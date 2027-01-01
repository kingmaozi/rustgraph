//! `STRICT` SQLite schema, `DELETE`-journal initialization, and zero-write `t3_strict_ro` opening.

use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::path::Path;
use t3_core::ro_vfs::{
    STRICT_RO_VFS_NAME, encode_sqlite_uri_with_query, ensure_strict_ro_vfs_registered,
};
use t3_core::{T3Error, T3Result};

/// Current RustGraph SQLite schema version.
pub const SCHEMA_VERSION: u32 = 3;

pub(crate) const SECONDARY_INDEXES_SQL: &str = r#"
CREATE INDEX IF NOT EXISTS idx_cg_wt_shares_source ON cg_wt_shares (source_wt, rel_path);
CREATE INDEX IF NOT EXISTS idx_cg_files_rel ON cg_files (rel_path, worktree_id);
CREATE INDEX IF NOT EXISTS idx_cg_cochange_a ON cg_cochange(worktree_id,file_a,weight DESC);
CREATE INDEX IF NOT EXISTS idx_cg_cochange_b ON cg_cochange(worktree_id,file_b,weight DESC);
DROP INDEX IF EXISTS idx_cg_decl_facts_wt_file;
CREATE INDEX IF NOT EXISTS idx_cg_decl_facts_body ON cg_decl_facts(worktree_id,body_fp) WHERE body_fp IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_cg_contract_sites_key ON cg_contract_sites(worktree_id,contract_key);
CREATE INDEX IF NOT EXISTS idx_cg_contract_sites_owner ON cg_contract_sites(worktree_id,owner_symbol_id);
DROP INDEX IF EXISTS idx_cg_contract_sites_wt_file;
CREATE INDEX IF NOT EXISTS idx_cg_symbols_wt_file ON cg_symbols (worktree_id, rel_path);
CREATE INDEX IF NOT EXISTS idx_cg_symbols_name ON cg_symbols (name);
CREATE INDEX IF NOT EXISTS idx_cg_symbols_prefix ON cg_symbols (name COLLATE NOCASE);
CREATE INDEX IF NOT EXISTS idx_cg_symbols_qname ON cg_symbols (qualified_name);
CREATE INDEX IF NOT EXISTS idx_cg_symbols_body_hash ON cg_symbols (body_hash) WHERE body_hash <> '';
DROP INDEX IF EXISTS idx_cg_symbols_kind;
CREATE INDEX IF NOT EXISTS idx_cg_pagerank_wt_rank ON cg_pagerank (worktree_id, rank DESC);
CREATE INDEX IF NOT EXISTS idx_cg_facts_file ON cg_type_facts(worktree_id,rel_path);
CREATE INDEX IF NOT EXISTS idx_cg_factory_calls ON cg_type_facts(symbol_id) WHERE has_receiver=1;
DROP INDEX IF EXISTS idx_cg_edges_wt_dst;
CREATE INDEX IF NOT EXISTS idx_cg_edges_wt_dst_nn ON cg_edges(worktree_id,dst_symbol_id) WHERE dst_symbol_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_cg_symbol_keys_stable ON cg_symbol_keys(stable_key);
CREATE INDEX IF NOT EXISTS idx_cg_edges_wt_src ON cg_edges (worktree_id, src_symbol_id);
CREATE INDEX IF NOT EXISTS idx_cg_edges_wt_file ON cg_edges (worktree_id, src_rel_path);
CREATE INDEX IF NOT EXISTS idx_cg_edges_wt_target ON cg_edges (worktree_id, dst_rel_path) WHERE dst_rel_path IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_cg_edges_dst_id ON cg_edges (dst_symbol_id) WHERE dst_symbol_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_cg_edges_dst_name ON cg_edges (dst_name);
-- Legacy writers drop dst_qualifier in place. Keep the index independent
-- of that optional column and check the qualifier on matching imports only.
CREATE INDEX IF NOT EXISTS idx_cg_edges_unresolved_imports ON cg_edges(worktree_id,src_rel_path,dst_symbol_id)
 WHERE edge_kind='imports' AND dst_symbol_id IS NULL;
CREATE INDEX IF NOT EXISTS idx_cg_edges_kind ON cg_edges (edge_kind) WHERE edge_kind <> 'calls';
"#;

