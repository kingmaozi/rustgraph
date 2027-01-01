//! Shared visibility and short-lived read transactions.
use super::*;

pub(crate) struct VisibleScope {
    worktree_id: String,
    has_shares: bool,
}
impl VisibleScope {
    pub(crate) fn new(wt: &str) -> Self {
        Self::with_shares(wt, false)
    }
    pub(crate) fn has_shares(&self) -> bool {
        self.is_overlay() && self.has_shares
    }
    pub(crate) fn for_conn(conn: &Connection, wt: &str) -> T3Result<Self> {
        Ok(Self::with_shares(
            wt,
            !wt.is_empty() && has_table(conn, "cg_wt_shares")?,
        ))
    }
    pub(crate) fn with_shares(wt: &str, has_shares: bool) -> Self {
        Self {
            worktree_id: wt.to_owned(),
            has_shares,
        }
    }
    pub(crate) fn is_overlay(&self) -> bool {
        !self.worktree_id.is_empty()
    }
    pub(crate) fn file_scopes(&self, i: usize) -> String {
        if self.has_shares() {
            format!(
                "SELECT '' UNION SELECT ?{i} UNION SELECT source_wt FROM cg_wt_shares WHERE worktree_id=?{i}"
            )
        } else {
            format!("'', ?{i}")
        }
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
        if self.has_shares {
            let blocked =
                format!("SELECT rel_path FROM cg_files WHERE worktree_id=?{i}{overrides}");
            let shares =
                format!("SELECT source_wt,rel_path FROM cg_wt_shares WHERE worktree_id=?{i}");
            return format!("({owned} OR ({a}.{path} NOT IN ({blocked}) AND (
                ({a}.worktree_id,{a}.{path}) IN ({shares}) OR
                ({a}.worktree_id='' AND {a}.{path} NOT IN (SELECT rel_path FROM cg_wt_shares WHERE worktree_id=?{i})))))");
        }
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
    pub(crate) shared_sources: Vec<String>,
    shared_paths: HashMap<String, String>,
    owned_files: HashSet<String>,
    edge_override_paths: HashSet<String>,
    overlay_to_bases: HashMap<String, Vec<String>>,
    pub(crate) hidden: HashSet<String>,
    pub(crate) rebound_tests: HashSet<String>,
}
impl InheritedRebindings {
    pub(crate) fn has_override(&self, path: &str) -> bool {
        self.edge_override_paths.contains(path)
    }
    pub(super) fn shared_path(&self, path: &str) -> &str {
        self.shared_paths.get(path).map_or("", String::as_str)
    }
    pub(super) fn overrides(&self) -> HashSet<String> {
        self.edge_override_paths
            .difference(&self.owned_files)
            .cloned()
            .collect()
    }
    pub(super) fn set_overrides(&mut self, paths: HashSet<String>) {
        self.edge_override_paths = paths;
    }
    // Mirrors VisibleScope::edge_visible, including paths overridden by edges alone.
    pub(crate) fn is_edge_visible(&self, wt: &str, edge_wt: &str, path: &str) -> bool {
        edge_wt == wt
            || (!self.owned_files.contains(path)
                && !self.has_override(path)
                && edge_wt == self.shared_paths.get(path).map_or("", String::as_str))
    }

