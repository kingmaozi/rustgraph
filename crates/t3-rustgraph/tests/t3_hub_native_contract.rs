//! Native T3 Hub ABI contract lock for the standalone RustGraph baseline.
//!
//! This integration test pins every public API signature and every
//! `camelCase` JSON field that `t3-cli`, `t3-daemon`, `t3-mcp` (transitively
//! via daemon/cli), and `t3-companion` rely on. Any breaking signature or
//! field rename must fail here before it can break T3 Hub native loading.
//! Backward-compatible additions are allowed; removals/renames are not.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use t3_core::{T3Error, T3Result, VerifiedProjectIdentity};
use t3_rustgraph::query::extract_prompt_code_tokens;
use t3_rustgraph::{
    BloatReport, CRATE_VERSION, CodeGraph, CodeGraphStatus, EdgeHit, EdgeKind, ImpactReport,
    LOCK_FILE_NAME, Language, ModuleCycle, ProjectSkeleton, RustGraph, RustGraphStatus, SymbolHit,
    SymbolKind, SyncReport, codegraph_dir_for, has_readable_graph, legacy_codegraph_dir_for,
    rustgraph_dir_for,
};

struct TempWorkspace {
    base: PathBuf,
    root: PathBuf,
    hub: PathBuf,
}

impl TempWorkspace {
    fn new(label: &str) -> T3Result<Self> {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let base = std::env::temp_dir().join(format!(
            "rustgraph-contract-{label}-{}-{id}-{nanos}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("repo");
        let hub = base.join("hub");
        fs::create_dir_all(&root)?;
        fs::create_dir_all(&hub)?;
        Ok(Self { base, root, hub })
    }

    fn write(&self, rel: &str, content: &str) -> T3Result<()> {
        let full = self.root.join(rel);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(full, content)?;
        Ok(())
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn to_json<T: Serialize>(value: &T) -> T3Result<serde_json::Value> {
    serde_json::to_value(value).map_err(|err| T3Error::Other(err.to_string()))
}

fn assert_camel_keys(
    value: &serde_json::Value,
    required: &[&str],
    forbidden: &[&str],
) -> T3Result<()> {
    let obj = value
        .as_object()
        .ok_or_else(|| T3Error::Other(format!("expected JSON object, got {value}")))?;
    for key in required {
        assert!(
            obj.contains_key(*key),
            "missing camelCase field {key} in {obj:?}"
        );
    }
    for key in forbidden {
        assert!(
            !obj.contains_key(*key),
            "snake_case field {key} must not appear in {obj:?}"
        );
    }
    Ok(())
}

type OpenOrSyncFn = fn(&Path, &VerifiedProjectIdentity) -> T3Result<(CodeGraph, SyncReport)>;
type OpenReadonlyFn = fn(&Path, &VerifiedProjectIdentity) -> T3Result<Option<CodeGraph>>;
type SearchFn = fn(&CodeGraph, &str, Option<&str>, Option<&str>, usize) -> T3Result<Vec<SymbolHit>>;
type TraverseFn = fn(&CodeGraph, &str, u32, usize) -> T3Result<Vec<EdgeHit>>;
type ImpactFn = fn(&CodeGraph, &str, u32) -> T3Result<ImpactReport>;
type SkeletonFn = fn(&CodeGraph, usize, usize) -> T3Result<ProjectSkeleton>;

/// Compile-time signature lock: reassigning to these exact fn-pointer types
/// fails compilation if any consumer-facing signature drifts.
#[test]
fn public_api_signatures_are_locked() {
    let _: fn(&Path, &VerifiedProjectIdentity) -> bool = has_readable_graph;
    let _: OpenOrSyncFn = RustGraph::open_or_sync;
    let _: OpenReadonlyFn = RustGraph::open_readonly_offline;
    let _: fn(&RustGraph) -> T3Result<RustGraphStatus> = RustGraph::status;
    let _: fn(&Path, &VerifiedProjectIdentity) -> PathBuf = rustgraph_dir_for;
    let _: fn(&Path, &VerifiedProjectIdentity) -> PathBuf = legacy_codegraph_dir_for;
    const _: &str = LOCK_FILE_NAME;
    assert_eq!(LOCK_FILE_NAME, "rustgraph.lock");
    let _open_or_sync: OpenOrSyncFn = CodeGraph::open_or_sync;
    let _open_readonly_offline: OpenReadonlyFn = CodeGraph::open_readonly_offline;
    let _dir_for: fn(&Path, &VerifiedProjectIdentity) -> PathBuf = codegraph_dir_for;
    let _search: SearchFn = CodeGraph::search;
    let _callers: TraverseFn = CodeGraph::callers;
    let _callees: TraverseFn = CodeGraph::callees;
    let _impact: ImpactFn = CodeGraph::impact;
    let _detect_cycles: fn(&CodeGraph) -> T3Result<Vec<ModuleCycle>> = CodeGraph::detect_cycles;
    let _bloat_signals: fn(&CodeGraph) -> T3Result<BloatReport> = CodeGraph::bloat_signals;
    let _project_skeleton: SkeletonFn = CodeGraph::project_skeleton;
    let _status: fn(&CodeGraph) -> T3Result<CodeGraphStatus> = CodeGraph::status;
    let _extract_tokens: fn(&str) -> Vec<String> = extract_prompt_code_tokens;
    let _lang_as_str: fn(Language) -> &'static str = Language::as_str;
    let _lang_parse: fn(&str) -> Option<Language> = Language::parse;
    let _lang_from_ext: fn(&str) -> Option<Language> = Language::from_extension;
    let _kind_as_str: fn(SymbolKind) -> &'static str = SymbolKind::as_str;
    let _edge_as_str: fn(EdgeKind) -> &'static str = EdgeKind::as_str;
    let _is_read_only: fn(&CodeGraph) -> bool = CodeGraph::is_read_only;
    let _is_stale: fn(&CodeGraph) -> bool = CodeGraph::is_stale;
    let _db_path: fn(&CodeGraph) -> &Path = CodeGraph::db_path;

    assert_eq!(CRATE_VERSION, "0.1.0");
    assert_eq!(Language::Rust.as_str(), "rust");
    assert_eq!(Language::TypeScript.as_str(), "typescript");
    assert_eq!(Language::Tsx.as_str(), "tsx");
    assert_eq!(Language::JavaScript.as_str(), "javascript");
    assert_eq!(Language::Python.as_str(), "python");
    assert_eq!(Language::Go.as_str(), "go");
    assert_eq!(Language::Sql.as_str(), "sql");
    assert_eq!(Language::parse(" rs "), Some(Language::Rust));
    assert_eq!(Language::parse("TS"), Some(Language::TypeScript));
    assert_eq!(Language::from_extension("tsx"), Some(Language::Tsx));
    assert_eq!(Language::from_extension("py"), Some(Language::Python));
    assert_eq!(Language::from_extension("unknown"), None);
    assert_eq!(SymbolKind::Function.as_str(), "function");
    assert_eq!(SymbolKind::TypeAlias.as_str(), "type_alias");
    assert_eq!(SymbolKind::Table.as_str(), "table");
    assert_eq!(EdgeKind::Calls.as_str(), "calls");
    assert_eq!(EdgeKind::TypeRef.as_str(), "type_ref");
    assert_eq!(EdgeKind::SqlTable.as_str(), "sql_table");
    assert_eq!(EdgeKind::RpcDispatch.as_str(), "rpc_dispatch");

    let tokens =
        extract_prompt_code_tokens("please check verify_balance in engine.rs and BillingEngine");
    assert!(tokens.contains(&"verify_balance".to_owned()), "{tokens:?}");
    assert!(tokens.contains(&"BillingEngine".to_owned()), "{tokens:?}");
}

#[test]
fn dto_json_fields_stay_camel_case() -> T3Result<()> {
    let hit = SymbolHit {
        id: "sym-1".to_owned(),
        rel_path: "src/engine.rs".to_owned(),
        lang: "rust".to_owned(),
        name: "verify_balance".to_owned(),
        qualified_name: "verify_balance".to_owned(),
        kind: "function".to_owned(),
        signature: "pub fn verify_balance(amount: u64) -> bool".to_owned(),
        line_start: 3,
        line_end: 7,
        line_span: 5,
        param_count: 1,
        visibility: "pub".to_owned(),
        is_exported: true,
        caller_count: 2,
        callee_count: 1,
        score: Some(100.0),
    };
    assert_camel_keys(
        &to_json(&hit)?,
        &[
            "id",
            "relPath",
            "lang",
            "name",
            "qualifiedName",
            "kind",
            "signature",
            "lineStart",
            "lineEnd",
            "lineSpan",
            "paramCount",
            "visibility",
            "isExported",
            "callerCount",
            "calleeCount",
            "score",
        ],
        &["rel_path", "qualified_name", "line_start", "caller_count"],
    )?;

    let edge = EdgeHit {
        depth: 1,
        edge_kind: "calls".to_owned(),
        src_symbol_id: "sym-2".to_owned(),
        src_name: "handle_checkout".to_owned(),
        src_rel_path: "src/handler.rs".to_owned(),
        dst_name: "verify_balance".to_owned(),
        dst_symbol_id: Some("sym-1".to_owned()),
        dst_rel_path: Some("src/engine.rs".to_owned()),
        line: 5,
        confidence: 0.9,
    };
    assert_camel_keys(
        &to_json(&edge)?,
        &[
            "depth",
            "edgeKind",
            "srcSymbolId",
            "srcName",
            "srcRelPath",
            "dstName",
            "dstSymbolId",
            "dstRelPath",
            "line",
            "confidence",
        ],
        &["edge_kind", "src_rel_path", "dst_name"],
    )?;

    let impact = ImpactReport {
        target: "verify_balance".to_owned(),
        max_depth: 2,
        risk_level: "low".to_owned(),
        matched_symbols: vec![hit],
        affected_symbols: vec![edge],
        affected_files: vec!["src/handler.rs".to_owned()],
        affected_modules: vec!["src".to_owned()],
    };
    assert_camel_keys(
        &to_json(&impact)?,
        &[
            "target",
            "maxDepth",
            "riskLevel",
            "matchedSymbols",
            "affectedSymbols",
            "affectedFiles",
            "affectedModules",
        ],
        &["risk_level", "affected_files", "max_depth"],
    )?;

    let mut languages = BTreeMap::new();
    languages.insert("rust".to_owned(), 1_u32);
    let status = CodeGraphStatus {
        ok: true,
        available: true,
        stale: false,
        schema_version: 1,
        db_path: "/tmp/graph.sqlite".to_owned(),
        canonical_slug: "repo".to_owned(),
        is_linked_worktree: false,
        worktree_id: String::new(),
        indexed_head: String::new(),
        file_count: 2,
        symbol_count: 3,
        edge_count: 4,
        module_count: 1,
        cycle_count: 0,
        languages,
    };
    assert_camel_keys(
        &to_json(&status)?,
        &[
            "ok",
            "available",
            "stale",
            "schemaVersion",
            "dbPath",
            "canonicalSlug",
            "isLinkedWorktree",
            "worktreeId",
            "indexedHead",
            "fileCount",
            "symbolCount",
            "edgeCount",
            "moduleCount",
            "cycleCount",
            "languages",
        ],
        &["canonical_slug", "file_count", "symbol_count", "edge_count"],
    )?;

    let skeleton = ProjectSkeleton {
        total_files: 2,
        total_symbols: 3,
        total_edges: 4,
        cycle_count: 0,
        top_modules: vec![t3_rustgraph::ModuleSummary {
            module: "src".to_owned(),
            file_count: 2,
            symbol_count: 3,
            incoming_deps: 1,
            outgoing_deps: 0,
        }],
        hub_symbols: vec!["verify_balance".to_owned()],
    };
    let skeleton_json = to_json(&skeleton)?;
    assert_camel_keys(
        &skeleton_json,
        &[
            "totalFiles",
            "totalSymbols",
            "totalEdges",
            "cycleCount",
            "topModules",
            "hubSymbols",
        ],
        &["total_files", "hub_symbols", "top_modules"],
    )?;
    let top0 = skeleton_json
        .get("topModules")
        .and_then(|v| v.get(0))
        .ok_or_else(|| T3Error::Other("topModules[0] missing".to_owned()))?;
    assert_camel_keys(
        top0,
        &[
            "module",
            "fileCount",
            "symbolCount",
            "incomingDeps",
            "outgoingDeps",
        ],
        &["file_count", "symbol_count"],
    )?;

    let report = SyncReport {
        skipped_lock_busy: false,
        is_worktree_overlay: false,
        indexed_files: 2,
        deleted_files: 0,
        unchanged_files: 0,
        elapsed_ms: 3,
    };
    assert_camel_keys(
        &to_json(&report)?,
        &[
            "skippedLockBusy",
            "isWorktreeOverlay",
            "indexedFiles",
            "deletedFiles",
            "unchangedFiles",
            "elapsedMs",
        ],
        &["indexed_files", "skipped_lock_busy"],
    )?;

    let bloat = BloatReport::default();
    assert_camel_keys(
        &to_json(&bloat)?,
        &[
            "oversizedFiles",
            "oversizedFunctions",
            "highParamFunctions",
            "duplicateWheels",
            "moduleCycles",
        ],
        &["oversized_files", "duplicate_wheels"],
    )?;

    // Enum wire values stay snake_case. Note: serde rename_all="snake_case"
    // turns Language::TypeScript into "type_script" (distinct from the
    // as_str() storage value "typescript" locked in the signature test).
    assert_eq!(
        serde_json::to_string(&Language::Rust).map_err(|err| T3Error::Other(err.to_string()))?,
        "\"rust\""
    );
    assert_eq!(
        serde_json::to_string(&Language::TypeScript)
            .map_err(|err| T3Error::Other(err.to_string()))?,
        "\"type_script\""
    );
    assert_eq!(
        serde_json::to_string(&SymbolKind::TypeAlias)
            .map_err(|err| T3Error::Other(err.to_string()))?,
        "\"type_alias\""
    );
    assert_eq!(
        serde_json::to_string(&EdgeKind::TypeRef).map_err(|err| T3Error::Other(err.to_string()))?,
        "\"type_ref\""
    );
    Ok(())
}

#[test]
fn open_or_sync_then_readonly_offline_zero_write_and_queries() -> T3Result<()> {
    let ws = TempWorkspace::new("native-contract")?;
    ws.write(
        "src/core/engine.rs",
        "pub struct BillingEngine;\n\npub fn verify_balance(amount: u64) -> bool {\n    amount > 0\n}\n",
    )?;
    ws.write(
        "src/api/handler.rs",
        "use crate::core::engine::verify_balance;\n\npub fn handle_checkout(amount: u64) -> bool {\n    verify_balance(amount)\n}\n",
    )?;
    ws.write(
        "src/web/client.ts",
        "export function validateCheckout(amount: number): boolean {\n    return amount > 0;\n}\n\nexport class CheckoutPanel {\n    submitOrder(amount: number): boolean {\n        return validateCheckout(amount);\n    }\n}\n",
    )?;

    let identity = VerifiedProjectIdentity::bind(&ws.root)?;
    let expected_dir = codegraph_dir_for(&ws.hub, &identity);
    let expected_db = expected_dir.join("graph.sqlite");
    // Path contract: <hub_dir>/rustgraph/<canonical_slug>-<scope_hash12>/graph.sqlite
    assert_eq!(
        expected_dir.parent().map(Path::to_path_buf),
        Some(ws.hub.join("rustgraph"))
    );
    let dir_name = expected_dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| T3Error::Other("codegraph dir has no file name".to_owned()))?;
    let hash12: String = identity.scope_hash().chars().take(12).collect();
    assert!(
        dir_name.ends_with(&format!("-{hash12}")),
        "dir {dir_name} must end with -{hash12}"
    );
    assert!(
        dir_name.starts_with(&format!("{}-", identity.canonical_slug())),
        "dir {dir_name} must start with slug {}-",
        identity.canonical_slug()
    );

    let (graph, report) = CodeGraph::open_or_sync(&ws.hub, &identity)?;
    assert!(!report.skipped_lock_busy);
    assert_eq!(expected_dir, rustgraph_dir_for(&ws.hub, &identity));
    assert_eq!(
        legacy_codegraph_dir_for(&ws.hub, &identity),
        ws.hub.join("codegraph").join(&dir_name)
    );
    assert!(!ws.hub.join("codegraph").exists());
    assert!(expected_dir.join("_state/rustgraph.lock").is_file());
    assert!(!expected_dir.join("_state/codegraph.lock").exists());
    assert_eq!(report.indexed_files, 3);
    assert_eq!(graph.db_path(), expected_db.as_path());
    assert!(!graph.is_read_only());
    assert!(!graph.is_stale());
    let db_path = graph.db_path().to_path_buf();
    drop(graph);

    // DELETE journal: no -wal / -shm / -journal sidecars after writer close.
    for suffix in ["-wal", "-shm", "-journal"] {
        let sidecar = PathBuf::from(format!("{}{suffix}", db_path.display()));
        assert!(
            !sidecar.exists(),
            "unexpected sidecar after close: {sidecar:?}"
        );
    }
    assert!(db_path.is_file());

    let before_meta = fs::metadata(&db_path)?;
    let before_mtime = before_meta.modified()?;
    let before_len = before_meta.len();

    let ro = CodeGraph::open_readonly_offline(&ws.hub, &identity)?
        .ok_or_else(|| T3Error::Other("expected readonly graph".to_owned()))?;
    assert!(ro.is_read_only());
    assert!(!ro.is_stale());
    assert_eq!(ro.db_path(), db_path.as_path());

    let status = ro.status()?;
    assert!(status.ok && status.available && !status.stale);
    assert_eq!(status.file_count, 3);
    assert_eq!(status.canonical_slug, identity.canonical_slug());
    assert_eq!(status.db_path, db_path.to_string_lossy());
    assert!(status.symbol_count > 0);
    assert_eq!(status.languages.get(Language::Rust.as_str()), Some(&2));
    assert_eq!(
        status.languages.get(Language::TypeScript.as_str()),
        Some(&1)
    );
    assert_camel_keys(
        &to_json(&status)?,
        &[
            "canonicalSlug",
            "fileCount",
            "symbolCount",
            "edgeCount",
            "schemaVersion",
            "dbPath",
        ],
        &["canonical_slug", "file_count"],
    )?;

    let skeleton = ro.project_skeleton(6, 5)?;
    assert_eq!(skeleton.total_files, 3);
    assert!(skeleton.total_symbols > 0);
    assert_camel_keys(
        &to_json(&skeleton)?,
        &[
            "totalFiles",
            "totalSymbols",
            "totalEdges",
            "topModules",
            "hubSymbols",
        ],
        &["total_files", "hub_symbols"],
    )?;

    let hits = ro.search("verify_balance", Some("rust"), None, 5)?;
    assert!(!hits.is_empty());
    assert_eq!(hits[0].name, "verify_balance");
    assert_camel_keys(
        &to_json(&hits[0])?,
        &[
            "relPath",
            "lineStart",
            "callerCount",
            "calleeCount",
            "qualifiedName",
        ],
        &["rel_path", "line_start", "caller_count"],
    )?;

    let ts_hits = ro.search("validateCheckout", Some("typescript"), None, 5)?;
    assert!(
        ts_hits.iter().any(|h| h.name == "validateCheckout"),
        "typescript symbol must be indexed: {ts_hits:?}"
    );

    let callers = ro.callers("verify_balance", 2, 20)?;
    assert!(
        callers
            .iter()
            .any(|e| e.src_name.contains("handle_checkout")),
        "expected handle_checkout caller: {callers:?}"
    );
    let callees = ro.callees("handle_checkout", 1, 20)?;
    assert!(
        callees.iter().any(|e| e.dst_name == "verify_balance"),
        "expected verify_balance callee: {callees:?}"
    );

    let impact = ro.impact("verify_balance", 2)?;
    assert!(
        impact
            .affected_files
            .contains(&"src/api/handler.rs".to_owned()),
        "impact must name handler file: {impact:?}"
    );
    assert_camel_keys(
        &to_json(&impact)?,
        &[
            "riskLevel",
            "affectedFiles",
            "affectedModules",
            "matchedSymbols",
            "maxDepth",
        ],
        &["risk_level", "affected_files"],
    )?;

    let cycles = ro.detect_cycles()?;
    assert!(
        cycles.is_empty(),
        "acyclic fixture must have no cycles: {cycles:?}"
    );
    let bloat = ro.bloat_signals()?;
    assert!(bloat.oversized_files.is_empty());
    assert!(bloat.duplicate_wheels.is_empty());

    // Journal mode on a fresh strict-ro connection must report DELETE.
    let raw_ro = t3_rustgraph::schema::open_readonly_offline(&db_path)?;
    let journal_mode: String = raw_ro
        .query_row("PRAGMA journal_mode;", [], |r| r.get(0))
        .map_err(|err| T3Error::Sqlite(err.to_string()))?;
    assert_eq!(journal_mode.to_ascii_lowercase(), "delete");
    drop(raw_ro);
    drop(ro);

    // Zero-write proof: same size/mtime, still no sidecars after readonly use.
    let after_meta = fs::metadata(&db_path)?;
    assert_eq!(
        after_meta.len(),
        before_len,
        "readonly offline must not change db size"
    );
    assert_eq!(
        after_meta.modified()?,
        before_mtime,
        "readonly offline must not change db mtime"
    );
    for suffix in ["-wal", "-shm", "-journal"] {
        let sidecar = PathBuf::from(format!("{}{suffix}", db_path.display()));
        assert!(
            !sidecar.exists(),
            "readonly offline created sidecar: {sidecar:?}"
        );
    }
    Ok(())
}

#[test]
fn readonly_offline_before_first_index_is_none_and_creates_nothing() -> T3Result<()> {
    let ws = TempWorkspace::new("ro-none")?;
    ws.write("src/lib.rs", "pub fn boot_system() -> bool { true }\n")?;
    let identity = VerifiedProjectIdentity::bind(&ws.root)?;
    assert!(CodeGraph::open_readonly_offline(&ws.hub, &identity)?.is_none());
    assert!(!codegraph_dir_for(&ws.hub, &identity).exists());
    Ok(())
}

#[test]
fn batch2_legacy_offline() -> T3Result<()> {
    for version in [1, 2] {
        let ws = TempWorkspace::new("legacy")?;
        ws.write("lib.rs", "fn caller(){target()} fn target(){}")?;
        let id = VerifiedProjectIdentity::bind(&ws.root)?;
        let (graph, _) = CodeGraph::open_or_sync(&ws.hub, &id)?;
        let path = graph.db_path().to_owned();
        drop(graph);
        let db = rusqlite::Connection::open(&path).map_err(|e| T3Error::Other(e.to_string()))?;
        db.execute_batch(&format!("DROP TABLE IF EXISTS cg_symbols_fts_tokens; DROP TABLE IF EXISTS cg_pagerank; UPDATE cg_meta SET value='{version}' WHERE key='schema_version'")).map_err(|e|T3Error::Other(e.to_string()))?;
        if version == 1 {
            db.execute_batch("ALTER TABLE cg_edges DROP COLUMN dst_qualifier; ALTER TABLE cg_edges DROP COLUMN dst_scope_rel").map_err(|e|T3Error::Other(e.to_string()))?;
        }
        drop(db);
        let bytes = fs::read(&path)?;
        let time = fs::metadata(&path)?.modified()?;
        let ro = CodeGraph::open_readonly_offline(&ws.hub, &id)?
            .ok_or_else(|| T3Error::Other("missing legacy database".into()))?;
        assert_eq!(ro.search("target", None, None, 1)?.len(), 1);
        assert!(ro.project_skeleton(3, 3)?.hub_symbols[0].contains("target"));
        assert_eq!(ro.status()?.schema_version, version);
        drop(ro);
        assert_eq!(time, fs::metadata(&path)?.modified()?);
        assert_eq!(bytes, fs::read(&path)?);
        for ext in ["sqlite-wal", "sqlite-shm", "sqlite-journal"] {
            assert!(!path.with_extension(ext).exists());
        }
    }
    Ok(())
}

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn legacy_fixture(
    ws: &TempWorkspace,
) -> Result<(VerifiedProjectIdentity, PathBuf, PathBuf), Box<dyn std::error::Error>> {
    ws.write("src/lib.rs", "pub fn legacy_marker() {}")?;
    let id = VerifiedProjectIdentity::bind(&ws.root)?;
    let seed = ws.base.join("seed");
    let (g, _) = CodeGraph::open_or_sync(&seed, &id)?;
    let scope = format!("{}-{}", id.canonical_slug(), &id.scope_hash()[..12]);
    let old = ws.hub.join("codegraph").join(&scope);
    let new = ws.hub.join("rustgraph").join(scope);
    fs::create_dir_all(&old)?;
    let db = g.db_path().to_owned();
    drop(g);
    fs::rename(db, old.join("graph.sqlite"))?;
    Ok((id, old, new))
}

fn fingerprint(db: &Path) -> T3Result<(String, u64, SystemTime)> {
    let meta = fs::metadata(db)?;
    Ok((
        t3_core::sha256_hex(&fs::read(db)?),
        meta.len(),
        meta.modified()?,
    ))
}

#[test]
fn legacy_readonly_never_creates_current_root() -> TestResult {
    let ws = TempWorkspace::new("legacy")?;
    let (id, old, _) = legacy_fixture(&ws)?;
    let db = old.join("graph.sqlite");
    let before = fingerprint(&db)?;
    let g = CodeGraph::open_readonly_offline(&ws.hub, &id)?.ok_or("no legacy graph")?;
    assert!(g.is_read_only());
    assert_eq!(g.db_path(), db);
    assert_eq!(g.search("legacy_marker", None, None, 5)?.len(), 1);
    drop(g);
    assert_eq!(before, fingerprint(&db)?);
    assert_eq!(fs::read_dir(old)?.count(), 1);
    assert!(!ws.hub.join("rustgraph").exists());
    Ok(())
}

#[test]
fn resident_refreshes_on_storage_switch_even_with_empty_meta() -> TestResult {
    for empty in [false, true] {
        let ws = TempWorkspace::new("switch")?;
        let (id, old, new) = legacy_fixture(&ws)?;
        let legacy = old.join("graph.sqlite");
        let current = new.join("graph.sqlite");
        if empty {
            rusqlite::Connection::open(&legacy)?.execute("DELETE FROM cg_meta", [])?;
        }
        let before = fingerprint(&legacy)?;
        let pool = t3_rustgraph::resident::ResidentGraphPool::default();
        let g = CodeGraph::open_readonly_offline(&ws.hub, &id)?.ok_or("missing legacy")?;
        let first = pool.load_or_refresh(&g)?.ok_or("no first snapshot")?;
        assert_eq!(Path::new(&first.status().db_path), legacy);
        drop(g);
        ws.write("src/lib.rs", "pub fn current_storage_marker() {}")?;
        drop(CodeGraph::open_or_sync(&ws.hub, &id)?);
        assert!(current.is_file());
        if empty {
            rusqlite::Connection::open(&current)?.execute("DELETE FROM cg_meta", [])?;
        }
        let g = CodeGraph::open_readonly_offline(&ws.hub, &id)?.ok_or("missing current")?;
        assert_eq!(g.db_path(), current);
        assert_eq!(g.search("current_storage_marker", None, None, 5)?.len(), 1);
        let second = pool.load_or_refresh(&g)?.ok_or("no second snapshot")?;
        assert!(!std::sync::Arc::ptr_eq(&first, &second));
        assert_eq!(
            second.search("current_storage_marker", None, None, 5).len(),
            1
        );
        assert_eq!(Path::new(&second.status().db_path), current);
        assert_eq!(before, fingerprint(&legacy)?);
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn readonly_rejects_symlinks_at_every_storage_layer() -> TestResult {
    for active in [true, false] {
        for depth in 0..3 {
            let ws = TempWorkspace::new("links")?;
            let (id, old, new) = legacy_fixture(&ws)?;
            let scope = if active { &new } else { &old };
            let link = match depth {
                0 => scope.parent().ok_or("missing parent")?.to_owned(),
                1 => scope.clone(),
                _ => scope.join("graph.sqlite"),
            };
            let target = if active {
                fs::create_dir_all(link.parent().ok_or("missing parent")?)?;
                match depth {
                    0 => ws.hub.join("codegraph"),
                    1 => old.clone(),
                    _ => old.join("graph.sqlite"),
                }
            } else {
                let target = ws.base.join("target");
                fs::rename(&link, &target)?;
                target
            };
            std::os::unix::fs::symlink(target, &link)?;
            assert!(!has_readable_graph(&ws.hub, &id), "{link:?}");
            assert!(
                CodeGraph::open_readonly_offline(&ws.hub, &id)?.is_none(),
                "{link:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn first_build_busy_serves_legacy_readonly() -> TestResult {
    let ws = TempWorkspace::new("busy")?;
    let (id, old, new) = legacy_fixture(&ws)?;
    let state = t3_core::SafePathGuard::open_or_create_dir_no_follow(&new.join("_state"))?;
    let _held = t3_core::FlockGuard::try_lock_exclusive_in_guard(&state, LOCK_FILE_NAME)?;
    let started = std::time::Instant::now();
    let (g, report) = CodeGraph::open_or_sync(&ws.hub, &id)?;
    assert!(
        started.elapsed().as_millis() < 300,
        "waited {:?}",
        started.elapsed()
    );
    assert!(report.skipped_lock_busy && g.is_stale() && g.is_read_only());
    assert_eq!(g.db_path(), old.join("graph.sqlite"));
    assert!(!new.join("graph.sqlite").exists());
    Ok(())
}

#[test]
fn rpc_dispatch_accepts_both_graph_namespaces() -> TestResult {
    let ws = TempWorkspace::new("rpc")?;
    ws.write("src/lib.rs",r#"pub fn dispatch() { send("rustgraph:status"); send("rustgraph:contextPack"); send("codegraph:status"); }"#)?;
    let id = VerifiedProjectIdentity::bind(&ws.root)?;
    let (g, _) = CodeGraph::open_or_sync(&ws.hub, &id)?;
    let edges = g.callees("dispatch", 1, 20)?;
    for name in [
        "codegraph:status",
        "rustgraph:status",
        "rustgraph:contextPack",
    ] {
        assert!(
            edges
                .iter()
                .any(|e| e.edge_kind == EdgeKind::RpcDispatch.as_str() && e.dst_name == name),
            "{name}: {edges:?}"
        );
    }
    Ok(())
}

#[test]
fn concurrent_migration_never_exposes_empty_graph() -> TestResult {
    let ws = TempWorkspace::new("concurrent")?;
    for i in 0..64 {
        let source = (0..24)
            .map(|j| format!("pub fn marker_{i}_{j}() {{}}\n"))
            .collect::<String>();
        ws.write(&format!("src/f{i}.rs"), &source)?;
    }
    let (id, old, new) = legacy_fixture(&ws)?;
    let before = fingerprint(&old.join("graph.sqlite"))?;
    fs::create_dir_all(&new)?;
    std::thread::scope(|scope| -> TestResult {
        let writer = scope.spawn(|| CodeGraph::open_or_sync(&ws.hub, &id).map(|(_, r)| r));
        while !writer.is_finished()
            && !fs::read_dir(&new)?
                .flatten()
                .any(|e| e.file_name().to_string_lossy().starts_with("graph.sqlite"))
        {
            std::thread::yield_now();
        }
        let mut busy = 0;
        while !writer.is_finished() {
            let ro = CodeGraph::open_readonly_offline(&ws.hub, &id)?.ok_or("missing graph")?;
            assert!(ro.status()?.file_count > 0);
            let (g, r) = CodeGraph::open_or_sync(&ws.hub, &id)?;
            assert!(g.status()?.file_count > 0);
            if r.skipped_lock_busy {
                assert!(g.is_read_only() && g.is_stale());
                busy += 1;
            }
        }
        assert!(
            !writer
                .join()
                .map_err(|_| "writer failed")??
                .skipped_lock_busy
        );
        assert!(busy > 0);
        Ok(())
    })?;
    assert!(new.join("_meta.json").is_file());
    assert_eq!(before, fingerprint(&old.join("graph.sqlite"))?);
    Ok(())
}

#[test]
fn has_readable_graph_empty_and_current() -> TestResult {
    let ws = TempWorkspace::new("probe-current")?;
    ws.write("lib.rs", "fn marker() {}")?;
    let id = VerifiedProjectIdentity::bind(&ws.root)?;
    assert!(!has_readable_graph(&ws.hub, &id));
    assert!(!ws.hub.join("rustgraph").exists());
    assert!(!ws.hub.join("codegraph").exists());
    drop(RustGraph::open_or_sync(&ws.hub, &id)?);
    assert!(has_readable_graph(&ws.hub, &id));
    fs::remove_dir_all(&ws.root)?;
    assert!(id.verify_unchanged().is_err());
    assert!(!has_readable_graph(&ws.hub, &id));
    Ok(())
}

#[test]
fn has_readable_graph_legacy_zero_write() -> TestResult {
    let ws = TempWorkspace::new("probe-legacy")?;
    let (id, old, _) = legacy_fixture(&ws)?;
    let db = old.join("graph.sqlite");
    let before = fingerprint(&db)?;
    assert!(has_readable_graph(&ws.hub, &id));
    assert_eq!(before, fingerprint(&db)?);
    assert_eq!(fs::read_dir(old)?.count(), 1);
    assert!(!ws.hub.join("rustgraph").exists());
    Ok(())
}