const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS cg_wt_shares (
 worktree_id TEXT NOT NULL, rel_path TEXT NOT NULL, source_wt TEXT NOT NULL,
 PRIMARY KEY(worktree_id,rel_path)
) STRICT, WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS cg_worktrees (slot TEXT PRIMARY KEY, worktree_id TEXT NOT NULL UNIQUE) STRICT, WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS cg_decl_facts (
    worktree_id TEXT NOT NULL, rel_path TEXT NOT NULL,
    start_byte INTEGER NOT NULL, end_byte INTEGER NOT NULL, line_start INTEGER NOT NULL,
    kind TEXT NOT NULL, qname TEXT NOT NULL, sig_fp TEXT, body_fp TEXT,
    file_sha TEXT NOT NULL DEFAULT '', fp_version INTEGER NOT NULL,
    PRIMARY KEY (worktree_id,rel_path,start_byte,end_byte,kind)
) STRICT, WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS cg_contract_sites (
    worktree_id TEXT NOT NULL, rel_path TEXT NOT NULL,
    start_byte INTEGER NOT NULL, end_byte INTEGER NOT NULL, line INTEGER NOT NULL,
    owner_symbol_id TEXT NOT NULL, contract_key TEXT NOT NULL, role TEXT NOT NULL,
    evidence_kind TEXT NOT NULL,
    PRIMARY KEY (worktree_id,rel_path,start_byte,end_byte,contract_key)
) STRICT;
CREATE TABLE IF NOT EXISTS cg_meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
) STRICT, WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS cg_files (
    worktree_id TEXT NOT NULL,
    rel_path TEXT NOT NULL,
    lang TEXT NOT NULL,
    content_sha TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    mtime_ns INTEGER NOT NULL DEFAULT 0,
    line_count INTEGER NOT NULL,
    deleted INTEGER NOT NULL DEFAULT 0,
    indexed_at_ms INTEGER NOT NULL,
    PRIMARY KEY (worktree_id, rel_path)
) STRICT, WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS cg_symbols (
    id TEXT PRIMARY KEY,
    worktree_id TEXT NOT NULL,
    rel_path TEXT NOT NULL,
    name TEXT NOT NULL,
    qualified_name TEXT NOT NULL,
    kind TEXT NOT NULL,
    signature TEXT NOT NULL,
    line_start INTEGER NOT NULL,
    line_end INTEGER NOT NULL,
    line_span INTEGER NOT NULL,
    param_count INTEGER NOT NULL DEFAULT 0,
    body_hash TEXT NOT NULL,
    visibility TEXT NOT NULL DEFAULT 'private',
    is_exported INTEGER NOT NULL DEFAULT 0
) STRICT;


CREATE TABLE IF NOT EXISTS cg_symbol_docs (
    symbol_id TEXT PRIMARY KEY REFERENCES cg_symbols(id) ON DELETE CASCADE,
    comment TEXT NOT NULL
) STRICT, WITHOUT ROWID;

CREATE VIRTUAL TABLE IF NOT EXISTS cg_symbols_fts USING fts5(
    name,
    qualified_name,
    rel_path,
    signature,
    content='cg_symbols', content_rowid='rowid',
    tokenize="unicode61 tokenchars '_-'"
);

CREATE VIRTUAL TABLE IF NOT EXISTS cg_symbols_fts_tokens USING fts5(
    name_tokens, path_tokens, content='', contentless_delete=1,
    tokenize="unicode61"
);

CREATE TABLE IF NOT EXISTS cg_edge_sites (
    edge_id INTEGER PRIMARY KEY REFERENCES cg_edges(id) ON DELETE CASCADE,
    lines TEXT NOT NULL
) STRICT;

CREATE TABLE IF NOT EXISTS cg_cochange (
    worktree_id TEXT NOT NULL,
    file_a TEXT NOT NULL,
    file_b TEXT NOT NULL,
    co_commits INTEGER NOT NULL,
    weight REAL NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    PRIMARY KEY (worktree_id,file_a,file_b)
) STRICT, WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS cg_pagerank (
    worktree_id TEXT NOT NULL,
    symbol_id TEXT NOT NULL,
    rank REAL NOT NULL,
    fan_in INTEGER NOT NULL DEFAULT 0,
    community_id INTEGER NOT NULL DEFAULT 0,
    computed_at_ms INTEGER NOT NULL,
    PRIMARY KEY (worktree_id, symbol_id)
) STRICT, WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS cg_edges (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    worktree_id TEXT NOT NULL,
    src_symbol_id TEXT NOT NULL,
    src_rel_path TEXT NOT NULL,
    dst_name TEXT NOT NULL,
    dst_qualifier TEXT NOT NULL DEFAULT '',
    dst_scope_rel TEXT NOT NULL DEFAULT '',
    dst_symbol_id TEXT,
    dst_rel_path TEXT,
    edge_kind TEXT NOT NULL,
    line INTEGER NOT NULL,
    confidence REAL NOT NULL DEFAULT 0.8
) STRICT;


