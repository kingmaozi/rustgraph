//! Subproject- and worktree-isolated RustGraph storage and incremental Lazy Sync.

use crate::census::IgnoreRules;
use crate::census::{DiscoveredFile, module_bucket_for_path, read_git_head};
use crate::extract::{TypeFact, extract_with_facts};
use crate::manifest::ManifestIndex;
use crate::schema::{SCHEMA_VERSION, has_table, open_rw, schema_version_opt, sqlite_err};
use crate::types::{Language, SyncReport};
use rayon::prelude::*;
use rusqlite::{Connection, params};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use t3_core::{FlockGuard, SafePathGuard, T3Error, T3Result, VerifiedProjectIdentity, sha256_hex};

/// Maximum bytes read from a single source file (matches [`crate::census::MAX_SOURCE_FILE_BYTES`]).
const MAX_READ_BYTES: u64 = crate::census::MAX_SOURCE_FILE_BYTES;

/// Writer lock within the active scope's _state directory.
pub const LOCK_FILE_NAME: &str = "rustgraph.lock";

/// Compatibility alias for the project-bound graph.
pub type CodeGraph = RustGraph;

fn scope_dir_name(identity: &VerifiedProjectIdentity) -> String {
    let hash12: String = identity.scope_hash().chars().take(12).collect();
    format!("{}-{hash12}", identity.canonical_slug())
}

/// Active storage directory for reads and writes.
#[must_use]
pub fn rustgraph_dir_for(hub_dir: &Path, identity: &VerifiedProjectIdentity) -> PathBuf {
    hub_dir.join("rustgraph").join(scope_dir_name(identity))
}

/// Previous storage directory, for offline reads only.
#[must_use]
pub fn legacy_codegraph_dir_for(hub_dir: &Path, identity: &VerifiedProjectIdentity) -> PathBuf {
    hub_dir.join("codegraph").join(scope_dir_name(identity))
}

/// Compatibility entry point for consumers of the active graph.
#[must_use]
pub fn codegraph_dir_for(hub_dir: &Path, identity: &VerifiedProjectIdentity) -> PathBuf {
    rustgraph_dir_for(hub_dir, identity)
}

enum DbProbe {
    Ready(PathBuf),
    Missing,
    Rejected,
}

fn probe_readonly_db(hub_dir: &Path, root_name: &str, scope_dir_name: &str) -> DbProbe {
    let mut path = hub_dir.to_owned();
    for (component, directory) in [
        (root_name, true),
        (scope_dir_name, true),
        ("graph.sqlite", false),
    ] {
        path.push(component);
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return DbProbe::Missing,
            Err(_) => return DbProbe::Rejected,
        };
        let expected_type = if directory {
            meta.is_dir()
        } else {
            meta.is_file()
        };
        if meta.is_symlink() || !expected_type {
            return DbProbe::Rejected;
        }
    }
    DbProbe::Ready(path)
}

fn resolve_readonly_db_path(hub_dir: &Path, identity: &VerifiedProjectIdentity) -> Option<PathBuf> {
    let scope = scope_dir_name(identity);
    match probe_readonly_db(hub_dir, "rustgraph", &scope) {
        DbProbe::Ready(db) => Some(db),
        DbProbe::Rejected => None,
        DbProbe::Missing => match probe_readonly_db(hub_dir, "codegraph", &scope) {
            DbProbe::Ready(db) => Some(db),
            DbProbe::Missing | DbProbe::Rejected => None,
        },
    }
}

/// Zero-write, symlink-safe fast probe for whether a readable graph database
/// exists under `<hub_dir>/rustgraph/` or (on `NotFound` only) legacy
/// `<hub_dir>/codegraph/`.
/// Checks metadata only, without opening SQLite or validating the schema.
#[must_use]
pub fn has_readable_graph(hub_dir: &Path, identity: &VerifiedProjectIdentity) -> bool {
    if identity.verify_unchanged().is_err() {
        return false;
    }
    resolve_readonly_db_path(hub_dir, identity).is_some()
}

fn now_epoch_ms() -> i64 {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    i64::try_from(ms).unwrap_or(i64::MAX)
}

#[derive(Default)]
struct Layout {
    has_core_tables: bool,
    has_module_deps: bool,
    has_fts: bool,
    has_worktrees: bool,
    has_wt_shares: bool,
    has_hook_summary: bool,
    fts_external: bool,
    fts_tokens_contentless: bool,
}

#[derive(Default)]
struct ReadState {
    active_worktree_id: String,
    layout: Layout,
    edge_flags: Option<(bool, bool)>,
    schema_cookie: i64,
    data_cookie: i64,
}

fn cookie(conn: &Connection, pragma: &str) -> T3Result<i64> {
    conn.prepare_cached(pragma)
        .and_then(|mut q| q.query_row([], |r| r.get(0)))
        .map_err(sqlite_err)
}

impl ReadState {
    fn load(
        conn: &Connection,
        raw: &str,
        read_only: bool,
        data_cookie: i64,
        schema_cookie: i64,
    ) -> T3Result<Self> {
        let layout = if read_only {
            layout(conn)?
        } else {
            Layout {
                has_core_tables: true,
                has_module_deps: true,
                has_fts: true,
                has_worktrees: true,
                has_wt_shares: true,
                has_hook_summary: true,
                fts_external: true,
                fts_tokens_contentless: true,
            }
        };
        let active_worktree_id = if layout.has_worktrees && !raw.is_empty() {
            storage_id(conn, raw)?
        } else {
            raw.to_owned()
        };
        Ok(Self {
            active_worktree_id,
            layout,
            edge_flags: (!read_only).then_some((true, true)),
            schema_cookie,
            data_cookie,
        })
    }
}

#[derive(Default)]
pub(crate) struct HealthCache {
    generation: (String, i64, i64, u64),
    pub cycles: Option<Vec<crate::ModuleCycle>>,
    pub bloat: HashMap<crate::BloatThresholds, crate::BloatReport>,
}

/// Handle to a project-bound SQLite RustGraph (`graph.sqlite`).
pub struct RustGraph {
    pub(crate) publication: crate::resident::Publication,
    pub(crate) project_root: PathBuf,
    read_state: std::cell::RefCell<ReadState>,
    health: std::cell::RefCell<HealthCache>,
    pub(crate) lock_busy: bool,
    pub(crate) conn: Connection,
    pub(crate) synced_changes: u64,
    pub(crate) db_path: PathBuf,
    pub(crate) canonical_slug: String,
    scope_hash: String,
    pub(crate) is_linked_worktree: bool,
    pub(crate) public_worktree_id: String,
    pub(crate) stale: bool,
    pub(crate) read_only: bool,
}

pub(crate) fn scope_key(key: &str, wt: &str) -> String {
    if wt.is_empty() {
        key.to_owned()
    } else {
        format!("{key}:{wt}")
    }
}

pub(crate) fn side_table_capabilities(conn: &Connection, wt: &str) -> T3Result<(bool, bool, bool)> {
    if !has_table(conn, "cg_meta")? {
        return Ok((false, false, false));
    }
    // Old writers can leave v3 tables behind. After an upgrade each scope
    // publishes its markers independently. FTS sees both scopes, whereas
    // PageRank materializes the visible graph under the active scope alone.
    let (version, tokens_ready, rank_ready): (_, bool, bool) = conn
        .query_row(
            "SELECT (SELECT value FROM cg_meta WHERE key='schema_version'),
                    EXISTS(SELECT 1 FROM cg_meta WHERE key='extractor_version' AND value<>'')
                AND EXISTS(SELECT 1 FROM cg_meta WHERE key=?1 AND value<>''),
                    EXISTS(SELECT 1 FROM cg_meta WHERE key=?2 AND value<>'')",
            [
                scope_key("extractor_version", wt),
                scope_key("pagerank_version", wt),
            ],
            |r| Ok((schema_version_opt(r.get_ref(0)?), r.get(1)?, r.get(2)?)),
        )
        .map_err(sqlite_err)?;
    if version != Some(SCHEMA_VERSION) {
        return Ok((false, false, false));
    }
    let tokens = tokens_ready && has_table(conn, "cg_symbols_fts_tokens")?;
    let rank = rank_ready
        && has_table(conn, "cg_pagerank")?
        && (wt.is_empty()
            || conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM cg_pagerank WHERE worktree_id=?1)",
                    [wt],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(sqlite_err)?);
    Ok((
        tokens,
        rank,
        rank && crate::schema::has_pagerank_fan_in(conn)?,
    ))
}

fn regular_db_exists(path: &Path) -> T3Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() && !meta.is_symlink() => Ok(true),
        Ok(_) => Err(T3Error::Other(format!(
            "invalid database path: {}",
            path.display()
        ))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

struct StagingFileGuard {
    path: PathBuf,
    armed: bool,
}

impl StagingFileGuard {
    fn create(dir: &Path) -> T3Result<Self> {
        // Only the exclusive writer can own a staging file in this scope.
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name();
            if let Some(name) = name.to_str()
                && name.starts_with("graph.sqlite.init-")
                && (name.ends_with(".tmp") || name.ends_with(".tmp-journal"))
                && entry.file_type()?.is_file()
            {
                fs::remove_file(entry.path())?;
            }
        }
        let path = dir.join(format!("graph.sqlite.init-{}.tmp", std::process::id()));
        for suffix in ["tmp-journal", "tmp-wal", "tmp-shm"] {
            if regular_db_exists(&path.with_extension(suffix))? {
                return Err(T3Error::Other("unexpected staging sidecar".into()));
            }
        }
        fs::File::create_new(&path)?;
        Ok(Self { path, armed: true })
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for StagingFileGuard {
    fn drop(&mut self) {
        if self.armed {
            for path in [&self.path, &self.path.with_extension("tmp-journal")] {
                if fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) {
                    let _ = fs::remove_file(path);
                }
            }
        }
    }
}

fn sync_directory(dir: &Path) {
    let _ = fs::File::open(dir).and_then(|file| file.sync_all());
}

/// Caller holds the scope writer lock through both sync and publication,
/// and syncs the directory when publishing metadata on a changed graph.
pub(crate) fn sync_database<T>(
    dir: &Path,
    sync: impl FnOnce(&mut Connection) -> T3Result<T>,
) -> T3Result<(Connection, T, bool)> {
    let db_path = dir.join("graph.sqlite");
    if regular_db_exists(&db_path)? {
        let mut conn = open_rw(&db_path)?;
        let before = conn.total_changes();
        let value = sync(&mut conn)?;
        let changed = conn.total_changes() != before;
        return Ok((conn, value, changed));
    }

    // Drop SQLite before the guard on every error, including an uncommitted write.
    let mut staging_guard = StagingFileGuard::create(dir)?;
    let mut staging_conn = crate::schema::open_staging(&staging_guard.path)?;
    let value = sync(&mut staging_conn)?;
    // Empty projects can skip the cold indexing branch entirely.
    staging_conn
        .execute_batch(crate::schema::SECONDARY_INDEXES_SQL)
        .map_err(sqlite_err)?;
    crate::schema::reclaim_freelist(&staging_conn, 1024)?;
    drop(staging_conn);
    if !regular_db_exists(&staging_guard.path)? || regular_db_exists(&db_path)? {
        return Err(T3Error::Other(
            "database path changed during first build".into(),
        ));
    }
    fs::rename(&staging_guard.path, &db_path)?;
    staging_guard.disarm();
    // On success the caller publishes _meta.json in this same directory.
    // Its directory sync covers both renames, including the database.
    let conn = open_rw(&db_path).inspect_err(|_| sync_directory(dir))?;
    Ok((conn, value, true))
}

fn acquire_first_build_lock(
    state: &SafePathGuard,
    hub: &Path,
    id: &VerifiedProjectIdentity,
) -> T3Result<FlockGuard> {
    crate::resident::Publication::wait_for(state.anchor());
    let scope = scope_dir_name(id);
    let deadline = Instant::now() + std::time::Duration::from_secs(1);
    for _ in 0..50 {
        match FlockGuard::try_lock_exclusive_in_guard(state, LOCK_FILE_NAME) {
            Err(T3Error::LockBusy { .. })
                if matches!(
                    probe_readonly_db(hub, "rustgraph", &scope),
                    DbProbe::Missing
                ) && matches!(
                    probe_readonly_db(hub, "codegraph", &scope),
                    DbProbe::Missing
                ) =>
            {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break;
                }
                std::thread::sleep(remaining.min(std::time::Duration::from_millis(20)))
            }
            result => return result,
        }
    }
    FlockGuard::try_lock_exclusive_in_guard(state, LOCK_FILE_NAME)
}
impl RustGraph {
    /// Opens an existing `graph.sqlite` strictly read-only with ZERO writes, ZERO DDL,
    /// ZERO write locks, and ZERO Lazy Sync (safe for `<5ms` hooks).
    ///
    /// Returns `Ok(None)` when the project has not been indexed yet.
    pub fn open_readonly_offline(
        hub_dir: &Path,
        identity: &VerifiedProjectIdentity,
    ) -> T3Result<Option<Self>> {
        identity.verify_unchanged()?;
        let Some(db_path) = resolve_readonly_db_path(hub_dir, identity) else {
            return Ok(None);
        };
        let conn = crate::schema::open_readonly_offline_raw(&db_path)?;
        Self::finish_open(conn, db_path, identity, true).map(Some)
    }