    pub(crate) fn load(conn: &Connection, wt: &str) -> T3Result<Self> {
        let mut out = Self::default();
        if wt.is_empty() {
            return Ok(out);
        }
        let paths = |sql: &str| {
            conn.prepare_cached(sql)
                .and_then(|mut q| q.query_map([wt], |r| r.get(0))?.collect())
                .map_err(sqlite_err)
        };
        out.owned_files = paths("SELECT rel_path FROM cg_files WHERE worktree_id=?1")?;
        out.edge_override_paths =
            paths("SELECT DISTINCT src_rel_path FROM cg_edges WHERE worktree_id=?1")?;
        if has_table(conn, "cg_wt_shares")? {
            out.shared_paths = conn
                .prepare_cached("SELECT rel_path,source_wt FROM cg_wt_shares WHERE worktree_id=?1")
                .and_then(|mut q| q.query_map([wt], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
                .map_err(sqlite_err)?;
            out.shared_sources
                .extend(out.shared_paths.values().cloned());
            out.shared_sources.sort_unstable();
            out.shared_sources.dedup();
        }
        // Keep indexed, two-pass probes for ordinary overlays, including
        // legacy databases where the sharing table does not exist.
        let owned = "SELECT s.id,s.rel_path,s.qualified_name,s.kind,0,s.signature,s.line_start,s.worktree_id
             FROM cg_files f JOIN cg_symbols s
               ON s.worktree_id=f.worktree_id AND s.rel_path=f.rel_path
             WHERE f.worktree_id=?1 AND f.deleted=0 ORDER BY s.line_start,s.id";
        let base = "SELECT b.id,b.rel_path,b.qualified_name,b.kind,1,b.signature,b.line_start,b.worktree_id
             FROM cg_files f JOIN cg_symbols b ON b.worktree_id='' AND b.rel_path=f.rel_path
             WHERE f.worktree_id=?1 ORDER BY b.line_start,b.id";
        // Only load base replacements for paths missing from a borrowed slot.
        let shared="WITH files AS (
            SELECT rel_path,worktree_id,deleted FROM cg_files WHERE worktree_id=?1
            UNION ALL SELECT rel_path,source_wt,0 FROM cg_wt_shares WHERE worktree_id=?1
        ), missing AS (
            SELECT f.rel_path,f.worktree_id FROM cg_files f
            WHERE f.worktree_id IN (SELECT source_wt FROM cg_wt_shares WHERE worktree_id=?1)
            AND f.deleted=0 AND NOT EXISTS (SELECT 1 FROM cg_wt_shares sh WHERE sh.worktree_id=?1
            AND sh.rel_path=f.rel_path AND sh.source_wt=f.worktree_id)
        ), candidates(rel_path,wt,original) AS (
            SELECT rel_path,worktree_id,0 FROM files WHERE deleted=0
            UNION SELECT rel_path,'',0 FROM missing WHERE rel_path NOT IN (SELECT rel_path FROM files)
            UNION SELECT rel_path,'',1 FROM files
            UNION SELECT rel_path,worktree_id,1 FROM missing)
        SELECT s.id,s.rel_path,s.qualified_name,s.kind,c.original,s.signature,s.line_start,s.worktree_id
        FROM candidates c JOIN cg_symbols s ON s.worktree_id=c.wt AND s.rel_path=c.rel_path
        ORDER BY c.original,s.line_start,s.id";
        let queries: &[&str] = if out.shared_sources.is_empty() {
            &[owned, base]
        } else {
            &[shared]
        };
        #[derive(Default)]
        struct Group {
            live: Vec<(String, String, i64)>,
            old: HashMap<String, Vec<(String, String, i64)>>,
        }
        let mut groups = HashMap::<_, Group>::new();
        for &sql in queries {
            let mut q = conn.prepare_cached(sql).map_err(sqlite_err)?;
            let mut rows = q.query([wt]).map_err(sqlite_err)?;

            while let Some(row) = rows.next().map_err(sqlite_err)? {
                let id = text_field(row, 0)?.to_owned();
                let key = (
                    text_field(row, 1)?.to_owned(),
                    text_field(row, 2)?.to_owned(),
                    text_field(row, 3)?.to_owned(),
                );
                let group = groups.entry(key).or_default();
                let symbol = (
                    id,
                    text_field(row, 5)?.to_owned(),
                    row.get(6).map_err(sqlite_err)?,
                );
                if row.get::<_, bool>(4).map_err(sqlite_err)? {
                    group
                        .old
                        .entry(text_field(row, 7)?.to_owned())
                        .or_default()
                        .push(symbol);
                } else {
                    group.live.push(symbol);
                }
            }
        }
        for ((path, name, _), group) in groups {
            for originals in group.old.into_values() {
                // Reserve exact matches before allowing a changed signature to take a slot.
                let mut available = vec![true; group.live.len()];
                let mut matches = vec![None; originals.len()];
                for pass in 0..3 {
                    let key = |signature: &str, line: i64| match pass {
                        0 => (signature.to_owned(), 0),
                        1 => (String::new(), line),
                        _ => (String::new(), 0),
                    };
                    let mut slots = HashMap::<_, Vec<usize>>::new();
                    for (i, (_, signature, line)) in group.live.iter().enumerate().rev() {
                        if available[i] {
                            slots.entry(key(signature, *line)).or_default().push(i);
                        }
                    }
                    for (slot, (_, signature, line)) in matches.iter_mut().zip(&originals) {
                        if slot.is_none()
                            && let Some(i) =
                                slots.get_mut(&key(signature, *line)).and_then(Vec::pop)
                        {
                            available[i] = false;
                            *slot = Some(i);
                        }
                    }
                    if !available.contains(&true) {
                        break;
                    }
                }
                for ((id, _, _), slot) in originals.into_iter().zip(matches) {
                    if let Some(i) = slot {
                        let (target, signature, _) = &group.live[i];
                        if crate::query::priority::test_parts(&path, &name, signature) {
                            out.rebound_tests.insert(target.clone());
                        }
                        out.base_to_overlay.insert(id.clone(), target.clone());
                        out.overlay_to_bases
                            .entry(target.clone())
                            .or_default()
                            .push(id);
                    } else {
                        out.hidden.insert(id);
                    }
                }
            }
        }
        Ok(out)
    }

    pub(crate) fn originals(&self, id: &str) -> &[String] {
        self.overlay_to_bases.get(id).map_or(&[], Vec::as_slice)
    }
}
