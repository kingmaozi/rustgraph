//! Shared visibility and short-lived read transactions.
use super::*;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::BTreeMap;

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

pub(crate) type RebindGroupKey = (String, String, String);

const REBIND_GROUP_PROMOTE_THRESHOLD: usize = 64;
const EDGE_OVERRIDE_PROMOTE_THRESHOLD: usize = 64;

pub(crate) const SQL_OWNED_FILES: &str =
    "SELECT rel_path, deleted FROM cg_files WHERE worktree_id=?1";
pub(crate) const SQL_SHARED_PATHS: &str =
    "SELECT rel_path, source_wt FROM cg_wt_shares WHERE worktree_id=?1";
pub(crate) const SQL_EDGE_OVERRIDE_EXISTS: &str =
    "SELECT EXISTS(SELECT 1 FROM cg_edges WHERE worktree_id=?1 AND src_rel_path=?2)";
pub(crate) const SQL_EDGE_OVERRIDE_ALL: &str =
    "SELECT DISTINCT src_rel_path FROM cg_edges WHERE worktree_id=?1";
pub(crate) const SQL_MISSING_PATHS: &str = "SELECT DISTINCT f.rel_path
FROM (SELECT DISTINCT source_wt FROM cg_wt_shares WHERE worktree_id=?1) src
JOIN cg_files f ON f.worktree_id=src.source_wt AND f.deleted=0
LEFT JOIN cg_wt_shares sh ON sh.worktree_id=?1 AND sh.rel_path=f.rel_path AND sh.source_wt=f.worktree_id
WHERE sh.rel_path IS NULL";
pub(crate) const SQL_LAZY_SYMBOL_GROUPS_BY_IDS: &str =
    "WITH ids(id) AS (SELECT value FROM json_each(?1))
SELECT s.id, s.rel_path, s.qualified_name, s.kind
FROM ids CROSS JOIN cg_symbols s ON s.id=ids.id";
pub(crate) const SQL_LAZY_OWNED_LIVE_SYMBOLS: &str =
    "WITH paths(rel_path) AS (SELECT value FROM json_each(?2)),
     names(qualified_name) AS (SELECT value FROM json_each(?3))
SELECT s.id, s.rel_path, s.qualified_name, s.kind, 0, s.signature, s.line_start, s.worktree_id
FROM paths p
CROSS JOIN cg_symbols s ON s.worktree_id=?1 AND s.rel_path=p.rel_path
WHERE s.qualified_name IN (SELECT qualified_name FROM names)
ORDER BY s.line_start, s.id";
pub(crate) const SQL_LAZY_BASE_SYMBOLS: &str =
    "WITH paths(rel_path) AS (SELECT value FROM json_each(?1)),
     names(qualified_name) AS (SELECT value FROM json_each(?2))
SELECT s.id, s.rel_path, s.qualified_name, s.kind, 1, s.signature, s.line_start, s.worktree_id
FROM paths p
CROSS JOIN cg_symbols s ON s.worktree_id='' AND s.rel_path=p.rel_path
WHERE s.qualified_name IN (SELECT qualified_name FROM names)
ORDER BY s.line_start, s.id";
pub(crate) const SQL_LAZY_SHARED_SYMBOLS: &str = "WITH paths(rel_path) AS (SELECT value FROM json_each(?2)),
     names(qualified_name) AS (SELECT value FROM json_each(?3)),
     files AS (
         SELECT rel_path, worktree_id, deleted FROM cg_files
         WHERE worktree_id=?1 AND rel_path IN (SELECT rel_path FROM paths)
         UNION ALL
         SELECT rel_path, source_wt, 0 FROM cg_wt_shares
         WHERE worktree_id=?1 AND rel_path IN (SELECT rel_path FROM paths)
     ), missing AS (
         SELECT f.rel_path, f.worktree_id
         FROM (SELECT DISTINCT source_wt FROM cg_wt_shares WHERE worktree_id=?1) src
         CROSS JOIN paths p
         JOIN cg_files f ON f.worktree_id=src.source_wt AND f.rel_path=p.rel_path
         LEFT JOIN cg_wt_shares sh ON sh.worktree_id=?1 AND sh.rel_path=f.rel_path AND sh.source_wt=f.worktree_id
         WHERE f.deleted=0 AND sh.rel_path IS NULL
     ), candidates(rel_path, wt, original) AS (
         SELECT rel_path, worktree_id, 0 FROM files WHERE deleted=0
         UNION SELECT rel_path, '', 0 FROM missing WHERE rel_path NOT IN (SELECT rel_path FROM files)
         UNION SELECT rel_path, '', 1 FROM files
         UNION SELECT rel_path, worktree_id, 1 FROM missing
     )