    pub(crate) fn health_cache(&self) -> T3Result<std::cell::RefMut<'_, HealthCache>> {
        let state = self.read_state.borrow();
        let schema = if self.read_only {
            state.schema_cookie
        } else {
            cookie(&self.conn, "PRAGMA schema_version")?
        };
        let data = state.data_cookie;
        let generation = (
            state.active_worktree_id.clone(),
            schema,
            data,
            self.conn.total_changes(),
        );
        let mut cache = self.health.borrow_mut();
        if cache.generation != generation {
            *cache = HealthCache {
                generation,
                ..Default::default()
            }
        }
        Ok(cache)
    }

    // Pin the read generation before comparing cookies. Nested consumers
    // share the outer transaction and its already resolved storage scope.
    pub(crate) fn read_snapshot(&self) -> T3Result<ReadSnapshot<'_>> {
        let snap = ReadSnapshot::begin(&self.conn)?;
        if !snap.owns_tx() {
            return Ok(snap);
        }
        let data = cookie(&self.conn, "PRAGMA data_version")?;
        if data == self.read_state.borrow().data_cookie {
            return Ok(snap);
        }
        let schema = cookie(&self.conn, "PRAGMA schema_version")?;
        let mut state = self.read_state.borrow_mut();
        if schema != state.schema_cookie {
            *state = ReadState::load(
                &self.conn,
                &self.public_worktree_id,
                self.read_only,
                data,
                schema,
            )?;
        } else {
            if self.is_linked_worktree && state.layout.has_worktrees {
                state.active_worktree_id = storage_id(&self.conn, &self.public_worktree_id)?;
            }
            state.data_cookie = data;
        }
        Ok(snap)
    }

    pub(crate) fn storage_wt(&self) -> String {
        self.read_state.borrow().active_worktree_id.clone()
    }
    pub(crate) fn visible_scope(&self, wt: &str) -> VisibleScope {
        VisibleScope::with_shares(wt, self.read_state.borrow().layout.has_wt_shares)
    }
    pub(crate) fn has_core_tables(&self) -> bool {
        self.read_state.borrow().layout.has_core_tables
    }
    pub(crate) fn has_module_deps(&self) -> bool {
        self.read_state.borrow().layout.has_module_deps
    }
    pub(crate) fn has_fts(&self) -> bool {
        self.read_state.borrow().layout.has_fts
    }
    pub(crate) fn has_hook_summary(&self) -> bool {
        self.read_state.borrow().layout.has_hook_summary
    }
    fn edge_flags(&self) -> (bool, bool) {
        if let Some(flags) = self.read_state.borrow().edge_flags {
            return flags;
        }
        let Ok(cols) = crate::schema::edge_columns(&self.conn) else {
            return (false, false);
        };
        let flags = (
            cols.iter().any(|c| c == "dst_qualifier"),
            cols.iter().any(|c| c == "dst_scope_rel"),
        );
        self.read_state.borrow_mut().edge_flags = Some(flags);
        flags
    }
    pub(crate) fn has_qualifier(&self) -> bool {
        self.edge_flags().0
    }
    pub(crate) fn has_scope_rel(&self) -> bool {
        self.edge_flags().1
    }
    pub(crate) fn fts_external(&self) -> bool {
        self.read_state.borrow().layout.fts_external
    }
    pub(crate) fn fts_tokens_contentless(&self) -> bool {
        self.read_state.borrow().layout.fts_tokens_contentless
    }
    fn finish_open(
        conn: Connection,
        db_path: PathBuf,
        identity: &VerifiedProjectIdentity,
        read_only: bool,
    ) -> T3Result<Self> {
        let wt = identity.worktree();
        let public_worktree_id = if wt.is_linked_worktree {
            wt.worktree_id.clone()
        } else {
            String::new()
        };
        let (state, stale) = if read_only && public_worktree_id.is_empty() {
            // Base handles need no worktree mapping or stale stamp. Negative cookies
            // force the first query to load the layout inside its own snapshot.
            (
                ReadState {
                    data_cookie: -1,
                    schema_cookie: -1,
                    ..ReadState::default()
                },
                false,
            )
        } else if read_only {
            let _snapshot = ReadSnapshot::begin(&conn)?;
            let state = ReadState::load(
                &conn,
                &public_worktree_id,
                true,
                cookie(&conn, "PRAGMA data_version")?,
                cookie(&conn, "PRAGMA schema_version")?,
            )?;
            let active = &state.active_worktree_id;
            let stale = !active.is_empty() && SnapshotStamp::load(&conn, active)?.stale(active);
            (state, stale)
        } else {
            (
                ReadState::load(&conn, &public_worktree_id, false, 0, 0)?,
                false,
            )
        };
        Ok(Self {
            publication: Default::default(),
            project_root: identity.canonical_root().to_owned(),
            public_worktree_id,
            read_state: std::cell::RefCell::new(state),
            health: Default::default(),
            lock_busy: false,
            synced_changes: conn.total_changes(),
            conn,
            db_path,
            canonical_slug: identity.canonical_slug().to_owned(),
            scope_hash: identity.scope_hash().to_owned(),
            is_linked_worktree: wt.is_linked_worktree,
            stale,
            read_only,
        })
    }

    /// Opens or initializes `graph.sqlite` and performs an incremental, non-blocking
    /// `flock`-guarded Lazy Sync against the bound project/worktree.
    ///
    /// If another process currently holds `_state/rustgraph.lock`, fails open into a
    /// read-only handle (`stale = true`) when `graph.sqlite` already exists so the
    /// caller is never blocked.
    pub fn open_or_sync(
        hub_dir: &Path,
        identity: &VerifiedProjectIdentity,
    ) -> T3Result<(Self, SyncReport)> {
        let (graph, report, _) = Self::open_or_sync_inner(hub_dir, identity, None)?;
        Ok((graph, report))
    }

    /// Synchronizes like [`Self::open_or_sync`] while publishing `graph.csr.bin`
    /// on disk and retaining the built [`crate::resident::GraphSnapshot`] under
    /// `pool`'s [`crate::resident::MemoryBudget`] so resident callers avoid
    /// immediately rereading `graph.csr.bin`.
    pub fn open_or_sync_with_pool(
        hub_dir: &Path,
        identity: &VerifiedProjectIdentity,
        pool: &crate::resident::ResidentGraphPool,
    ) -> T3Result<(
        Self,
        SyncReport,
        Option<std::sync::Arc<crate::resident::GraphSnapshot>>,
    )> {
        Self::open_or_sync_inner(hub_dir, identity, Some(pool))
    }

    fn open_or_sync_inner(
        hub_dir: &Path,
        identity: &VerifiedProjectIdentity,
        pool: Option<&crate::resident::ResidentGraphPool>,
    ) -> T3Result<(
        Self,
        SyncReport,
        Option<std::sync::Arc<crate::resident::GraphSnapshot>>,
    )> {
        let start = Instant::now();
        identity.verify_unchanged()?;
        let dir = rustgraph_dir_for(hub_dir, identity);
        let dir_guard = SafePathGuard::open_or_create_dir_no_follow(&dir)?;
        let state_guard = SafePathGuard::open_or_create_dir_no_follow(&dir.join("_state"))?;
        let db_path = dir.join("graph.sqlite");
        let wt = identity.worktree();
        let lock = match acquire_first_build_lock(&state_guard, hub_dir, identity) {
            Ok(guard) => guard,
            Err(err @ T3Error::LockBusy { .. }) => {
                if let Some(mut ro) = Self::open_readonly_offline(hub_dir, identity)? {
                    ro.stale = true;
                    ro.lock_busy = true;
                    return Ok((
                        ro,
                        SyncReport {
                            skipped_lock_busy: true,
                            is_worktree_overlay: wt.is_linked_worktree,
                            elapsed_ms: u64::try_from(start.elapsed().as_millis())
                                .unwrap_or(u64::MAX),
                            ..SyncReport::default()
                        },
                        None,
                    ));
                }
                return Err(err);
            }
            Err(err) => return Err(err),
        };

        // The writer lock keeps published scopes stable while Git enumerates
        // siblings. Recheck a suspected removal immediately before pruning.
        let (synced, live) = std::thread::scope(|scope| {
            let listing = wt
                .is_linked_worktree
                .then(|| scope.spawn(|| live_worktrees(identity)));
            let synced = sync_database(&dir, |conn| {
                let result = if wt.is_linked_worktree {
                    let base_root = identity.canonical_project_path();
                    if base_needs_sync(conn, base_root)? {
                        let (_, base_head) = sync_tree_scope(conn, base_root, "", None)?;
                        cochange::refresh(conn, base_root, "", &base_head)?;
                    }
                    let base_shas = load_scope_shas(conn, "")?;
                    sync_tree_scope(
                        conn,
                        identity.canonical_root(),
                        &wt.worktree_id,
                        Some(&base_shas),
                    )
                } else {
                    sync_tree_scope(conn, identity.canonical_root(), "", None)
                }?;
                let scope = if wt.is_linked_worktree {
                    storage_id(conn, &wt.worktree_id)?
                } else {
                    String::new()
                };
                cochange::refresh(conn, identity.canonical_root(), &scope, &result.1)?;
                Ok(result)
            });
            (
                synced,
                listing.and_then(|worker| worker.join().ok().flatten()),
            )
        });
        let (conn, (report, head), changed) = synced?;

        let meta_doc = json!({
            "schemaVersion": SCHEMA_VERSION,
            "canonicalProjectRoot": identity.canonical_project_path().to_string_lossy(),
            "canonicalSlug": identity.canonical_slug(),
            "scopeHash": identity.scope_hash(),
            "indexedHead": head,
            "updatedAtMs": now_epoch_ms(),
        });
        let mut graph = Self::finish_open(conn, db_path, identity, false)?;
        graph.prune_removed_worktrees(identity, live)?;
        let previous = dir_guard.metadata_regular_nofollow("graph.csr.bin").ok();
        // A sparse refresh leaves the committed database immediately usable.
        // Transfer the lock to the packer. It publishes before the writer is
        // dropped (including CLI exit) or used to build a resident snapshot.
        let incremental = pool.is_none()
            && changed
            && !wt.is_linked_worktree
            && report.unchanged_files > report.indexed_files
            && previous.is_some();
        let metadata = || {
            if !serde_json::to_vec_pretty(&meta_doc)
                .is_ok_and(|bytes| dir_guard.atomic_write_0600("_meta.json", &bytes).is_ok())
            {
                sync_directory(&dir);
            }
        };
        let published = if incremental {
            let lock = std::sync::Arc::new(lock);
            let pack_lock = lock.clone();
            let hub = hub_dir.to_owned();
            let id = identity.clone();
            let graph_dir = dir.clone();
            let worker = std::thread::Builder::new()
                .name("graph-cache".into())
                .spawn(move || {
                    let _lock = pack_lock;
                    if let Ok(Some(reader)) = Self::open_readonly_offline(&hub, &id)
                        && let Ok(dir) = SafePathGuard::open_existing_dir_no_follow(&graph_dir)
                    {
                        crate::resident::publish(&reader, &dir);
                    }
                });
            if let Ok(worker) = worker {
                graph.publication = crate::resident::Publication::new(state_guard.anchor(), worker);
            } else {
                crate::resident::publish(&graph, &dir_guard);
            }
            metadata();
            drop(lock);
            None
        } else if let Some(pool) = pool {
            std::thread::scope(|scope| {
                if changed {
                    scope.spawn(metadata);
                }
                if changed || wt.is_linked_worktree || previous.is_none() {
                    pool.publish_for(&graph, &dir_guard)
                } else {
                    Ok(None)
                }
            })?
        } else {
            std::thread::scope(|scope| {
                if changed {
                    scope.spawn(metadata);
                }
                if changed || wt.is_linked_worktree || previous.is_none() {
                    crate::resident::publish(&graph, &dir_guard);
                }
            });
            None
        };
        let mut report = report;
        report.is_worktree_overlay = wt.is_linked_worktree;
        report.elapsed_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);

        Ok((graph, report, published))
    }

    /// Returns whether this handle was opened strictly read-only.
    #[must_use]
    pub const fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// Returns whether synchronization was skipped due to a busy lock.
    #[must_use]
    pub const fn is_stale(&self) -> bool {
        self.stale
    }

    /// Returns the active SQLite database path.
    #[must_use]
    pub fn db_path(&self) -> &Path {
        &self.db_path
    }
}

pub(crate) mod cochange;
const WORKTREE_TABLES: &[&str] = &[
    "cg_wt_shares",
    "cg_files",
    "cg_symbols",
    "cg_symbol_keys",
    "cg_edges",
    "cg_pagerank",
    "cg_hook_summary",
    "cg_arch_slice",
    "cg_module_deps",
    "cg_type_facts",
    "cg_decl_facts",
    "cg_contract_sites",
    "cg_memory_links",
    "cg_cochange",
];

fn layout(conn: &Connection) -> T3Result<Layout> {
    // One schema scan. Only the two virtual tables need their DDL decoded.
    let mut stmt = conn
        .prepare("SELECT name,sql FROM sqlite_master WHERE type='table'")
        .map_err(sqlite_err)?;
    let mut rows = stmt.query([]).map_err(sqlite_err)?;
    let mut result = Layout::default();
    let (mut core, mut summary) = (0, 0);
    let (mut main, mut tokens) = (String::new(), String::new());
    while let Some(row) = rows.next().map_err(sqlite_err)? {
        match text_field(row, 0)? {
            "cg_files" | "cg_symbols" | "cg_edges" => core += 1,
            "cg_hook_summary" | "cg_meta" => summary += 1,
            "cg_wt_shares" => result.has_wt_shares = true,
            "cg_worktrees" => result.has_worktrees = true,
            "cg_module_deps" => result.has_module_deps = true,
            "cg_symbols_fts" => {
                result.has_fts = true;
                main = row.get(1).map_err(sqlite_err)?;
            }
            "cg_symbols_fts_tokens" => tokens = row.get(1).map_err(sqlite_err)?,
            _ => {}
        }
    }
    result.has_core_tables = core == 3;
    result.has_hook_summary = summary == 2;
    (result.fts_external, result.fts_tokens_contentless) =
        crate::schema::fts_layout(&main, &tokens);
    Ok(result)
}

fn storage_id(conn: &Connection, raw: &str) -> T3Result<String> {
    conn.query_row(
        "SELECT coalesce((SELECT slot FROM cg_worktrees WHERE worktree_id=?1),?1)",
        [raw],
        |r| r.get(0),
    )
    .map_err(sqlite_err)
}

fn compact_slot(id: &str) -> bool {
    id.strip_prefix('w').is_some_and(|n| {
        !n.is_empty() && !n.starts_with('0') && n.bytes().all(|b| b.is_ascii_digit())
    })
}

fn scope_ids(conn: &Connection, all: bool) -> T3Result<HashSet<String>> {
    let mut sql = String::from(
        "SELECT slot FROM cg_worktrees UNION SELECT substr(key,instr(key,':')+1) FROM cg_meta WHERE instr(key,':')>0",
    );
    for &table in WORKTREE_TABLES {
        if all || matches!(table, "cg_hook_summary" | "cg_files") {
            sql.push_str(&format!(
                " UNION SELECT DISTINCT worktree_id FROM {table} WHERE worktree_id>''"
            ));
        }
    }
    conn.prepare(&sql)
        .and_then(|mut q| q.query_map([], |r| r.get(0))?.collect())
        .map_err(sqlite_err)
}

// A keep set may contain either spelling. Protect both when legacy rows coexist.
fn retained_scopes(conn: &Connection, keep: &HashSet<String>) -> T3Result<HashSet<String>> {
    let mut retained = keep.clone();
    let mut q = conn
        .prepare("SELECT slot,worktree_id FROM cg_worktrees")
        .map_err(sqlite_err)?;
    let rows = q
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(sqlite_err)?;
    for row in rows {
        let (slot, raw) = row.map_err(sqlite_err)?;
        if keep.contains(&raw) || keep.contains(&slot) {
            retained.insert(raw);
            retained.insert(slot);
        }
    }
    Ok(retained)
}

fn next_slot(conn: &Connection) -> T3Result<i64> {
    let mut max: i64 = conn
        .query_row(
            "SELECT max(coalesce(max(CAST(substr(slot,2) AS INTEGER)),0),
                     coalesce((SELECT CAST(value AS INTEGER) FROM cg_meta
                               WHERE key='worktree_slot_seq'),0))
         FROM cg_worktrees",
            [],
            |r| r.get(0),
        )
        .map_err(sqlite_err)?;
    for id in scope_ids(conn, true)? {
        if compact_slot(&id) {
            max = max.max(id[1..].parse().unwrap_or(i64::MAX));
        }
    }
    max.checked_add(1)
        .ok_or_else(|| T3Error::Sqlite("worktree slot sequence exhausted".into()))
}