CREATE TABLE IF NOT EXISTS cg_module_deps (
    worktree_id TEXT NOT NULL,
    src_module TEXT NOT NULL,
    dst_module TEXT NOT NULL,
    edge_count INTEGER NOT NULL,
    PRIMARY KEY (worktree_id, src_module, dst_module)
) STRICT, WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS cg_type_facts (
 symbol_id TEXT PRIMARY KEY, worktree_id TEXT NOT NULL, rel_path TEXT NOT NULL, target TEXT, factory INTEGER, has_receiver INTEGER NOT NULL DEFAULT 0
) STRICT, WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS cg_symbol_keys (
 symbol_id TEXT PRIMARY KEY, worktree_id TEXT NOT NULL, rel_path TEXT NOT NULL, stable_key TEXT NOT NULL
) STRICT, WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS cg_hook_summary (
 worktree_id TEXT PRIMARY KEY, total_files INTEGER NOT NULL, total_symbols INTEGER NOT NULL,
 total_edges INTEGER NOT NULL, cycle_count INTEGER NOT NULL, top_modules_json TEXT NOT NULL,
 hub_symbols_json TEXT NOT NULL, computed_at_ms INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS cg_arch_slice (
 worktree_id TEXT NOT NULL, module TEXT NOT NULL, file_count INTEGER NOT NULL,
 symbol_count INTEGER NOT NULL, incoming_deps INTEGER NOT NULL, outgoing_deps INTEGER NOT NULL,
 PRIMARY KEY(worktree_id,module)
) STRICT, WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS cg_memory_links (
    worktree_id TEXT NOT NULL,
    memory_id TEXT NOT NULL,
    symbol_id TEXT NOT NULL,
    rel_path TEXT NOT NULL,
    link_kind TEXT NOT NULL,
    PRIMARY KEY (worktree_id, memory_id, symbol_id)
) STRICT, WITHOUT ROWID;
"#;

// Reuse the canonical definitions for migration. Only static schema identifiers
// enter the generated SQL, never identifiers from a database being upgraded.
fn clustered_tables() -> impl Iterator<Item = (&'static str, &'static str)> {
    SCHEMA_SQL.split(';').filter_map(|ddl| {
        let ddl = ddl.trim().strip_prefix("CREATE TABLE IF NOT EXISTS ")?;
        let (name, body) = ddl.split_once(' ')?;
        body.ends_with("WITHOUT ROWID").then_some((name, body))
    })
}

fn cluster_table(conn: &Connection, table: &str, body: &str) -> rusqlite::Result<()> {
    let tmp = format!("_r5_mig_{table}");
    conn.execute_batch(&format!("CREATE TABLE {tmp} {body}"))?;
    // Older ALTER TABLE upgrades appended columns in a different order.
    let columns: String = conn.query_row(
        "SELECT group_concat(name, ',') FROM pragma_table_info(?1)",
        [&tmp],
        |r| r.get(0),
    )?;
    let (source, join) = if table == "cg_decl_facts" {
        // Preserve a legacy digest if the corresponding file is missing or differs.
        (
            columns.replace(
                "file_sha",
                "CASE WHEN file_sha=f.content_sha THEN '' ELSE file_sha END",
            ),
            " LEFT JOIN cg_files f USING(worktree_id,rel_path)",
        )
    } else {
        (columns.clone(), "")
    };
    conn.execute_batch(&format!(
        "INSERT INTO {tmp} ({columns}) SELECT {source} FROM {table}{join};
         DROP TABLE {table};
         ALTER TABLE {tmp} RENAME TO {table};"
    ))
}

pub(crate) fn has_pagerank_fan_in(conn: &Connection) -> T3Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('cg_pagerank') WHERE name='fan_in')",
        [],
        |r| r.get(0),
    )
    .map_err(sqlite_err)
}

pub(crate) fn sqlite_err(err: rusqlite::Error) -> T3Error {
    T3Error::Sqlite(err.to_string())
}