SELECT s.id, s.rel_path, s.qualified_name, s.kind, c.original, s.signature, s.line_start, s.worktree_id
FROM candidates c
CROSS JOIN cg_symbols s ON s.worktree_id=c.wt AND s.rel_path=c.rel_path
WHERE s.qualified_name IN (SELECT qualified_name FROM names)
ORDER BY c.original, s.line_start, s.id";

#[derive(Default)]
struct RebindGroup {
    live: Vec<(String, String, i64)>,
    old: BTreeMap<String, Vec<(String, String, i64)>>,
}

#[derive(Default)]
struct RebindMaps {
    base_to_overlay: HashMap<String, String>,
    overlay_to_bases: HashMap<String, Vec<String>>,
    hidden: HashSet<String>,
    rebound_tests: HashSet<String>,
}

fn match_rebind_group(path: &str, name: &str, group: RebindGroup, out: &mut RebindMaps) {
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
                    && let Some(i) = slots.get_mut(&key(signature, *line)).and_then(Vec::pop)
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
                if crate::query::priority::test_parts(path, name, signature) {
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

pub(crate) enum TargetRebind {
    Mapped { id: String, is_rebound_test: bool },
    Hidden,
    Normal,
}

#[derive(Default)]
struct ScopeOverlayFiles {
    wt: String,
    owned_files: HashSet<String>,
    owned_live_files: HashSet<String>,
    shared_paths: HashMap<String, String>,
    shared_sources: Vec<String>,
    missing_paths: OnceCell<HashSet<String>>,
    edge_override_full: Cell<bool>,
    edge_override_all: RefCell<HashSet<String>>,
    edge_override_cache: RefCell<HashMap<String, bool>>,
    #[cfg(test)]
    override_queries: Cell<usize>,
}

impl ScopeOverlayFiles {
    fn open_lazy(conn: &Connection, wt: &str) -> T3Result<Self> {
        let mut out = Self {
            wt: wt.to_owned(),
            ..Self::default()
        };
        if wt.is_empty() {
            return Ok(out);
        }
        {
            let mut stmt = conn.prepare_cached(SQL_OWNED_FILES).map_err(sqlite_err)?;
            let mut rows = stmt.query([wt]).map_err(sqlite_err)?;
            while let Some(row) = rows.next().map_err(sqlite_err)? {
                let path: String = row.get(0).map_err(sqlite_err)?;
                let deleted: i64 = row.get(1).map_err(sqlite_err)?;
                if deleted == 0 {
                    out.owned_live_files.insert(path.clone());
                }
                out.owned_files.insert(path);
            }
        }
        if has_table(conn, "cg_wt_shares")? {
            out.shared_paths = conn
                .prepare_cached(SQL_SHARED_PATHS)
                .and_then(|mut q| q.query_map([wt], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
                .map_err(sqlite_err)?;
            out.shared_sources
                .extend(out.shared_paths.values().cloned());
            out.shared_sources.sort_unstable();
            out.shared_sources.dedup();
        }
        Ok(out)
    }

    fn load_all_edge_overrides(&self, conn: &Connection) -> T3Result<()> {
        if self.edge_override_full.get() || self.wt.is_empty() {
            return Ok(());
        }
        #[cfg(test)]
        self.override_queries.set(self.override_queries.get() + 1);
        let paths: HashSet<String> = conn
            .prepare_cached(SQL_EDGE_OVERRIDE_ALL)
            .and_then(|mut q| q.query_map([&self.wt], |r| r.get(0))?.collect())
            .map_err(sqlite_err)?;
        *self.edge_override_all.borrow_mut() = paths;
        self.edge_override_cache.borrow_mut().clear();
        self.edge_override_full.set(true);
        Ok(())
    }

    fn promote_overrides_from(&self, paths: HashSet<String>) {
        if self.edge_override_full.get() {
            return;
        }
        *self.edge_override_all.borrow_mut() = paths;
        self.edge_override_cache.borrow_mut().clear();
        self.edge_override_full.set(true);
    }

    fn has_override(&self, conn: &Connection, path: &str) -> T3Result<bool> {
        if self.wt.is_empty() {
            return Ok(false);
        }
        if self.edge_override_full.get() {
            return Ok(self.edge_override_all.borrow().contains(path));
        }
        if let Some(&cached) = self.edge_override_cache.borrow().get(path) {
            return Ok(cached);
        }
        if self.edge_override_cache.borrow().len() >= EDGE_OVERRIDE_PROMOTE_THRESHOLD {
            self.load_all_edge_overrides(conn)?;
            return Ok(self.edge_override_all.borrow().contains(path));
        }
        #[cfg(test)]
        self.override_queries.set(self.override_queries.get() + 1);
        let exists: bool = conn
            .prepare_cached(SQL_EDGE_OVERRIDE_EXISTS)
            .and_then(|mut q| q.query_row(params![&self.wt, path], |r| r.get(0)))
            .map_err(sqlite_err)?;
        self.edge_override_cache
            .borrow_mut()
            .insert(path.to_owned(), exists);
        Ok(exists)
    }

    fn is_edge_visible(
        &self,
        conn: &Connection,
        wt: &str,
        edge_wt: &str,
        path: &str,
    ) -> T3Result<bool> {
        if edge_wt == wt {
            return Ok(true);
        }
        if self.owned_files.contains(path) {
            return Ok(false);
        }
        if edge_wt != self.shared_paths.get(path).map_or("", String::as_str) {
            return Ok(false);
        }
        Ok(!self.has_override(conn, path)?)
    }

    fn missing_paths(&self, conn: &Connection) -> T3Result<&HashSet<String>> {
        if let Some(cached) = self.missing_paths.get() {
            return Ok(cached);
        }
        let loaded: HashSet<String> = if self.shared_sources.is_empty() {
            HashSet::new()
        } else {
            conn.prepare_cached(SQL_MISSING_PATHS)
                .and_then(|mut q| q.query_map([&self.wt], |r| r.get(0))?.collect())
                .map_err(sqlite_err)?
        };
        Ok(self.missing_paths.get_or_init(|| loaded))
    }

    fn rebind_relevant_path(&self, conn: &Connection, path: &str) -> T3Result<bool> {
        if self.wt.is_empty() {
            return Ok(false);
        }
        if self.owned_files.contains(path) || self.shared_paths.contains_key(path) {
            return Ok(true);
        }
        if self.shared_sources.is_empty() {
            return Ok(false);
        }
        Ok(self.missing_paths(conn)?.contains(path))
    }
}

/// Lightweight handle proving that the caller ensured relevant symbol groups
/// on the parent [`LazyRebindings`] before reading its maps.
#[derive(Clone, Copy)]
pub(crate) struct EnsuredRebindings<'a>(&'a LazyRebindings);

impl EnsuredRebindings<'_> {
    pub(crate) fn base_to_overlay(&self, id: &str) -> Option<String> {
        self.0.maps.borrow().base_to_overlay.get(id).cloned()
    }

    pub(crate) fn originals(&self, id: &str) -> Vec<String> {
        self.0
            .maps
            .borrow()
            .overlay_to_bases
            .get(id)
            .cloned()
            .unwrap_or_default()
    }

    pub(crate) fn hidden(&self, id: &str) -> bool {
        self.0.maps.borrow().hidden.contains(id)
    }

    pub(crate) fn is_edge_visible(
        &self,
        conn: &Connection,
        wt: &str,
        edge_wt: &str,
        path: &str,
    ) -> T3Result<bool> {
        self.0.is_edge_visible(conn, wt, edge_wt, path)
    }
}

/// Per-snapshot, on-demand grouped loader for [`InheritedRebindings`].
/// Keeps all rebinding maps private behind controlled `ensure_*` methods so
/// callers cannot accidentally read unensured groups.
pub(crate) struct LazyRebindings {
    wt: String,
    files: ScopeOverlayFiles,
    full_loaded: Cell<bool>,
    loaded_groups: RefCell<HashSet<RebindGroupKey>>,
    checked_ids: RefCell<HashSet<String>>,
    maps: RefCell<RebindMaps>,
    #[cfg(test)]
    symbol_rebind_queries: Cell<usize>,
    #[cfg(test)]
    group_id_queries: Cell<usize>,
}

impl LazyRebindings {
    pub(crate) fn open_lazy(conn: &Connection, wt: &str) -> T3Result<Self> {
        Ok(Self {
            wt: wt.to_owned(),
            files: ScopeOverlayFiles::open_lazy(conn, wt)?,
            full_loaded: Cell::new(false),
            loaded_groups: RefCell::new(HashSet::new()),
            checked_ids: RefCell::new(HashSet::new()),
            maps: RefCell::new(RebindMaps::default()),
            #[cfg(test)]
            symbol_rebind_queries: Cell::new(0),
            #[cfg(test)]
            group_id_queries: Cell::new(0),
        })
    }

    pub(crate) fn is_overlay(&self) -> bool {
        !self.wt.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn is_full(&self) -> bool {
        self.full_loaded.get()
    }

    #[cfg(test)]
    pub(crate) fn symbol_rebind_queries(&self) -> usize {
        self.symbol_rebind_queries.get()
    }

    #[cfg(test)]
    pub(crate) fn override_queries(&self) -> usize {
        self.files.override_queries.get()
    }

    #[cfg(test)]
    pub(crate) fn group_id_queries(&self) -> usize {
        self.group_id_queries.get()
    }

    pub(crate) fn has_shared_sources(&self) -> bool {
        !self.files.shared_sources.is_empty()
    }

    pub(crate) fn is_edge_visible(
        &self,
        conn: &Connection,
        wt: &str,
        edge_wt: &str,
        path: &str,
    ) -> T3Result<bool> {
        self.files.is_edge_visible(conn, wt, edge_wt, path)
    }

    pub(crate) fn is_rebind_relevant_path(&self, conn: &Connection, path: &str) -> T3Result<bool> {
        self.files.rebind_relevant_path(conn, path)
    }

    fn promote_full(&self, conn: &Connection) -> T3Result<()> {
        if self.full_loaded.get() {
            return Ok(());
        }
        #[cfg(test)]
        self.symbol_rebind_queries
            .set(self.symbol_rebind_queries.get() + 1);
        let full = InheritedRebindings::load_full(conn, &self.wt)?;
        self.files.promote_overrides_from(full.edge_override_paths);
        let mut maps = self.maps.borrow_mut();
        maps.base_to_overlay = full.base_to_overlay;
        maps.overlay_to_bases = full.overlay_to_bases;
        maps.hidden = full.hidden;
        maps.rebound_tests = full.rebound_tests;
        self.loaded_groups.borrow_mut().clear();
        self.checked_ids.borrow_mut().clear();
        self.full_loaded.set(true);
        Ok(())
    }

    pub(crate) fn ensure_groups(
        &self,
        conn: &Connection,
        keys: impl IntoIterator<Item = RebindGroupKey>,
    ) -> T3Result<EnsuredRebindings<'_>> {
        if self.wt.is_empty() || self.full_loaded.get() {
            return Ok(EnsuredRebindings(self));
        }
        let mut new_keys = HashSet::new();
        {
            let loaded = self.loaded_groups.borrow();
            for key in keys {
                if !loaded.contains(&key) && self.files.rebind_relevant_path(conn, &key.0)? {
                    new_keys.insert(key);
                }
            }
        }
        if new_keys.is_empty() {
            return Ok(EnsuredRebindings(self));
        }
        if self.loaded_groups.borrow().len() + new_keys.len() > REBIND_GROUP_PROMOTE_THRESHOLD {
            self.promote_full(conn)?;
            return Ok(EnsuredRebindings(self));
        }

        let mut all_paths = HashSet::new();
        let mut live_paths = HashSet::new();
        let mut names = HashSet::new();
        for (path, qname, _) in &new_keys {
            if all_paths.insert(path.as_str()) && self.files.owned_live_files.contains(path) {
                live_paths.insert(path.as_str());
            }
            names.insert(qname.as_str());
        }
        let paths_json = serde_json::json!(all_paths.into_iter().collect::<Vec<_>>()).to_string();
        let names_json = serde_json::json!(names.into_iter().collect::<Vec<_>>()).to_string();
        let mut groups = HashMap::<RebindGroupKey, RebindGroup>::new();
        let collect_row = |row: &rusqlite::Row<'_>,
                           groups: &mut HashMap<RebindGroupKey, RebindGroup>|
         -> T3Result<()> {
            let key = (
                text_field(row, 1)?.to_owned(),
                text_field(row, 2)?.to_owned(),
                text_field(row, 3)?.to_owned(),
            );
            if !new_keys.contains(&key) {
                return Ok(());
            }
            let symbol = (
                text_field(row, 0)?.to_owned(),
                text_field(row, 5)?.to_owned(),
                row.get(6).map_err(sqlite_err)?,
            );
            let group = groups.entry(key).or_default();
            if row.get::<_, bool>(4).map_err(sqlite_err)? {
                group
                    .old
                    .entry(text_field(row, 7)?.to_owned())
                    .or_default()
                    .push(symbol);
            } else {
                group.live.push(symbol);
            }
            Ok(())
        };

        if self.files.shared_sources.is_empty() {
            if !live_paths.is_empty() {
                let live_json =
                    serde_json::json!(live_paths.into_iter().collect::<Vec<_>>()).to_string();
                #[cfg(test)]
                self.symbol_rebind_queries
                    .set(self.symbol_rebind_queries.get() + 1);
                let mut stmt = conn
                    .prepare_cached(SQL_LAZY_OWNED_LIVE_SYMBOLS)
                    .map_err(sqlite_err)?;
                let mut rows = stmt
                    .query(params![&self.wt, &live_json, &names_json])
                    .map_err(sqlite_err)?;
                while let Some(row) = rows.next().map_err(sqlite_err)? {
                    collect_row(row, &mut groups)?;
                }
            }
            #[cfg(test)]
            self.symbol_rebind_queries
                .set(self.symbol_rebind_queries.get() + 1);
            let mut stmt = conn
                .prepare_cached(SQL_LAZY_BASE_SYMBOLS)
                .map_err(sqlite_err)?;
            let mut rows = stmt
                .query(params![&paths_json, &names_json])
                .map_err(sqlite_err)?;
            while let Some(row) = rows.next().map_err(sqlite_err)? {
                collect_row(row, &mut groups)?;
            }
        } else {
            #[cfg(test)]
            self.symbol_rebind_queries
                .set(self.symbol_rebind_queries.get() + 1);
            let mut stmt = conn
                .prepare_cached(SQL_LAZY_SHARED_SYMBOLS)
                .map_err(sqlite_err)?;
            let mut rows = stmt
                .query(params![&self.wt, &paths_json, &names_json])
                .map_err(sqlite_err)?;
            while let Some(row) = rows.next().map_err(sqlite_err)? {
                collect_row(row, &mut groups)?;
            }
        }

        let mut maps = self.maps.borrow_mut();
        for ((path, name, _), group) in groups {
            match_rebind_group(&path, &name, group, &mut maps);
        }
        self.loaded_groups.borrow_mut().extend(new_keys);
        Ok(EnsuredRebindings(self))
    }

    pub(crate) fn ensure_for_symbol_ids(
        &self,
        conn: &Connection,
        ids: &[String],
    ) -> T3Result<EnsuredRebindings<'_>> {
        if self.wt.is_empty() || self.full_loaded.get() || ids.is_empty() {
            return Ok(EnsuredRebindings(self));
        }
        let mut pending = Vec::new();
        {
            let checked = self.checked_ids.borrow();
            let mut seen = HashSet::new();
            for id in ids {
                if !id.is_empty() && !checked.contains(id) && seen.insert(id.as_str()) {
                    pending.push(id.as_str());
                }
            }
        }
        if pending.is_empty() {
            return Ok(EnsuredRebindings(self));
        }
        let ids_json = serde_json::json!(&pending).to_string();
        #[cfg(test)]
        self.group_id_queries.set(self.group_id_queries.get() + 1);
        let mut keys = Vec::new();
        {
            let mut stmt = conn
                .prepare_cached(SQL_LAZY_SYMBOL_GROUPS_BY_IDS)
                .map_err(sqlite_err)?;
            let mut rows = stmt.query([&ids_json]).map_err(sqlite_err)?;
            while let Some(row) = rows.next().map_err(sqlite_err)? {
                keys.push((
                    text_field(row, 1)?.to_owned(),
                    text_field(row, 2)?.to_owned(),
                    text_field(row, 3)?.to_owned(),
                ));
            }
        }
        let ensured = self.ensure_groups(conn, keys)?;
        if !self.full_loaded.get() {
            let mut checked = self.checked_ids.borrow_mut();
            for id in pending {
                checked.insert(id.to_owned());
            }
        }
        Ok(ensured)
    }

    pub(crate) fn lookup_outgoing_target(
        &self,
        conn: &Connection,
        id: &str,
        group: &RebindGroupKey,
    ) -> T3Result<TargetRebind> {
        if self.wt.is_empty() {
            return Ok(TargetRebind::Normal);
        }
        if !self.full_loaded.get() {
            if !self.files.rebind_relevant_path(conn, &group.0)? {
                return Ok(TargetRebind::Normal);
            }
            self.ensure_groups(conn, [group.clone()])?;
        }
        let maps = self.maps.borrow();
        if let Some(mapped) = maps.base_to_overlay.get(id) {
            return Ok(TargetRebind::Mapped {
                id: mapped.clone(),
                is_rebound_test: maps.rebound_tests.contains(mapped),
            });
        }
        if maps.hidden.contains(id) {
            return Ok(TargetRebind::Hidden);
        }
        Ok(TargetRebind::Normal)
    }

    #[cfg(test)]
    fn assert_matches_full(&self, full: &InheritedRebindings) {
        let maps = self.maps.borrow();
        assert_eq!(maps.base_to_overlay, full.base_to_overlay);
        assert_eq!(maps.overlay_to_bases, full.overlay_to_bases);
        assert_eq!(maps.hidden, full.hidden);
        assert_eq!(maps.rebound_tests, full.rebound_tests);
    }
}

#[cfg(test)]
mod l1_lazy_tests {
    use super::*;

    fn test_db() -> T3Result<Connection> {
        let db = Connection::open_in_memory().map_err(sqlite_err)?;
        db.execute_batch(
            "CREATE TABLE cg_wt_shares (
                worktree_id TEXT NOT NULL, rel_path TEXT NOT NULL, source_wt TEXT NOT NULL,
                PRIMARY KEY(worktree_id, rel_path)
            ) STRICT, WITHOUT ROWID;
            CREATE TABLE cg_files (
                worktree_id TEXT NOT NULL, rel_path TEXT NOT NULL, deleted INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY(worktree_id, rel_path)
            ) STRICT, WITHOUT ROWID;
            CREATE TABLE cg_symbols (
                id TEXT PRIMARY KEY, worktree_id TEXT NOT NULL, rel_path TEXT NOT NULL,
                name TEXT NOT NULL, qualified_name TEXT NOT NULL, kind TEXT NOT NULL,
                signature TEXT NOT NULL, line_start INTEGER NOT NULL
            ) STRICT;
            CREATE INDEX idx_cg_symbols_wt_file ON cg_symbols (worktree_id, rel_path);
            CREATE TABLE cg_edges (
                worktree_id TEXT NOT NULL, src_rel_path TEXT NOT NULL
            ) STRICT;
            CREATE INDEX idx_cg_edges_wt_file ON cg_edges (worktree_id, src_rel_path);",
        )
        .map_err(sqlite_err)?;
        Ok(db)
    }

    #[test]
    fn shared_cte_missing_multi_source_tombstone_and_overload_match_full() -> T3Result<()> {
        let db = test_db()?;
        db.execute_batch(
            "
            -- Base files
            INSERT INTO cg_files VALUES ('', 'shared1.rs', 0), ('', 'shared2.rs', 0),
                ('', 'missing.rs', 0), ('', 'tomb.rs', 0), ('', 'swap.rs', 0),
                ('', 'sig.rs', 0), ('', 'test_rebind.rs', 0), ('', 'untouched.rs', 0);

            -- Source worktrees
            INSERT INTO cg_files VALUES ('src1', 'shared1.rs', 0), ('src1', 'missing.rs', 0);
            INSERT INTO cg_files VALUES ('src2', 'shared2.rs', 0);
            -- Active wt1 owns tomb (deleted=1), swap, sig, test_rebind; shares shared1 from src1 & shared2 from src2.
            -- wt1 does NOT share missing.rs from src1, triggering the missing branch!
            INSERT INTO cg_files VALUES ('wt1', 'tomb.rs', 1), ('wt1', 'swap.rs', 0),
                ('wt1', 'sig.rs', 0), ('wt1', 'test_rebind.rs', 0);
            INSERT INTO cg_wt_shares VALUES ('wt1', 'shared1.rs', 'src1'), ('wt1', 'shared2.rs', 'src2');
            -- Separate worktree wt2 for isolation check.
            INSERT INTO cg_files VALUES ('wt2', 'untouched.rs', 0);

            -- Base symbols
            INSERT INTO cg_symbols VALUES
                ('b_sh1', '', 'shared1.rs', 'f1', 'f1', 'function', 'fn()', 1),
                ('b_sh2', '', 'shared2.rs', 'f2', 'f2', 'function', 'fn()', 1),
                ('b_miss', '', 'missing.rs', 'fm', 'fm', 'function', 'fn()', 1),
                ('b_tomb', '', 'tomb.rs', 'ft', 'ft', 'function', 'fn()', 1),
                ('b_sw1', '', 'swap.rs', 'ov', 'ov', 'function', 'str', 1),
                ('b_sw2', '', 'swap.rs', 'ov', 'ov', 'function', 'int', 2),
                ('b_sig_exact', '', 'sig.rs', 'sg', 'sg', 'function', 'exact', 1),
                ('b_sig_line', '', 'sig.rs', 'sg', 'sg', 'function', 'old_l2', 2),
                ('b_sig_slot', '', 'sig.rs', 'sg', 'sg', 'function', 'old_l3', 3),
                ('b_sig_drop', '', 'sig.rs', 'sg', 'sg', 'function', 'removed', 4),
                ('b_prod', '', 'test_rebind.rs', 'helper', 'helper', 'function', 'fn()', 1),
                ('b_unt', '', 'untouched.rs', 'u', 'u', 'function', 'fn()', 1);

            -- Source & overlay symbols
            INSERT INTO cg_symbols VALUES
                ('s1_sh1', 'src1', 'shared1.rs', 'f1', 'f1', 'function', 'fn()', 1),
                ('s1_miss', 'src1', 'missing.rs', 'fm', 'fm', 'function', 'fn()', 1),
                ('s2_sh2', 'src2', 'shared2.rs', 'f2', 'f2', 'function', 'fn()', 1),
                ('w1_sw_x', 'wt1', 'swap.rs', 'ov', 'ov', 'function', 'int', 1),
                ('w1_sw_y', 'wt1', 'swap.rs', 'ov', 'ov', 'function', 'str', 2),
                ('w1_sig_exact', 'wt1', 'sig.rs', 'sg', 'sg', 'function', 'exact', 10),
                ('w1_sig_line', 'wt1', 'sig.rs', 'sg', 'sg', 'function', 'new_l2', 2),
                ('w1_sig_slot', 'wt1', 'sig.rs', 'sg', 'sg', 'function', 'new_slot', 99),
                ('w1_test', 'wt1', 'test_rebind.rs', 'helper', 'helper', 'function', '#[test] fn()', 1),
                ('w2_unt', 'wt2', 'untouched.rs', 'u', 'u', 'function', 'fn()', 1);

            -- Edge-only override (no cg_files row for edge_only.rs in wt1)
            INSERT INTO cg_edges VALUES ('wt1', 'edge_only.rs');
            ",
        )
        .map_err(sqlite_err)?;

        let full = InheritedRebindings::load_full(&db, "wt1")?;
        let lazy = LazyRebindings::open_lazy(&db, "wt1")?;
        assert!(!lazy.is_full());
        assert_eq!(lazy.symbol_rebind_queries(), 0);
        assert_eq!(lazy.override_queries(), 0);

        // Irrelevant path triggers ZERO symbol rebinding queries.
        let _ = lazy.ensure_groups(
            &db,
            [("untouched.rs".into(), "u".into(), "function".into())],
        )?;
        assert_eq!(lazy.symbol_rebind_queries(), 0);

        // Load all relevant groups lazily (< 64 groups -> stays lazy!).
        let keys = vec![
            ("shared1.rs".into(), "f1".into(), "function".into()),
            ("shared2.rs".into(), "f2".into(), "function".into()),
            ("missing.rs".into(), "fm".into(), "function".into()),
            ("tomb.rs".into(), "ft".into(), "function".into()),
            ("swap.rs".into(), "ov".into(), "function".into()),
            ("sig.rs".into(), "sg".into(), "function".into()),
            ("test_rebind.rs".into(), "helper".into(), "function".into()),
        ];
        let _ = lazy.ensure_groups(&db, keys)?;
        assert!(!lazy.is_full());
        lazy.assert_matches_full(&full);

        // Spot-check all key semantics explicitly.
        let maps = lazy.maps.borrow();
        assert_eq!(maps.base_to_overlay["b_sh1"], "s1_sh1");
        assert_eq!(maps.base_to_overlay["b_sh2"], "s2_sh2");
        assert_eq!(maps.base_to_overlay["s1_miss"], "b_miss");
        assert!(maps.hidden.contains("b_tomb"));
        assert_eq!(maps.base_to_overlay["b_sw1"], "w1_sw_y");
        assert_eq!(maps.base_to_overlay["b_sw2"], "w1_sw_x");
        assert_eq!(maps.base_to_overlay["b_sig_exact"], "w1_sig_exact");
        assert_eq!(maps.base_to_overlay["b_sig_line"], "w1_sig_line");
        assert_eq!(maps.base_to_overlay["b_sig_slot"], "w1_sig_slot");
        assert!(maps.hidden.contains("b_sig_drop"));
        assert_eq!(maps.base_to_overlay["b_prod"], "w1_test");
        assert!(maps.rebound_tests.contains("w1_test"));
        drop(maps);

        // Edge-only override visibility matches load_full().
        for (edge_wt, path) in [
            ("wt1", "edge_only.rs"),
            ("", "edge_only.rs"),
            ("", "untouched.rs"),
            ("src1", "shared1.rs"),
            ("", "shared1.rs"),
            ("src2", "shared2.rs"),
            ("src1", "missing.rs"),
            ("", "missing.rs"),
            ("", "tomb.rs"),
            ("wt1", "tomb.rs"),
            ("wt2", "untouched.rs"),
        ] {
            assert_eq!(
                lazy.is_edge_visible(&db, "wt1", edge_wt, path)?,
                full.is_edge_visible("wt1", edge_wt, path),
                "mismatch for edge_wt={edge_wt} path={path}"
            );
        }

        // wt2 isolation check.
        let full2 = InheritedRebindings::load_full(&db, "wt2")?;
        let lazy2 = LazyRebindings::open_lazy(&db, "wt2")?;
        let _ = lazy2.ensure_groups(
            &db,
            [("untouched.rs".into(), "u".into(), "function".into())],
        )?;
        lazy2.assert_matches_full(&full2);
        assert!(lazy2.maps.borrow().base_to_overlay.contains_key("b_unt"));
        assert!(!lazy2.maps.borrow().base_to_overlay.contains_key("b_sh1"));
        Ok(())
    }

    #[test]
    fn lazy_auto_promotes_past_64_groups_and_64_edge_overrides() -> T3Result<()> {
        let db = test_db()?;
        let mut sql = String::new();
        for i in 0..70 {
            sql.push_str(&format!(
                "INSERT INTO cg_files VALUES ('', 'f{i}.rs', 0), ('wt', 'f{i}.rs', 0);
                 INSERT INTO cg_symbols VALUES
                   ('b{i}', '', 'f{i}.rs', 's{i}', 's{i}', 'function', 'fn()', 1),
                   ('w{i}', 'wt', 'f{i}.rs', 's{i}', 's{i}', 'function', 'fn()', 1);
                 INSERT INTO cg_edges VALUES ('wt', 'eo{i}.rs');"
            ));
        }
        db.execute_batch(&sql).map_err(sqlite_err)?;

        let full = InheritedRebindings::load_full(&db, "wt")?;
        let lazy = LazyRebindings::open_lazy(&db, "wt")?;
        assert!(!lazy.is_full());

        // Exactly 64 groups stays in lazy mode.
        let first_64: Vec<RebindGroupKey> = (0..64)
            .map(|i| (format!("f{i}.rs"), format!("s{i}"), "function".into()))
            .collect();
        let _ = lazy.ensure_groups(&db, first_64)?;
        assert!(!lazy.is_full());

        // 65th group triggers automatic promotion to full_loaded!
        let _ = lazy.ensure_groups(&db, [("f64.rs".into(), "s64".into(), "function".into())])?;
        assert!(lazy.is_full());
        lazy.assert_matches_full(&full);

        // Edge override point-lookup cache promotes cleanly past 64 distinct paths.
        let lazy_eo = LazyRebindings::open_lazy(&db, "wt")?;
        for i in 0..64 {
            assert_eq!(
                lazy_eo.is_edge_visible(&db, "wt", "", &format!("eo{i}.rs"))?,
                full.is_edge_visible("wt", "", &format!("eo{i}.rs"))
            );
        }
        assert!(!lazy_eo.files.edge_override_full.get());
        assert_eq!(lazy_eo.override_queries(), 64);

        // 65th distinct non-owned path triggers full edge_override_paths load.
        assert_eq!(
            lazy_eo.is_edge_visible(&db, "wt", "", "eo64.rs")?,
            full.is_edge_visible("wt", "", "eo64.rs")
        );
        assert!(lazy_eo.files.edge_override_full.get());
        assert_eq!(lazy_eo.override_queries(), 65);

        // Subsequent lookups hit memory only (0 extra SQL).
        for i in 65..70 {
            assert_eq!(
                lazy_eo.is_edge_visible(&db, "wt", "", &format!("eo{i}.rs"))?,
                full.is_edge_visible("wt", "", &format!("eo{i}.rs"))
            );
        }
        assert_eq!(lazy_eo.override_queries(), 65);
        Ok(())
    }

    #[test]
    fn empty_wt_performs_zero_sql() -> T3Result<()> {
        let db = test_db()?;
        let lazy = LazyRebindings::open_lazy(&db, "")?;
        assert!(!lazy.is_overlay());
        let ensured = lazy.ensure_for_symbol_ids(&db, &["x".into()])?;
        assert!(ensured.originals("x").is_empty());
        assert!(ensured.base_to_overlay("x").is_none());
        assert!(!ensured.hidden("x"));
        assert_eq!(lazy.symbol_rebind_queries(), 0);
        assert_eq!(lazy.group_id_queries(), 0);
        assert_eq!(lazy.override_queries(), 0);
        Ok(())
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
        Self::load_full(conn, wt)
    }

    pub(crate) fn load_full(conn: &Connection, wt: &str) -> T3Result<Self> {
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
        let mut groups = HashMap::<RebindGroupKey, RebindGroup>::new();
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
        let mut maps = RebindMaps::default();
        for ((path, name, _), group) in groups {
            match_rebind_group(&path, &name, group, &mut maps);
        }
        out.base_to_overlay = maps.base_to_overlay;
        out.overlay_to_bases = maps.overlay_to_bases;
        out.hidden = maps.hidden;
        out.rebound_tests = maps.rebound_tests;
        Ok(out)
    }

    #[allow(dead_code, reason = "kept for InheritedRebindings API compatibility")]
    pub(crate) fn originals(&self, id: &str) -> &[String] {
        self.overlay_to_bases.get(id).map_or(&[], Vec::as_slice)
    }
}