fn has_raw_rows(conn: &Connection, raw: &str) -> T3Result<bool> {
    let mut sql = String::from(
        "SELECT EXISTS(SELECT 1 FROM cg_meta WHERE instr(key,':')>0 AND substr(key,instr(key,':')+1)=?1)",
    );
    for &table in WORKTREE_TABLES {
        // cg_symbol_keys has no worktree_id index and mirrors cg_symbols rows;
        // skipping it keeps steady-state linked worktree syncs O(log N).
        if table == "cg_symbol_keys" {
            continue;
        }
        sql.push_str(&format!(
            " OR EXISTS(SELECT 1 FROM {table} WHERE worktree_id=?1)"
        ));
    }
    conn.query_row(&sql, [raw], |r| r.get(0))
        .map_err(sqlite_err)
}

fn delete_scopes(conn: &Connection, ids: &HashSet<String>, remove_mapping: bool) -> T3Result<()> {
    let list = json!(ids).to_string();
    let predicate = "worktree_id IN (SELECT value FROM json_each(?1))";
    let layout = layout(conn)?;
    delete_fts(
        conn,
        predicate,
        &[&list],
        layout.fts_external,
        layout.fts_tokens_contentless,
    )?;
    for table in WORKTREE_TABLES {
        conn.execute(&format!("DELETE FROM {table} WHERE {predicate}"), [&list])
            .map_err(sqlite_err)?;
    }
    conn.execute(
        "DELETE FROM cg_meta WHERE instr(key,':')>0
         AND substr(key,instr(key,':')+1) IN (SELECT value FROM json_each(?1))",
        [&list],
    )
    .map_err(sqlite_err)?;
    if remove_mapping {
        conn.execute(
            "DELETE FROM cg_worktrees WHERE slot IN (SELECT value FROM json_each(?1))
             OR worktree_id IN (SELECT value FROM json_each(?1))",
            [&list],
        )
        .map_err(sqlite_err)?;
    }
    Ok(())
}

fn linked_id(id: &str) -> bool {
    id.len() == 65
        && id.starts_with('~')
        && id[1..]
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

// NUL framing avoids Git quoting or ambiguity for worktree paths containing newlines.
fn live_worktrees(identity: &VerifiedProjectIdentity) -> Option<HashSet<String>> {
    let out = crate::census::git_output(
        identity.canonical_root(),
        &["worktree", "list", "--porcelain", "-z"],
    )?;
    if !out.stderr.is_empty() {
        return None;
    }
    let listing = std::str::from_utf8(&out.stdout)
        .ok()?
        .strip_suffix("\0\0")?;
    let mut keep = HashSet::new();
    let mut saw_base = false;
    for record in listing.split("\0\0") {
        let mut fields = record.split('\0');
        let path = fields.next()?.strip_prefix("worktree ")?;
        if path.is_empty() || !Path::new(path).is_absolute() {
            return None;
        }
        if fields.any(|f| f == "prunable" || f.starts_with("prunable ")) {
            continue;
        }
        let bound = VerifiedProjectIdentity::bind(Path::new(path)).ok()?;
        if bound.scope_hash() != identity.scope_hash() {
            return None;
        }
        let wt = bound.worktree();
        if wt.is_linked_worktree {
            if !linked_id(&wt.worktree_id) {
                return None;
            }
            keep.insert(wt.worktree_id.clone());
        } else if bound.canonical_root() == identity.canonical_project_path() {
            saw_base = true;
        } else {
            return None;
        }
    }
    (saw_base
        && (!identity.worktree().is_linked_worktree
            || keep.contains(&identity.worktree().worktree_id)))
    .then_some(keep)
}

impl RustGraph {
    /// Removes unused overlay scopes atomically. Always retains the base and this handle's scope.
    pub fn prune_worktrees(&mut self, keep_worktree_ids: &HashSet<String>) -> T3Result<usize> {
        if self.read_only {
            return Err(T3Error::Sqlite("cannot prune a read-only graph".into()));
        }
        let dir = self
            .db_path
            .parent()
            .ok_or_else(|| T3Error::Other("missing graph directory".into()))?;
        let state = SafePathGuard::open_existing_dir_no_follow(&dir.join("_state"))?;
        self.publication.finish();
        crate::resident::Publication::wait_for(state.anchor());
        let _lock = FlockGuard::try_lock_exclusive_in_guard(&state, LOCK_FILE_NAME)?;
        self.prune_locked(keep_worktree_ids, false)
    }

    fn prune_removed_worktrees(
        &mut self,
        identity: &VerifiedProjectIdentity,
        observed: Option<HashSet<String>>,
    ) -> T3Result<()> {
        // The sync writer lock is already held. Published overlays have a summary
        // even when they contain no edited files. Avoid scanning FTS on normal sync.
        let ids = scope_ids(&self.conn, false)?;
        let prefetched = observed.is_some();
        let active = self.storage_wt();
        if ids
            .iter()
            .any(|id| *id != active && (linked_id(id) || compact_slot(id)))
            && let Some(keep) = observed.or_else(|| live_worktrees(identity))
        {
            let live = retained_scopes(&self.conn, &keep)?;
            if ids
                .iter()
                .any(|id| (compact_slot(id) || linked_id(id)) && !live.contains(id))
            {
                if !prefetched {
                    self.prune_locked(&keep, true)?;
                } else if let Some(confirmed) = live_worktrees(identity) {
                    self.prune_locked(&confirmed, true)?;
                }
            }
        }
        Ok(())
    }

    fn prune_locked(&mut self, keep: &HashSet<String>, linked_only: bool) -> T3Result<usize> {
        let active = self.storage_wt();
        let tx = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(sqlite_err)?;
        let mut ids = scope_ids(&tx, true)?;
        let mut retained = retained_scopes(&tx, keep)?;
        retained.insert(active);
        retained.insert(self.public_worktree_id.clone());
        ids.retain(|id| {
            !id.is_empty()
                && !shared_slot(id)
                && !retained.contains(id)
                && (!linked_only || linked_id(id) || compact_slot(id))
        });
        if !ids.is_empty() {
            delete_scopes(&tx, &ids, true)?;
        }
        let gc = gc_orphan_shared_files(&tx, None)?;
        tx.commit().map_err(sqlite_err)?;
        if gc > 0 || !ids.is_empty() {
            crate::schema::reclaim_freelist(&self.conn, 1024)?;
        }
        self.synced_changes = self.conn.total_changes();
        Ok(ids.len())
    }
}

// Revisit existing scopes once for unreadable sources and test-only edge filtering.
const FILTER_VERSION: &str = "2";
const MIN_BUNDLE_BYTES: usize = 16 * 1024;

fn manifest_and_rules(guard: &SafePathGuard) -> (ManifestIndex, String, IgnoreRules) {
    let (manifest, hash) = ManifestIndex::load_with_fingerprint(guard);
    let ignore = IgnoreRules::load(guard);
    let fingerprint = format!("{hash}:{}", ignore.fingerprint);
    (manifest, fingerprint, ignore)
}

fn script_language(lang: Language) -> bool {
    matches!(
        lang,
        Language::JavaScript | Language::TypeScript | Language::Tsx
    )
}

pub(crate) fn is_bundled_js_ts_content(lang: Language, source: &str) -> bool {
    if !script_language(lang) || source.len() < MIN_BUNDLE_BYTES {
        return false;
    }
    let mut count = 0usize;
    let mut longest = 0usize;
    let mut long_bytes = 0usize;
    let mut head_end = 0;
    let mut tail_starts = [0; 4];
    let mut offset = 0;
    for line in source.split_inclusive('\n') {
        tail_starts[count % 4] = offset;
        offset += line.len();
        count += 1;
        if count <= 16 {
            head_end = offset;
        }
        let line = line.strip_suffix('\n').unwrap_or(line);
        let len = line.strip_suffix('\r').unwrap_or(line).len();
        longest = longest.max(len);
        if len >= 4096 {
            long_bytes += len;
        }
    }
    let average = source.len() / count.max(1);
    if average >= 300 || longest >= 16384 || long_bytes.saturating_mul(2) >= source.len() {
        return true;
    }
    let head = &source[..source.floor_char_boundary(head_end.min(4096))];
    if [
        "/* esbuild */",
        "// esbuild",
        "/* webpack",
        "webpackBootstrap",
        "__webpack_require__",
        "/* rollup",
        "/* parcel",
    ]
    .iter()
    .any(|marker| head.contains(marker))
    {
        return true;
    }
    if average < 120 && longest < 1024 {
        return false;
    }
    let tail =
        &source[source.ceil_char_boundary(tail_starts[count % 4].max(source.len() - 2048))..];
    [head, tail].iter().any(|part| {
        part.contains("//# sourceMappingURL=")
            || part.contains("//@ sourceMappingURL=")
            || part.contains("@generated")
            || ["DO NOT EDIT", "AUTO-GENERATED"].iter().any(|marker| {
                part.as_bytes()
                    .windows(marker.len())
                    .any(|w| w.eq_ignore_ascii_case(marker.as_bytes()))
            })
    })
}

fn base_needs_sync(conn: &Connection, base_root: &Path) -> T3Result<bool> {
    let base_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM cg_files WHERE worktree_id = ''",
            [],
            |r| r.get(0),
        )
        .map_err(sqlite_err)?;
    if base_count == 0
        || !version_matches(conn, "filter_version", FILTER_VERSION)?
        || !version_matches(conn, "pagerank_version", PAGERANK_VERSION)?
        || !version_matches(conn, "extractor_version", EXTRACTOR_VERSION)?
        || !version_matches(conn, "test_scope_version", TEST_SCOPE_VERSION)?
        || !version_matches(conn, "doc_version", DOC_VERSION)?
        || !version_matches(conn, "extractor_rev", EXTRACTOR_REV)?
    {
        return Ok(true);
    }
    if !version_matches(conn, "edge_resolver_version", EDGE_RESOLVER_VERSION)? {
        return Ok(true);
    }
    let guard = SafePathGuard::open_existing_dir_no_follow(base_root)?;
    if !version_matches(conn, "manifest_fingerprint", &manifest_and_rules(&guard).1)? {
        return Ok(true);
    }
    Ok(!version_matches(
        conn,
        "base_git_head",
        &read_git_head(base_root),
    )?)
}

/// Bumped whenever cross-file edge resolution rules change so existing `graph.sqlite`
/// databases re-resolve edges in place on the next sync without re-parsing unchanged files.
pub(crate) const EDGE_RESOLVER_VERSION: &str = "15";
pub(crate) const EXTRACTOR_REV: &str = "1";
pub(crate) const TEST_SCOPE_VERSION: &str = "1";
pub(crate) const DOC_VERSION: &str = "1";
// The same source hash can produce different symbols in different builds.
// Preserve the historical marker for the complete grammar set.
const fn extractor_version(systems: bool, apple: bool, jvm: bool) -> &'static str {
    match (systems, apple, jvm) {
        (true, true, true) => "16",
        (false, false, false) => "16:core",
        // Earlier builds without ObjC cached empty extractions for shared headers.
        (true, false, false) => "16:systems",
        (false, true, false) => "16:apple",
        (false, false, true) => "16:jvm",
        (true, true, false) => "16:systems+apple",
        (true, false, true) => "16:systems+jvm",
        (false, true, true) => "16:apple+jvm",
    }
}

// The stable grammar-set markers above also identify the previous cache
// generation. Map each to its new extraction format, including partial builds.
pub(crate) const EXTRACTOR_VERSION: &str = match extractor_version(
    cfg!(feature = "lang-systems"),
    cfg!(feature = "lang-apple"),
    cfg!(feature = "lang-jvm"),
)
.as_bytes()
{
    b"16:core" => "17:core",
    b"16:systems" => "17:systems",
    b"16:apple" => "17:apple",
    b"16:jvm" => "17:jvm",
    b"16:systems+apple" => "17:systems+apple",
    b"16:systems+jvm" => "17:systems+jvm",
    b"16:apple+jvm" => "17:apple+jvm",
    _ => "17",
};

#[test]
fn extractor_versions_distinguish_all_grammar_sets() {
    let versions: HashSet<_> = (0..8)
        .map(|bits| extractor_version(bits & 1 != 0, bits & 2 != 0, bits & 4 != 0))
        .collect();
    assert_eq!(versions.len(), 8);
    assert_eq!(extractor_version(true, true, true), "16");
}
const PAGERANK_VERSION: &str = "2";
pub(crate) mod scope;
use crate::types::LangFamily;
use scope::{InheritedRebindings, ReadSnapshot, SnapshotStamp, VisibleScope};
mod rank;
mod resolve;

#[derive(Debug, Clone)]
struct StoredFileMeta {
    shared: Option<String>,
    content_sha: String,
    size_bytes: u64,
    mtime_ns: i64,
    indexed_at_ms: i64,
    deleted: bool,
}

/// Racy-git guard window (ms): a file's mtime must be strictly older than its
/// index timestamp by at least 2 seconds before `(mtime_ns, size_bytes)` fast-skip
/// is permitted (covers 1s coarse-mtime filesystems plus 1s safety margin).
const METADATA_FAST_SKIP_GRACE_MS: i64 = 2_000;

fn meta_was_stable_at_index(stored: &StoredFileMeta) -> bool {
    if stored.deleted || stored.mtime_ns <= 0 {
        return false;
    }
    let mtime_ms = stored.mtime_ns / 1_000_000;
    stored.indexed_at_ms >= mtime_ms
        && stored.indexed_at_ms - mtime_ms >= METADATA_FAST_SKIP_GRACE_MS
}

fn meta_fast_matches(stored: &StoredFileMeta, live: &DiscoveredFile) -> bool {
    meta_was_stable_at_index(stored)
        && live.mtime_ns > 0
        && stored.mtime_ns == live.mtime_ns
        && stored.size_bytes == live.size_bytes
}

fn load_scope_shas(
    conn: &Connection,
    worktree_id: &str,
) -> T3Result<HashMap<String, StoredFileMeta>> {
    let mut stmt = conn
        .prepare(
            "SELECT rel_path, content_sha, size_bytes, mtime_ns, indexed_at_ms, deleted,NULL \
             FROM cg_files WHERE worktree_id = ?1
             UNION ALL SELECT f.rel_path,f.content_sha,f.size_bytes,f.mtime_ns,f.indexed_at_ms,f.deleted,f.worktree_id
             FROM cg_wt_shares sh JOIN cg_files f ON f.worktree_id=sh.source_wt AND f.rel_path=sh.rel_path
             WHERE sh.worktree_id=?1",
        )
        .map_err(sqlite_err)?;
    let rows = stmt
        .query_map([worktree_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                StoredFileMeta {
                    shared: r.get(6)?,
                    content_sha: r.get(1)?,
                    size_bytes: u64::try_from(r.get::<_, i64>(2)?.max(0)).unwrap_or(0),
                    mtime_ns: r.get(3)?,
                    indexed_at_ms: r.get(4)?,
                    deleted: r.get::<_, i64>(5)? != 0,
                },
            ))
        })
        .map_err(sqlite_err)?;
    rows.collect::<rusqlite::Result<_>>().map_err(sqlite_err)
}