pub(crate) fn fts_layout(main: &str, tokens: &str) -> (bool, bool) {
    let normalize = |s: &str| {
        s.split_ascii_whitespace()
            .collect::<String>()
            .to_ascii_lowercase()
    };
    let tokens = normalize(tokens);
    (
        normalize(main).contains("content='cg_symbols'"),
        tokens.contains("content=''") && tokens.contains("contentless_delete=1"),
    )
}

fn backfill_tokens(conn: &Connection) -> rusqlite::Result<()> {
    use crate::store::split_identifier_tokens;
    let mut select = conn.prepare("SELECT rowid,name,qualified_name,rel_path FROM cg_symbols")?;
    let mut rows = select.query([])?;
    let mut insert = conn.prepare(
        "INSERT INTO cg_symbols_fts_tokens(rowid,name_tokens,path_tokens) VALUES(?1,?2,?3)",
    )?;
    while let Some(row) = rows.next()? {
        let (id, name, qualified, path): (i64, String, String, String) =
            (row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?);
        insert.execute(rusqlite::params![
            id,
            split_identifier_tokens(&format!("{name} {qualified}")),
            split_identifier_tokens(&path)
        ])?;
    }
    Ok(())
}

/// Opens or initializes `graph.sqlite` in read-write `DELETE` journal mode (writers are
/// already serialized by `_state/rustgraph.lock`, and `DELETE` mode lets offline readers
/// use real SQLite `SHARED` locks via `t3_strict_ro` with zero `-wal`/`-shm` sidecars and
/// without `immutable=1`) and applies schema DDL.
pub fn open_rw(db_path: &Path) -> T3Result<Connection> {
    open_writer(db_path, false)
}

