//! Shared visibility and short-lived read transactions.
use super::*;

pub(crate) struct VisibleScope {
    worktree_id: String,
}
impl VisibleScope {
    pub(crate) fn new(wt: &str) -> Self {
        Self {
            worktree_id: wt.to_owned(),
        }
    }
    pub(crate) fn is_overlay(&self) -> bool {
        !self.worktree_id.is_empty()
    }
    fn visible(&self, a: &str, i: usize, edge: bool) -> String {
        let owned = format!("{a}.worktree_id=?{i}");
        if !self.is_overlay() {
            return owned;
        }
        let (path, overrides) = if edge {
            (
                "src_rel_path",
                format!(" UNION SELECT src_rel_path FROM cg_edges WHERE worktree_id=?{i}"),
            )
        } else {
            ("rel_path", String::new())
        };
        format!(
            "({owned} OR ({a}.worktree_id='' AND {a}.{path} NOT IN (SELECT rel_path FROM cg_files WHERE worktree_id=?{i}{overrides})))"
        )
    }
    pub(crate) fn symbol_visible(&self, a: &str, i: usize) -> String {
        self.visible(a, i, false)
    }
    pub(crate) fn edge_visible(&self, a: &str, i: usize) -> String {
        self.visible(a, i, true)
    }
    pub(crate) fn file_visible(&self, a: &str, i: usize, live_only: bool) -> String {
        let visible = self.visible(a, i, false);
        if live_only {
            format!("({a}.deleted=0 AND {visible})")
        } else {
            visible
        }
    }
}

#[derive(Default)]
pub(crate) struct SnapshotStamp {
    pub(crate) schema_version: u32,
    base_sync_gen: u64,
    wt_seen_base_gen: u64,
    pub(crate) indexed_head: String,
    last_sync_ms: i64,
}
impl SnapshotStamp {
    pub(crate) fn load(conn: &Connection, wt: &str) -> T3Result<Self> {
        if !has_table(conn, "cg_meta")? {
            return Ok(Self {
                schema_version: 1,
                ..Self::default()
            });
        }
        let head = if wt.is_empty() {
            "base_git_head".to_owned()
        } else {
            format!("wt_git_head:{wt}")
        };
        conn.query_row(
            "SELECT (SELECT value FROM cg_meta WHERE key='schema_version'),
 (SELECT value FROM cg_meta WHERE key='base_sync_gen'),
 (SELECT value FROM cg_meta WHERE key=?1),
 (SELECT value FROM cg_meta WHERE key=?2),
 (SELECT value FROM cg_meta WHERE key='last_sync_ms')",
            params![format!("wt_base_sync_gen:{wt}"), head],
            |r| {
                let number = |i: usize| {
                    r.get::<_, Option<String>>(i)
                        .map(|v| v.and_then(|s| s.parse::<u64>().ok()))
                };
                Ok(Self {
                    schema_version: schema_version_opt(r.get_ref(0)?).unwrap_or(1),
                    base_sync_gen: number(1)?.unwrap_or(0),
                    wt_seen_base_gen: number(2)?.unwrap_or(u64::MAX),
                    indexed_head: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                    last_sync_ms: number(4)?
                        .and_then(|v| i64::try_from(v).ok())
                        .unwrap_or_default(),
                })
            },
        )
        .map_err(sqlite_err)
    }
    pub(crate) fn stale(&self, wt: &str) -> bool {
        !wt.is_empty() && (self.last_sync_ms == 0 || self.wt_seen_base_gen != self.base_sync_gen)
    }
}