fn text_field<'a>(row: &'a rusqlite::Row<'_>, i: usize) -> T3Result<&'a str> {
    row.get_ref(i)
        .map_err(sqlite_err)?
        .as_str()
        .map_err(|e| T3Error::Sqlite(e.to_string()))
}

fn set_meta(conn: &Connection, key: &str, value: &str) -> T3Result<()> {
    conn.prepare_cached("INSERT OR REPLACE INTO cg_meta(key,value) VALUES (?1,?2)")
        .and_then(|mut stmt| stmt.execute(params![key, value]))
        .map_err(sqlite_err)?;
    Ok(())
}

fn meta_or(conn: &Connection, key: &str, default: &str) -> T3Result<String> {
    conn.query_row(
        "SELECT COALESCE((SELECT value FROM cg_meta WHERE key=?1),?2)",
        [key, default],
        |r| r.get(0),
    )
    .map_err(sqlite_err)
}

fn version_matches(conn: &Connection, key: &str, value: &str) -> T3Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM cg_meta WHERE key=?1 AND value=?2)",
        params![key, value],
        |r| r.get(0),
    )
    .map_err(sqlite_err)
}
fn shared_slot(id: &str) -> bool {
    id.strip_prefix('s').is_some_and(|n| {
        !n.is_empty() && !n.starts_with('0') && n.bytes().all(|b| b.is_ascii_digit())
    })
}

fn share_candidates(
    conn: &Connection,
    wt: &str,
    filter: Option<&[&str]>,
) -> T3Result<HashMap<(String, String), String>> {
    let mut result = HashMap::new();
    if !wt.is_empty() && filter.is_none_or(|paths| !paths.is_empty()) {
        let predicate = if filter.is_some() {
            "AND f.rel_path IN (SELECT value FROM json_each(?6))"
        } else {
            ""
        };
        let mut q = conn
            .prepare(&format!(
                "SELECT f.rel_path,f.content_sha,f.worktree_id FROM cg_files f
            JOIN cg_meta m ON m.key='extractor_version:'||f.worktree_id AND m.value=?2
            JOIN cg_meta rev ON rev.key='extractor_rev:'||f.worktree_id AND rev.value=?3
            JOIN cg_meta ts ON ts.key='test_scope_version:'||f.worktree_id AND ts.value=?5
            JOIN cg_meta doc ON doc.key='doc_version:'||f.worktree_id AND doc.value=?4
            WHERE (f.worktree_id GLOB 's[1-9]*' OR f.worktree_id GLOB 'w[1-9]*')
            AND f.worktree_id<>?1 AND f.deleted=0 {predicate} ORDER BY f.worktree_id"
            ))
            .map_err(sqlite_err)?;
        let mut rows = if let Some(paths) = filter {
            q.query(params![
                wt,
                EXTRACTOR_VERSION,
                EXTRACTOR_REV,
                DOC_VERSION,
                TEST_SCOPE_VERSION,
                json!(paths).to_string()
            ])
        } else {
            q.query([
                wt,
                EXTRACTOR_VERSION,
                EXTRACTOR_REV,
                DOC_VERSION,
                TEST_SCOPE_VERSION,
            ])
        }
        .map_err(sqlite_err)?;
        while let Some(r) = rows.next().map_err(sqlite_err)? {
            let src = text_field(r, 2)?;
            if shared_slot(src) || compact_slot(src) {
                result
                    .entry((text_field(r, 0)?.to_owned(), text_field(r, 1)?.to_owned()))
                    .or_insert_with(|| src.to_owned());
            }
        }
    }
    Ok(result)
}

fn borrow_file(tx: &Connection, wt: &str, path: &str, slot: &str) -> T3Result<()> {
    tx.prepare_cached(
        "INSERT OR REPLACE INTO cg_wt_shares(worktree_id,rel_path,source_wt) VALUES(?1,?2,?3)",
    )
    .and_then(|mut q| q.execute([wt, path, slot]))
    .map_err(sqlite_err)?;
    Ok(())
}

// Move the rows, including FTS rowids and stable identities, exactly once.
// A slot may pack many paths but never two revisions of the same path.
fn promote_file(tx: &Connection, src: &str, path: &str) -> T3Result<String> {
    if shared_slot(src) {
        return Ok(src.to_owned());
    }
    let existing: Option<String> = tx
        .query_row(
            "SELECT (SELECT substr(key,length('extractor_version:')+1) AS slot FROM cg_meta
        WHERE key GLOB 'extractor_version:s[1-9]*' AND value=?1
        AND EXISTS(SELECT 1 FROM cg_meta rev WHERE rev.key='extractor_rev:'||substr(cg_meta.key,length('extractor_version:')+1) AND rev.value=?3)
        AND EXISTS(SELECT 1 FROM cg_meta ts WHERE ts.key='test_scope_version:'||substr(cg_meta.key,length('extractor_version:')+1) AND ts.value=?5)
        AND EXISTS(SELECT 1 FROM cg_meta doc WHERE doc.key='doc_version:'||substr(cg_meta.key,length('extractor_version:')+1) AND doc.value=?4)
        AND NOT EXISTS(SELECT 1 FROM cg_files WHERE worktree_id=substr(key,length('extractor_version:')+1) AND rel_path=?2)
        ORDER BY length(key),key LIMIT 1)",
            [EXTRACTOR_VERSION, path, EXTRACTOR_REV, DOC_VERSION, TEST_SCOPE_VERSION],
            |r| r.get(0),
        )
        .map_err(sqlite_err)?;
    let slot = if let Some(slot) = existing {
        slot
    } else {
        let seq = meta_or(tx, "shared_slot_seq", "0")?
            .parse::<u64>()
            .ok()
            .and_then(|n| n.checked_add(1))
            .ok_or_else(|| T3Error::Sqlite("invalid shared slot sequence".into()))?;
        set_meta(tx, "shared_slot_seq", &seq.to_string())?;
        let slot = format!("s{seq}");
        set_meta(
            tx,
            &scope_key("extractor_version", &slot),
            EXTRACTOR_VERSION,
        )?;
        set_meta(tx, &scope_key("extractor_rev", &slot), EXTRACTOR_REV)?;
        set_meta(
            tx,
            &scope_key("test_scope_version", &slot),
            TEST_SCOPE_VERSION,
        )?;
        set_meta(tx, &scope_key("doc_version", &slot), DOC_VERSION)?;
        slot
    };
    for table in [
        "cg_files",
        "cg_symbols",
        "cg_symbol_keys",
        "cg_edges",
        "cg_decl_facts",
        "cg_contract_sites",
        "cg_type_facts",
    ] {
        let column = if table == "cg_edges" {
            "src_rel_path"
        } else {
            "rel_path"
        };
        tx.prepare_cached(&format!(
            "UPDATE {table} SET worktree_id=?1 WHERE worktree_id=?2 AND {column}=?3"
        ))
        .and_then(|mut q| q.execute([slot.as_str(), src, path]))
        .map_err(sqlite_err)?;
    }
    borrow_file(tx, src, path, &slot)?;
    Ok(slot)
}

// A borrowed call may still resolve through the identity of an orphaned
// target. Freeze the effective IDs for those callers before removing that
// identity. Unaffected paths and the shared edge rows stay untouched.
fn preserve_borrowed_calls(tx: &Connection, orphans: &[(String, String)]) -> T3Result<()> {
    let mut orphan_ids = HashSet::new();
    let mut targets = tx
        .prepare_cached("SELECT id FROM cg_symbols WHERE worktree_id=?1 AND rel_path=?2")
        .map_err(sqlite_err)?;
    for (slot, path) in orphans {
        if shared_slot(slot) {
            let mut rows = targets.query([slot, path]).map_err(sqlite_err)?;
            while let Some(row) = rows.next().map_err(sqlite_err)? {
                orphan_ids.insert(text_field(row, 0)?.to_owned());
            }
        }
    }
    if orphan_ids.is_empty() {
        return Ok(());
    }
    // Drive both borrower selection and cleanup from the same validated slots.
    let ids = json!(orphan_ids).to_string();
    let mut q=tx.prepare(
        "SELECT DISTINCT sh.worktree_id,sh.rel_path FROM cg_edges e
         JOIN cg_wt_shares sh ON sh.source_wt=e.worktree_id AND sh.rel_path=e.src_rel_path
         WHERE e.dst_symbol_id IN (SELECT value FROM json_each(?1))
         AND NOT EXISTS(SELECT 1 FROM cg_edges p WHERE p.worktree_id=sh.worktree_id AND p.src_rel_path=sh.rel_path)"
    ).map_err(sqlite_err)?;
    let mut borrowers = HashMap::<String, Vec<String>>::new();
    let mut rows = q.query([&ids]).map_err(sqlite_err)?;
    while let Some(r) = rows.next().map_err(sqlite_err)? {
        borrowers
            .entry(text_field(r, 0)?.to_owned())
            .or_default()
            .push(text_field(r, 1)?.to_owned());
    }
    for (wt, paths) in borrowers {
        let aliases = InheritedRebindings::load(tx, &wt)?;
        let mut cleared: HashSet<&str> = aliases.hidden.iter().map(String::as_str).collect();
        cleared.extend(orphan_ids.iter().map(String::as_str));
        tx.execute(
            "WITH aliases AS MATERIALIZED (SELECT key,value FROM json_each(?3)),
             cleared AS MATERIALIZED (SELECT value FROM json_each(?4))
             INSERT INTO cg_edges(worktree_id,src_symbol_id,src_rel_path,dst_name,dst_qualifier,
             dst_scope_rel,dst_symbol_id,dst_rel_path,edge_kind,line,confidence)
             SELECT ?1,e.src_symbol_id,e.src_rel_path,e.dst_name,e.dst_qualifier,e.dst_scope_rel,
                CASE WHEN a.value IS NOT NULL THEN a.value WHEN h.value IS NOT NULL THEN NULL ELSE e.dst_symbol_id END,
                CASE WHEN a.value IS NULL AND h.value IS NOT NULL THEN NULL ELSE e.dst_rel_path END,
                e.edge_kind,e.line,e.confidence
             FROM cg_wt_shares sh JOIN cg_edges e ON e.worktree_id=sh.source_wt AND e.src_rel_path=sh.rel_path
             LEFT JOIN aliases a ON a.key=e.dst_symbol_id
             LEFT JOIN cleared h ON h.value=e.dst_symbol_id
             WHERE sh.worktree_id=?1 AND sh.rel_path IN (SELECT value FROM json_each(?2)) ORDER BY e.id",
             params![wt,json!(paths).to_string(),json!(aliases.base_to_overlay).to_string(),json!(cleared).to_string()]
        ).map_err(sqlite_err)?;
        for path in paths {
            copy_sites(tx, &wt, aliases.shared_path(&path), &path)?;
        }
    }
    // Every current borrower now has a private edge set. Retire only
    // dead bindings on the masked source rows, keeping lexical facts for
    // future borrowers to resolve against their own visible symbols.
    tx.execute(
        "UPDATE cg_edges SET dst_symbol_id=NULL,dst_rel_path=NULL
         WHERE dst_symbol_id IN (SELECT value FROM json_each(?1))
         AND EXISTS(SELECT 1 FROM cg_wt_shares sh WHERE sh.source_wt=cg_edges.worktree_id
                    AND sh.rel_path=cg_edges.src_rel_path)",
        [ids],
    )
    .map_err(sqlite_err)?;
    Ok(())
}

fn gc_orphan_shared_files(
    tx: &Connection,
    released: Option<&[(String, String)]>,
) -> T3Result<usize> {
    let orphans = if let Some(targets) = released {
        let mut q = tx
            .prepare_cached(
                "SELECT NOT EXISTS(SELECT 1 FROM cg_wt_shares WHERE source_wt=?1 AND rel_path=?2)",
            )
            .map_err(sqlite_err)?;
        let mut files = Vec::new();
        for (slot, path) in targets {
            if q.query_row([slot, path], |r| r.get::<_, bool>(0))
                .map_err(sqlite_err)?
            {
                files.push((slot.clone(), path.clone()))
            }
        }
        files
    } else {
        let mut files=tx.prepare(
        "SELECT f.worktree_id,f.rel_path FROM cg_files f WHERE f.worktree_id GLOB 's[1-9]*'
         AND NOT EXISTS(SELECT 1 FROM cg_wt_shares sh WHERE sh.source_wt=f.worktree_id AND sh.rel_path=f.rel_path)"
    ).map_err(sqlite_err)?;
        files
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .and_then(Iterator::collect::<rusqlite::Result<Vec<_>>>)
            .map_err(sqlite_err)?
    };
    if !orphans.is_empty() {
        preserve_borrowed_calls(tx, &orphans)?;
    }
    let mut deleted = 0;
    for (slot, path) in orphans {
        if !shared_slot(&slot) {
            continue;
        }
        delete_file_rows(tx, &mut HashSet::new(), &slot, &path)?;
        tx.execute("DELETE FROM cg_meta WHERE substr(key,instr(key,':')+1)=?1 AND NOT EXISTS(SELECT 1 FROM cg_files WHERE worktree_id=?1)",[slot]).map_err(sqlite_err)?;
        deleted += 1;
    }
    Ok(deleted)
}