/// The unpublished staging file needs no on-disk rollback journal. A failed
/// build discards the entire file. Publication still follows a normal commit.
pub(crate) fn open_staging(db_path: &Path) -> T3Result<Connection> {
    open_writer(db_path, true)
}
fn open_writer(db_path: &Path, staging: bool) -> T3Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(db_path, flags).map_err(sqlite_err)?;
    // Validate before even changing journal mode. SQLite integer casts accept
    // numeric prefixes, which could mistake a future format for a known one.
    let previous = if has_table(&conn, "cg_meta")? {
        let version = schema_version(&conn)?;
        if version > SCHEMA_VERSION {
            return Err(T3Error::Sqlite(format!(
                "unsupported rustgraph schema version {version}"
            )));
        }
        Some(version)
    } else {
        None
    };
    conn.execute_batch(
        "PRAGMA journal_mode = DELETE;
         PRAGMA synchronous = NORMAL;
         PRAGMA temp_store = MEMORY;
         PRAGMA cache_size = -64000;
         PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;",
    )
    .map_err(sqlite_err)?;
    if previous.is_none()
        && conn
            .query_row("PRAGMA page_count", [], |r| r.get::<_, i64>(0))
            .map_err(sqlite_err)?
            == 0
    {
        conn.execute_batch("PRAGMA auto_vacuum = INCREMENTAL;")
            .map_err(sqlite_err)?;
    }
    if staging && previous.is_none() {
        conn.execute_batch("PRAGMA journal_mode=MEMORY; BEGIN IMMEDIATE;")
            .map_err(sqlite_err)?;
        conn.execute_batch(SCHEMA_SQL).map_err(sqlite_err)?;
        conn.execute(
            "INSERT INTO cg_meta(key,value) VALUES('schema_version',?1)",
            [SCHEMA_VERSION.to_string()],
        )
        .map_err(sqlite_err)?;
        conn.execute_batch("COMMIT").map_err(sqlite_err)?;
        return Ok(conn);
    }
    let objects = conn
        .prepare(
            "SELECT name, COALESCE(sql, '') FROM sqlite_master WHERE type IN ('index','table')",
        )
        .and_then(|mut stmt| {
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<std::collections::HashMap<String, String>>>()
        })
        .map_err(sqlite_err)?;
    let has = |name: &str| objects.contains_key(name);
    let mut rebuild = Vec::new();
    let mut complete = true;
    for (table, body) in clustered_tables() {
        if let Some(sql) = objects.get(table) {
            if !sql
                .split_ascii_whitespace()
                .collect::<String>()
                .to_ascii_lowercase()
                .contains("withoutrowid")
            {
                rebuild.push((table, body));
            }
        } else {
            complete = false;
        }
    }
    let obsolete_kind = has("idx_cg_symbols_kind");
    let mut obsolete = Vec::new();
    let mut partial = true;
    for (name, predicate) in [
        ("idx_cg_symbols_body_hash", "wherebody_hash<>''"),
        ("idx_cg_edges_wt_target", "wheredst_rel_pathisnotnull"),
        ("idx_cg_edges_dst_id", "wheredst_symbol_idisnotnull"),
        ("idx_cg_edges_kind", "whereedge_kind<>'calls'"),
    ] {
        let Some(sql) = objects.get(name) else {
            partial = false;
            continue;
        };
        let normalized = sql
            .split_ascii_whitespace()
            .collect::<String>()
            .to_ascii_lowercase();
        if !normalized.ends_with(predicate) {
            obsolete.push(name);
            partial = false;
        }
    }
    let has_column = |table: &str, column: &str| {
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name=?2)",
            [table, column],
            |r| r.get::<_, bool>(0),
        )
        .map_err(sqlite_err)
    };

    let side_facts = has("cg_decl_facts") && has("cg_contract_sites");
    let tokens = has("cg_symbols_fts_tokens");
    let definition = |name: &str| objects.get(name).map_or("", String::as_str);
    let (external, contentless) = fts_layout(
        definition("cg_symbols_fts"),
        definition("cg_symbols_fts_tokens"),
    );
    let redundant_prefix = has("idx_cg_decl_facts_wt_file") || has("idx_cg_contract_sites_wt_file");
    let upgraded_fts = !external || !contentless;
    let keys = has("cg_symbol_keys");
    let summaries = has("cg_hook_summary") && has("cg_arch_slice");
    let indexes = partial
        && !obsolete_kind
        && has("idx_cg_files_rel")
        && has("idx_cg_edges_wt_dst_nn")
        && has("idx_cg_edges_unresolved_imports")
        && !has("idx_cg_edges_wt_dst");
    let columns = [
        ("cg_files", "mtime_ns", "INTEGER NOT NULL DEFAULT 0"),
        ("cg_edges", "dst_qualifier", "TEXT NOT NULL DEFAULT ''"),
        ("cg_edges", "dst_scope_rel", "TEXT NOT NULL DEFAULT ''"),
        ("cg_type_facts", "worktree_id", "TEXT NOT NULL DEFAULT ''"),
        ("cg_type_facts", "rel_path", "TEXT NOT NULL DEFAULT ''"),
        ("cg_pagerank", "fan_in", "INTEGER NOT NULL DEFAULT 0"),
    ];
    let mut missing = Vec::new();
    for (table, col, definition) in columns {
        if !has_column(table, col)? {
            missing.push((table, col, definition));
        }
    }
    let facts = !missing.iter().any(|m| m.0 == "cg_type_facts");
    let fan_in = !missing.iter().any(|m| m.0 == "cg_pagerank");
    let cochange = has("cg_cochange") && has("idx_cg_cochange_a") && has("idx_cg_cochange_b");
    let sites = has("cg_edge_sites") && has_column("cg_edge_sites", "edge_id")?;
    if cochange
        && sites
        && complete
        && rebuild.is_empty()
        && has("cg_symbol_docs")
        && has("cg_worktrees")
        && has("cg_wt_shares")
        && has("idx_cg_wt_shares_source")
        && !upgraded_fts
        && !redundant_prefix
        && missing.is_empty()
        && side_facts
        && tokens
        && keys
        && summaries
        && indexes
        && previous == Some(SCHEMA_VERSION)
    {
        return Ok(conn);
    }
    let tx = conn.unchecked_transaction().map_err(sqlite_err)?;
    if !external {
        tx.execute_batch("DROP TABLE IF EXISTS cg_symbols_fts")
            .map_err(sqlite_err)?;
    }
    if !contentless {
        tx.execute_batch("DROP TABLE IF EXISTS cg_symbols_fts_tokens")
            .map_err(sqlite_err)?;
    }
    if !sites && has("cg_edge_sites") {
        conn.execute_batch("DROP TABLE cg_edge_sites")
            .map_err(sqlite_err)?;
    }
    conn.execute_batch(SCHEMA_SQL).map_err(sqlite_err)?;
    if has("cg_type_facts") && !facts {
        conn.execute_batch("DELETE FROM cg_type_facts")
            .map_err(sqlite_err)?;
    }
    // Newly created tables already include every column. Upgrade older ones
    // before creating indexes that depend on the added columns.
    for (table, col, definition) in missing {
        if has(table) {
            conn.execute_batch(&format!(
                "ALTER TABLE {table} ADD COLUMN {col} {definition}"
            ))
            .map_err(sqlite_err)?;
        }
    }
    for &(table, body) in &rebuild {
        cluster_table(&tx, table, body).map_err(sqlite_err)?;
    }
    for name in &obsolete {
        conn.execute_batch(&format!("DROP INDEX IF EXISTS {name}"))
            .map_err(sqlite_err)?;
    }
    conn.execute_batch(SECONDARY_INDEXES_SQL)
        .map_err(sqlite_err)?;
    // An older writer can leave newer side tables intact but stale, even in
    // dormant overlays. Invalidate every scope before publishing the upgrade.
    if previous.is_some() && !has("cg_wt_shares") {
        // Revisit legacy private copies on each overlay's next sync. The
        // base resolver and all existing symbol identities remain valid.
        tx.execute(
            "DELETE FROM cg_meta WHERE key GLOB 'edge_resolver_version:*'",
            [],
        )
        .map_err(sqlite_err)?;
    }
    let upgraded = previous.is_some_and(|v| v < SCHEMA_VERSION);
    if upgraded || !external {
        tx.execute_batch("INSERT INTO cg_symbols_fts(cg_symbols_fts) VALUES('rebuild')")
            .map_err(sqlite_err)?;
    }
    if !upgraded && tokens && !contentless {
        backfill_tokens(&tx).map_err(sqlite_err)?;
    }
    if upgraded {
        conn.execute(
            "DELETE FROM cg_meta WHERE key='filter_version' OR key GLOB 'filter_version:*'",
            [],
        )
        .map_err(sqlite_err)?;
        // A legacy writer may reuse symbol rowids. Per-file deletion cannot
        // match stale FTS rows once their symbol IDs have changed.
        conn.execute_batch(
            "INSERT INTO cg_symbols_fts_tokens(cg_symbols_fts_tokens) VALUES('delete-all');
             DELETE FROM cg_pagerank;
             DELETE FROM cg_cochange;
             DELETE FROM cg_meta WHERE key GLOB 'cochange_*';
             DELETE FROM cg_decl_facts; DELETE FROM cg_contract_sites;
             DELETE FROM cg_symbol_keys; DELETE FROM cg_type_facts;
             DELETE FROM cg_hook_summary;
             DELETE FROM cg_arch_slice;
             DELETE FROM cg_meta WHERE key IN ('base_file_counts', 'base_edge_count', 'edge_resolver_version')
                OR key GLOB 'edge_resolver_version:*';",
        )
        .map_err(sqlite_err)?;
    }
    if !summaries || !keys || !fan_in || !tokens {
        conn.execute_batch("DELETE FROM cg_hook_summary; DELETE FROM cg_arch_slice;")
            .map_err(sqlite_err)?;
    }
    if upgraded || !side_facts || !facts || !tokens || !keys || !sites {
        conn.execute(
            "DELETE FROM cg_meta WHERE key='extractor_version' OR key GLOB 'extractor_version:*' OR key='extractor_rev' OR key GLOB 'extractor_rev:*'",
            [],
        )
        .map_err(sqlite_err)?;
    }
    if upgraded || !fan_in {
        conn.execute(
            "DELETE FROM cg_meta WHERE key='pagerank_version' OR key GLOB 'pagerank_version:*' OR key GLOB 'pagerank_graph_hash*'",
            [],
        )
        .map_err(sqlite_err)?;
    }
    conn.execute(
        "INSERT OR REPLACE INTO cg_meta (key, value) VALUES ('schema_version', ?1)",
        [SCHEMA_VERSION.to_string()],
    )
    .map_err(sqlite_err)?;
    tx.commit().map_err(sqlite_err)?;
    if !rebuild.is_empty()
        || obsolete_kind
        || !obsolete.is_empty()
        || upgraded_fts
        || redundant_prefix
    {
        reclaim_freelist(&conn, 64)?;
    }
    Ok(conn)
}