pub(crate) struct ReadSnapshot<'c>(Option<&'c Connection>);
impl<'c> ReadSnapshot<'c> {
    pub(crate) fn owns_tx(&self) -> bool {
        self.0.is_some()
    }
    pub(crate) fn begin(conn: &'c Connection) -> T3Result<Self> {
        if !conn.is_autocommit() {
            return Ok(Self(None));
        }
        conn.execute_batch("BEGIN DEFERRED").map_err(sqlite_err)?;
        Ok(Self(Some(conn)))
    }
}
impl Drop for ReadSnapshot<'_> {
    fn drop(&mut self) {
        if let Some(c) = self.0 {
            let _ = c.execute_batch("ROLLBACK");
        }
    }
}

#[derive(Default)]
pub(crate) struct InheritedRebindings {
    pub(crate) base_to_overlay: HashMap<String, String>,
    shadowed_edge_paths: HashSet<String>,
    overlay_to_bases: HashMap<String, Vec<String>>,
    pub(crate) hidden: HashSet<String>,
}
impl InheritedRebindings {
    // Mirrors VisibleScope::edge_visible, including paths overridden by edges alone.
    pub(crate) fn is_edge_visible(&self, wt: &str, edge_wt: &str, path: &str) -> bool {
        edge_wt == wt || (edge_wt.is_empty() && !self.shadowed_edge_paths.contains(path))
    }

    pub(crate) fn load(conn: &Connection, wt: &str) -> T3Result<Self> {
        let mut out = Self::default();
        if wt.is_empty() {
            return Ok(out);
        }
        out.shadowed_edge_paths = conn
            .prepare_cached(
                "SELECT rel_path FROM cg_files WHERE worktree_id=?1
             UNION SELECT src_rel_path FROM cg_edges WHERE worktree_id=?1",
            )
            .map_err(sqlite_err)?
            .query_map([wt], |r| r.get(0))
            .map_err(sqlite_err)?
            .collect::<rusqlite::Result<_>>()
            .map_err(sqlite_err)?;
        // Preserve the old LIMIT 1 tie-break without a correlated lookup for each base row.
        let key = |row: &rusqlite::Row<'_>| -> rusqlite::Result<(String, String, String)> {
            Ok((row.get(1)?, row.get(2)?, row.get(3)?))
        };
        let mut overlay = HashMap::new();
        let mut live = conn
            .prepare_cached(
                "SELECT s.id, s.rel_path, s.qualified_name, s.kind
             FROM cg_files f JOIN cg_symbols s
               ON s.worktree_id = f.worktree_id AND s.rel_path = f.rel_path
             WHERE f.worktree_id = ?1 AND f.deleted = 0 ORDER BY s.line_start, s.id",
            )
            .map_err(sqlite_err)?;
        let mut rows = live.query([wt]).map_err(sqlite_err)?;
        while let Some(row) = rows.next().map_err(sqlite_err)? {
            let id: String = row.get(0).map_err(sqlite_err)?;
            overlay.entry(key(row).map_err(sqlite_err)?).or_insert(id);
        }

        let mut base = conn
            .prepare_cached(
                "SELECT b.id, b.rel_path, b.qualified_name, b.kind, f.deleted
             FROM cg_files f JOIN cg_symbols b ON b.worktree_id = '' AND b.rel_path = f.rel_path
             WHERE f.worktree_id = ?1 ORDER BY b.id",
            )
            .map_err(sqlite_err)?;
        let mut rows = base.query([wt]).map_err(sqlite_err)?;
        while let Some(row) = rows.next().map_err(sqlite_err)? {
            let id: String = row.get(0).map_err(sqlite_err)?;
            if !row.get::<_, bool>(4).map_err(sqlite_err)?
                && let Some(target) = overlay.get(&key(row).map_err(sqlite_err)?)
            {
                out.base_to_overlay.insert(id.clone(), target.clone());
                out.overlay_to_bases
                    .entry(target.clone())
                    .or_default()
                    .push(id);
            } else {
                out.hidden.insert(id);
            }
        }
        Ok(out)
    }

    pub(crate) fn originals(&self, id: &str) -> &[String] {
        self.overlay_to_bases.get(id).map_or(&[], Vec::as_slice)
    }
}