fn sync_tree_scope(
    conn: &mut Connection,
    root: &Path,
    raw: &str,
    base_shas: Option<&HashMap<String, StoredFileMeta>>,
) -> T3Result<(SyncReport, String)> {
    let guard = SafePathGuard::open_existing_dir_no_follow(root)?;

    let mut transaction = None;
    // Keep allocation and legacy cleanup inside the lazy sync transaction.
    let mut slot = String::new();
    let mut migrated = false;
    if !raw.is_empty() {
        slot = storage_id(conn, raw)?;
        if slot == raw || has_raw_rows(conn, raw)? {
            transaction = Some(
                rusqlite::Transaction::new_unchecked(
                    conn,
                    rusqlite::TransactionBehavior::Immediate,
                )
                .map_err(sqlite_err)?,
            );
            let allocate = slot == raw;
            delete_scopes(conn, &[raw.to_owned()].into(), false)?;
            if allocate {
                let seq = next_slot(conn)?;
                slot = format!("w{seq}");
                conn.execute(
                    "INSERT INTO cg_worktrees(slot,worktree_id) VALUES(?1,?2)",
                    [&slot, raw],
                )
                .map_err(sqlite_err)?;
                set_meta(conn, "worktree_slot_seq", &seq.to_string())?;
            }
            migrated = true;
        }
    }
    let worktree_id = slot.as_str();
    let existing = load_scope_shas(conn, worktree_id)?;
    let now_ms = now_epoch_ms();

    let mut indexed_files = 0usize;
    let mut deleted_files = 0usize;
    let mut unchanged_files = 0usize;
    let mut dirty = HashSet::new();
    let mut removed_names = HashSet::new();
    let mut provider_changes = HashSet::new();
    let mut local_edits = HashSet::new();
    let mut reused = HashSet::new();
    let mut nodes_added = false;
    let extractor_key = scope_key("extractor_version", worktree_id);
    let rev_key = scope_key("extractor_rev", worktree_id);
    let doc_key = scope_key("doc_version", worktree_id);
    let test_key = scope_key("test_scope_version", worktree_id);
    let reextract = !version_matches(conn, &test_key, TEST_SCOPE_VERSION)?
        || !version_matches(conn, &doc_key, DOC_VERSION)?
        || !version_matches(conn, &extractor_key, EXTRACTOR_VERSION)?
        || !version_matches(conn, &rev_key, EXTRACTOR_REV)?;

    let resolver_key = scope_key("edge_resolver_version", worktree_id);
    let generation = meta_or(conn, "base_sync_gen", "0")?;
    let seen_key = format!("wt_base_sync_gen:{worktree_id}");
    let base_changed = !worktree_id.is_empty() && !version_matches(conn, &seen_key, &generation)?;
    let missing_summary: bool = conn
        .query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM cg_hook_summary WHERE worktree_id=?1)",
            [worktree_id],
            |r| r.get(0),
        )
        .map_err(sqlite_err)?;
    let manifest_key = scope_key("manifest_fingerprint", worktree_id);
    let (manifest, fingerprint, mut ignore) = manifest_and_rules(&guard);
    let filter_key = scope_key("filter_version", worktree_id);
    let filter_stale = !version_matches(conn, &filter_key, FILTER_VERSION)?;
    let full = filter_stale
        || !version_matches(conn, &manifest_key, &fingerprint)?
        || missing_summary
        || base_changed
        || reextract
        || !version_matches(conn, &resolver_key, EDGE_RESOLVER_VERSION)?;
    // A linked .git file has no local exclude stamp, so dirty_union cannot
    // skip the census. Run the two independent read-only Git probes together.
    let (git, scan) = if (full || !worktree_id.is_empty()) && crate::census::has_git_marker(root) {
        let mut stamp = IgnoreRules::default();
        stamp.fingerprint.clone_from(&ignore.fingerprint);
        std::thread::scope(|scope| {
            let status = scope.spawn(|| crate::census::git_snapshot(root, &stamp));
            let files = crate::census::scan(
                &guard,
                std::mem::take(&mut ignore),
                crate::census::MAX_INDEXED_FILES,
            );
            (status.join().ok().flatten(), Some(files))
        })
    } else {
        (crate::census::git_snapshot(root, &ignore), None)
    };
    let (head, snapshot) = match git {
        Some((head, snapshot)) if !head.is_empty() => (head, Some(snapshot)),
        _ => (read_git_head(root), None),
    };
    let head_key = if worktree_id.is_empty() {
        "base_git_head".to_owned()
    } else {
        format!("wt_git_head:{worktree_id}")
    };

    let rank_key = scope_key("pagerank_version", worktree_id);
    let rank_stale = !version_matches(conn, &rank_key, PAGERANK_VERSION)?;
    let head_changed = !version_matches(conn, &head_key, &head)?;
    let dirty_key = scope_key("git_dirty_paths", worktree_id);
    let previous = meta_or(conn, &dirty_key, "")?;
    let prior = serde_json::from_str::<Snapshot>(&previous).ok();
    let git_unknown =
        (prior.is_none() || snapshot.is_none()) && crate::census::has_git_marker(root);
    let bounded = snapshot.as_ref().filter(|(_, paths)| paths.len() <= 64);
    let mut snapshot_json = json!(bounded).to_string();
    // At most 64 paths per snapshot. Leave room for both sets so a
    // partial census cannot cross the full census truncation boundary.
    let delta = if scan.is_none()
        && !full
        && !head_changed
        && !rank_stale
        && !existing.is_empty()
        && existing.len().saturating_add(128) <= crate::census::MAX_INDEXED_FILES
    {
        dirty_union(prior.as_ref(), bounded)
    } else {
        None
    };
    let census = if let Some(files) = scan {
        files
    } else if let Some(paths) = &delta {
        unchanged_files = existing.keys().filter(|p| !paths.contains(*p)).count();
        let mut census = crate::census::Census::new(ignore);
        for path in paths {
            census.inspect(&guard, path);
        }
        census
    } else {
        crate::census::scan(&guard, ignore, crate::census::MAX_INDEXED_FILES)
    };

    let mut complete = !census.truncated;
    let discovered = census.files;
    let candidates: Vec<_> = discovered
        .iter()
        .filter(|(path, file)| {
            // Hash every Git delta, including reverted and same-mtime edits.
            // A full census still needs hashes for dirty paths and reversions.
            reextract
                || (filter_stale
                    && script_language(file.lang)
                    && file.size_bytes >= MIN_BUNDLE_BYTES as u64)
                || delta.is_some()
                || git_unknown
                || snapshot
                    .iter()
                    .chain(prior.iter())
                    .any(|(_, dirty)| dirty.contains(*path))
                || head_changed
                || base_changed
                || !existing
                    .get(*path)
                    .is_some_and(|prev| meta_fast_matches(prev, file))
        })
        .collect();
    unchanged_files += discovered.len() - candidates.len();
    let pool = if candidates.len() > 2 {
        static POOL: std::sync::OnceLock<Result<rayon::ThreadPool, String>> =
            std::sync::OnceLock::new();
        Some(
            POOL.get_or_init(|| {
                rayon::ThreadPoolBuilder::new()
                    .num_threads(
                        std::thread::available_parallelism()
                            .map_or(1, usize::from)
                            .clamp(1, 16),
                    )
                    .build()
                    .map_err(|e| e.to_string())
            })
            .as_ref()
            .map_err(|e| T3Error::Other(e.clone()))?,
        )
    } else {
        None
    };

    // A complete scope containing only bundles also has no stored files.
    // Do not drop and recreate its indexes on every unchanged sync.
    let cold = full && worktree_id.is_empty() && existing.is_empty() && !discovered.is_empty();
    // Bound retained extraction data. Large trees and existing overlays keep
    // the streaming path, including its incremental binding semantics.
    let buffered = cold
        && discovered.values().map(|f| f.size_bytes).sum::<u64>() <= 128 * 1024 * 1024
        && !conn
            .query_row("SELECT EXISTS(SELECT 1 FROM cg_edges)", [], |r| {
                r.get::<_, bool>(0)
            })
            .map_err(sqlite_err)?;
    let mut pending = Vec::new();
    if cold {
        conn.execute_batch("PRAGMA cache_size=-64000")
            .map_err(sqlite_err)?;
        begin(conn, &mut transaction)?;
        for ddl in crate::schema::SECONDARY_INDEXES_SQL.lines() {
            if let Some(name) = ddl
                .strip_prefix("CREATE INDEX IF NOT EXISTS ")
                .and_then(|d| d.split_whitespace().next())
            {
                conn.execute_batch(&format!("DROP INDEX IF EXISTS {name}"))
                    .map_err(sqlite_err)?;
            }
        }
    }
    let filter = (candidates.len() <= 64).then(|| {
        candidates
            .iter()
            .map(|(p, _)| p.as_str())
            .collect::<Vec<_>>()
    });
    let reusable = share_candidates(conn, worktree_id, filter.as_deref())?;
    let mut freelist_dirty = false;
    let mut released = Vec::new();
    let prepare = |&(path, info): &(&String, &DiscoveredFile)| -> T3Result<_> {
        let Ok(bytes) = guard.read_regular_limited(Path::new(path), MAX_READ_BYTES) else {
            return Ok(FileObservation::Unreadable);
        };
        let Ok(source) = std::str::from_utf8(&bytes) else {
            return Ok(FileObservation::Unreadable);
        };
        if is_bundled_js_ts_content(info.lang, source) {
            return Ok(FileObservation::SkippedBundle);
        }
        let sha = sha256_hex(&bytes);
        if base_shas
            .and_then(|base| base.get(path))
            .is_some_and(|m| !m.deleted && m.content_sha == sha)
        {
            return Ok(FileObservation::Inherit);
        }
        let candidate = if reusable.is_empty() {
            None
        } else {
            reusable.get(&(path.clone(), sha.clone()))
        };
        if let Some(prev) = existing.get(path)
            && !prev.deleted
            && prev.content_sha == sha
        {
            match &prev.shared {
                Some(src) if candidate == Some(src) => {
                    return Ok(FileObservation::Unchanged {
                        refresh_meta: false,
                    });
                }
                None if !reextract => {
                    return Ok(FileObservation::Unchanged {
                        refresh_meta: prev.mtime_ns != info.mtime_ns
                            || prev.size_bytes != info.size_bytes,
                    });
                }
                _ => {}
            }
        }
        if let Some(src) = candidate {
            return Ok(FileObservation::Share {
                sha,
                source_wt: src.clone(),
            });
        }
        let id_scope = crate::extract::id_scope(worktree_id, &sha);
        let mut facts = Vec::new();
        let mut side = crate::extract::SideFacts::default();
        let output = extract_with_facts(&id_scope, path, info.lang, source, &mut facts, &mut side)?;
        Ok(FileObservation::Replace {
            sha,
            writes: SymbolWrites::new(worktree_id, path, &output, source),
            output,
            side,
            facts,
        })
    };

    let mut remove = |names: &mut HashSet<String>, path: &str| -> T3Result<()> {
        if let Some(src) = existing.get(path).and_then(|m| m.shared.as_deref()) {
            collect_symbol_names(conn, names, src, path)?;
            conn.execute(
                "DELETE FROM cg_wt_shares WHERE worktree_id=?1 AND rel_path=?2",
                [worktree_id, path],
            )
            .map_err(sqlite_err)?;
            conn.execute(
                "DELETE FROM cg_edges WHERE worktree_id=?1 AND src_rel_path=?2",
                [worktree_id, path],
            )
            .map_err(sqlite_err)?;
            released.push((src.to_owned(), path.to_owned()));
        } else {
            delete_file_rows(conn, names, worktree_id, path)?;
        }
        Ok(())
    };
    let old_scope = |path: &str| {
        existing
            .get(path)
            .map_or("", |m| m.shared.as_deref().unwrap_or(worktree_id))
    };
    let track_providers =
        |changes: &mut HashSet<String>, path: &str, new_scope: &str| -> T3Result<()> {
            if !full {
                for scope in [old_scope(path), new_scope] {
                    for (_, key) in provider_keys(conn, scope, path)? {
                        if let Some(("sql" | "rpc", name)) = key.split_once(':') {
                            changes.insert(name.to_owned());
                        }
                    }
                }
            }
            Ok(())
        };
    let mut invalidated = Vec::new();
    for rel in &census.unreadable {
        let inherited = base_shas
            .and_then(|base| base.get(rel))
            .is_some_and(|m| !m.deleted);
        if (inherited || existing.contains_key(rel))
            && !existing.get(rel).is_some_and(|m| m.deleted)
        {
            complete = false;
            eprintln!(
                "rustgraph: unreadable or oversized source {rel:?}; invalidating stale index"
            );
            invalidated.push((rel.clone(), inherited));
        }
    }
    let mut write = |(rel_path, file_info): (&String, &DiscoveredFile),
                     result: T3Result<FileObservation>|
     -> T3Result<()> {
        let (content_sha, mut extracted, facts, side, writes) = match result? {
            observation @ (FileObservation::SkippedBundle | FileObservation::Unreadable) => {
                if matches!(observation, FileObservation::Unreadable) {
                    complete = false;
                    // An interrupted overlay migration must keep the last private
                    // revision recoverable. Invalidate its freshness until a full rebuild.
                    if reextract
                        && !worktree_id.is_empty()
                        && existing
                            .get(rel_path)
                            .is_some_and(|m| !m.deleted && m.shared.is_none())
                        && meta_or(conn, &extractor_key, "")?.is_empty()
                    {
                        eprintln!(
                            "rustgraph: incomplete overlay rebuild for {rel_path:?}; last private revision is stale"
                        );
                        return Ok(());
                    }
                    eprintln!(
                        "rustgraph: unreadable, oversized or non-UTF-8 source {rel_path:?}; invalidating stale index"
                    );
                }
                let inherited = base_shas
                    .and_then(|base| base.get(rel_path))
                    .is_some_and(|m| !m.deleted);
                if inherited && existing.get(rel_path).is_some_and(|m| m.deleted) {
                    unchanged_files += 1;
                } else if inherited || existing.contains_key(rel_path) {
                    invalidated.push((rel_path.clone(), inherited));
                }
                return Ok(());
            }
            FileObservation::Unchanged {
                refresh_meta: false,
            } => {
                unchanged_files += 1;
                return Ok(());
            }
            FileObservation::Share { sha, source_wt } => {
                begin(conn, &mut transaction)?;
                track_providers(&mut provider_changes, rel_path, &source_wt)?;
                let before = conn.total_changes();
                if existing.contains_key(rel_path) {
                    remove(&mut removed_names, rel_path)?;
                } else {
                    collect_symbol_names(conn, &mut removed_names, "", rel_path)?;
                    conn.execute(
                        "DELETE FROM cg_edges WHERE worktree_id=?1 AND src_rel_path=?2",
                        [worktree_id, rel_path],
                    )
                    .map_err(sqlite_err)?;
                }
                let target = promote_file(conn, &source_wt, rel_path)?;
                freelist_dirty |= conn.total_changes() != before;
                debug_assert_eq!(reusable.get(&(rel_path.clone(), sha)), Some(&source_wt));
                borrow_file(conn, worktree_id, rel_path, &target)?;

                dirty.insert(rel_path.clone());
                indexed_files += 1;
                return Ok(());
            }
            FileObservation::Inherit => {
                if existing.contains_key(rel_path) {
                    begin(conn, &mut transaction)?;
                    track_providers(&mut provider_changes, rel_path, "")?;
                    let before = conn.total_changes();
                    remove(&mut removed_names, rel_path)?;
                    freelist_dirty |= conn.total_changes() != before;
                    dirty.insert(rel_path.clone());
                }
                unchanged_files += 1;
                return Ok(());
            }
            FileObservation::Unchanged { refresh_meta: true } => {
                begin(conn, &mut transaction)?;
                conn.prepare_cached("UPDATE cg_files SET mtime_ns=?1,size_bytes=?2,indexed_at_ms=?3 WHERE worktree_id=?4 AND rel_path=?5")
                    .map_err(sqlite_err)?.execute(params![file_info.mtime_ns,i64::try_from(file_info.size_bytes).unwrap_or(i64::MAX),now_ms,worktree_id,rel_path]).map_err(sqlite_err)?;
                unchanged_files += 1;
                return Ok(());
            }
            FileObservation::Replace {
                sha,
                output,
                facts,
                side,
                writes,
            } => (sha, output, facts, side, writes),
        };
        begin(conn, &mut transaction)?;
        let tx = &*conn;
        if !full {
            let old = provider_keys(tx, old_scope(rel_path), rel_path)?;
            let new = side
                .providers()
                .map(|(owner, key, _, _)| (owner.to_owned(), key.to_owned()))
                .collect();
            for (_, key) in old.symmetric_difference(&new) {
                if let Some(("rpc" | "sql", name)) = key.split_once(':') {
                    provider_changes.insert(name.to_owned());
                }
            }
        }
        let mut sites = compact_sites(&mut extracted);
        let receivers: HashSet<_> = extracted
            .edges
            .iter()
            .filter(|e| {
                e.dst_scope_rel.starts_with("@factory:")
                    || e.dst_scope_rel.starts_with("@variant:")
                    || e.dst_scope_rel.starts_with("@field:")
            })
            .map(|e| e.src_symbol_id.clone())
            .collect();
        if existing.contains_key(rel_path) {
            if !full
                && existing
                    .get(rel_path)
                    .is_some_and(|m| m.shared.is_none() && !m.deleted)
                && dirty.len() < 16
            {
                let edit = resolve::classify_edit(tx, worktree_id, rel_path, &extracted, &facts)?;

                if !matches!(edit, resolve::Edit::Global) {
                    local_edits.insert(rel_path.clone());
                }
                if let resolve::Edit::ReuseEdges { added_symbols } = edit {
                    nodes_added |= added_symbols || !worktree_id.is_empty();
                    reused.insert(rel_path.clone());
                    extracted.edges.clear();
                }
            }

            let mut old_names = HashSet::new();
            if reused.contains(rel_path) {
                delete_file_symbols(tx, worktree_id, rel_path)?;
            } else {
                remove(&mut old_names, rel_path)?;
            }
            for sym in &extracted.symbols {
                old_names.remove(&sym.name);
                old_names.remove(&sym.qualified_name);
            }

            removed_names.extend(old_names);
        } else if !worktree_id.is_empty()
            && base_shas.is_some_and(|b| b.get(rel_path).is_some_and(|m| !m.deleted))
        {
            // First-time worktree override shadows the base file's symbols; record
            // them so previously ambiguous overlay edges can re-resolve incrementally.
            collect_symbol_names(tx, &mut removed_names, "", rel_path)?;
        }
        if !worktree_id.is_empty() && !existing.contains_key(rel_path) {
            // A formerly inherited source may have scope-local edge overrides.
            tx.execute(
                "DELETE FROM cg_edges WHERE worktree_id=?1 AND src_rel_path=?2",
                params![worktree_id, rel_path],
            )
            .map_err(sqlite_err)?;
        }
        if buffered {
            let mut file = resolve::PendingFile::new(
                rel_path.clone(),
                std::mem::take(&mut extracted.edges),
                std::mem::take(&mut sites),
            );
            let by_id: HashMap<_, _> = facts.iter().map(|f| (f.symbol_id.as_str(), f)).collect();
            for (i, _, _) in &writes.rows {
                let sym = &extracted.symbols[*i];
                file.add(sym, by_id.get(sym.id.as_str()).copied());
            }
            pending.push(file);
        }
        insert_file(
            tx,
            worktree_id,
            file_info,
            &content_sha,
            &extracted,
            now_ms,
            (&sites, buffered, writes),
        )?;
        if reused.contains(rel_path) {
            // same_edges verified the physical rows in extraction order.
            tx.execute("DELETE FROM cg_edge_sites WHERE edge_id IN (SELECT id FROM cg_edges WHERE worktree_id=?1 AND src_rel_path=?2)",params![worktree_id,rel_path]).map_err(sqlite_err)?;
            if !sites.is_empty() {
                let mut q=tx.prepare_cached("SELECT id FROM cg_edges WHERE worktree_id=?1 AND src_rel_path=?2 ORDER BY id").map_err(sqlite_err)?;
                for (pos, id) in q
                    .query_map(params![worktree_id, rel_path], |r| r.get::<_, i64>(0))
                    .map_err(sqlite_err)?
                    .enumerate()
                {
                    if let Some(lines) = sites.get(&pos) {
                        insert_sites(tx, id.map_err(sqlite_err)?, lines)?;
                    }
                }
            }
        }
        side.insert(tx, worktree_id, rel_path)?;
        insert_type_facts(tx, worktree_id, rel_path, facts)?;
        for source in receivers {
            tx.prepare_cached("INSERT INTO cg_type_facts(symbol_id,has_receiver,worktree_id,rel_path) VALUES(?1,1,?2,?3) ON CONFLICT(symbol_id) DO UPDATE SET has_receiver=1").map_err(sqlite_err)?.execute(params![source,worktree_id,rel_path]).map_err(sqlite_err)?;
        }
        indexed_files += 1;
        dirty.insert(rel_path.clone());

        Ok(())
    };
    if let Some(pool) = pool {
        // Overlap parsing with the single SQLite writer, bounded to one batch.
        std::thread::scope(|scope| -> T3Result<()> {
            // Consume in census order even when a large file finishes last.
            // Give long parses a head start while SQLite writes earlier files.
            for chunk in candidates.chunks(384) {
                // One job per file, each with its own bounded channel. The
                // first 32 files keep census order so the writer is fed
                // promptly: without that head start, early (typically small)
                // files queued behind later large ones would leave the writer
                // idle while holding the transaction. The rest run
                // largest-first so long parses overlap the writes ahead of them.
                let priority = chunk.len().min(32);
                let (mut jobs, receivers): (Vec<_>, Vec<_>) = chunk
                    .iter()
                    .map(|&file| {
                        let (send, recv) = std::sync::mpsc::sync_channel(1);
                        ((file, send), recv)
                    })
                    .unzip();
                jobs[priority..].sort_by_key(|(file, _)| std::cmp::Reverse(file.1.size_bytes));
                let prepare = &prepare;
                scope.spawn(move || {
                    pool.install(|| {
                        jobs.into_par_iter()
                            .with_max_len(1)
                            .for_each(|(file, send)| {
                                let _ = send.send(prepare(&file));
                            })
                    })
                });
                for (file, recv) in chunk.iter().zip(receivers) {
                    let result = recv.recv().map_err(|e| T3Error::Other(e.to_string()))?;
                    write(*file, result)?;
                }
            }
            Ok(())
        })?;
    } else {
        for file in &candidates {
            write(*file, prepare(file))?;
        }
    }
    if !complete {
        snapshot_json = "null".to_owned();
    }

    let tx = &*conn;
    {
        let mut delete_paths = |path: &String, tombstone: bool| -> T3Result<()> {
            begin(conn, &mut transaction)?;
            if !full {
                for (_, key) in provider_keys(tx, old_scope(path), path)? {
                    if let Some(("rpc" | "sql", name)) = key.split_once(':') {
                        provider_changes.insert(name.to_owned());
                    }
                }
            }
            remove(&mut removed_names, path)?;
            if tombstone {
                collect_symbol_names(tx, &mut removed_names, "", path)?;
                tx.prepare_cached("INSERT INTO cg_files
                    (worktree_id,rel_path,lang,content_sha,size_bytes,mtime_ns,line_count,deleted,indexed_at_ms)
                    VALUES (?1,?2,'','',0,0,0,1,?3)")
                    .and_then(|mut stmt|stmt.execute(params![worktree_id,path,now_ms])).map_err(sqlite_err)?;
            }
            deleted_files += 1;
            dirty.insert(path.clone());
            Ok(())
        };
        // Explicit observations are actionable even on a partial walk.
        for (path, inherited) in invalidated {
            delete_paths(&path, inherited)?;
        }
        if !census.truncated {
            // Only inherited paths need a tombstone. Never infer a deletion
            // outside the observed Git delta or from a truncated walk.
            if let Some(base) = base_shas {
                for (path, meta) in base {
                    if !meta.deleted
                        && delta.as_ref().is_none_or(|paths| paths.contains(path))
                        && !discovered.contains_key(path)
                        && !census.unreadable.contains(path)
                        && !existing.get(path).is_some_and(|m| m.deleted)
                    {
                        delete_paths(path, true)?;
                    }
                }
            }
            for path in existing.keys() {
                if !discovered.contains_key(path)
                    && !census.unreadable.contains(path)
                    && base_shas.is_none_or(|base| !base.contains_key(path))
                    && delta.as_ref().is_none_or(|paths| paths.contains(path))
                {
                    delete_paths(path, false)?;
                }
            }
        }
    }
    if !complete && !worktree_id.is_empty() {
        begin(conn, &mut transaction)?;
        tx.execute("DELETE FROM cg_meta WHERE key=?1", [&seen_key])
            .map_err(sqlite_err)?;
    }
    if !complete && !reextract {
        begin(conn, &mut transaction)?;
        tx.execute("DELETE FROM cg_meta WHERE key=?1", [&extractor_key])
            .map_err(sqlite_err)?;
    }
    if transaction.is_none() && !full && !rank_stale && !head_changed && previous == snapshot_json {
        return Ok((
            SyncReport {
                unchanged_files,
                ..SyncReport::default()
            },
            head,
        ));
    }
    begin(conn, &mut transaction)?;
    if !released.is_empty() || migrated {
        freelist_dirty |= gc_orphan_shared_files(tx, (!migrated).then_some(&released))? > 0;
    }
    if previous != snapshot_json {
        set_meta(tx, &dirty_key, &snapshot_json)?;
    }
    // full includes missing summaries and base generation changes.
    // Isolated new functions preserve bindings but change PageRank and totals.
    let resolve_needed = full || dirty != reused || !provider_changes.is_empty();
    if !provider_changes.is_empty() {
        // Standalone SQL preserves identifier case. Include its exact spellings
        // in the indexed name probe even when the previous edge was unresolved.
        let mut q=tx.prepare("SELECT DISTINCT dst_name FROM cg_edges WHERE edge_kind='sql_table' AND edge_kind<>'calls' AND lower(dst_name) IN (SELECT value FROM json_each(?1))").map_err(sqlite_err)?;
        let mut rows = q
            .query([json!(provider_changes).to_string()])
            .map_err(sqlite_err)?;
        while let Some(row) = rows.next().map_err(sqlite_err)? {
            removed_names.insert(text_field(row, 0)?.into());
        }
        removed_names.extend(provider_changes);
    }
    let mut aliases = if resolve_needed || nodes_added || rank_stale {
        InheritedRebindings::load(tx, worktree_id)?
    } else {
        InheritedRebindings::default()
    };
    if full || !dirty.is_empty() {
        if buffered {
            resolve::insert_cold(tx, &manifest, &mut pending, pool, now_ms)?;
        } else if resolve_needed {
            freelist_dirty |= resolve::resolve_edges(
                tx,
                (&manifest, &guard, &mut aliases),
                worktree_id,
                (&dirty, &reused),
                &removed_names,
                full,
                !full
                    && removed_names.is_empty()
                    && dirty == local_edits
                    && released.is_empty()
                    && deleted_files == 0,
            )? > 0;
        }
        if worktree_id.is_empty() {
            tx.execute_batch("DELETE FROM cg_hook_summary WHERE worktree_id<>''; DELETE FROM cg_arch_slice WHERE worktree_id<>'';").map_err(sqlite_err)?;
            tx.execute(
                "INSERT INTO cg_meta(key,value) VALUES ('base_sync_gen','1')
                ON CONFLICT(key) DO UPDATE SET value=CAST(value AS INTEGER)+1",
                [],
            )
            .map_err(sqlite_err)?;
        } else if base_changed && complete {
            set_meta(tx, &seen_key, &generation)?;
        }
        if full && complete {
            set_meta(tx, &manifest_key, &fingerprint)?;
            set_meta(tx, &filter_key, FILTER_VERSION)?;
        }
        if reextract && complete {
            set_meta(tx, &extractor_key, EXTRACTOR_VERSION)?;
            set_meta(tx, &test_key, TEST_SCOPE_VERSION)?;
            set_meta(tx, &doc_key, DOC_VERSION)?;
            set_meta(tx, &rev_key, EXTRACTOR_REV)?;
        }
        set_meta(tx, &resolver_key, EDGE_RESOLVER_VERSION)?;
    }

    if resolve_needed || nodes_added || rank_stale {
        if !buffered {
            rank::compute_and_store_pagerank(
                tx,
                worktree_id,
                now_ms,
                full || rank_stale,
                &aliases,
                None,
            )?;
        }

        if cold {
            if !buffered {
                // Resolution grows variable-width destination columns in place. Pack
                // rows in ID order before building secondary indexes on a cold sync.
                tx.execute_batch(
                    "CREATE TEMP TABLE packed_edges AS SELECT * FROM cg_edges ORDER BY id;
                CREATE TEMP TABLE packed_sites AS SELECT * FROM cg_edge_sites;
                DELETE FROM cg_edges;
                INSERT INTO cg_edges SELECT * FROM packed_edges ORDER BY id;
                DROP TABLE packed_edges;
                INSERT INTO cg_edge_sites SELECT * FROM packed_sites; DROP TABLE packed_sites;",
                )
                .map_err(sqlite_err)?;
            }
            // Repack clustered primary keys before creating secondary indexes.
            tx.execute_batch("REINDEX;").map_err(sqlite_err)?;
            tx.execute_batch(crate::schema::SECONDARY_INDEXES_SQL)
                .map_err(sqlite_err)?;
        }
        if worktree_id.is_empty() {
            // Publish base counts atomically with the corresponding graph. Include
            // files with no declarations, which still contribute to module size.
            tx.execute_batch(
                "INSERT OR REPLACE INTO cg_meta(key,value)
                 SELECT 'base_edge_count',CAST(COUNT(*) AS TEXT) FROM cg_edges WHERE worktree_id='';
                 INSERT OR REPLACE INTO cg_meta(key,value)
                 SELECT 'base_file_counts',json_group_object(f.rel_path,COALESCE(s.n,0))
                 FROM cg_files f LEFT JOIN (
                    SELECT rel_path,COUNT(*) AS n FROM cg_symbols WHERE worktree_id='' GROUP BY rel_path
                 ) s ON f.rel_path=s.rel_path WHERE f.worktree_id='' AND f.deleted=0;"
            ).map_err(sqlite_err)?;
        }
        set_meta(tx, &rank_key, PAGERANK_VERSION)?;
        crate::query::materialize_summary(tx, worktree_id, now_ms)?;
    }
    set_meta(tx, &head_key, &head)?;
    set_meta(tx, "last_sync_ms", &now_ms.to_string())?;

    if let Some(tx) = transaction {
        tx.commit().map_err(sqlite_err)?;
        if migrated || deleted_files > 0 || freelist_dirty {
            crate::schema::reclaim_freelist(conn, 1024)?;
        }
    }

    Ok((
        SyncReport {
            skipped_lock_busy: false,
            is_worktree_overlay: !worktree_id.is_empty(),
            indexed_files,
            deleted_files,
            unchanged_files,
            elapsed_ms: 0,
        },
        head,
    ))
}