pub(crate) fn reclaim_freelist(conn: &Connection, min_legacy_freelist: i64) -> T3Result<bool> {
    reclaim(conn, 1, min_legacy_freelist)
}

// A full VACUUM may renumber implicit rowids. Once it has committed,
// failure to republish the corresponding FTS docids is a hard error.
fn rebuild_after_vacuum(conn: &Connection) -> rusqlite::Result<()> {
    let mode: String = conn.query_row("PRAGMA journal_mode = DELETE", [], |r| r.get(0))?;
    if !mode.eq_ignore_ascii_case("delete") {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    let definition = |name: &str| {
        tx.query_row(
            "SELECT sql FROM sqlite_master WHERE type='table' AND name=?1",
            [name],
            |r| r.get::<_, String>(0),
        )
        .optional()
    };
    let (external, contentless) = fts_layout(
        &definition("cg_symbols_fts")?.unwrap_or_default(),
        &definition("cg_symbols_fts_tokens")?.unwrap_or_default(),
    );
    if external {
        tx.execute_batch("INSERT INTO cg_symbols_fts(cg_symbols_fts) VALUES('rebuild')")?;
    }
    if contentless
        && tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM cg_symbols_fts_tokens)",
            [],
            |r| r.get::<_, bool>(0),
        )?
    {
        tx.execute_batch(
            "INSERT INTO cg_symbols_fts_tokens(cg_symbols_fts_tokens) VALUES('delete-all')",
        )?;
        backfill_tokens(&tx)?;
    }
    tx.commit()
}

// Only contention is recoverable here. The graph transaction is already durable.
fn reclaim(conn: &Connection, minimum: i64, legacy: i64) -> T3Result<bool> {
    let free = || conn.query_row("PRAGMA freelist_count", [], |r| r.get::<_, i64>(0));
    let mut pages = free().map_err(sqlite_err)?;
    if pages < minimum {
        return Ok(false);
    }
    let mode = conn
        .query_row("PRAGMA auto_vacuum", [], |r| r.get::<_, i64>(0))
        .map_err(sqlite_err)?;
    let mut run = || -> rusqlite::Result<bool> {
        match mode {
            2 => {
                let initial = pages;
                for _ in 0..8 {
                    // SQLite yields a row per reclaimed page. Stepping only once
                    // (execute_batch) would reclaim just one page per batch.
                    let mut stmt = conn.prepare("PRAGMA incremental_vacuum(4096)")?;
                    let mut rows = stmt.query([])?;
                    while rows.next()?.is_some() {}
                    let remaining = free()?;
                    if remaining == 0 {
                        return Ok(true);
                    }
                    if remaining >= pages {
                        break;
                    }
                    pages = remaining;
                }
                Ok(pages < initial)
            }
            0 if pages >= legacy => {
                conn.execute_batch("PRAGMA auto_vacuum = INCREMENTAL; VACUUM;")?;
                Ok(true)
            }
            _ => Ok(false),
        }
    };
    match run() {
        Ok(true) if mode == 0 => {
            rebuild_after_vacuum(conn).map_err(sqlite_err)?;
            // Rebuilding the FTS segments may free more pages after the
            // full vacuum. The database now supports incremental reclamation.
            if free().map_err(sqlite_err)? > 0 {
                let mut stmt = conn
                    .prepare("PRAGMA incremental_vacuum")
                    .map_err(sqlite_err)?;
                let mut rows = stmt.query([]).map_err(sqlite_err)?;
                while rows.next().map_err(sqlite_err)?.is_some() {}
            }
            Ok(true)
        }
        Err(e)
            if matches!(
                e.sqlite_error_code(),
                Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
            ) =>
        {
            Ok(false)
        }
        result => result.map_err(sqlite_err),
    }
}

pub(crate) fn edge_columns(conn: &Connection) -> T3Result<Vec<String>> {
    conn.prepare("PRAGMA table_info(cg_edges)")
        .and_then(|mut stmt| stmt.query_map([], |r| r.get(1))?.collect())
        .map_err(sqlite_err)
}

fn sidecar_path(db_path: &Path, suffix: &str) -> std::path::PathBuf {
    let mut os = db_path.as_os_str().to_os_string();
    os.push(suffix);
    std::path::PathBuf::from(os)
}

fn inspect_sidecar(path: &Path, label: &str) -> T3Result<Option<std::fs::Metadata>> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                return Err(T3Error::Sqlite(format!(
                    "refusing read-only open with unsafe {label} sidecar: {}",
                    path.display()
                )));
            }
            Ok(Some(meta))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(T3Error::Io(err)),
    }
}

fn verify_sidecars(db_path: &Path) -> T3Result<()> {
    let wal = inspect_sidecar(&sidecar_path(db_path, "-wal"), "-wal")?;
    let shm = inspect_sidecar(&sidecar_path(db_path, "-shm"), "-shm")?;
    inspect_sidecar(&sidecar_path(db_path, "-journal"), "-journal")?;
    if wal.is_some_and(|m| m.len() > 0) && shm.is_none() {
        return Err(T3Error::Sqlite(format!(
            "refusing read-only open with non-empty -wal and missing -shm sidecar: {}",
            db_path.display()
        )));
    }
    Ok(())
}