fn provider_keys(tx: &Connection, wt: &str, path: &str) -> T3Result<HashSet<(String, String)>> {
    tx.prepare_cached(
        "SELECT owner_symbol_id,contract_key FROM cg_contract_sites
        WHERE worktree_id=?2 AND role='provider' AND owner_symbol_id IN
        (SELECT id FROM cg_symbols WHERE worktree_id=?2 AND rel_path=?1)",
    )
    .map_err(sqlite_err)?
    .query_map([path, wt], |r| Ok((r.get(0)?, r.get(1)?)))
    .map_err(sqlite_err)?
    .collect::<rusqlite::Result<_>>()
    .map_err(sqlite_err)
}

fn insert_type_facts(
    tx: &Connection,
    worktree_id: &str,
    rel_path: &str,
    facts: Vec<TypeFact>,
) -> T3Result<()> {
    if !facts.is_empty() {
        let mut stmt=tx.prepare_cached("INSERT OR REPLACE INTO cg_type_facts(symbol_id,target,factory,worktree_id,rel_path) VALUES(?1,?2,?3,?4,?5)").map_err(sqlite_err)?;
        for fact in facts {
            stmt.execute(params![
                fact.symbol_id,
                fact.target,
                fact.factory,
                worktree_id,
                rel_path
            ])
            .map_err(sqlite_err)?;
        }
    }
    Ok(())
}

// Edge-only overrides cannot represent an empty set. Install the verified
// source as a private file so visibility stays masked even with zero rows.
fn materialize_empty_overlay_file(
    tx: &Connection,
    wt: &str,
    path: &str,
    guard: &SafePathGuard,
) -> T3Result<()> {
    let scope = VisibleScope::for_conn(tx, wt)?;
    let (physical,sha,size,mtime,lines,stamp,language):(String,String,i64,i64,u32,i64,String)=tx.query_row(
        &format!("SELECT worktree_id,content_sha,size_bytes,mtime_ns,line_count,indexed_at_ms,lang FROM cg_files f WHERE rel_path=?2 AND {}",scope.file_visible("f",1,true)),
        [wt,path],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?))).map_err(sqlite_err)?;
    let bytes = guard.read_regular_limited(Path::new(path), MAX_READ_BYTES)?;
    let source =
        std::str::from_utf8(&bytes).map_err(|_| T3Error::Other("invalid overlay source".into()))?;
    let lang = crate::census::classify_source_path(path)
        .filter(|l| l.as_str() == language && sha256_hex(&bytes) == sha)
        .ok_or_else(|| T3Error::Other("overlay source changed during resolution".into()))?;
    let info = DiscoveredFile {
        rel_path: path.into(),
        lang,
        size_bytes: u64::try_from(size).map_err(|_| T3Error::Other("invalid file size".into()))?,
        mtime_ns: mtime,
    };
    // Promotion preserves the originating worktree's IDs. Namespace a private
    // copy of a promoted revision separately to protect other borrowers.
    let salt = if shared_slot(&physical) {
        format!("{wt}\0private")
    } else {
        wt.to_owned()
    };
    let mut facts = Vec::new();
    let mut side = crate::extract::SideFacts::default();
    let mut output = extract_with_facts(
        &crate::extract::id_scope(&salt, &sha),
        path,
        lang,
        source,
        &mut facts,
        &mut side,
    )?;
    output.edges.clear();
    output.line_count = lines;
    tx.execute(
        "DELETE FROM cg_wt_shares WHERE worktree_id=?1 AND rel_path=?2",
        [wt, path],
    )
    .map_err(sqlite_err)?;
    tx.execute(
        "DELETE FROM cg_edges WHERE worktree_id=?1 AND src_rel_path=?2",
        [wt, path],
    )
    .map_err(sqlite_err)?;
    insert_file(
        tx,
        wt,
        &info,
        &sha,
        &output,
        stamp,
        (
            &HashMap::new(),
            false,
            SymbolWrites::new(wt, path, &output, source),
        ),
    )?;
    side.insert(tx, wt, path)?;
    insert_type_facts(tx, wt, path, facts)?;
    tx.execute("UPDATE cg_edges AS e SET dst_symbol_id=new.id FROM cg_symbols old JOIN cg_symbols new
      ON old.rel_path=new.rel_path AND old.qualified_name=new.qualified_name AND old.kind=new.kind AND old.line_start=new.line_start
      WHERE old.worktree_id=?3 AND new.worktree_id=?1 AND old.rel_path=?2 AND e.worktree_id=?1 AND e.dst_symbol_id=old.id",
      [wt,path,&physical]).map_err(sqlite_err)?;
    if shared_slot(&physical) {
        gc_orphan_shared_files(tx, Some(&[(physical, path.to_owned())]))?;
    }
    Ok(())
}

// Compact by complete binding identity, retaining the ordinal of the base row.
fn compact_sites(output: &mut crate::extract::FileExtraction) -> HashMap<usize, Vec<u32>> {
    let mut first = HashMap::new();
    let mut sites = HashMap::<usize, Vec<u32>>::new();
    let mut kept = 0;
    let mut keep = Vec::with_capacity(output.edges.len());
    for e in &output.edges {
        let kind = e.edge_kind.as_str();
        let compact = matches!(kind, "calls" | "references")
            && !e.dst_qualifier.starts_with("@field")
            && !resolve::prelude_receiver(kind, &e.dst_qualifier)
            && e.dst_scope_rel != "@macro";
        let mut retain = true;
        if compact {
            let key = (
                &e.src_symbol_id,
                kind,
                &e.dst_name,
                &e.dst_qualifier,
                &e.dst_scope_rel,
            );
            let (pos, line) = *first.entry(key).or_insert((kept, e.line));
            if line != e.line {
                sites.entry(pos).or_default().push(e.line);
                retain = false;
            }
        }
        keep.push(retain);
        kept += usize::from(retain);
    }
    let mut keep = keep.into_iter();
    output.edges.retain(|_| keep.next().unwrap_or(true));
    sites
}

// Overlay copies retain physical source IDs and lexical binding, even when
// the destination is rebound in another worktree.
fn copy_sites(tx: &Connection, wt: &str, source: &str, path: &str) -> T3Result<()> {
    // preserve_borrowed_calls inserts in source id order. Pair by ordinal,
    // since rebinding can remap or clear even the destination identity.
    tx.prepare_cached("WITH src AS (
      SELECT id,row_number() OVER (ORDER BY id) AS pos FROM cg_edges WHERE worktree_id=?2 AND src_rel_path=?3
    ), dst AS (
      SELECT id,row_number() OVER (ORDER BY id) AS pos FROM cg_edges WHERE worktree_id=?1 AND src_rel_path=?3
    ) INSERT INTO cg_edge_sites(edge_id,lines)
      SELECT dst.id,s.lines FROM src JOIN dst USING(pos) JOIN cg_edge_sites s ON s.edge_id=src.id")
        .and_then(|mut q|q.execute([wt,source,path])).map_err(sqlite_err)?;
    Ok(())
}

pub(crate) fn site_column(conn: &Connection) -> T3Result<&'static str> {
    Ok(if !has_table(conn, "cg_edge_sites")? {
        "NULL"
    } else if conn
        .prepare_cached("SELECT edge_id FROM cg_edge_sites LIMIT 0")
        .is_ok()
    {
        "(SELECT lines FROM cg_edge_sites WHERE edge_id=e.id)"
    } else {
        "(SELECT lines FROM cg_edge_sites WHERE src=e.src_symbol_id AND first_line=e.line AND name=e.dst_name AND kind=e.edge_kind)"
    })
}
pub(crate) fn site_lines(row: &rusqlite::Row<'_>, index: usize) -> T3Result<Vec<u32>> {
    match row.get_ref(index).map_err(sqlite_err)?.as_str() {
        Ok(raw) => serde_json::from_str(raw).map_err(|e| T3Error::Sqlite(e.to_string())),
        Err(_) => Ok(Vec::new()),
    }
}

fn insert_sites(tx: &Connection, edge: i64, lines: &[u32]) -> T3Result<()> {
    tx.prepare_cached("INSERT INTO cg_edge_sites(edge_id,lines) VALUES(?1,?2)")
        .and_then(|mut q| q.execute(params![edge, json!(lines).to_string()]))
        .map_err(sqlite_err)?;
    Ok(())
}

// Tokenization and hashing run on the parser workers, off the SQLite writer.
struct SymbolWrites {
    docs: Vec<(String, String)>,
    path_tokens: String,
    rows: Vec<(usize, String, String)>,
}
impl SymbolWrites {
    fn new(
        worktree_id: &str,
        rel_path: &str,
        extracted: &crate::extract::FileExtraction,
        source: &str,
    ) -> Self {
        let lines = source.lines().collect::<Vec<_>>();
        let mut docs = Vec::new();
        let mut rows = Vec::with_capacity(extracted.symbols.len());
        let mut seen = HashSet::with_capacity(extracted.symbols.len());
        // Keep the final declaration per ID, in extraction order.
        for (i, sym) in extracted.symbols.iter().enumerate().rev() {
            if seen.insert(&sym.id) {
                let doc = crate::query::hybrid::doc(&lines, sym.line_start);
                if !doc.is_empty() {
                    docs.push((sym.id.clone(), doc));
                }
                let tokens = if sym.name == sym.qualified_name {
                    IdentifierTokens::new(&[&sym.name]).joined()
                } else {
                    IdentifierTokens::new(&[&sym.name, &sym.qualified_name]).joined()
                };
                rows.push((
                    i,
                    tokens,
                    crate::extract::make_stable_symbol_key(
                        worktree_id,
                        rel_path,
                        &sym.qualified_name,
                        sym.kind,
                    ),
                ));
            }
        }
        rows.reverse();
        Self {
            rows,
            docs,
            path_tokens: split_identifier_tokens(rel_path),
        }
    }
}

/// Shared tail so the plain INSERT and the conflict-only INSERT OR REPLACE
/// for `cg_symbols` cannot drift apart.
macro_rules! cg_symbol_insert_sql {
    ($verb:literal) => {
        concat!(
            $verb,
            " INTO cg_symbols \
             (id, worktree_id, rel_path, name, qualified_name, kind, signature, \
              line_start, line_end, line_span, param_count, body_hash, visibility, is_exported) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)"
        )
    };
}
const CG_SYMBOL_INSERT_SQL: &str = cg_symbol_insert_sql!("INSERT");
const CG_SYMBOL_REPLACE_SQL: &str = cg_symbol_insert_sql!("INSERT OR REPLACE");

fn is_symbol_pk_conflict(err: &rusqlite::Error) -> bool {
    let rusqlite::Error::SqliteFailure(failure, _) = err else {
        return false;
    };
    failure.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_PRIMARYKEY
        || failure.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE
}

/// Plain `INSERT` fast path for `cg_symbols`: the measured cold-index cost is
/// dominated by `INSERT OR REPLACE` conflict handling on every row. Only a
/// primary-key/unique conflict falls back, in the same transaction with the
/// same parameters, to the original `INSERT OR REPLACE` (preserving its
/// cascade-delete of the old row and fresh rowid); every other error
/// propagates unchanged. The REPLACE statement is prepared only on conflict.
fn insert_symbol_row(
    tx: &Connection,
    plain: &mut rusqlite::Statement<'_>,
    row: &[&dyn rusqlite::ToSql],
) -> T3Result<()> {
    match plain.execute(rusqlite::params_from_iter(row.iter().copied())) {
        Ok(_) => Ok(()),
        Err(err) if is_symbol_pk_conflict(&err) => {
            let mut replace = tx
                .prepare_cached(CG_SYMBOL_REPLACE_SQL)
                .map_err(sqlite_err)?;
            replace
                .execute(rusqlite::params_from_iter(row.iter().copied()))
                .map_err(sqlite_err)?;
            Ok(())
        }
        Err(err) => Err(sqlite_err(err)),
    }
}

#[cfg(test)]
mod r30_tests;

fn insert_file(
    tx: &Connection,
    worktree_id: &str,
    file_info: &DiscoveredFile,
    content_sha: &str,
    extracted: &crate::extract::FileExtraction,
    now_ms: i64,
    (sites, bulk, writes): (&HashMap<usize, Vec<u32>>, bool, SymbolWrites),
) -> T3Result<()> {
    let rel_path = &file_info.rel_path;
    tx.prepare_cached("INSERT INTO cg_files \
             (worktree_id, rel_path, lang, content_sha, size_bytes, mtime_ns, line_count, deleted, indexed_at_ms) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, ?8)",
            ).map_err(sqlite_err)?.execute(params![
                worktree_id,
                rel_path,
                file_info.lang.as_str(),
                content_sha,
                i64::try_from(file_info.size_bytes).unwrap_or(i64::MAX),
                file_info.mtime_ns,
                i64::from(extracted.line_count),
                now_ms
            ],
        )
        .map_err(sqlite_err)?;

    let mut insert_symbol = tx
        .prepare_cached(CG_SYMBOL_INSERT_SQL)
        .map_err(sqlite_err)?;
    let mut insert_key=tx.prepare_cached("INSERT OR REPLACE INTO cg_symbol_keys(symbol_id,worktree_id,rel_path,stable_key) VALUES (?1,?2,?3,?4)").map_err(sqlite_err)?;
    let mut insert_tokens = tx
        .prepare_cached(
            "INSERT INTO cg_symbols_fts_tokens(rowid,name_tokens,path_tokens) VALUES (?1,?2,?3)",
        )
        .map_err(sqlite_err)?;
    let mut insert_original=tx.prepare_cached("INSERT INTO cg_symbols_fts(rowid,name,qualified_name,rel_path,signature) VALUES (?1,?2,?3,?4,?5)").map_err(sqlite_err)?;
    for (i, tokens, key) in writes.rows {
        let sym = &extracted.symbols[i];
        let row = params![
            sym.id,
            worktree_id,
            rel_path,
            sym.name,
            sym.qualified_name,
            sym.kind.as_str(),
            sym.signature,
            i64::from(sym.line_start),
            i64::from(sym.line_end),
            i64::from(sym.line_span),
            i64::from(sym.param_count),
            sym.body_hash,
            sym.visibility,
            i64::from(sym.is_exported)
        ];
        insert_symbol_row(tx, &mut insert_symbol, row)?;
        let rowid = tx.last_insert_rowid();
        insert_tokens
            .execute(params![rowid, tokens, writes.path_tokens])
            .map_err(sqlite_err)?;
        if !bulk {
            insert_original
                .execute(params![
                    rowid,
                    sym.name,
                    sym.qualified_name,
                    rel_path,
                    sym.signature
                ])
                .map_err(sqlite_err)?;
        }
        insert_key
            .execute(params![sym.id, worktree_id, rel_path, key])
            .map_err(sqlite_err)?;
    }

    if !writes.docs.is_empty() {
        let mut insert = tx
            .prepare_cached("INSERT INTO cg_symbol_docs(symbol_id,comment) VALUES (?1,?2)")
            .map_err(sqlite_err)?;
        for (key, doc) in writes.docs {
            insert.execute(params![key, doc]).map_err(sqlite_err)?;
        }
    }

    if extracted.edges.is_empty() {
        return Ok(());
    }
    let mut insert_edge=tx.prepare_cached("INSERT INTO cg_edges \
                 (worktree_id, src_symbol_id, src_rel_path, dst_name, dst_symbol_id, dst_rel_path, edge_kind, line, confidence,dst_qualifier,dst_scope_rel) \
                 VALUES (?1, ?2, ?3, ?4, NULL, NULL, ?5, ?6, ?7, ?8, ?9)").map_err(sqlite_err)?;
    for (pos, edge) in extracted.edges.iter().enumerate() {
        insert_edge
            .execute(params![
                worktree_id,
                edge.src_symbol_id,
                rel_path,
                edge.dst_name,
                edge.edge_kind.as_str(),
                i64::from(edge.line),
                edge.confidence,
                edge.dst_qualifier,
                edge.dst_scope_rel
            ])
            .map_err(sqlite_err)?;
        if let Some(lines) = sites.get(&pos) {
            insert_sites(tx, tx.last_insert_rowid(), lines)?;
        }
    }

    Ok(())
}