/// Opens an existing `graph.sqlite` strictly read-only via `t3_strict_ro` with zero
/// writes, zero DDL, zero sidecar creation, and full SQLite `SHARED` locking (never
/// `immutable=1`, so concurrent writer commits remain ACID-consistent).
pub fn open_readonly_offline(db_path: &Path) -> T3Result<Connection> {
    let conn = open_readonly_offline_raw(db_path)?;
    let _schema_version: i64 = conn
        .query_row("PRAGMA schema_version;", [], |r| r.get(0))
        .map_err(sqlite_err)?;
    Ok(conn)
}

pub(crate) fn open_readonly_offline_raw(db_path: &Path) -> T3Result<Connection> {
    use std::io::{ErrorKind, Read};
    // Reject unsafe paths before inspecting any sibling of the database.
    let file = match t3_core::open_regular_file_nofollow_fast(db_path) {
        Ok(file) => Some(file),
        // Preserve SQLite's error variant for a missing database.
        Err(T3Error::Io(e)) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    verify_sidecars(db_path)?;
    // A cleanly closed WAL database can have no sidecars at all.
    let valid_header = if let Some(mut file) = file.as_ref() {
        let mut header = [0; 20];
        let mut n = 0;
        while n < header.len() {
            match file.read(&mut header[n..]) {
                Ok(0) => break,
                Ok(count) => n += count,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.into()),
            }
        }
        let sqlite = n == header.len() && header.starts_with(b"SQLite format 3\0");
        if sqlite && header[18..20].contains(&2) {
            return Err(T3Error::Sqlite(
                "WAL database refused: read-only access requires DELETE journal mode".into(),
            ));
        }
        sqlite
    } else {
        false
    };
    let before = file.as_ref().map(std::fs::File::metadata).transpose()?;
    ensure_strict_ro_vfs_registered()?;
    let uri = encode_sqlite_uri_with_query(db_path, "mode=ro&readonly_shm=1");
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
        | OpenFlags::SQLITE_OPEN_URI
        | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn =
        Connection::open_with_flags_and_vfs(&uri, flags, STRICT_RO_VFS_NAME).map_err(sqlite_err)?;
    let before = before.ok_or_else(|| T3Error::Sqlite("database appeared during open".into()))?;
    let after = std::fs::symlink_metadata(db_path)?;
    #[cfg(unix)]
    let unchanged = {
        use std::os::unix::fs::MetadataExt;
        (before.dev(), before.ino()) == (after.dev(), after.ino())
    };
    #[cfg(not(unix))]
    let unchanged = before.created().ok() == after.created().ok()
        && before.len() == after.len()
        && before.modified().ok() == after.modified().ok();
    if !after.is_file() || !unchanged {
        return Err(T3Error::Sqlite("database replaced during open".into()));
    }
    verify_sidecars(db_path)?;
    drop(file);
    conn.execute_batch(
        "PRAGMA query_only = ON;
         PRAGMA temp_store = MEMORY;
         PRAGMA cache_size = -64000;",
    )
    .map_err(sqlite_err)?;
    conn.busy_timeout(std::time::Duration::from_millis(500))
        .map_err(sqlite_err)?;
    if !valid_header {
        let _: i64 = conn
            .query_row("PRAGMA schema_version;", [], |r| r.get(0))
            .map_err(sqlite_err)?;
    }
    Ok(conn)
}

pub(crate) fn has_table(conn: &Connection, name: &str) -> T3Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
        [name],
        |r| r.get(0),
    )
    .map_err(sqlite_err)
}

pub(crate) fn schema_version_opt(marker: rusqlite::types::ValueRef<'_>) -> Option<u32> {
    // SQLite TEXT may contain invalid UTF-8. Readers must treat it like
    // any other unusable marker without accepting numeric prefixes.
    marker.as_str().ok()?.parse::<u32>().ok().filter(|v| *v > 0)
}

pub(crate) fn schema_version(conn: &Connection) -> T3Result<u32> {
    let marker = conn
        .query_row(
            "SELECT value FROM cg_meta WHERE key='schema_version'",
            [],
            |r| Ok(schema_version_opt(r.get_ref(0)?)),
        )
        .optional()
        .map_err(sqlite_err)?;
    match marker {
        None => Ok(1),
        Some(Some(version)) => Ok(version),
        Some(None) => Err(T3Error::Sqlite("invalid rustgraph schema version".into())),
    }
}