fn collect_symbol_names(
    tx: &Connection,
    removed_names: &mut HashSet<String>,
    worktree_id: &str,
    rel_path: &str,
) -> T3Result<()> {
    let mut old = tx
        .prepare_cached(
            "SELECT name,qualified_name FROM cg_symbols WHERE worktree_id=?1 AND rel_path=?2",
        )
        .map_err(sqlite_err)?;
    for row in old
        .query_map(params![worktree_id, rel_path], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .map_err(sqlite_err)?
    {
        let (name, qualified) = row.map_err(sqlite_err)?;
        removed_names.insert(name);
        removed_names.insert(qualified);
    }
    Ok(())
}

fn delete_file_rows(
    tx: &Connection,
    removed_names: &mut HashSet<String>,
    worktree_id: &str,
    rel_path: &str,
) -> T3Result<()> {
    // A deletion can turn a previously ambiguous call into a unique match.
    collect_symbol_names(tx, removed_names, worktree_id, rel_path)?;
    tx.prepare_cached("DELETE FROM cg_edges WHERE worktree_id = ?1 AND src_rel_path = ?2")
        .map_err(sqlite_err)?
        .execute(params![worktree_id, rel_path])
        .map_err(sqlite_err)?;
    delete_file_symbols(tx, worktree_id, rel_path)
}

fn delete_fts(
    conn: &Connection,
    predicate: &str,
    args: &[&str],
    external: bool,
    contentless: bool,
) -> T3Result<()> {
    let main = if external {
        format!(
            "INSERT INTO cg_symbols_fts(cg_symbols_fts,rowid,name,qualified_name,rel_path,signature) SELECT 'delete',rowid,name,qualified_name,rel_path,signature FROM cg_symbols WHERE {predicate}"
        )
    } else {
        format!("DELETE FROM cg_symbols_fts WHERE {predicate}")
    };
    let tokens = if contentless {
        format!(
            "DELETE FROM cg_symbols_fts_tokens WHERE rowid IN (SELECT rowid FROM cg_symbols WHERE {predicate})"
        )
    } else {
        format!(
            "DELETE FROM cg_symbols_fts_tokens WHERE symbol_id IN (SELECT id FROM cg_symbols WHERE {predicate})"
        )
    };
    for sql in [main, tokens] {
        conn.prepare_cached(&sql)
            .and_then(|mut q| q.execute(rusqlite::params_from_iter(args)))
            .map_err(sqlite_err)?;
    }
    Ok(())
}

fn delete_file_symbols(tx: &Connection, worktree_id: &str, rel_path: &str) -> T3Result<()> {
    // open_rw upgrades both indexes before any file mutation.
    delete_fts(
        tx,
        "worktree_id=?1 AND rel_path=?2",
        &[worktree_id, rel_path],
        true,
        true,
    )?;
    for sql in [
        "DELETE FROM cg_decl_facts WHERE worktree_id=?1 AND rel_path=?2",
        "DELETE FROM cg_contract_sites WHERE worktree_id=?1 AND rel_path=?2",
        "DELETE FROM cg_type_facts WHERE worktree_id=?1 AND rel_path=?2",
        "DELETE FROM cg_symbol_keys WHERE symbol_id IN (SELECT id FROM cg_symbols WHERE worktree_id=?1 AND rel_path=?2)",
        "DELETE FROM cg_symbols WHERE worktree_id=?1 AND rel_path=?2",
        "DELETE FROM cg_files WHERE worktree_id=?1 AND rel_path=?2",
    ] {
        tx.prepare_cached(sql)
            .and_then(|mut stmt| stmt.execute([worktree_id, rel_path]))
            .map_err(sqlite_err)?;
    }
    Ok(())
}

pub(crate) fn lang_family(rel_path: &str) -> LangFamily {
    Path::new(rel_path)
        .extension()
        .and_then(|s| s.to_str())
        .and_then(crate::Language::from_extension)
        .map_or(LangFamily::Other, crate::Language::family)
}

fn has_camel_test_suffix(orig_file: &str, ext: &str) -> bool {
    let ext_len = ext.len();
    if orig_file.len() <= ext_len {
        return false;
    }
    let split = orig_file.len() - ext_len;
    if !orig_file.is_char_boundary(split) || !orig_file[split..].eq_ignore_ascii_case(ext) {
        return false;
    }
    let stem = &orig_file[..split];
    stem.eq_ignore_ascii_case("test")
        || stem.eq_ignore_ascii_case("tests")
        || stem.ends_with("Test")
        || stem.ends_with("Tests")
        || {
            let low = stem.to_ascii_lowercase();
            low.ends_with("_test")
                || low.ends_with("_tests")
                || low.ends_with("-test")
                || low.ends_with("-tests")
                || low.ends_with(".test")
                || low.ends_with(".tests")
        }
}

pub(crate) fn is_test_rel_path(rel_path: &str) -> bool {
    let orig_file = rel_path.rsplit('/').next().unwrap_or("");
    let lower = rel_path.to_ascii_lowercase();
    let mut parts = lower.rsplit('/');
    let file = parts.next().unwrap_or("");
    parts.any(|seg| {
        matches!(
            seg,
            "test" | "tests" | "__tests__" | "spec" | "fixtures" | "mocks" | "testdata"
        )
    }) || matches!(file, "tests.rs" | "test.rs")
        || (file.starts_with("tests_") && file.ends_with(".rs"))
        || (file.starts_with("test_") && file.ends_with(".py"))
        || file.contains(".test.")
        || file.contains(".spec.")
        || file.contains("_test.")
        || file.contains("_tests.")
        || file.ends_with(".tests.ps1")
        || [".java", ".kt", ".swift", ".m", ".mm"]
            .iter()
            .any(|ext| has_camel_test_suffix(orig_file, ext))
}

// Prefer a standalone definition over inline DDL among eligible owners.
// A test-only provider is evidence only for test consumers. Duplicate sites
// on one owner do not introduce ambiguity.
pub(crate) fn pick_contract<'a>(
    src: &str,
    src_id: &str,
    providers: impl Iterator<Item = (&'a str, &'a str, bool)>,
) -> Option<&'a str> {
    let test_source = is_test_rel_path(src);
    let mut best = None;
    let mut owner = None;
    for (id, path, standalone) in providers {
        if id == src_id {
            continue;
        }
        let production = !is_test_rel_path(path);
        if !production && !test_source {
            continue;
        }
        let rank = Some((production, standalone));
        if rank > best {
            best = rank;
            owner = Some(id);
        } else if rank == best && owner != Some(id) {
            owner = None;
        }
    }
    owner
}

fn rust_crate_root(rel_path: &str) -> Option<String> {
    let parts: Vec<&str> = rel_path.split('/').collect();
    if parts.len() >= 3 && parts[0] == "rust" && parts[1] == "crates" {
        return Some(format!("rust/crates/{}/", parts[2]));
    }
    if parts.len() >= 2 && parts[0] == "crates" {
        return Some(format!("crates/{}/", parts[1]));
    }
    None
}

fn resolve_relative_import(
    src_rel: &str,
    import_spec: &str,
    file_set: &HashSet<String>,
) -> Option<String> {
    if !(matches!(import_spec, "." | "..")
        || import_spec.starts_with("./")
        || import_spec.starts_with("../"))
    {
        return None;
    }
    let base_dir = Path::new(src_rel).parent().unwrap_or_else(|| Path::new(""));
    let joined = base_dir.join(import_spec);
    let mut parts: Vec<&str> = Vec::new();
    for comp in joined.components() {
        match comp {
            std::path::Component::Normal(os) => {
                if let Some(s) = os.to_str() {
                    parts.push(s);
                }
            }
            std::path::Component::ParentDir => {
                parts.pop()?;
            }
            _ => {}
        }
    }
    if parts.is_empty() {
        return None;
    }
    let stem = parts.join("/");
    if file_set.contains(&stem) {
        return Some(stem);
    }
    for suffix in [
        ".ts",
        ".tsx",
        ".js",
        ".jsx",
        ".mjs",
        ".cjs",
        ".mts",
        ".cts",
        "/index.cjs",
        "/index.mts",
        "/index.cts",
        "/index.ts",
        "/index.tsx",
        "/index.js",
        "/index.mjs",
    ] {
        let cand = format!("{stem}{suffix}");
        if file_set.contains(&cand) {
            return Some(cand);
        }
    }
    None
}

pub(crate) fn split_identifier_tokens(raw: &str) -> String {
    if raw.chars().nth(1).is_none() && raw.starts_with(char::is_alphanumeric) {
        return raw.to_ascii_lowercase();
    }
    IdentifierTokens::new(&[raw]).joined()
}

// Whitespace-separated fields share the same FTS token limit and deduplication.
// Borrow slices until the caller needs the final ASCII-folded representation.
pub(crate) struct IdentifierTokens<'a> {
    parts: [&'a str; 48],
    len: usize,
}

impl<'a> IdentifierTokens<'a> {
    pub(crate) fn new(fields: &[&'a str]) -> Self {
        let mut tokens = Self {
            parts: [""; 48],
            len: 0,
        };
        for &field in fields {
            tokens.append(field);
            if tokens.len == tokens.parts.len() {
                break;
            }
        }
        tokens
    }

    pub(crate) fn parts(&self) -> &[&'a str] {
        &self.parts[..self.len]
    }

    fn joined(&self) -> String {
        let mut joined = self.parts().join(" ");
        joined.make_ascii_lowercase();
        joined
    }

    fn append(&mut self, raw: &'a str) {
        let mut chars = raw.char_indices().peekable();
        let mut prev = ' ';
        let mut start = 0;
        while let Some((i, c)) = chars.next() {
            if !c.is_alphanumeric()
                || (prev.is_alphanumeric()
                    && (prev.is_numeric() != c.is_numeric()
                        || (c.is_uppercase()
                            && (prev.is_lowercase()
                                || (prev.is_uppercase()
                                    && chars
                                        .peek()
                                        .is_some_and(|(_, next)| next.is_lowercase()))))))
            {
                self.push(&raw[start..i]);
                if self.len == self.parts.len() {
                    return;
                }
                start = if c.is_alphanumeric() {
                    i
                } else {
                    i + c.len_utf8()
                };
            }
            prev = c;
        }
        self.push(&raw[start..]);
    }

    fn push(&mut self, word: &'a str) {
        if word.chars().nth(1).is_some()
            && !self.parts().iter().any(|t| t.eq_ignore_ascii_case(word))
        {
            self.parts[self.len] = word;
            self.len += 1;
        }
    }
}

enum FileObservation {
    SkippedBundle,
    Unreadable,
    Unchanged {
        refresh_meta: bool,
    },
    Inherit,
    Share {
        sha: String,
        source_wt: String,
    },
    Replace {
        sha: String,
        output: crate::extract::FileExtraction,
        writes: SymbolWrites,
        facts: Vec<TypeFact>,
        side: crate::extract::SideFacts,
    },
}

fn begin<'a>(conn: &'a Connection, tx: &mut Option<rusqlite::Transaction<'a>>) -> T3Result<()> {
    if tx.is_none() {
        *tx = Some(conn.unchecked_transaction().map_err(sqlite_err)?);
    }
    Ok(())
}

type Snapshot = (String, std::collections::BTreeSet<String>);
fn dirty_union(
    previous: Option<&Snapshot>,
    current: Option<&Snapshot>,
) -> Option<std::collections::BTreeSet<String>> {
    let (fingerprint, paths) = current?;
    let (old, mut union) = previous?.clone();
    union.extend(paths.iter().cloned());
    if fingerprint.is_empty()
        || old != *fingerprint
        || union
            .iter()
            .any(|p| p.ends_with('/') || p.rsplit('/').next() == Some(".gitignore"))
    {
        return None;
    }
    Some(union)
}

impl RustGraph {
    /// Stable cache identity, including the complete project scope and overlay.
    pub fn resident_key(&self) -> crate::resident::ResidentProjectKey {
        crate::resident::ResidentProjectKey {
            canonical_slug: self.canonical_slug.clone(),
            scope_hash: self.scope_hash.clone(),
            worktree_id: self.public_worktree_id.clone(),
        }
    }

    /// Freeze one read transaction. None requests SQLite fallback.
    pub fn build_resident_snapshot(
        &self,
        budget: &crate::resident::MemoryBudget,
    ) -> T3Result<Option<std::sync::Arc<crate::resident::GraphSnapshot>>> {
        crate::resident::build(self, budget, |bytes| budget.try_acquire(bytes))
    }
}

#[test]
fn r22_distinct_sites() -> T3Result<()> {
    let db = Connection::open_in_memory().map_err(sqlite_err)?;
    db.execute_batch("CREATE TABLE cg_edges(id INTEGER PRIMARY KEY,worktree_id TEXT,src_symbol_id TEXT,src_rel_path TEXT,line INTEGER,edge_kind TEXT,dst_name TEXT,dst_qualifier TEXT,dst_scope_rel TEXT,dst_symbol_id TEXT,dst_rel_path TEXT) STRICT;
 CREATE TABLE cg_edge_sites(edge_id INTEGER PRIMARY KEY,lines TEXT) STRICT;
 INSERT INTO cg_edges VALUES(1,'','s','p',1,'calls','f','','','a','a'),(2,'','s','p',1,'calls','f','','','b','b');
 INSERT INTO cg_edges SELECT id+2,'wt','s','p',1,'calls','f','','',dst_symbol_id,dst_rel_path FROM cg_edges ORDER BY id;
 INSERT INTO cg_edge_sites VALUES(1,'[2]'),(2,'[3]');").map_err(sqlite_err)?;
    copy_sites(&db, "wt", "", "p")?;
    let lines: String = db
        .query_row(
            "SELECT group_concat(lines ORDER BY edge_id) FROM cg_edge_sites WHERE edge_id>2",
            [],
            |r| r.get(0),
        )
        .map_err(sqlite_err)?;
    assert_eq!(lines, "[2],[3]");
    Ok(())
}
#[test]
fn r22_overload_rebindings() -> T3Result<()> {
    let db = Connection::open_in_memory().map_err(sqlite_err)?;
    db.execute_batch("CREATE TABLE cg_files(worktree_id TEXT,rel_path TEXT,deleted INTEGER) STRICT;
 CREATE TABLE cg_edges(worktree_id TEXT,src_rel_path TEXT) STRICT;
 CREATE TABLE cg_symbols(id TEXT,worktree_id TEXT,rel_path TEXT,qualified_name TEXT,kind TEXT,line_start INTEGER,signature TEXT) STRICT;
 INSERT INTO cg_files VALUES ('wt','p',0);
 INSERT INTO cg_symbols VALUES ('a','','p','f','function',1,'str'),('b','','p','f','function',2,'int'),('x','wt','p','f','function',1,'int'),('y','wt','p','f','function',2,'str');").map_err(sqlite_err)?;
    let map = InheritedRebindings::load(&db, "wt")?;
    assert_eq!(map.base_to_overlay["a"], "y");
    assert_eq!(map.base_to_overlay["b"], "x");
    Ok(())
}
