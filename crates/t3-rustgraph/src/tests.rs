//! Unit and integration tests for `t3-rustgraph`.

use crate::query::extract_prompt_code_tokens;
use crate::{Language, RustGraph, rustgraph_dir_for};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use t3_core::{FlockGuard, SafePathGuard, T3Result, VerifiedProjectIdentity};

struct TempWorkspace {
    root: PathBuf,
    hub: PathBuf,
}

impl TempWorkspace {
    fn new(label: &str) -> T3Result<Self> {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let base =
            std::env::temp_dir().join(format!("t3-rustgraph-{label}-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("repo");
        let hub = base.join("hub");
        fs::create_dir_all(&root)?;
        fs::create_dir_all(&hub)?;
        Ok(Self { root, hub })
    }

    fn write(&self, rel: &str, content: &str) -> T3Result<()> {
        let full = self.root.join(rel);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(full, content)?;
        Ok(())
    }

    fn git(&self, args: &[&str]) -> T3Result<()> {
        let status = Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(args)
            .status()?;
        assert!(status.success(), "git {args:?} failed");
        Ok(())
    }

    fn init_git(&self) -> T3Result<()> {
        self.git(&["init", "-q"])?;
        self.git(&["config", "user.email", "test@local.invalid"])?;
        self.git(&["config", "user.name", "Test User"])?;
        Ok(())
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        if let Some(parent) = self.root.parent() {
            let _ = fs::remove_dir_all(parent);
        }
    }
}

#[test]
fn multi_language_index_search_callers_callees_and_impact() -> T3Result<()> {
    let ws = TempWorkspace::new("multilang")?;
    ws.write(
        "src/core/engine.rs",
        r#"
pub struct BillingEngine;

pub trait Settlement {
    fn settle(&self, amount: u64) -> bool;
}

impl Settlement for BillingEngine {
    fn settle(&self, amount: u64) -> bool {
        verify_balance(amount)
    }
}

pub fn verify_balance(amount: u64) -> bool {
    let _rpc = "companion:tab:predict";
    let _sql = "SELECT id FROM ledger_entries WHERE amount > 0";
    amount > 0
}
"#,
    )?;
    ws.write(
        "src/api/handler.rs",
        r#"
use crate::core::engine::verify_balance;

pub fn handle_checkout(amount: u64) -> bool {
    verify_balance(amount)
}
"#,
    )?;
    ws.write(
        "src/web/client.ts",
        r#"
import { BillingEngine } from "../core/engine";

export class CheckoutPanel {
    submitOrder(amount: number) {
        return validateCheckout(amount);
    }
}

export function validateCheckout(amount: number): boolean {
    return amount > 0;
}
"#,
    )?;
    ws.write(
        "src/scripts/worker.py",
        r#"
class SyncWorker:
    def run_sync(self, batch):
        return dispatch_job(batch)

def dispatch_job(batch):
    return len(batch)
"#,
    )?;
    ws.write(
        "src/go/service.go",
        r#"
package service

type Runner struct{}

func StartRunner(limit int) int {
    return computeQuota(limit)
}

func computeQuota(limit int) int {
    return limit * 2
}
"#,
    )?;
    ws.write(
        "src/schema/init.sql",
        "CREATE TABLE IF NOT EXISTS ledger_entries (id TEXT PRIMARY KEY);\n",
    )?;

    let identity = VerifiedProjectIdentity::bind(&ws.root)?;
    let (graph, report) = RustGraph::open_or_sync(&ws.hub, &identity)?;
    assert!(!report.skipped_lock_busy);
    assert_eq!(report.indexed_files, 6);

    let status = graph.status()?;
    assert!(status.ok && status.available);
    assert_eq!(status.file_count, 6);
    assert_eq!(status.languages.get(Language::Rust.as_str()), Some(&2));
    assert_eq!(
        status.languages.get(Language::TypeScript.as_str()),
        Some(&1)
    );
    assert_eq!(status.languages.get(Language::Python.as_str()), Some(&1));
    assert_eq!(status.languages.get(Language::Go.as_str()), Some(&1));
    assert_eq!(status.languages.get(Language::Sql.as_str()), Some(&1));

    // Exact symbol search
    let hits = graph.search("verify_balance", Some("rust"), None, 5)?;
    assert!(!hits.is_empty());
    assert_eq!(hits[0].name, "verify_balance");
    assert!(hits[0].caller_count >= 2);

    // Callers & impact traversal
    let callers = graph.callers("verify_balance", 2, 20)?;
    assert!(
        callers
            .iter()
            .any(|e| e.src_name.contains("handle_checkout")),
        "expected handle_checkout in callers: {callers:?}"
    );
    let impact = graph.impact("verify_balance", 2)?;
    assert!(
        impact
            .affected_files
            .contains(&"src/api/handler.rs".to_owned())
    );
    assert!(impact.affected_modules.contains(&"src/api".to_owned()));

    // Callees include RPC & SQL table edges
    let callees = graph.callees("verify_balance", 1, 20)?;
    assert!(
        callees
            .iter()
            .any(|e| e.edge_kind == "rpc_dispatch" && e.dst_name == "companion:tab:predict")
    );
    assert!(
        callees
            .iter()
            .any(|e| e.edge_kind == "sql_table" && e.dst_name == "ledger_entries")
    );

    // Incremental re-sync does zero re-indexing when unchanged
    let (_, report2) = RustGraph::open_or_sync(&ws.hub, &identity)?;
    assert_eq!(report2.indexed_files, 0);
    assert_eq!(report2.unchanged_files, 6);

    Ok(())
}

#[test]
fn tarjan_cycle_and_duplicate_wheel_bloat_detection() -> T3Result<()> {
    let ws = TempWorkspace::new("bloat")?;
    let dup_body = r#"
    let step_one = input.saturating_add(10);
    let step_two = step_one.saturating_mul(2);
    let step_three = step_two.saturating_sub(5);
    let step_four = step_three.saturating_add(1);
    let step_five = step_four.saturating_mul(3);
    let step_six = step_five.saturating_sub(7);
    let step_seven = step_six.saturating_add(4);
    step_seven
"#;
    ws.write(
        "src/mod_a/a.rs",
        &format!(
            "use crate::mod_b::b::beta_fn;\npub fn alpha_fn(input: u64) -> u64 {{\n    let _ = beta_fn(input);\n{dup_body}\n}}\n"
        ),
    )?;
    ws.write(
        "src/mod_b/b.rs",
        &format!(
            "use crate::mod_a::a::alpha_fn;\npub fn beta_fn(input: u64) -> u64 {{\n    let _ = alpha_fn(input);\n{dup_body}\n}}\n"
        ),
    )?;
    ws.write(
        "src/mod_c/c.rs",
        &format!(
            "pub fn wheel_one(input: u64) -> u64 {{\n{dup_body}\n}}\npub fn wheel_two(input: u64) -> u64 {{\n{dup_body}\n}}\npub fn many_params(a: u32, b: u32, c: u32, d: u32, e: u32, f: u32, g: u32) -> u32 {{ a + b + c + d + e + f + g }}\n"
        ),
    )?;

    let identity = VerifiedProjectIdentity::bind(&ws.root)?;
    let (graph, _) = RustGraph::open_or_sync(&ws.hub, &identity)?;

    let cycles = graph.detect_cycles()?;
    assert!(
        cycles.iter().any(|c| {
            c.modules.contains(&"src/mod_a".to_owned())
                && c.modules.contains(&"src/mod_b".to_owned())
        }),
        "expected cycle between src/mod_a and src/mod_b, got {cycles:?}"
    );

    let bloat = graph.bloat_signals()?;
    assert!(
        !bloat.duplicate_wheels.is_empty(),
        "expected duplicate wheel detection"
    );
    assert!(
        bloat
            .high_param_functions
            .iter()
            .any(|f| f.qualified_name == "many_params" && f.param_count == 7)
    );
    Ok(())
}

#[test]
fn worktree_overlay_isolates_edits_and_deletions_from_base() -> T3Result<()> {
    let ws = TempWorkspace::new("worktree")?;
    ws.init_git()?;
    ws.write("src/shared.rs", "pub fn shared_base_fn() -> u32 { 1 }\n")?;
    ws.write("src/legacy.rs", "pub fn legacy_removed_fn() -> u32 { 2 }\n")?;
    ws.git(&["add", "."])?;
    ws.git(&["commit", "-q", "-m", "initial"])?;

    let wt_path = ws
        .root
        .parent()
        .map(|p| p.join("wt-feature"))
        .unwrap_or_else(|| ws.root.join("../wt-feature"));
    let wt_str = wt_path.to_string_lossy().into_owned();
    ws.git(&["worktree", "add", "-q", "-b", "feat-overlay", &wt_str])?;

    // Modify one file, delete another, add a new worktree-only file.
    fs::write(
        wt_path.join("src/wt_only.rs"),
        "pub fn worktree_only_symbol() -> u32 { 42 }\n",
    )?;
    fs::remove_file(wt_path.join("src/legacy.rs"))?;

    let base_id = VerifiedProjectIdentity::bind(&ws.root)?;
    let wt_id = VerifiedProjectIdentity::bind(&wt_path)?;
    assert!(wt_id.worktree().is_linked_worktree);

    let (base_graph, _) = RustGraph::open_or_sync(&ws.hub, &base_id)?;
    let (wt_graph, wt_sync) = RustGraph::open_or_sync(&ws.hub, &wt_id)?;
    assert!(wt_sync.is_worktree_overlay);

    // Worktree sees worktree_only_symbol and shared_base_fn, but NOT deleted legacy_removed_fn.
    assert!(
        !wt_graph
            .search("worktree_only_symbol", None, None, 5)?
            .is_empty()
    );
    assert!(!wt_graph.search("shared_base_fn", None, None, 5)?.is_empty());
    assert!(
        wt_graph
            .search("legacy_removed_fn", None, None, 5)?
            .is_empty(),
        "tombstone must hide deleted file in linked worktree"
    );

    // Base checkout still sees legacy_removed_fn and MUST NOT see worktree_only_symbol.
    assert!(
        !base_graph
            .search("legacy_removed_fn", None, None, 5)?
            .is_empty()
    );
    assert!(
        base_graph
            .search("worktree_only_symbol", None, None, 5)?
            .is_empty(),
        "base checkout must remain isolated from worktree overlay"
    );

    let _ = ws.git(&["worktree", "remove", "--force", &wt_str]);
    Ok(())
}

#[test]
fn readonly_offline_and_busy_lock_fail_open() -> T3Result<()> {
    let ws = TempWorkspace::new("readonly")?;
    ws.write("src/app.rs", "pub fn boot_system() -> bool { true }\n")?;
    let identity = VerifiedProjectIdentity::bind(&ws.root)?;

    // Before first index, open_readonly_offline returns Ok(None) with zero directory creation.
    assert!(RustGraph::open_readonly_offline(&ws.hub, &identity)?.is_none());
    assert!(!rustgraph_dir_for(&ws.hub, &identity).exists());

    // Build index once.
    let (_rw, _) = RustGraph::open_or_sync(&ws.hub, &identity)?;

    // Read-only offline query works cleanly via t3_strict_ro.
    let ro = RustGraph::open_readonly_offline(&ws.hub, &identity)?;
    assert!(ro.is_some());
    if let Some(ro_graph) = ro {
        assert!(ro_graph.is_read_only());
        let hits = ro_graph.search("boot_system", None, None, 5)?;
        assert_eq!(hits.len(), 1);
    }

    // Hold exclusive flock externally -> open_or_sync falls back non-blocking to stale RO handle.
    let state_dir = rustgraph_dir_for(&ws.hub, &identity).join("_state");
    let guard = SafePathGuard::open_existing_dir_no_follow(&state_dir)?;
    let _held = FlockGuard::lock_exclusive_in_guard(&guard, Path::new(crate::LOCK_FILE_NAME))?;
    let (stale_graph, report) = RustGraph::open_or_sync(&ws.hub, &identity)?;
    assert!(report.skipped_lock_busy);
    assert!(stale_graph.is_stale());
    assert!(stale_graph.is_read_only());
    assert_eq!(stale_graph.search("boot_system", None, None, 5)?.len(), 1);

    Ok(())
}

#[test]
fn prompt_code_token_extraction_filters_natural_language() {
    let tokens = extract_prompt_code_tokens(
        "请帮我排查 verify_and_finalize 在 wiki_compiler.rs 里是否调用 MemoryVault",
    );
    assert!(tokens.contains(&"verify_and_finalize".to_owned()));
    assert!(tokens.contains(&"wiki_compiler".to_owned()));
    assert!(tokens.contains(&"MemoryVault".to_owned()));
}

#[test]
fn ambiguous_common_names_and_cross_language_calls_do_not_fabricate_cycles() -> T3Result<()> {
    let ws = TempWorkspace::new("disambiguate")?;
    ws.write(
        "src/mod_a/a.rs",
        "pub struct A;\nimpl A { pub fn new() -> Self { Self } pub fn run() { let _ = B::new(); } }\n",
    )?;
    ws.write(
        "src/mod_b/b.rs",
        "pub struct B;\nimpl B { pub fn new() -> Self { Self } pub fn run() { let _ = Self::new(); } }\n",
    )?;
    ws.write(
        "src/web/app.ts",
        "export function run() { return new Date(); }\n",
    )?;
    ws.write(
        "tests/cycle_test.rs",
        "pub fn test_bridge() { alpha_only(); }\n",
    )?;

    let identity = VerifiedProjectIdentity::bind(&ws.root)?;
    let (graph, _) = RustGraph::open_or_sync(&ws.hub, &identity)?;
    let cycles = graph.detect_cycles()?;
    assert!(
        cycles.is_empty(),
        "ambiguous bare names like new()/run() must not fabricate false module cycles: {cycles:?}"
    );
    Ok(())
}

#[test]
fn external_crate_same_type_name_does_not_create_false_rust_crate_cycle() -> T3Result<()> {
    let ws = TempWorkspace::new("rust-external-thiserror")?;
    // Mirrors the real workspace case: `t3-core` imports `thiserror::Error` while
    // downstream `t3-companion` defines `pub enum Error` and imports `t3_core`.
    ws.write("rust/crates/crate-core/src/lib.rs", "pub mod error;\n")?;
    ws.write(
        "rust/crates/crate-core/src/error.rs",
        "use thiserror::Error;\npub enum CoreErr { Io }\n",
    )?;
    ws.write("rust/crates/crate-app/src/lib.rs", "pub mod error;\n")?;
    ws.write(
        "rust/crates/crate-app/src/error.rs",
        "use crate_core::error::CoreErr;\npub enum Error { Core(CoreErr) }\n",
    )?;

    let identity = VerifiedProjectIdentity::bind(&ws.root)?;
    let (graph, _) = RustGraph::open_or_sync(&ws.hub, &identity)?;
    let cycles = graph.detect_cycles()?;
    assert!(
        cycles.is_empty(),
        "external crate `use thiserror::Error` must never resolve to downstream `crate-app::Error` and form a fake cycle: {cycles:?}"
    );
    Ok(())
}

#[test]
fn racy_same_second_equal_length_rewrite_is_not_skipped_by_fast_path() -> T3Result<()> {
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    let ws = TempWorkspace::new("racy-same-sec")?;
    let body_v1 = "pub fn alpha_one() -> i32 { 1 }\n";
    let body_v2 = "pub fn beta_two_() -> i32 { 2 }\n";
    assert_eq!(body_v1.len(), body_v2.len());

    ws.write("src/racy.rs", body_v1)?;
    let racy_path = ws.root.join("src/racy.rs");
    let t0 = SystemTime::now()
        .checked_sub(Duration::from_secs(5))
        .unwrap_or(UNIX_EPOCH);
    let t0_ms =
        i64::try_from(t0.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis())).unwrap_or(0);
    fs::File::options()
        .write(true)
        .open(&racy_path)?
        .set_modified(t0)?;

    let identity = VerifiedProjectIdentity::bind(&ws.root)?;
    let (graph, _) = RustGraph::open_or_sync(&ws.hub, &identity)?;
    assert_eq!(graph.search("alpha_one", None, None, 5)?.len(), 1);
    let db_path = graph.db_path().to_path_buf();
    drop(graph);

    // Simulate the row having been indexed at `t0 + 100ms` (inside the same-second racy window),
    // while `now` is 5 seconds later (`now - indexed_at_ms > 4s`).
    {
        let conn = crate::schema::open_rw(&db_path)?;
        conn.execute(
            "UPDATE cg_files SET indexed_at_ms = ?1 WHERE rel_path = 'src/racy.rs'",
            [t0_ms + 100],
        )
        .map_err(|e| t3_core::T3Error::Sqlite(e.to_string()))?;
    }

    // Overwrite with equal-length content while keeping exact same mtime `t0`.
    ws.write("src/racy.rs", body_v2)?;
    fs::File::options()
        .write(true)
        .open(&racy_path)?
        .set_modified(t0)?;

    let (graph2, report2) = RustGraph::open_or_sync(&ws.hub, &identity)?;
    assert_eq!(
        report2.indexed_files, 1,
        "racy index row must re-verify SHA-256 and detect same-mtime equal-length rewrite"
    );
    assert_eq!(graph2.search("beta_two_", None, None, 5)?.len(), 1);
    assert!(graph2.search("alpha_one", None, None, 5)?.is_empty());
    Ok(())
}

#[test]
fn linked_worktree_same_mtime_and_size_different_content_is_not_skipped_against_base()
-> T3Result<()> {
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    let ws = TempWorkspace::new("wt-same-meta")?;
    let base_body = "pub fn base_only_fn() -> i32 { 1 }\n";
    let wt_body = "pub fn wt_diff_fn__() -> i32 { 2 }\n";
    assert_eq!(base_body.len(), wt_body.len());

    ws.write("src/lib.rs", base_body)?;
    ws.git(&["init", "-q"])?;
    ws.git(&["config", "user.email", "test@example.com"])?;
    ws.git(&["config", "user.name", "Tester"])?;
    ws.git(&["add", "."])?;
    ws.git(&["commit", "-q", "-m", "init"])?;

    let t0 = SystemTime::now()
        .checked_sub(Duration::from_secs(10))
        .unwrap_or(UNIX_EPOCH);
    fs::File::options()
        .write(true)
        .open(ws.root.join("src/lib.rs"))?
        .set_modified(t0)?;

    let base_id = VerifiedProjectIdentity::bind(&ws.root)?;
    let (base_graph, _) = RustGraph::open_or_sync(&ws.hub, &base_id)?;
    let db_path = base_graph.db_path().to_path_buf();
    drop(base_graph);

    // Ensure base row is strictly outside any grace window (`indexed_at_ms` 5s ago, `mtime` 10s ago).
    let five_s_ago_ms = i64::try_from(
        SystemTime::now()
            .checked_sub(Duration::from_secs(5))
            .unwrap_or(UNIX_EPOCH)
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis()),
    )
    .unwrap_or(0);
    {
        let conn = crate::schema::open_rw(&db_path)?;
        conn.execute(
            "UPDATE cg_files SET indexed_at_ms = ?1 WHERE worktree_id = '' AND rel_path = 'src/lib.rs'",
            [five_s_ago_ms],
        )
        .map_err(|e| t3_core::T3Error::Sqlite(e.to_string()))?;
    }

    let wt_dir = ws
        .root
        .parent()
        .ok_or_else(|| t3_core::T3Error::Other("missing parent dir".to_owned()))?
        .join(format!("wt-same-meta-linked-{}", std::process::id()));
    let _ = fs::remove_dir_all(&wt_dir);
    let wt_str = wt_dir.to_string_lossy().into_owned();
    ws.git(&["worktree", "add", "-q", "-b", "feat-meta", &wt_str])?;

    // Write different content of identical length and stamp identical `t0` mtime in linked worktree.
    fs::write(wt_dir.join("src/lib.rs"), wt_body)?;
    fs::File::options()
        .write(true)
        .open(wt_dir.join("src/lib.rs"))?
        .set_modified(t0)?;

    let wt_id = VerifiedProjectIdentity::bind(&wt_dir)?;
    let (wt_graph, _) = RustGraph::open_or_sync(&ws.hub, &wt_id)?;
    let found_wt = wt_graph.search("wt_diff_fn__", None, None, 5)?;
    let _ = ws.git(&["worktree", "remove", "--force", &wt_str]);
    assert_eq!(
        found_wt.len(),
        1,
        "linked worktree must never skip SHA-256 verification solely because (mtime, size) matches base"
    );
    Ok(())
}

#[test]
fn readonly_offline_succeeds_after_writer_closes_and_removes_wal_shm() -> T3Result<()> {
    let ws = TempWorkspace::new("ro-closed-wal")?;
    ws.write(
        "src/lib.rs",
        "pub fn closed_wal_symbol() -> bool { true }\n",
    )?;
    let identity = VerifiedProjectIdentity::bind(&ws.root)?;

    let db_path = {
        let (rw, _) = RustGraph::open_or_sync(&ws.hub, &identity)?;
        rw.db_path().to_path_buf()
    };
    // Writer handle is now dropped: SQLite has checkpointed and deleted `-wal` / `-shm`.
    let wal_path = std::ffi::OsString::from(format!("{}-wal", db_path.display()));
    let shm_path = std::ffi::OsString::from(format!("{}-shm", db_path.display()));
    assert!(
        !Path::new(&wal_path).exists() && !Path::new(&shm_path).exists(),
        "cleanly closed writer should leave no -wal/-shm sidecars"
    );

    let ro = RustGraph::open_readonly_offline(&ws.hub, &identity)?;
    assert!(
        ro.is_some(),
        "open_readonly_offline must succeed on cleanly closed graph.sqlite with no -wal/-shm"
    );
    if let Some(ro_graph) = ro {
        let skel = ro_graph.project_skeleton(6, 5)?;
        assert_eq!(skel.total_files, 1);
        assert_eq!(
            ro_graph.search("closed_wal_symbol", None, None, 5)?.len(),
            1
        );
    }
    assert!(
        !Path::new(&wal_path).exists() && !Path::new(&shm_path).exists(),
        "open_readonly_offline must create zero -wal/-shm sidecar files"
    );
    Ok(())
}

#[test]
fn readonly_offline_stays_consistent_across_concurrent_writer_commit_and_close() -> T3Result<()> {
    let ws = TempWorkspace::new("ro-live-commit")?;
    ws.write("src/v1.rs", "pub fn sym_v1() -> i32 { 1 }\n")?;
    let identity = VerifiedProjectIdentity::bind(&ws.root)?;

    // Initial index, then close writer completely.
    {
        let (_rw1, _) = RustGraph::open_or_sync(&ws.hub, &identity)?;
    }

    // Open long-lived read-only handle BEFORE the writer modifies, commits, and closes.
    let ro = RustGraph::open_readonly_offline(&ws.hub, &identity)?
        .ok_or_else(|| t3_core::T3Error::Other("expected readonly graph".to_owned()))?;
    assert_eq!(ro.search("sym_v1", None, None, 5)?.len(), 1);
    assert!(ro.search("sym_v2", None, None, 5)?.is_empty());

    // Writer updates existing file + adds a new file, commits, and closes while `ro` stays open.
    ws.write("src/v1.rs", "pub fn sym_renamed_v3() -> i32 { 3 }\n")?;
    ws.write("src/v2.rs", "pub fn sym_v2() -> i32 { 2 }\n")?;
    {
        let (_rw2, _) = RustGraph::open_or_sync(&ws.hub, &identity)?;
    }

    // Existing `ro` handle must NOT serve stale/corrupt pages (which `immutable=1` would do).
    assert_eq!(
        ro.search("sym_v2", None, None, 5)?.len(),
        1,
        "open readonly handle must observe freshly committed writer pages without immutable=1 staleness"
    );
    assert_eq!(ro.search("sym_renamed_v3", None, None, 5)?.len(), 1);
    assert!(ro.search("sym_v1", None, None, 5)?.is_empty());
    Ok(())
}

#[test]
fn readonly_offline_project_skeleton_succeeds_when_group_by_spills_temp_btree() -> T3Result<()> {
    let ws = TempWorkspace::new("ro-temp-btree")?;
    // Generate enough distinct `cg_symbols` + `cg_edges` rows (with realistic long
    // signatures) that SQLite's `USE TEMP B-TREE FOR GROUP BY / ORDER BY` exceeds the
    // default 2 MiB page cache and would spill a temp file via `t3_strict_ro` unless
    // `open_readonly_offline` configures `PRAGMA temp_store = MEMORY`.
    let pad = "_".repeat(180);
    for file_idx in 0..16 {
        let mut src = String::new();
        for i in 0..150 {
            src.push_str(&format!(
                "pub fn f_{file_idx}_{i}(arg_{pad}: i32) -> i32 {{ f_{file_idx}_0(arg_{pad}) + {i} }}\n"
            ));
        }
        ws.write(&format!("src/m_{file_idx}.rs"), &src)?;
    }
    let identity = VerifiedProjectIdentity::bind(&ws.root)?;
    {
        let (_rw, _) = RustGraph::open_or_sync(&ws.hub, &identity)?;
    }

    let ro = RustGraph::open_readonly_offline(&ws.hub, &identity)?
        .ok_or_else(|| t3_core::T3Error::Other("expected readonly graph".to_owned()))?;
    let temp_store: i64 = ro
        .conn
        .query_row("PRAGMA temp_store;", [], |r| r.get(0))
        .map_err(|e| t3_core::T3Error::Sqlite(e.to_string()))?;
    assert_eq!(
        temp_store, 2,
        "readonly_offline must keep PRAGMA temp_store = MEMORY (2) so large GROUP BY/ORDER BY never spills to t3_strict_ro"
    );
    let skel = ro.project_skeleton(8, 6)?;
    assert_eq!(skel.total_files, 16);
    assert!(skel.total_symbols >= 2400);
    assert!(!skel.hub_symbols.is_empty());
    Ok(())
}

fn fixture(files: &[(&str, &str)]) -> T3Result<(TempWorkspace, RustGraph)> {
    let ws = TempWorkspace::new("phase1")?;
    for (p, s) in files {
        ws.write(p, s)?;
    }
    let (g, _) = RustGraph::open_or_sync(&ws.hub, &VerifiedProjectIdentity::bind(&ws.root)?)?;
    Ok((ws, g))
}
fn count_rows(g: &RustGraph, sql: &str) -> T3Result<i64> {
    g.conn
        .query_row(sql, [], |r| r.get(0))
        .map_err(crate::schema::sqlite_err)
}
fn edge(
    g: &RustGraph,
    kind: &str,
    name: &str,
    target: Option<&str>,
    path: Option<&str>,
) -> T3Result<()> {
    let mut stmt=g.conn.prepare("SELECT s.qualified_name,e.dst_rel_path FROM cg_edges e LEFT JOIN cg_symbols s ON s.id=e.dst_symbol_id WHERE e.edge_kind=?1 AND e.dst_name=?2").map_err(crate::schema::sqlite_err)?;
    let targets = stmt
        .query_map([kind, name], |r| {
            Ok((
                r.get::<_, Option<String>>(0)?,
                r.get::<_, Option<String>>(1)?,
            ))
        })
        .map_err(crate::schema::sqlite_err)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(crate::schema::sqlite_err)?;
    assert!(!targets.is_empty(), "missing {kind} {name}");
    for (q, p) in targets {
        assert_eq!(q.as_deref(), target, "{kind} {name}");
        if path.is_some() {
            assert_eq!(p.as_deref(), path);
        }
    }
    Ok(())
}
#[test]
fn phase1_t01_rust_alias() -> T3Result<()> {
    let (_w, g) = fixture(&[
        ("src/a.rs", "pub fn parse(){}"),
        (
            "src/lib.rs",
            "use crate::a::parse as my_parse; fn parse(){} fn main(){my_parse();}",
        ),
    ])?;
    edge(&g, "calls", "my_parse", Some("parse"), Some("src/a.rs"))
}
#[test]
fn phase1_t02_owner() -> T3Result<()> {
    let (_w, g) = fixture(&[(
        "lib.rs",
        "struct Alpha; struct Beta; impl Alpha {fn run(&self){}} impl Beta {fn run(&self){} fn via(&self){self.run();}} fn foo(){Beta::run();}",
    )])?;
    edge(&g, "calls", "Beta::run", Some("Beta::run"), None)?;
    assert_eq!(g.callers("Beta::run", 1, 10)?.len(), 2);
    assert!(g.callers("Alpha::run", 1, 10)?.is_empty());
    Ok(())
}
#[test]
fn phase1_t03_rust_groups() -> T3Result<()> {
    let (_w, g) = fixture(&[
        (
            "lib.rs",
            "use crate::{a::{b::f, g}, h}; mod sub; trait Trait {} struct Type; impl Trait for Type {}",
        ),
        ("sub.rs", "fn x(){}"),
    ])?;
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_edges WHERE edge_kind='imports' AND dst_name IN ('crate::a::b::f','crate::a::g','crate::h')"
        )?,
        3
    );
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_edges WHERE dst_name LIKE '%::'"
        )?,
        0
    );
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_edges WHERE edge_kind='imports' AND dst_rel_path='sub.rs'"
        )?,
        1
    );
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_edges e JOIN cg_symbols s ON s.id=e.src_symbol_id WHERE e.edge_kind='implements' AND s.name='Type'"
        )?,
        1
    );
    Ok(())
}
#[test]
fn phase1_t04_ts_bindings() -> T3Result<()> {
    let (_w, g) = fixture(&[
        (
            "x.ts",
            "export default function main(){} export function a(){}",
        ),
        (
            "app.ts",
            "import Def, { a as b } from './x'; Def(); b(); require(path.join('a','b'));",
        ),
    ])?;
    edge(&g, "calls", "Def", Some("main"), Some("x.ts"))?;
    edge(&g, "calls", "b", Some("a"), Some("x.ts"))?;
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_edges WHERE edge_kind='imports'"
        )?,
        2
    );
    Ok(())
}
#[test]
fn phase1_t05_barrel() -> T3Result<()> {
    let (_w, g) = fixture(&[
        ("y.ts", "export function a(){}"),
        ("other.ts", "export function a(){}"),
        ("dir/index.ts", "export * from '../b';"),
        (
            "b.ts",
            "export {a as foo} from './y'; export * from './dir';",
        ),
        ("app.ts", "import {foo} from './dir'; foo();"),
    ])?;
    edge(&g, "calls", "foo", Some("a"), Some("y.ts"))
}
#[test]
fn phase1_t06_ts_class() -> T3Result<()> {
    let (_w, g) = fixture(&[(
        "x.ts",
        "class Base<T>{} interface Iface<U>{} class C extends Base<T> implements Iface<U> {m(){} submit = () => {this.m()} } export default function(){}",
    )])?;
    edge(&g, "extends", "Base", Some("Base"), None)?;
    edge(&g, "implements", "Iface", Some("Iface"), None)?;
    edge(&g, "calls", "C.m", Some("C.m"), None)?;
    assert_eq!(g.callees("C.submit", 1, 5)?.len(), 1);
    assert_eq!(
        count_rows(&g, "SELECT count(*) FROM cg_symbols WHERE name='default'")?,
        1
    );
    Ok(())
}
#[test]
fn phase1_t07_python() -> T3Result<()> {
    let (_w, g) = fixture(&[
        ("pkg/mod.py", "def fn(): pass"),
        (
            "pkg/api.py",
            "from .mod import fn as al\n@app.get('/api/x')\ndef route(): al()\nclass A:\n def m(self): pass\nclass B:\n def m(self): pass\n def via(self): self.m()\n",
        ),
    ])?;
    edge(&g, "calls", "al", Some("fn"), Some("pkg/mod.py"))?;
    edge(&g, "calls", "B.m", Some("B.m"), None)?;
    assert!(
        g.callees("route", 1, 10)?
            .iter()
            .any(|e| e.edge_kind == "route_handler" && e.dst_name == "/api/x")
    );
    Ok(())
}
#[test]
fn phase1_t08_go() -> T3Result<()> {
    let (_w, g) = fixture(&[
        ("store/api.go", "package store\nfunc Open(){}"),
        (
            "main.go",
            "package main\nimport st \"x/store\"\ntype I interface{}\ntype Store struct{ I }\ntype Other struct{}\nfunc (s *Store) Open(){s.Open();st.Open()}\nfunc (o *Other) Open(){}",
        ),
    ])?;
    edge(&g, "calls", "Store::Open", Some("Store::Open"), None)?;
    edge(&g, "calls", "st.Open", Some("Open"), Some("store/api.go"))?;
    edge(&g, "extends", "I", Some("I"), None)
}
#[test]
fn phase1_t09_sql() -> T3Result<()> {
    let (_w, g) = fixture(&[(
        "init.sql",
        "CREATE TEMP TABLE t(id INT); CREATE TABLE child(x INT REFERENCES t(id));\nCREATE VIEW v AS SELECT *\nFROM t;",
    )])?;
    edge(&g, "extends", "t", Some("t"), None)?;
    edge(&g, "sql_table", "t", Some("t"), None)
}
#[test]
fn phase1_t10_negative() -> T3Result<()> {
    let (_w, g) = fixture(&[
        ("a/a.rs", "pub fn duplicate(){}"),
        ("b/b.rs", "fn duplicate(){}"),
        (
            "src/lib.rs",
            "struct Store; mod Name {} fn run(){} impl Store {fn new(){} fn parse(&self){}} fn main(parser:&Store){let _=\"memory:dream:run\"; Store(); Name(); duplicate(); Ok(Some(Err(1))); Store::new(); parser.parse();}",
        ),
    ])?;
    edge(&g, "rpc_dispatch", "memory:dream:run", None, None)?;
    for n in ["Store", "Name", "duplicate"] {
        edge(&g, "calls", n, None, None)?;
    }
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_edges WHERE dst_name IN ('Ok','Some','Err')"
        )?,
        0
    );
    for n in ["Store::new", "Store::parse"] {
        edge(&g, "calls", n, Some(n), None)?;
    }
    Ok(())
}
#[test]
fn phase1_t11_incremental() -> T3Result<()> {
    let w = TempWorkspace::new("incremental")?;
    for i in 0..320 {
        let mut source =
            format!("import {{shared}} from '../shared'; export function f{i}(){{shared()}}");
        for k in 0..6 {
            source.push_str(&format!(
                "\nexport function task{i}_{k}(){{f{i}();shared();}}"
            ));
        }
        w.write(&format!("src/m{i}/file.ts"), &source)?;
    }
    w.write("src/shared.ts", "export function shared(){}")?;
    let id = VerifiedProjectIdentity::bind(&w.root)?;
    let start = std::time::Instant::now();
    let (g, _) = RustGraph::open_or_sync(&w.hub, &id)?;
    let cold = start.elapsed();
    let sql = "SELECT min(id) FROM cg_edges WHERE src_rel_path='src/m1/file.ts'";
    let old = count_rows(&g, sql)?;
    g.conn.execute_batch("CREATE TRIGGER guard BEFORE UPDATE ON cg_edges WHEN OLD.src_rel_path='src/m1/file.ts' BEGIN SELECT RAISE(ABORT,'unrelated update'); END;").map_err(crate::schema::sqlite_err)?;
    drop(g);
    let mut best_warm = std::time::Duration::MAX;
    for i in 0..3 {
        w.write(
            "src/m0/file.ts",
            &format!(
                "export function changed{i}(){{}} // {}",
                "x".repeat((i + 1) * 7)
            ),
        )?;
        let start = std::time::Instant::now();
        let (g, r) = RustGraph::open_or_sync(&w.hub, &id)?;
        let warm = start.elapsed();
        assert_eq!(r.indexed_files, 1);
        assert_eq!(count_rows(&g, sql)?, old);
        assert!(
            count_rows(
                &g,
                "SELECT count(*) FROM cg_module_deps WHERE worktree_id=''"
            )? > 0
        );
        best_warm = best_warm.min(warm);
        drop(g);
    }
    eprintln!("cold {cold:?}, best_warm {best_warm:?}");
    assert!(
        best_warm * 2 < cold,
        "cold={cold:?}, best_warm={best_warm:?}"
    );
    Ok(())
}
#[test]
fn phase1_t12_legacy() -> T3Result<()> {
    let (w, g) = fixture(&[("lib.rs", "fn main(){helper()} fn helper(){}")])?;
    let path = g.db_path().to_owned();
    g.conn.execute_batch("DROP TABLE cg_edges; CREATE TABLE cg_edges(id INTEGER PRIMARY KEY AUTOINCREMENT,worktree_id TEXT NOT NULL,src_symbol_id TEXT NOT NULL,src_rel_path TEXT NOT NULL,dst_name TEXT NOT NULL,dst_symbol_id TEXT,dst_rel_path TEXT,edge_kind TEXT NOT NULL,line INTEGER NOT NULL,confidence REAL NOT NULL DEFAULT 0.8) STRICT; DELETE FROM cg_meta WHERE key='extractor_version'; UPDATE cg_meta SET value='1' WHERE key='schema_version';").map_err(crate::schema::sqlite_err)?;
    drop(g);
    let id = VerifiedProjectIdentity::bind(&w.root)?;
    let bytes = fs::read(&path)?;
    let modified = fs::metadata(&path)?.modified()?;
    let ro = RustGraph::open_readonly_offline(&w.hub, &id)?
        .ok_or_else(|| std::io::Error::other("missing graph"))?;
    assert_eq!(ro.search("helper", None, None, 1)?.len(), 1);
    assert!(ro.callers("helper", 1, 5)?.is_empty());
    drop(ro);
    assert_eq!(fs::read(&path)?, bytes);
    assert_eq!(fs::metadata(&path)?.modified()?, modified);
    for ext in ["sqlite-wal", "sqlite-shm", "sqlite-journal"] {
        assert!(!path.with_extension(ext).exists());
    }
    let (g, r) = RustGraph::open_or_sync(&w.hub, &id)?;
    assert_eq!(r.indexed_files, 1);
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM pragma_table_info('cg_edges') WHERE name IN ('dst_scope_rel','dst_qualifier')"
        )?,
        2
    );
    assert_eq!(
        count_rows(
            &g,
            &format!(
                "SELECT count(*) FROM cg_meta WHERE (key='schema_version' AND value='{}') OR (key='extractor_version' AND value='{}') OR (key='edge_resolver_version' AND value='{}')",
                crate::schema::SCHEMA_VERSION,
                crate::store::EXTRACTOR_VERSION,
                crate::store::EDGE_RESOLVER_VERSION
            )
        )?,
        3
    );
    edge(&g, "calls", "helper", Some("helper"), None)
}

#[test]
fn phase1_removed_duplicate_restores_unique_target() -> T3Result<()> {
    let (w, g) = fixture(&[
        ("a/x.rs", "pub fn choose(){}"),
        ("b/x.rs", "pub fn choose(){}"),
        ("main.rs", "fn main(){choose()}"),
    ])?;
    edge(&g, "calls", "choose", None, None)?;
    drop(g);
    fs::remove_file(w.root.join("a/x.rs"))?;
    let (g, _) = RustGraph::open_or_sync(&w.hub, &VerifiedProjectIdentity::bind(&w.root)?)?;
    edge(&g, "calls", "choose", Some("choose"), Some("b/x.rs"))
}
#[test]
fn phase1_default_local_namespace_and_shadowing() -> T3Result<()> {
    let (_w, g) = fixture(&[
        (
            "x.ts",
            "export default function start(){} export function run(){} function f(){start()}",
        ),
        ("app.ts", "import * as ns from './x'; ns.run();"),
        (
            "a.rs",
            "struct A; struct B; impl A {fn run(&self){}} impl B {fn run(&self){}} fn main(){let val:A=A; let val:B=B; val.run();}",
        ),
    ])?;
    edge(&g, "calls", "start", Some("start"), Some("x.ts"))?;
    edge(&g, "calls", "ns.run", Some("run"), Some("x.ts"))?;
    edge(&g, "calls", "B::run", Some("B::run"), Some("a.rs"))
}
#[test]
fn phase1_filter_before_limit_and_literal_prefix() -> T3Result<()> {
    let w = TempWorkspace::new("filter")?;
    for i in 0..75 {
        w.write(&format!("a{i}.rs"), "struct FilterMe; fn aXb(){}")?;
    }
    w.write("z.ts", "export function FilterMe(){}")?;
    let (g, _) = RustGraph::open_or_sync(&w.hub, &VerifiedProjectIdentity::bind(&w.root)?)?;
    assert_eq!(
        g.search("FilterMe", Some("typescript"), Some("function"), 1)?
            .len(),
        1
    );
    for q in ["a_b", "a%b", "a\\b"] {
        assert!(g.search(q, None, None, 1)?.is_empty());
    }
    Ok(())
}
#[test]
fn phase1_sql_comment_and_rust_super() -> T3Result<()> {
    let (_w, g) = fixture(&[
        (
            "x.sql",
            "-- bootstrap\nCREATE TEMPORARY TABLE t(x INT); CREATE VIEW v AS SELECT * FROM t;",
        ),
        ("src/a.rs", "pub fn f(){}"),
        ("src/b.rs", "use super::a::f as g; fn foo(){g()}"),
    ])?;
    edge(&g, "calls", "g", Some("f"), Some("src/a.rs"))?;
    edge(&g, "sql_table", "t", Some("t"), Some("x.sql"))
}

#[test]
fn phase1_linked_module_dependencies() -> T3Result<()> {
    let w = TempWorkspace::new("deps-overlay")?;
    w.init_git()?;
    w.write("src/a/index.ts", "import { foo } from '../b'; foo();")?;
    w.write("src/b/index.ts", "export function foo(){}")?;
    w.git(&["add", "."])?;
    w.git(&["commit", "-qm", "fixture"])?;
    let wt = w.root.with_file_name("overlay");
    w.git(&["worktree", "add", "-q", "-b", "deps", &wt.to_string_lossy()])?;
    let id = VerifiedProjectIdentity::bind(&wt)?;
    let (g, _) = RustGraph::open_or_sync(&w.hub, &id)?;
    let sql = "SELECT count(*) FROM cg_module_deps WHERE src_module='src/a' AND dst_module='src/b'";
    assert_eq!(count_rows(&g, sql)?, 2);
    drop(g);
    fs::remove_file(wt.join("src/b/index.ts"))?;
    let (g, _) = RustGraph::open_or_sync(&w.hub, &id)?;
    assert_eq!(count_rows(&g, sql)?, 1);
    drop(g);
    fs::write(wt.join("src/b/index.ts"), "export function foo(){}")?;
    let (g, _) = RustGraph::open_or_sync(&w.hub, &id)?;
    assert_eq!(count_rows(&g, sql)?, 2);
    Ok(())
}
#[test]
fn phase1_noise_with_side_effect_import() -> T3Result<()> {
    let (_w, g) = fixture(&[(
        "app.ts",
        "import './init'; String(1); console.log(1); function parseInt(){} parseInt();",
    )])?;
    assert_eq!(
        count_rows(&g, "SELECT count(*) FROM cg_edges WHERE edge_kind='calls'")?,
        1
    );
    edge(&g, "calls", "parseInt", Some("parseInt"), None)
}

#[test]
fn r1_receivers() -> T3Result<()> {
    let (_w, g) = fixture(&[
        (
            "a.ts",
            "class CheckoutPanel {submitOrder(){}} function loose(panel){panel.submitOrder()} function typed(panel: CheckoutPanel){panel.submitOrder()} const p = new CheckoutPanel(); p.submitOrder();",
        ),
        (
            "a.rs",
            "struct Store; impl Store {fn open_db(&self){}} fn a(){let s=Store; s.open_db()} fn b(mut s: &crate::store::Store){s.open_db()} fn c(){let s=Store::new(); s.open_db()}",
        ),
        (
            "a.py",
            "class SyncWorker:\n def run_sync(self): pass\nw = SyncWorker()\nw.run_sync()",
        ),
        (
            "a.go",
            "package a\ntype Store struct{}\nfunc (s *Store) Open(){}\nfunc f(s *Store){s.Open()}",
        ),
    ])?;
    edge(
        &g,
        "calls",
        "submitOrder",
        Some("CheckoutPanel.submitOrder"),
        None,
    )?;
    edge(
        &g,
        "calls",
        "CheckoutPanel.submitOrder",
        Some("CheckoutPanel.submitOrder"),
        None,
    )?;
    assert_eq!(g.callers("CheckoutPanel.submitOrder", 1, 10)?.len(), 3);
    assert_eq!(
        g.search("CheckoutPanel.submitOrder", None, None, 1)?[0].caller_count,
        3
    );
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_edges WHERE dst_name='Store::open_db' AND dst_symbol_id IS NOT NULL"
        )?,
        3
    );
    edge(
        &g,
        "calls",
        "SyncWorker.run_sync",
        Some("SyncWorker.run_sync"),
        None,
    )?;
    edge(&g, "calls", "Store::Open", Some("Store::Open"), None)
}
#[test]
fn r1_facades() -> T3Result<()> {
    let (_w, g) = fixture(&[
        (
            "crates/lib-x/src/store.rs",
            "mod resolve; pub fn lookup(){}",
        ),
        ("crates/lib-x/src/store/resolve.rs", "fn internal(){}"),
        (
            "crates/lib-x/src/lib.rs",
            "pub use crate::store::lookup; fn here(){lookup()}",
        ),
        (
            "crates/client/src/lib.rs",
            "use lib_x::lookup as find; fn run(){find()}",
        ),
        ("pkg/__init__.py", "from .mod import job"),
        ("pkg/mod.py", "def job(): pass"),
        ("main.py", "from pkg import job as task\ntask()"),
    ])?;
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_edges WHERE dst_rel_path='crates/lib-x/src/store/resolve.rs'"
        )?,
        1
    );
    for name in ["lookup", "find"] {
        edge(
            &g,
            "calls",
            name,
            Some("lookup"),
            Some("crates/lib-x/src/store.rs"),
        )?;
    }
    edge(&g, "calls", "task", Some("job"), Some("pkg/mod.py"))
}
#[test]
fn r1_generic_chains() -> T3Result<()> {
    let (_w, g) = fixture(&[
        (
            "a.ts",
            "function load(client){client.get<User>('/api/users').then(render)}",
        ),
        (
            "a.rs",
            "fn main(){conn.query_row::<String, _, _>(\"SELECT id FROM ledger_entries\", [], |r| decode(r)).map_err(sqlite_err);}",
        ),
    ])?;
    for (kind, n) in [
        ("route_handler", "/api/users"),
        ("calls", "then"),
        ("calls", "get"),
        ("calls", "query_row"),
        ("calls", "decode"),
        ("sql_table", "ledger_entries"),
    ] {
        edge(&g, kind, n, None, None)?;
    }
    Ok(())
}
#[test]
fn r1_overlay_generation() -> T3Result<()> {
    let w = TempWorkspace::new("generation")?;
    w.init_git()?;
    w.write("src/b/index.ts", "export function target(){}")?;
    w.git(&["add", "."])?;
    w.git(&["commit", "-qm", "fixture"])?;
    let wt = w.root.with_file_name("overlay");
    w.git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "overlay",
        &wt.to_string_lossy(),
    ])?;
    fs::create_dir_all(wt.join("src/a"))?;
    fs::write(
        wt.join("src/a/index.ts"),
        "import {target} from '../b'; target()",
    )?;
    let id = VerifiedProjectIdentity::bind(&wt)?;
    let (g, _) = RustGraph::open_or_sync(&w.hub, &id)?;
    edge(&g, "calls", "target", Some("target"), None)?;
    drop(g);
    let new = "import {dep} from '../c';\nexport function target(){dep()}";
    w.write("src/c/index.ts", "export function dep(){}")?;
    fs::create_dir_all(wt.join("src/c"))?;
    fs::write(wt.join("src/c/index.ts"), "export function dep(){}")?;
    w.write("src/b/index.ts", new)?;
    fs::write(wt.join("src/b/index.ts"), new)?;
    drop(RustGraph::open_or_sync(
        &w.hub,
        &VerifiedProjectIdentity::bind(&w.root)?,
    )?);
    let (g, r) = RustGraph::open_or_sync(&w.hub, &id)?;
    assert_eq!(r.indexed_files, 0);
    edge(&g, "calls", "target", Some("target"), None)?;
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_edges e LEFT JOIN cg_symbols s ON s.id=e.dst_symbol_id WHERE e.dst_symbol_id IS NOT NULL AND s.id IS NULL"
        )?,
        0
    );
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_meta WHERE key LIKE 'wt_base_sync_gen:%' AND value=(SELECT value FROM cg_meta WHERE key='base_sync_gen')"
        )?,
        1
    );
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_module_deps WHERE src_module='src/b' AND dst_module='src/c'"
        )?,
        2
    );
    Ok(())
}
#[test]
fn r1_no_fake_struct() -> T3Result<()> {
    let (_w, g) = fixture(&[
        ("src/ext.rs", "pub struct ExternalType;"),
        ("src/fmt.rs", "impl Display for ExternalType {}"),
        (
            "src/lib.rs",
            "mod a {struct Local; impl Display for Local {}} mod b {struct Local; impl Display for Local {}}",
        ),
    ])?;
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_symbols WHERE name='ExternalType'"
        )?,
        1
    );
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_symbols_fts WHERE name='ExternalType'"
        )?,
        1
    );
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(DISTINCT src_symbol_id) FROM cg_edges WHERE edge_kind='implements' AND src_rel_path='src/lib.rs'"
        )?,
        2
    );
    Ok(())
}
#[test]
fn r1_receiver_shadow() -> T3Result<()> {
    let (_w, g) = fixture(&[(
        "a.rs",
        "struct Old; impl Old {fn run(&self){}} fn test(s:&Old){let s=unknown();s.run();}",
    )])?;
    edge(&g, "calls", "run", Some("Old::run"), None)
}

#[test]
fn r2_worktree_edited_callee_keeps_inherited_callers() -> T3Result<()> {
    let w = TempWorkspace::new("r2-wt-callee")?;
    w.init_git()?;
    w.write("src/leaf.rs", "pub fn leaf_check() -> bool { true }\n")?;
    w.write(
        "src/engine.rs",
        "use crate::leaf::leaf_check;\npub fn verify_balance() -> bool { leaf_check() }\n",
    )?;
    w.write(
        "src/handler.rs",
        "use crate::engine::verify_balance;\npub fn handle_checkout() -> bool { verify_balance() }\n",
    )?;
    w.git(&["add", "."])?;
    w.git(&["commit", "-qm", "base"])?;
    let wt = w.root.with_file_name("r2-wt-callee-overlay");
    w.git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "r2-wt-callee-overlay",
        &wt.to_string_lossy(),
    ])?;

    // Sync base and initial worktree first.
    let wt_id = VerifiedProjectIdentity::bind(&wt)?;
    drop(RustGraph::open_or_sync(&w.hub, &wt_id)?);

    // Edit ONLY src/engine.rs in worktree (shifting line_start so symbol_id changes); leave src/handler.rs untouched.
    fs::write(
        wt.join("src/engine.rs"),
        "use crate::leaf::leaf_check;\n// shifted line 1\n// shifted line 2\npub fn verify_balance() -> bool {\n    leaf_check()\n}\n",
    )?;
    let (g, _) = RustGraph::open_or_sync(&w.hub, &wt_id)?;

    let callers = g.callers("verify_balance", 2, 20)?;
    assert!(
        callers
            .iter()
            .any(|e| e.src_name.contains("handle_checkout")),
        "inherited caller must survive editing callee file in worktree: {callers:?}"
    );
    let impact = g.impact("verify_balance", 2)?;
    assert!(
        impact.affected_files.contains(&"src/handler.rs".to_owned()),
        "impact must include unmodified caller file: {impact:?}"
    );
    let hits = g.search("verify_balance", Some("rust"), None, 5)?;
    let vb = hits
        .iter()
        .find(|h| h.name == "verify_balance")
        .ok_or_else(|| t3_core::T3Error::Other("missing verify_balance".to_owned()))?;
    assert!(
        vb.caller_count >= 1,
        "caller_count must include inherited callers: {vb:?}"
    );
    let callees = g.callees("handle_checkout", 2, 20)?;
    assert!(
        callees
            .iter()
            .any(|e| e.dst_name == "leaf_check" && e.depth == 2),
        "depth-2 callees must cross from untouched base file into edited worktree file: {callees:?}"
    );
    let skel = g.project_skeleton(6, 10)?;
    assert!(
        skel.hub_symbols
            .iter()
            .any(|h| h.contains("verify_balance (src/engine.rs:4,")),
        "project_skeleton hub_symbols must point to live worktree line: {:?}",
        skel.hub_symbols
    );

    // Tombstone-deleting src/engine.rs must exclude it from hub_symbols and stop depth-2 callees.
    drop(g);
    fs::remove_file(wt.join("src/engine.rs"))?;
    let (g, _) = RustGraph::open_or_sync(&w.hub, &wt_id)?;
    let skel2 = g.project_skeleton(6, 10)?;
    assert!(
        !skel2
            .hub_symbols
            .iter()
            .any(|h| h.contains("verify_balance")),
        "tombstoned symbol must not remain in hub_symbols: {:?}",
        skel2.hub_symbols
    );
    let callees2 = g.callees("handle_checkout", 2, 20)?;
    assert!(
        !callees2.iter().any(|e| e.dst_name == "leaf_check"),
        "tombstoned file must not be traversed at depth 2: {callees2:?}"
    );
    Ok(())
}

#[test]
fn r2_incoming_edges_uses_index_no_table_scan() -> T3Result<()> {
    let (_w, g) = fixture(&[
        ("src/a.rs", "pub fn alpha_target() {}\n"),
        (
            "src/b.rs",
            "use crate::a::alpha_target;\npub fn caller_fn() { alpha_target(); }\n",
        ),
    ])?;
    let hits = g.search("alpha_target", Some("rust"), None, 5)?;
    let sym = hits
        .first()
        .ok_or_else(|| t3_core::T3Error::Other("missing alpha_target".to_owned()))?;
    let (resolved_plan, unresolved_plan) = crate::query::explain_incoming_edge_plans(
        &g.conn,
        &g.storage_wt(),
        &sym.id,
        &sym.name,
        g.has_qualifier(),
    )?;
    assert!(!resolved_plan.is_empty() && !unresolved_plan.is_empty());
    assert!(
        resolved_plan
            .iter()
            .any(|p| p.contains("USING INDEX idx_cg_edges_dst_id")),
        "resolved query must use idx_cg_edges_dst_id: {resolved_plan:?}"
    );
    assert!(
        !resolved_plan
            .iter()
            .any(|p| p.contains("SCAN e") || p.contains("SCAN cg_edges")),
        "resolved query must not table-scan cg_edges: {resolved_plan:?}"
    );
    assert!(
        unresolved_plan
            .iter()
            .any(|p| p.contains("USING INDEX idx_cg_edges_dst_name")),
        "unresolved fallback must use idx_cg_edges_dst_name (never NULL scan on dst_id): {unresolved_plan:?}"
    );
    assert!(
        !unresolved_plan.iter().any(|p| p.contains("SCAN e")
            || p.contains("SCAN cg_edges")
            || p.contains("idx_cg_edges_dst_id")),
        "unresolved fallback must not table-scan or scan NULL bucket of idx_cg_edges_dst_id: {unresolved_plan:?}"
    );
    Ok(())
}

#[test]
fn r2_worktree_removed_base_symbol_resolves_overlay() -> T3Result<()> {
    let w = TempWorkspace::new("r2-wt-removed-base")?;
    w.init_git()?;
    w.write("src/a/x.rs", "pub fn choose() -> u32 { 1 }\n")?;
    w.write("src/b/x.rs", "pub fn choose() -> u32 { 2 }\n")?;
    w.git(&["add", "."])?;
    w.git(&["commit", "-qm", "base"])?;
    let wt = w.root.with_file_name("r2-wt-removed-base-overlay");
    w.git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "r2-wt-removed-base-overlay",
        &wt.to_string_lossy(),
    ])?;
    fs::write(wt.join("src/main.rs"), "pub fn entry() { choose(); }\n")?;

    let wt_id = VerifiedProjectIdentity::bind(&wt)?;
    let (g, _) = RustGraph::open_or_sync(&w.hub, &wt_id)?;
    // Initially ambiguous between src/a/x.rs and src/b/x.rs.
    let initial = g.callees("entry", 1, 10)?;
    assert!(
        initial
            .iter()
            .any(|e| e.dst_name == "choose" && e.dst_symbol_id.is_none()),
        "expected initially ambiguous choose edge: {initial:?}"
    );
    drop(g);

    // Case 1: first-time override of base file src/a/x.rs removing choose().
    fs::write(wt.join("src/a/x.rs"), "pub fn other_fn() -> u32 { 9 }\n")?;
    let (g, _) = RustGraph::open_or_sync(&w.hub, &wt_id)?;
    let after_override = g.callees("entry", 1, 10)?;
    assert!(
        after_override
            .iter()
            .any(|e| e.dst_name == "choose" && e.dst_rel_path.as_deref() == Some("src/b/x.rs")),
        "first-time override removing conflicting base symbol must resolve overlay edge: {after_override:?}"
    );
    drop(g);

    // Restore ambiguity by reverting src/a/x.rs to base, then Case 2: tombstone-delete src/a/x.rs.
    fs::write(wt.join("src/a/x.rs"), "pub fn choose() -> u32 { 1 }\n")?;
    drop(RustGraph::open_or_sync(&w.hub, &wt_id)?);
    fs::remove_file(wt.join("src/a/x.rs"))?;
    let (g, _) = RustGraph::open_or_sync(&w.hub, &wt_id)?;
    let after_delete = g.callees("entry", 1, 10)?;
    assert!(
        after_delete
            .iter()
            .any(|e| e.dst_name == "choose" && e.dst_rel_path.as_deref() == Some("src/b/x.rs")),
        "tombstone-deleting conflicting base file must resolve overlay edge: {after_delete:?}"
    );
    Ok(())
}

#[test]
fn r2_go_multifile_pkg_delete_clears_module_deps() -> T3Result<()> {
    let w = TempWorkspace::new("r2-go-pkg-del")?;
    w.write(
        "cmd/main.go",
        "package main\nimport \"example.com/p/store\"\nfunc main() { store.Open() }\n",
    )?;
    w.write("store/a.go", "package store\nfunc Open() {}\n")?;
    w.write("store/b.go", "package store\nfunc Close() {}\n")?;
    let id = VerifiedProjectIdentity::bind(&w.root)?;
    let (g, _) = RustGraph::open_or_sync(&w.hub, &id)?;
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_module_deps WHERE src_module='cmd' AND dst_module='store'"
        )?,
        1
    );
    drop(g);

    // Delete entire multi-file Go package store/*.go and incrementally sync.
    fs::remove_file(w.root.join("store/a.go"))?;
    fs::remove_file(w.root.join("store/b.go"))?;
    let (g, _) = RustGraph::open_or_sync(&w.hub, &id)?;
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_module_deps WHERE src_module='cmd' AND dst_module='store'"
        )?,
        0,
        "deleting multi-file Go package must clear ghost module deps"
    );
    Ok(())
}

#[test]
fn r2_rust_wildcard_reexport_resolves_lookup() -> T3Result<()> {
    let (_w, g) = fixture(&[
        ("crates/lib-x/src/sub.rs", "pub fn lookup() -> u32 { 1 }\n"),
        (
            "crates/lib-x/src/lib.rs",
            "mod sub;\npub use crate::sub::*;\n",
        ),
        ("crates/other/src/lib.rs", "pub fn lookup() -> u32 { 2 }\n"),
        (
            "crates/client/src/lib.rs",
            "use lib_x::lookup;\npub fn run_client() -> u32 { lookup() }\n",
        ),
    ])?;
    let callees = g.callees("run_client", 1, 10)?;
    assert!(
        callees.iter().any(|e| {
            e.dst_name == "lookup" && e.dst_rel_path.as_deref() == Some("crates/lib-x/src/sub.rs")
        }),
        "pub use crate::sub::*; must traverse wildcard re-export: {callees:?}"
    );
    Ok(())
}

#[test]
fn r3_python_wildcard_import_and_reexport() -> T3Result<()> {
    let (_w, g) = fixture(&[
        ("pkg/mod.py", "def exported_fn():\n    return 1\n"),
        ("pkg/__init__.py", "from .mod import *\n"),
        ("other/mod.py", "def exported_fn():\n    return 2\n"),
        (
            "app/main.py",
            "from pkg import exported_fn\ndef run_app():\n    return exported_fn()\n",
        ),
        (
            "cyc_a/a.py",
            "from cyc_b.b import *\ndef alpha():\n    return beta()\n",
        ),
        (
            "cyc_b/b.py",
            "from cyc_a.a import *\ndef beta():\n    return alpha()\n",
        ),
    ])?;
    let callees = g.callees("run_app", 1, 10)?;
    assert!(
        callees
            .iter()
            .any(|e| e.dst_name == "exported_fn" && e.dst_rel_path.as_deref() == Some("pkg/mod.py")),
        "from .mod import * in __init__.py must re-export symbols: {callees:?}"
    );
    let cycles = g.detect_cycles()?;
    assert!(
        cycles
            .iter()
            .any(|c| c.modules.contains(&"cyc_a".to_owned())
                && c.modules.contains(&"cyc_b".to_owned())),
        "from ... import * between modules must be detected by detect_cycles: {cycles:?}"
    );
    Ok(())
}

#[test]
fn r3_python_src_layout_absolute_import_and_cycles() -> T3Result<()> {
    let (_w, g) = fixture(&[
        (
            "src/mod_a/a.py",
            "from mod_b.b import beta_fn as bf\nimport mod_b.b as mb\ndef alpha_fn():\n    bf()\n    return mb.beta_fn()\n",
        ),
        (
            "src/mod_b/b.py",
            "from mod_a.a import alpha_fn\ndef beta_fn():\n    return alpha_fn()\n",
        ),
        ("src/other/c.py", "def beta_fn():\n    return 0\n"),
    ])?;
    let callees = g.callees("alpha_fn", 1, 20)?;
    assert!(
        callees
            .iter()
            .any(|e| e.dst_name == "bf" && e.dst_rel_path.as_deref() == Some("src/mod_b/b.py")),
        "src/ layout alias call bf() must resolve to src/mod_b/b.py: {callees:?}"
    );
    assert!(
        callees.iter().any(|e| {
            e.dst_name == "mb.beta_fn" && e.dst_rel_path.as_deref() == Some("src/mod_b/b.py")
        }),
        "src/ layout module alias call mb.beta_fn() must resolve to src/mod_b/b.py: {callees:?}"
    );
    let callers = g.callers("src/mod_b/b.py", 1, 20)?;
    assert!(
        callers.iter().any(|e| e.src_rel_path == "src/mod_a/a.py"),
        "callers of src/mod_b/b.py must include src/mod_a/a.py: {callers:?}"
    );
    let cycles = g.detect_cycles()?;
    assert!(
        cycles
            .iter()
            .any(|c| c.modules.contains(&"src/mod_a".to_owned())
                && c.modules.contains(&"src/mod_b".to_owned())),
        "src/ layout absolute imports must populate cg_module_deps and detect cycles: {cycles:?}"
    );
    Ok(())
}

#[test]
fn batch15_rust_paths() -> T3Result<()> {
    let (_w, g) = fixture(&[
        ("src/m/lib.rs", "pub fn parse(){}"),
        ("src/sub/m.rs", "pub fn parse(){}"),
        (
            "src/sub/app.rs",
            "use super::m::{self, parse as read}; fn one(){read();} fn two(){crate::m::parse();} fn three(){super::m::parse();} fn four(){m::parse();}",
        ),
        (
            "src/sub/lib.rs",
            "use m::parse as local; fn five(){local();}",
        ),
    ])?;
    for f in ["one", "two", "three", "four", "five"] {
        let path = if f == "two" {
            "src/m/lib.rs"
        } else {
            "src/sub/m.rs"
        };
        let calls = g.callees(f, 1, 10)?;
        assert!(
            calls
                .iter()
                .any(|e| e.dst_name == "parse" && e.dst_rel_path.as_deref() == Some(path)),
            "{f} {calls:?}"
        );
    }
    Ok(())
}

#[test]
fn batch15_rust_trait_and_construction() -> T3Result<()> {
    let (_w, g) = fixture(&[(
        "lib.rs",
        "trait Act<T>{fn act(&self);} struct Item<T>{v:T} impl<T> Act<T> for Item<T>{fn act(&self){self.help()}} impl<T> Item<T>{fn help(&self){}} struct Other; impl Other{fn act(&self){}} fn uf(x:Item<i32>){<Item<i32> as Act<i32>>::act(&x)} fn lit(){(&Item{v:1}).act()} fn bound(){let x=Item{v:1}; x.act()}",
    )])?;
    let item_refs = g.callers("Item", 1, 20)?;
    for f in ["uf", "lit", "bound"] {
        let c = g.callees(f, 1, 20)?;
        assert!(
            c.iter().any(|e| e.edge_kind == "calls"
                && e.dst_name == "Item::act"
                && e.dst_symbol_id.is_some()),
            "{c:?}"
        );
        assert!(!c.iter().any(|e| e.edge_kind == "type_ref"), "{c:?}");
        assert!(
            item_refs
                .iter()
                .any(|e| e.edge_kind == "type_ref" && e.src_name == f && e.dst_symbol_id.is_some()),
            "{item_refs:?}"
        );
    }
    edge(&g, "type_ref", "Act", Some("Act"), None)?;
    edge(&g, "implements", "Act", Some("Act"), None)?;
    edge(&g, "calls", "Item::help", Some("Item::help"), None)
}

#[test]
fn batch15_canonical_aliases() -> T3Result<()> {
    let (_w, g) = fixture(&[
        ("a.ts", "export function target(){}"),
        (
            "b.ts",
            "import {target as renamed} from './a'; function entry(){renamed()}",
        ),
        ("a.py", "def work(): pass"),
        ("b.py", "from a import work as go\ndef start(): go()"),
    ])?;
    for (from, to) in [("entry", "target"), ("start", "work")] {
        for edges in [g.callees(from, 1, 10)?, g.callers(to, 1, 10)?] {
            assert!(
                edges.iter().any(|e| e.edge_kind == "calls"
                    && e.dst_name == to
                    && e.dst_symbol_id.is_some()),
                "{edges:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn batch15_python_dispatch() -> T3Result<()> {
    let (_w, g) = fixture(&[(
        "x.py",
        "class Base:\n def run(self): pass\nclass Other:\n def run(self): pass\nclass Mid(Base): pass\nclass Child(Mid):\n def go(self):\n  super().run()\n  after()\n @classmethod\n def via(cls): cls.run()\n @staticmethod\n def static(cls): cls.run()\ndef after(): pass",
    )])?;
    for f in ["Child.go", "Child.via"] {
        let c = g.callees(f, 1, 10)?;
        assert!(
            c.iter()
                .any(|e| e.dst_name == "Base.run" && e.dst_symbol_id.is_some()),
            "{c:?}"
        );
    }
    edge(&g, "calls", "after", Some("after"), None)?;
    assert!(
        !g.callees("Child.static", 1, 10)?
            .iter()
            .any(|e| e.dst_name == "Base.run")
    );
    Ok(())
}

#[test]
fn batch15_python_exports_and_decorators() -> T3Result<()> {
    let (_w, g) = fixture(&[
        (
            "pkg/__init__.py",
            "from .api import handler as public_handler",
        ),
        (
            "pkg/api.py",
            "@app.get('/path')\ndef handler(): pass\ndef get(): pass",
        ),
    ])?;
    assert_eq!(g.search("app.get", None, None, 1)?[0].name, "handler");
    assert!(
        g.search("public_handler", None, None, 5)?
            .iter()
            .any(|s| s.name == "public_handler" && s.is_exported)
    );
    edge(&g, "route_handler", "/path", None, None)?;
    edge(&g, "references", "app.get", None, None)?;
    edge(
        &g,
        "imports",
        "export:handler",
        Some("handler"),
        Some("pkg/api.py"),
    )
}

#[test]
fn batch15_commonjs() -> T3Result<()> {
    let (_w, g) = fixture(&[
        ("a.js", "function parse(){} function run(){}"),
        ("b.js", "function parse(){} function run(){}"),
        (
            "app.js",
            "const {parse: read, run}=require('./a'); const b=require('./b'); function entry(){read();run();b.parse();}",
        ),
    ])?;
    edge(&g, "calls", "read", Some("parse"), Some("a.js"))?;
    edge(&g, "calls", "run", Some("run"), Some("a.js"))?;
    edge(&g, "calls", "b.parse", Some("parse"), Some("b.js"))
}

#[test]
fn batch15_ts_inheritance() -> T3Result<()> {
    let (_w, g) = fixture(&[(
        "x.ts",
        "interface Runner { run():void } interface Audited extends Runner {} class Base {run(){}} class Child extends Base implements Audited {via(){this.run()}} class Other {run(){}} function direct(){new Child().run()} function bound(){const c=new Child(); const {run}=c; run()}",
    )])?;
    for f in ["direct", "bound", "Child.via"] {
        let c = g.callees(f, 1, 10)?;
        assert!(
            c.iter()
                .any(|e| e.dst_name == "Base.run" && e.dst_symbol_id.is_some()),
            "{c:?}"
        );
    }
    assert!(
        g.impact("Runner", 3)?
            .affected_symbols
            .iter()
            .any(|e| e.src_name == "Child")
    );
    Ok(())
}

#[test]
fn batch15_go_receivers() -> T3Result<()> {
    let (_w, g) = fixture(&[
        (
            "lib/pkg/store/api.go",
            "package store\ntype Store struct{}\nfunc (s Store) Open(){}",
        ),
        (
            "other/api.go",
            "package other\ntype Store struct{}\nfunc (s Store) Open(){}",
        ),
        (
            "main.go",
            "package main\nimport st \"example.com/pkg/store\"\ntype Runner interface{Open()}\nfunc enter(r Runner){r.Open()}\nfunc direct(){(&st.Store{}).Open()}\nfunc bound(){s:=&st.Store{};s.Open()}",
        ),
    ])?;
    edge(
        &g,
        "calls",
        "Runner::Open",
        Some("Runner::Open"),
        Some("main.go"),
    )?;
    let store_refs = g.callers("Store", 1, 20)?;
    for f in ["direct", "bound"] {
        let c = g.callees(f, 1, 10)?;
        assert!(
            c.iter().any(|e| e.edge_kind == "calls"
                && e.dst_rel_path.as_deref() == Some("lib/pkg/store/api.go")),
            "{c:?}"
        );
        assert!(!c.iter().any(|e| e.edge_kind == "type_ref"), "{c:?}");
        assert!(
            store_refs.iter().any(|e| e.edge_kind == "type_ref"
                && e.src_name == f
                && e.dst_rel_path.as_deref() == Some("lib/pkg/store/api.go")),
            "{store_refs:?}"
        );
    }
    Ok(())
}

#[test]
fn batch15_sql_statements() -> T3Result<()> {
    let (_w, g) = fixture(&[
        (
            "schema.sql",
            "CREATE TABLE users(id int); CREATE TABLE orders(id int);",
        ),
        (
            "q.sql",
            "/* CREATE TABLE fake(x); */ SELECT '--; FROM bogus', \"a--b\" FROM users JOIN orders ON 1; -- FROM nope\nUPDATE users SET id=2; DELETE FROM users; INSERT INTO users VALUES(1);",
        ),
        (
            "migration.sql",
            "ALTER TABLE users ADD x int; CREATE INDEX idx ON users(id);",
        ),
        (
            "v.sql",
            "CREATE VIEW v AS SELECT * FROM users; CREATE FUNCTION f() RETURNS int AS $$ SELECT id FROM users; $$ LANGUAGE sql; CREATE PROCEDURE p() AS BEGIN DELETE FROM users; END;",
        ),
    ])?;
    let impact = g.impact("users", 2)?;
    for path in ["q.sql", "migration.sql", "v.sql"] {
        assert!(
            impact.affected_files.iter().any(|p| p == path),
            "{impact:?}"
        );
        assert!(
            g.search("users", Some("sql"), None, 20)?
                .iter()
                .any(|s| s.rel_path == path)
        );
    }
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_edges WHERE edge_kind='sql_table' AND dst_name='users' AND dst_symbol_id IS NOT NULL"
        )?,
        9
    );
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_edges WHERE dst_name IN ('bogus','nope')"
        )?,
        0
    );
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_symbols WHERE name IN ('f','p') AND kind='function'"
        )?,
        2
    );
    Ok(())
}

#[test]
fn batch15_language_and_import_noise() -> T3Result<()> {
    let (_w, g) = fixture(&[
        ("a.rs", "pub fn only_rs(){}"),
        ("b.rs", "use crate::a::only_rs;"),
        ("c.js", "function leaked(){only_rs()}"),
        ("d.py", "def wrong(): only_rs()"),
    ])?;
    let hit = &g.search("only_rs", Some("rust"), None, 1)?[0];
    assert!(g.callers(&hit.id, 1, 10)?.is_empty());
    assert_eq!(hit.caller_count, 0);
    assert!(g.impact("only_rs", 2)?.affected_symbols.is_empty());
    Ok(())
}

#[test]
fn batch15_impact_members() -> T3Result<()> {
    let (_w, g) = fixture(&[
        ("api.ts", "export class Store {open(){}}"),
        (
            "use.ts",
            "import {Store} from './api'; function useIt(s:Store){s.open()}",
        ),
    ])?;
    let hit = &g.search("Store", None, None, 1)?[0];
    for name in ["Store", &hit.id] {
        let report = g.impact(name, 1)?;
        assert!(report.matched_symbols.iter().any(|s| s.id == hit.id));
        assert!(
            report
                .affected_symbols
                .iter()
                .any(|e| e.src_name == "useIt" && e.edge_kind == "calls"),
            "{report:?}"
        );
    }
    Ok(())
}

#[test]
fn batch15_incremental_qualified_targets() -> T3Result<()> {
    let (w, g) = fixture(&[
        ("src/lib.rs", "fn entry(){crate::child::work();}"),
        ("base.ts", "export class Base {}"),
        (
            "child.ts",
            "import {Base} from './base'; export class Child extends Base {}",
        ),
        (
            "entry.ts",
            "import {Child} from './child'; function go(c:Child){c.run()}",
        ),
    ])?;
    drop(g);
    w.write("src/child.rs", "pub fn work(){}")?;
    w.write("base.ts", "export class Base {run(){}}")?;
    let (g, _) = RustGraph::open_or_sync(&w.hub, &VerifiedProjectIdentity::bind(&w.root)?)?;
    edge(
        &g,
        "calls",
        "crate::child::work",
        Some("work"),
        Some("src/child.rs"),
    )?;
    edge(&g, "calls", "Child.run", Some("Base.run"), Some("base.ts"))
}

#[test]
fn batch15_scoped_receivers_and_super() -> T3Result<()> {
    let (_w, g) = fixture(&[
        (
            "src/a.rs",
            "pub struct Cell{} impl Cell {pub fn read(&self){}}",
        ),
        (
            "src/b.rs",
            "pub struct Cell{} impl Cell {pub fn read(&self){}}",
        ),
        (
            "src/lib.rs",
            "fn f(){let a=crate::a::Cell{}; a.read(); let b=crate::b::Cell{}; b.read();}",
        ),
        (
            "x.ts",
            "class A { run(){} } class B extends A { run(){super.run()} }",
        ),
    ])?;
    let edges = g.callees("f", 1, 20)?;
    for path in ["src/a.rs", "src/b.rs"] {
        assert!(
            edges
                .iter()
                .any(|e| e.edge_kind == "calls" && e.dst_rel_path.as_deref() == Some(path)),
            "{edges:?}"
        );
    }
    assert!(
        g.callees("B.run", 1, 10)?
            .iter()
            .any(|e| e.dst_name == "A.run")
    );
    Ok(())
}

#[test]
fn batch15_sql_literal_noise() -> T3Result<()> {
    let (_w, g) = fixture(&[
        (
            "api.ts",
            "function request(){query(\"SELECT '-- FROM bogus' FROM real_table /* JOIN phantom */\")}",
        ),
        ("schema.sql", "CREATE TABLE real_table(id int);"),
    ])?;
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_edges WHERE edge_kind='sql_table'"
        )?,
        1
    );
    edge(
        &g,
        "sql_table",
        "real_table",
        Some("real_table"),
        Some("schema.sql"),
    )
}

#[test]
fn batch15_typed_chain_and_shadowed_parent() -> T3Result<()> {
    let (_w, g) = fixture(&[
        (
            "a.ts",
            "export class Root {run(){}} export class Leaf extends Root { step():this { return this } }",
        ),
        ("b.ts", "export class Leaf {run(){}}"),
        (
            "c.ts",
            "import {Leaf} from './a'; function chained(){new Leaf().step().run()} function via(x:Leaf){x.run()}",
        ),
    ])?;
    for f in ["via", "chained"] {
        let c = g.callees(f, 1, 10)?;
        assert!(
            c.iter()
                .any(|e| e.dst_name == "Root.run" && e.dst_rel_path.as_deref() == Some("a.ts")),
            "{c:?}"
        );
    }
    Ok(())
}

#[test]
fn batch15_type_impact_bounded() -> T3Result<()> {
    let mut src = String::from("class Large {");
    for i in 0..80 {
        src.push_str(&format!("m{i}(){{}}\n"));
    }
    src.push_str("}\n");
    for i in 0..80 {
        src.push_str(&format!("function f{i}(v:Large){{v.m{i}();}}\n"));
    }
    let (_w, g) = fixture(&[("large.ts", &src)])?;
    let start = std::time::Instant::now();
    let report = g.impact("Large", 3)?;
    eprintln!("impact 80 methods {:?}", start.elapsed());
    assert_eq!(report.affected_symbols.len(), 80);
    Ok(())
}

#[test]
fn batch2_tokens() -> T3Result<()> {
    let (w, g) = fixture(&[(
        "lib.rs",
        "fn handleUserLogin(){} fn open_readonly_offline(){} struct HTTPServer;",
    )])?;
    for (query, name) in [
        ("user login", "handleUserLogin"),
        ("readonly offline", "open_readonly_offline"),
        ("http server", "HTTPServer"),
        ("handleUserLogin", "handleUserLogin"),
        ("open_readonly_offline", "open_readonly_offline"),
        ("HTTPServer", "HTTPServer"),
    ] {
        assert_eq!(
            g.search(query, None, None, 1)?
                .first()
                .map(|h| h.name.as_str()),
            Some(name),
            "{query}"
        );
    }
    let id = VerifiedProjectIdentity::bind(&w.root)?;
    w.write("lib.rs", "fn replaceMe(){}")?;
    let (g, _) = RustGraph::open_or_sync(&w.hub, &id)?;
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_symbols_fts_tokens WHERE cg_symbols_fts_tokens MATCH 'login OR offline OR http'"
        )?,
        0
    );
    fs::remove_file(w.root.join("lib.rs"))?;
    let (g, _) = RustGraph::open_or_sync(&w.hub, &id)?;
    assert_eq!(
        count_rows(&g, "SELECT count(*) FROM cg_symbols_fts_tokens")?,
        0
    );
    Ok(())
}

#[test]
fn batch2_rank() -> T3Result<()> {
    let (_, g) = fixture(&[
        (
            "lib.rs",
            "fn start(){hub()} fn hub(){zcore()} fn zcore(){} fn alone(){}",
        ),
        ("tests.rs", "fn test1(){aaa()} fn test2(){aaa()} fn aaa(){}"),
    ])?;
    assert!(g.project_skeleton(4, 1)?.hub_symbols[0].contains("zcore"));
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_pagerank p JOIN cg_symbols s ON p.symbol_id=s.id WHERE s.name='zcore' AND p.rank>(SELECT rank FROM cg_pagerank JOIN cg_symbols ON symbol_id=id WHERE name='alone')"
        )?,
        1
    );
    Ok(())
}

#[test]
fn batch2_noop() -> T3Result<()> {
    let (w, g) = fixture(&[("lib.rs", "fn a(){}")])?;
    let path = g.db_path();
    let before = fs::metadata(path)?;
    let bytes = fs::read(path)?;
    std::thread::sleep(std::time::Duration::from_millis(12));
    let (_, r) = RustGraph::open_or_sync(&w.hub, &VerifiedProjectIdentity::bind(&w.root)?)?;
    assert_eq!(r.indexed_files, 0);
    assert_eq!(fs::metadata(path)?.modified()?, before.modified()?);
    assert_eq!(fs::metadata(path)?.len(), before.len());
    assert_eq!(bytes, fs::read(path)?);
    Ok(())
}

#[test]
fn batch2_git() -> T3Result<()> {
    let w = TempWorkspace::new("dirty")?;
    w.init_git()?;
    w.write("lib.rs", "fn original(){}")?;
    w.git(&["add", "."])?;
    w.git(&["commit", "-qm", "base"])?;
    let id = VerifiedProjectIdentity::bind(&w.root)?;
    let sync = || RustGraph::open_or_sync(&w.hub, &id);
    sync()?;
    let fixed = std::time::SystemTime::now() - std::time::Duration::from_secs(10);
    for name in ["one", "two"] {
        w.write("lib.rs", &format!("fn {name}(){{}}"))?;
        fs::File::options()
            .write(true)
            .open(w.root.join("lib.rs"))?
            .set_modified(fixed)?;
        let (g, r) = sync()?;
        assert_eq!(r.indexed_files, 1);
        assert_eq!(g.search(name, None, None, 1)?.len(), 1);
    }
    w.git(&["checkout", "--", "lib.rs"])?;
    assert_eq!(sync()?.0.search("original", None, None, 1)?.len(), 1);
    w.write("nested/local.rs", "fn privateThing(){}")?;
    assert_eq!(sync()?.0.status()?.file_count, 2);
    w.write(".gitignore", "nested/\n")?;
    assert_eq!(sync()?.0.status()?.file_count, 1);
    fs::remove_file(w.root.join(".gitignore"))?;
    assert_eq!(sync()?.0.status()?.file_count, 2);
    w.write(".git/info/exclude", "nested/\n")?;
    assert_eq!(sync()?.0.status()?.file_count, 1);
    w.write(".git/info/exclude", "")?;
    w.git(&["mv", "lib.rs", "renamed file.rs"])?;
    let (g, _) = sync()?;
    assert_eq!(
        g.search("original", None, None, 1)?[0].rel_path,
        "renamed file.rs"
    );
    assert_eq!(sync()?.0.status()?.file_count, 2);
    assert_eq!(
        count_rows(
            &sync()?.0,
            "SELECT count(*) FROM cg_meta WHERE key='git_dirty_paths'"
        )?,
        1
    );
    Ok(())
}

#[test]
fn batch2_parallel() -> T3Result<()> {
    let w = TempWorkspace::new("parallel")?;
    let id = VerifiedProjectIdentity::bind(&w.root)?;
    for i in 0..5 {
        w.write(&format!("m{i}.rs"), &format!("fn item{i}(){{item0()}}"))?;
        RustGraph::open_or_sync(&w.hub, &id)?;
    }
    let (g, _) = RustGraph::open_or_sync(&w.hub, &id)?;
    let (cold, _) = RustGraph::open_or_sync(&w.hub.join("cold"), &id)?;
    for sql in [
        "SELECT * FROM cg_symbols ORDER BY id",
        "SELECT * FROM cg_edges ORDER BY id",
        "SELECT symbol_id,rank,community_id FROM cg_pagerank ORDER BY symbol_id",
    ] {
        let dump = |graph: &RustGraph| -> rusqlite::Result<Vec<Vec<rusqlite::types::Value>>> {
            let mut stmt = graph.conn.prepare(sql)?;
            let n = stmt.column_count();
            stmt.query_map([], |row| (0..n).map(|k| row.get(k)).collect())?
                .collect()
        };
        assert_eq!(
            dump(&g).map_err(crate::schema::sqlite_err)?,
            dump(&cold).map_err(crate::schema::sqlite_err)?
        );
    }
    Ok(())
}

#[test]
fn batch2_identifier_boundaries() {
    use crate::store::split_identifier_tokens as split;
    assert_eq!(
        split("XMLHttpRequest/HTTPServer-42.foo_bar::bar"),
        "xml http request server 42 foo bar"
    );
    assert_eq!(split("Z"), "z");
    assert_eq!(split("a_b2_foo99Bar"), "foo 99 bar");
}

#[test]
fn batch2_scale_probe() -> T3Result<()> {
    let w = TempWorkspace::new("scale")?;
    w.init_git()?;
    for i in 0..598 {
        let mut body = String::new();
        for j in 0..22 {
            body.push_str(&format!("fn handleUserLogin{i}_{j}(){{"));
            for k in 1..=4 {
                body.push_str(&format!("handleUserLogin{i}_{}();", (j + k) % 22));
            }
            body.push_str("}\n");
        }
        w.write(&format!("mod{i}.rs"), &body)?;
    }
    w.git(&["add", "."])?;
    w.git(&["commit", "-qm", "base"])?;
    let id = VerifiedProjectIdentity::bind(&w.root)?;
    let (graph, cold) = RustGraph::open_or_sync(&w.hub, &id)?;
    assert_eq!(cold.indexed_files, 598);
    assert_eq!(graph.status()?.symbol_count, 598 * 22);
    assert_eq!(graph.status()?.edge_count, 598 * 22 * 4);
    let (_, noop) = RustGraph::open_or_sync(&w.hub, &id)?;
    assert_eq!((noop.indexed_files, noop.unchanged_files), (0, 598));
    w.write("mod1.rs", "fn changed(){}")?;
    let (_, inc) = RustGraph::open_or_sync(&w.hub, &id)?;
    assert_eq!((inc.indexed_files, inc.unchanged_files), (1, 597));
    let mut times = Vec::new();
    for _ in 0..20 {
        let start = std::time::Instant::now();
        assert_eq!(graph.search("user login", None, None, 10)?.len(), 10);
        times.push(start.elapsed());
    }
    times.sort();
    eprintln!(
        "cold={} noop={} inc={} query50={:?} query95={:?}",
        cold.elapsed_ms, noop.elapsed_ms, inc.elapsed_ms, times[9], times[18]
    );
    Ok(())
}

#[test]
fn batch2_duplicated_same_line_symbol_cleanup() -> T3Result<()> {
    let (w, _g) = fixture(&[("lib.rs", "fn processUser(){} fn processUser(){}")])?;
    fs::remove_file(w.root.join("lib.rs"))?;
    let (g, _) = RustGraph::open_or_sync(&w.hub, &VerifiedProjectIdentity::bind(&w.root)?)?;
    assert_eq!(
        count_rows(&g, "SELECT count(*) FROM cg_symbols_fts_tokens")?,
        0
    );
    Ok(())
}

#[test]
fn batch2_overlay_ranks_and_tokens() -> T3Result<()> {
    let w = TempWorkspace::new("overlay-rank")?;
    w.init_git()?;
    w.write(
        "lib.rs",
        "fn start(){processUser()} fn again(){processUser()}",
    )?;
    w.write("helper.rs", "fn processUser(){}")?;
    w.write("old.rs", "fn oldWidget(){}")?;
    w.git(&["add", "."])?;
    w.git(&["commit", "-qm", "base"])?;
    let wt = w.hub.join("feature");
    w.git(&["worktree", "add", "-qb", "feature", &wt.to_string_lossy()])?;
    fs::write(
        wt.join("helper.rs"),
        "fn processUser(){newWidget()} fn newWidget(){}",
    )?;
    fs::remove_file(wt.join("old.rs"))?;
    let base = VerifiedProjectIdentity::bind(&w.root)?;
    let overlay = VerifiedProjectIdentity::bind(&wt)?;
    let (g, _) = RustGraph::open_or_sync(&w.hub, &base)?;
    let (o, _) = RustGraph::open_or_sync(&w.hub, &overlay)?;
    assert!(
        o.search("old widget", None, None, 10)?
            .iter()
            .all(|h| h.name != "oldWidget")
    );
    assert_eq!(o.search("new widget", None, None, 1)?[0].name, "newWidget");
    assert!(
        g.search("new widget", None, None, 10)?
            .iter()
            .all(|h| h.name != "newWidget")
    );
    assert_eq!(
        count_rows(
            &o,
            "SELECT count(*) FROM cg_pagerank p JOIN cg_symbols s ON p.symbol_id=s.id WHERE p.worktree_id<>'' AND s.worktree_id='' AND s.rel_path IN ('old.rs','helper.rs')"
        )?,
        0
    );
    assert_eq!(
        count_rows(
            &o,
            "SELECT count(*) FROM cg_pagerank p JOIN cg_symbols s ON p.symbol_id=s.id WHERE p.worktree_id<>'' AND s.name='processUser' AND p.rank>(SELECT rank FROM cg_pagerank JOIN cg_symbols ON symbol_id=id WHERE cg_pagerank.worktree_id<>'' AND name='start')"
        )?,
        1
    );
    assert!(
        o.project_skeleton(4, 4)?
            .hub_symbols
            .iter()
            .any(|h| h.contains("processUser") && h.contains("2 refs"))
    );
    Ok(())
}

#[test]
fn polish_rust_local_root() -> T3Result<()> {
    let (_, g) = fixture(&[
        ("pkg/alpha.rs", "pub fn parse(){}"),
        ("pkg/gamma.rs", "pub fn handle(){}"),
        (
            "pkg/app.rs",
            "use crate::alpha::parse as alias; fn run(){ alias(); crate::gamma::handle(); }",
        ),
        ("other.rs", "pub fn handle(){}"),
    ])?;
    edge(&g, "calls", "alias", Some("parse"), Some("pkg/alpha.rs"))?;
    let calls = g.callees("run", 1, 8)?;
    assert!(
        calls
            .iter()
            .any(|e| e.dst_rel_path.as_deref() == Some("pkg/gamma.rs")),
        "{calls:?}"
    );
    Ok(())
}

#[test]
fn polish_abstract_impact() -> T3Result<()> {
    let (_w, g) = fixture(&[
        (
            "lib.ts",
            "export abstract class BaseProcessor<T> { protected submit(x:T){} } export class Child extends BaseProcessor<string>{ run(){this.submit('a')} }",
        ),
        (
            "app.ts",
            "import {Child} from './lib'; export function start(){ return new Child(); }",
        ),
    ])?;
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_edges e JOIN cg_symbols s ON s.id=e.dst_symbol_id WHERE e.edge_kind='calls' AND s.name='submit' AND s.qualified_name LIKE 'BaseProcessor%'"
        )?,
        1
    );
    assert!(
        !g.impact("BaseProcessor", 2)?
            .affected_files
            .iter()
            .any(|p| p == "app.ts")
    );
    assert!(
        g.impact("Child", 1)?
            .affected_files
            .iter()
            .any(|p| p == "app.ts")
    );
    assert!(
        !g.callees("start", 1, 8)?
            .iter()
            .any(|e| e.edge_kind == "type_ref")
    );
    Ok(())
}

#[test]
fn polish_interpolation() -> T3Result<()> {
    let (_w, g) = fixture(&[
        (
            "a.ts",
            "function foo(){} function render(){return `${foo()}`;}",
        ),
        (
            "p.py",
            "def parse(x): return x\nclass Parent:\n def process(self): pass\nclass Sub(Parent):\n def render(self): return f\"{parse('x')}-{super().process()}\"\n",
        ),
    ])?;
    for name in ["foo", "parse", "process"] {
        assert_eq!(
            count_rows(
                &g,
                &format!(
                    "SELECT count(*) FROM cg_edges e JOIN cg_symbols s ON s.id=e.dst_symbol_id WHERE e.edge_kind='calls' AND s.name='{name}'"
                )
            )?,
            1,
            "{name}"
        );
    }
    Ok(())
}

#[test]
fn polish_sql_refs() -> T3Result<()> {
    let (_w, g) = fixture(&[
        (
            "schema.sql",
            "CREATE TABLE a(id int); CREATE TABLE b(id int);",
        ),
        (
            "q.sql",
            "ALTER TABLE a ADD x int; SELECT * FROM a JOIN b ON 1; INSERT INTO a VALUES(1); UPDATE b SET id=2; CREATE INDEX idx ON a(id); CREATE TABLE c(id int); SELECT * FROM c;",
        ),
    ])?;
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_symbols WHERE rel_path='q.sql' AND visibility='ref' AND name IN ('a','b') AND qualified_name=name AND is_exported=0"
        )?,
        2
    );
    assert_eq!(
        count_rows(&g, "SELECT count(*) FROM cg_symbols WHERE rel_path='q.sql'")?,
        3
    );
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(DISTINCT s.name) FROM cg_edges e JOIN cg_symbols s ON s.id=e.dst_symbol_id WHERE e.src_rel_path='q.sql' AND s.is_exported AND s.rel_path='schema.sql' AND s.id<>e.src_symbol_id"
        )?,
        2
    );
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_edges e JOIN cg_symbols s ON s.id=e.src_symbol_id WHERE s.visibility='ref' AND e.edge_kind='sql_table'"
        )?,
        2
    );
    Ok(())
}

#[test]
fn polish_rank_legacy() -> T3Result<()> {
    let (w, g) = fixture(&[("lib.rs", "fn leaf(){} fn run(){leaf()}")])?;
    let id = VerifiedProjectIdentity::bind(&w.root)?;
    assert_eq!(count_rows(&g, "SELECT sum(fan_in) FROM cg_pagerank")?, 1);
    g.conn
        .execute_batch("UPDATE cg_pagerank SET fan_in=77 WHERE fan_in=1;")
        .map_err(crate::schema::sqlite_err)?;
    assert!(g.project_skeleton(4, 1)?.hub_symbols[0].contains("77 refs"));
    g.conn
        .execute_batch("ALTER TABLE cg_pagerank DROP COLUMN fan_in")
        .map_err(crate::schema::sqlite_err)?;
    let path = g.db_path.clone();
    drop(g);
    let before = fs::metadata(&path)?.modified()?;
    let ro = RustGraph::open_readonly_offline(&w.hub, &id)?
        .ok_or_else(|| t3_core::T3Error::Other("missing graph".into()))?;
    assert!(ro.project_skeleton(4, 1)?.hub_symbols[0].contains("1 refs"));
    drop(ro);
    assert_eq!(before, fs::metadata(&path)?.modified()?);
    let (g, _) = RustGraph::open_or_sync(&w.hub, &id)?;
    assert_eq!(count_rows(&g, "SELECT sum(fan_in) FROM cg_pagerank")?, 1);
    Ok(())
}

#[test]
fn polish_cold_indexes_and_incremental_rank() -> T3Result<()> {
    let (w, g) = fixture(&[("a.rs", "pub fn leaf(){}"), ("b.rs", "fn run(){leaf()}")])?;
    let id = VerifiedProjectIdentity::bind(&w.root)?;
    let pristine = crate::schema::open_rw(&w.hub.join("empty.sqlite"))?;
    let indexes = |db: &rusqlite::Connection| -> rusqlite::Result<Vec<String>> {
        db.prepare(
            "SELECT sql FROM sqlite_master WHERE type='index' AND sql IS NOT NULL ORDER BY name",
        )?
        .query_map([], |r| r.get(0))?
        .collect()
    };
    assert_eq!(
        indexes(&g.conn).map_err(crate::schema::sqlite_err)?,
        indexes(&pristine).map_err(crate::schema::sqlite_err)?
    );
    g.conn.execute_batch("CREATE TRIGGER unchanged BEFORE DELETE ON cg_pagerank BEGIN SELECT RAISE(ABORT,'unnecessary rank delete'); END;").map_err(crate::schema::sqlite_err)?;
    w.write("b.rs", "fn run(){leaf(); /* comment */}")?;
    let (inc, _) = RustGraph::open_or_sync(&w.hub, &id)?;
    let (cold, _) = RustGraph::open_or_sync(&w.hub.join("fresh"), &id)?;
    let ranks = |g: &RustGraph| -> rusqlite::Result<Vec<(String, f64, i64, i64)>> {
        g.conn
            .prepare(
                "SELECT symbol_id,rank,fan_in,community_id FROM cg_pagerank ORDER BY symbol_id",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect()
    };
    assert_eq!(
        ranks(&inc).map_err(crate::schema::sqlite_err)?,
        ranks(&cold).map_err(crate::schema::sqlite_err)?
    );
    Ok(())
}

#[test]
fn polish_search_avoids_path_only_hits() -> T3Result<()> {
    let (_w, g) = fixture(&[
        (
            "router.py",
            "class Factory: pass\ndef unrelated(): pass\n@router.fetch('/v1')\ndef endpoint(): pass\ndef fetch(): pass\n",
        ),
        ("app.py", "def router(): pass"),
    ])?;
    let direct = g.search("router", None, None, 12)?;
    assert!(!direct.iter().any(|s| s.name == "unrelated"), "{direct:?}");
    let dotted = g.search("router.fetch", None, None, 12)?;
    assert!(dotted.iter().any(|s| s.name == "endpoint"));
    assert!(!dotted.iter().any(|s| s.name == "fetch"));
    Ok(())
}

#[test]
fn polish_reuse_and_invalidate() -> T3Result<()> {
    let (w, g) = fixture(&[
        ("pkg/lib.rs", "pub fn existing(){old()} fn old(){}"),
        ("outside.rs", "fn entry(){pending()}"),
    ])?;
    let id = VerifiedProjectIdentity::bind(&w.root)?;
    let sql = "SELECT id FROM cg_edges WHERE dst_name='old'";
    let old = count_rows(&g, sql)?;
    w.write(
        "pkg/lib.rs",
        "pub fn existing(){old()} fn old(){} pub fn added(){}",
    )?;
    let (g, _) = RustGraph::open_or_sync(&w.hub, &id)?;
    assert_eq!(old, count_rows(&g, sql)?);
    w.write(
        "pkg/lib.rs",
        "pub fn existing(){old()} fn old(){} pub fn added(){} pub fn pending(){}",
    )?;
    let (g, _) = RustGraph::open_or_sync(&w.hub, &id)?;
    edge(&g, "calls", "pending", Some("pending"), Some("pkg/lib.rs"))
}

#[test]
fn polish_type_impact_internal_calls() -> T3Result<()> {
    let (_w, g) = fixture(&[
        (
            "base.ts",
            "export class Base{ helper(){} run(){ this.helper() } }",
        ),
        (
            "derived.ts",
            "import {Base} from './base'; export class Derived extends Base{ run(){super.run()} extra(){} }",
        ),
        (
            "client.ts",
            "import {Derived} from './derived'; function invoke(x:Derived){x.extra()}",
        ),
    ])?;
    let report = g.impact("Base", 2)?;
    assert!(
        report
            .affected_symbols
            .iter()
            .any(|e| e.src_name == "Derived")
    );
    assert!(
        !report
            .affected_symbols
            .iter()
            .any(|e| matches!(e.src_name.as_str(), "Base.run" | "Derived.run" | "invoke")),
        "{report:?}"
    );
    Ok(())
}

#[test]
fn failed_initial_sync_preserves_legacy_graph() -> T3Result<()> {
    let ws = TempWorkspace::new("failed-build")?;
    ws.write("lib.rs", "pub fn preserved_marker() {}")?;
    let id = VerifiedProjectIdentity::bind(&ws.root)?;
    drop(RustGraph::open_or_sync(&ws.hub, &id)?);
    let dir = rustgraph_dir_for(&ws.hub, &id);
    let old = crate::legacy_codegraph_dir_for(&ws.hub, &id);
    fs::create_dir_all(&old)?;
    let legacy = old.join("graph.sqlite");
    fs::rename(dir.join("graph.sqlite"), &legacy)?;
    let before = fs::read(&legacy)?;
    let state = SafePathGuard::open_existing_dir_no_follow(&dir.join("_state"))?;
    let _lock = FlockGuard::try_lock_exclusive_in_guard(&state, crate::LOCK_FILE_NAME)?;
    fs::write(dir.join("graph.sqlite.init-0.tmp"), b"orphan")?;
    fs::write(dir.join("graph.sqlite.init-0.tmp-journal"), b"orphan")?;
    let mut opened = false;
    let result = crate::store::sync_database(&dir, |conn| {
        conn.execute_batch("BEGIN IMMEDIATE; DELETE FROM cg_meta;")
            .map_err(crate::schema::sqlite_err)?;
        opened = true;
        Err::<(), _>(t3_core::T3Error::Other("sync interrupted".into()))
    });
    assert!(opened && result.is_err());
    assert!(!dir.join("graph.sqlite").exists());
    for entry in fs::read_dir(&dir)? {
        assert!(!entry?.file_name().to_string_lossy().contains(".tmp"));
    }
    let g = RustGraph::open_readonly_offline(&ws.hub, &id)?
        .ok_or_else(|| t3_core::T3Error::Other("missing legacy".into()))?;
    assert_eq!(g.db_path(), legacy);
    assert_eq!(g.search("preserved_marker", None, None, 5)?.len(), 1);
    assert_eq!(before, fs::read(legacy)?);
    Ok(())
}

#[test]
fn regression_crate_cycle() -> T3Result<()> {
    let (_w, g) = fixture(&[
        (
            "crates/alpha/src/lib.rs",
            "use beta::beta; pub fn alpha(){beta()}",
        ),
        (
            "crates/beta/src/lib.rs",
            "use alpha::alpha; pub fn beta(){alpha()}",
        ),
    ])?;
    assert_eq!(
        crate::census::module_bucket_for_path("crates/alpha/src/lib.rs"),
        "crates/alpha"
    );
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_module_deps WHERE src_module='crates/alpha' AND dst_module='crates/beta'"
        )?,
        1
    );
    assert!(
        g.detect_cycles()?
            .iter()
            .any(|c| c.modules.contains(&"crates/alpha".into())
                && c.modules.contains(&"crates/beta".into()))
    );
    Ok(())
}

#[test]
fn regression_unknown_methods() -> T3Result<()> {
    let (_w, g) = fixture(&[
        (
            "lib.rs",
            "fn join(){} pub fn wander(){} fn secret(){} pub struct StringPool; impl StringPool { pub fn get(&self){} pub fn mystery(&self){} }",
        ),
        (
            "caller.rs",
            "fn run(pool: StringPool,map: HashMap){path.join(); map.get(); x.wander(); x.mystery(); secret(); pool.get();} fn explicit(){ StringPool::get();}",
        ),
        ("other.js", "function privateMember(){}"),
        (
            "app.js",
            "function run(){ arr.includes(); onlyTest(); obj.privateMember(); }",
        ),
        (
            "tests/app.test.js",
            "export function onlyTest(){} function includes(){}",
        ),
    ])?;
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_edges WHERE dst_name='secret' AND dst_rel_path='lib.rs'"
        )?,
        1
    );
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_edges WHERE dst_name IN ('wander','mystery') AND dst_scope_rel='@method'"
        )?,
        2
    );
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_edges WHERE dst_name='HashMap::get' AND dst_symbol_id IS NULL"
        )?,
        1
    );
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_edges WHERE edge_kind='calls' AND dst_symbol_id IS NOT NULL AND dst_name NOT IN ('StringPool::get','secret')"
        )?,
        0
    );
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_edges WHERE dst_name='StringPool::get' AND dst_symbol_id IS NOT NULL"
        )?,
        2
    );
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_edges WHERE edge_kind='calls' AND dst_name IN ('includes','join')"
        )?,
        0
    );
    Ok(())
}

#[test]
fn regression_deep_calls() -> T3Result<()> {
    for (lang, path, start) in [
        (Language::Rust, "deep.rs", "fn run(){"),
        (Language::JavaScript, "deep.js", "function run(){"),
    ] {
        let code = format!(
            "{start}{}tooDeep(){}; afterDeep();}}",
            "wrap(".repeat(430),
            ")".repeat(430)
        );
        let f = crate::extract::extract_file("", path, lang, &code)?;
        assert!(!f.edges.iter().any(|e| e.dst_name == "tooDeep"));
        assert!(f.edges.iter().any(|e| e.dst_name == "afterDeep"));
    }
    Ok(())
}

#[test]
fn regression_fts_duplicate() -> T3Result<()> {
    let (_w, g) = fixture(&[("dup.rs", "fn twice(){} fn twice(){}")])?;
    assert_eq!(
        count_rows(&g, "SELECT count(*) FROM cg_symbols_fts WHERE name='twice'")?,
        1
    );
    Ok(())
}

#[test]
fn regression_auto_prune() -> T3Result<()> {
    let w = TempWorkspace::new("prune")?;
    w.init_git()?;
    w.write("base.rs", "pub fn base(){}")?;
    w.git(&["add", "."])?;
    w.git(&["commit", "-qm", "base"])?;
    let path = w.root.with_file_name("linked");
    let p = path.to_string_lossy();
    w.git(&["worktree", "add", "-q", "--detach", &p])?;
    fs::write(path.join("linked.rs"), "pub fn linked(){}")?;
    let base = VerifiedProjectIdentity::bind(&w.root)?;
    let (mut g, _) = RustGraph::open_or_sync(&w.hub, &VerifiedProjectIdentity::bind(&path)?)?;
    assert_eq!(g.prune_worktrees(&Default::default())?, 0);
    g.conn
        .execute_batch("INSERT INTO cg_meta VALUES('extractor_version:dormant','9')")
        .map_err(crate::schema::sqlite_err)?;
    drop(g);
    let query = "SELECT count(*) FROM cg_files WHERE worktree_id<>''";
    assert!(count_rows(&RustGraph::open_or_sync(&w.hub, &base)?.0, query)? > 0);
    w.git(&["worktree", "remove", "--force", &p])?;
    let (g, _) = RustGraph::open_or_sync(&w.hub, &base)?;
    assert_eq!(count_rows(&g, query)?, 0);
    assert_eq!(
        count_rows(&g, "SELECT count(*) FROM cg_meta WHERE key LIKE '%:~%'")?,
        0
    );
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_meta WHERE key='extractor_version:dormant'"
        )?,
        1
    );
    Ok(())
}

#[test]
fn regression_limit() -> T3Result<()> {
    for git in [false, true] {
        let w = TempWorkspace::new("limit")?;
        if git {
            w.init_git()?;
        }
        w.write("a.rs", "fn a(){}")?;
        w.write("b.txt", "skip")?;
        assert!(!crate::census::census_with_limit(&w.root, 1)?.truncated);
        w.write("c.rs", "fn c(){}")?;
        let c = crate::census::census_with_limit(&w.root, 1)?;
        assert!(c.truncated);
        assert_eq!(c.files.len(), 1);
    }
    Ok(())
}

#[test]
fn regression_aliases() -> T3Result<()> {
    let (_w, g) = fixture(&[
        ("a.rs", "pub fn rustAlias(){}"),
        ("a.ts", "export function tsAlias(){}"),
        ("a.js", "export function jsAlias(){}"),
        ("a.py", "def pyAlias(): pass"),
    ])?;
    let snap = g
        .build_resident_snapshot(&crate::resident::MemoryBudget::default())?
        .ok_or_else(|| t3_core::T3Error::Sqlite("no snapshot".into()))?;
    for (alias, q) in [
        ("rs", "rustAlias"),
        ("ts", "tsAlias"),
        ("js", "jsAlias"),
        ("py", "pyAlias"),
        ("type_script", "tsAlias"),
        ("java_script", "jsAlias"),
    ] {
        let hits = g.search(q, Some(alias), None, 5)?;
        assert_eq!(hits.len(), 1, "{alias}");
        assert_eq!(hits[0].id, snap.search(q, Some(alias), None, 5)[0].id);
    }
    Ok(())
}

#[test]
fn regression_import_priority() -> T3Result<()> {
    let (_w, g) = fixture(&[
        (
            "main.py",
            "from broken import choice\nfrom good import *\nchoice()",
        ),
        ("broken.py", "def other(): pass"),
        ("good.py", "def choice(): pass"),
    ])?;
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_edges WHERE edge_kind='calls' AND dst_symbol_id IS NOT NULL"
        )?,
        0
    );
    Ok(())
}

#[test]
fn regression_dot_import() -> T3Result<()> {
    let f = crate::extract::extract_file(
        "",
        "main.go",
        Language::Go,
        "package main\nimport . \"pkg\"\n",
    )?;
    assert!(
        f.edges
            .iter()
            .any(|e| e.dst_scope_rel == "pkg" && e.dst_name == "*" && e.dst_qualifier.is_empty())
    );
    let (_w, g) = fixture(&[
        (
            "main.go",
            "package main\nimport . \"pkg\"\nfunc main(){ Foo() }",
        ),
        ("pkg/a.go", "package pkg\nfunc Foo(){}"),
        ("other/b.go", "package other\nfunc Foo(){}"),
    ])?;
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_edges WHERE edge_kind='calls' AND dst_rel_path='pkg/a.go'"
        )?,
        1
    );
    Ok(())
}

#[test]
fn regression_constructor() -> T3Result<()> {
    for lang in [Language::JavaScript, Language::TypeScript] {
        let f = crate::extract::extract_file("", "a.ts", lang, "class A { constructor(){} }")?;
        assert!(
            f.symbols
                .iter()
                .any(|s| s.name == "constructor" && s.kind == crate::SymbolKind::Method)
        );
    }
    Ok(())
}

#[cfg(feature = "lang-systems")]
#[test]
fn regression_forward() -> T3Result<()> {
    let f = crate::extract::extract_file(
        "",
        "a.cpp",
        Language::Cpp,
        "class Foo; struct Bar; class Foo {}; struct Bar {};",
    )?;
    assert_eq!(
        f.symbols
            .iter()
            .filter(|s| s.visibility == "declaration")
            .count(),
        2
    );
    Ok(())
}

#[test]
fn regression_test_plan() -> T3Result<()> {
    use crate::context::*;
    let (_w, g) = fixture(&[
        ("src/block.rs", "pub fn blockFn(){}"),
        ("src/clock.ts", "export function clockFn(){}"),
        ("src/db.rs", "pub fn databaseFn(){}"),
        ("tests/db_test.rs", "fn valid(){}"),
        ("tests/sandbank_test.rs", "fn invalid(){}"),
    ])?;
    for path in ["src/block.rs", "src/clock.ts", "src/db.rs"] {
        let plan = context_pack(
            ContextView::Store(&g),
            &ContextRequestV2 {
                files: vec![path.into()],
                ..Default::default()
            },
        )?
        .required_tests;
        assert!(!matches!(plan, TestPlan::FullRegression { .. }), "{plan:?}");
        if path == "src/db.rs" {
            assert!(
                matches!(&plan,TestPlan::Targeted{tests} if tests.len()==1 && tests[0].rel_path=="tests/db_test.rs"),
                "{plan:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn regression_manual_prune() -> T3Result<()> {
    let (w, mut g) = fixture(&[("a.rs", "pub fn retained(){}")])?;
    g.conn.execute_batch(
        "INSERT INTO cg_memory_links VALUES
             ('old','m','s','a.rs','ref'),('keep','m','s','a.rs','ref');
         INSERT INTO cg_meta VALUES
             ('wt_git_head:old','value'),('wt_git_head:keep','value'),('wt_git_head:meta_only','value');"
    ).map_err(crate::schema::sqlite_err)?;
    let keep = std::collections::HashSet::from(["keep".to_owned()]);
    assert_eq!(g.prune_worktrees(&keep)?, 2);
    assert_eq!(g.prune_worktrees(&keep)?, 0);
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_memory_links WHERE worktree_id='keep'"
        )?,
        1
    );
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_memory_links WHERE worktree_id='old'"
        )?,
        0
    );
    assert_eq!(g.search("retained", None, None, 1)?.len(), 1);
    let mut ro =
        RustGraph::open_readonly_offline(&w.hub, &VerifiedProjectIdentity::bind(&w.root)?)?
            .ok_or_else(|| t3_core::T3Error::Other("missing graph".into()))?;
    assert!(ro.prune_worktrees(&keep).is_err());
    Ok(())
}

#[test]
fn regression_missing_git_keeps_scopes() -> T3Result<()> {
    let (w, g) = fixture(&[("base.rs", "fn base(){}")])?;
    let key = format!("extractor_version:~{}", "a".repeat(64));
    g.conn
        .execute("INSERT INTO cg_meta(key,value) VALUES(?1,'9')", [&key])
        .map_err(crate::schema::sqlite_err)?;
    drop(g);
    let (g, _) = RustGraph::open_or_sync(&w.hub, &VerifiedProjectIdentity::bind(&w.root)?)?;
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM cg_meta WHERE key LIKE 'extractor_version:~%'"
        )?,
        1
    );
    Ok(())
}

#[test]
fn regression_wire_language_filters() -> T3Result<()> {
    use crate::query::normalize_language;
    use Language::*;
    for lang in [
        Rust, TypeScript, Tsx, JavaScript, Python, Go, Sql, Shell, Swift, C, Cpp, PowerShell, Java,
        Kotlin, ObjC, Zig,
    ] {
        let json =
            serde_json::to_string(&lang).map_err(|e| t3_core::T3Error::Other(e.to_string()))?;
        let wire = json.trim_matches('"');
        assert_eq!(
            normalize_language(Some(wire)).as_deref(),
            Some(lang.as_str()),
            "{wire}"
        );
        assert_eq!(Language::parse(wire), Some(lang));
    }
    assert_eq!(Language::parse(" CTS "), Some(TypeScript));
    assert_eq!(
        normalize_language(Some("  UnknownLang ")).as_deref(),
        Some("unknownlang")
    );
    Ok(())
}

#[test]
fn regression_extended_search_filters() -> T3Result<()> {
    use crate::context::*;
    let (_w, g) = fixture(&[
        ("engine.mts", "export function tsEntry(){}"),
        ("script.ps1", "function psEntry {}"),
        ("native.m", "void objcEntry(){}"),
    ])?;
    let snap = g
        .build_resident_snapshot(&Default::default())?
        .ok_or_else(|| t3_core::T3Error::Other("missing snapshot".into()))?;
    for (alias, symbol, path) in [
        ("mts", "tsEntry", "engine.mts"),
        #[cfg(feature = "lang-systems")]
        ("power_shell", "psEntry", "script.ps1"),
        #[cfg(feature = "lang-apple")]
        ("obj_c", "objcEntry", "native.m"),
    ] {
        let hits = g.search(symbol, Some(alias), None, 5)?;
        assert_eq!(hits.len(), 1, "{alias}");
        assert_eq!(hits[0].rel_path, path);
        let resident = snap.search(symbol, Some(alias), None, 5);
        assert_eq!(resident.len(), 1);
        assert_eq!(hits[0].id, resident[0].id);
        let req = ContextRequestV2 {
            symbols: vec![symbol.into()],
            lang: Some(alias.into()),
            ..Default::default()
        };
        for view in [ContextView::Store(&g), ContextView::Resident(&snap)] {
            let pack = context_pack(view, &req)?;
            assert_eq!(pack.anchors.len(), 1, "{alias}");
            assert_eq!(pack.anchors[0].id, hits[0].id);
        }
    }
    Ok(())
}

#[test]
fn regression_legacy_search_filters() -> T3Result<()> {
    use crate::context::*;
    let (w, g) = fixture(&[
        ("rust.rs", "pub fn rustEntry(){}"),
        ("ts.ts", "export function tsEntry(){}"),
        ("script.ps1", "function psEntry {}"),
    ])?;
    g.conn
        .execute_batch("DROP TABLE cg_symbols_fts")
        .map_err(crate::schema::sqlite_err)?;
    drop(g);
    let ro = RustGraph::open_readonly_offline(&w.hub, &VerifiedProjectIdentity::bind(&w.root)?)?
        .ok_or_else(|| t3_core::T3Error::Other("missing legacy graph".into()))?;
    let snap = ro
        .build_resident_snapshot(&Default::default())?
        .ok_or_else(|| t3_core::T3Error::Other("missing snapshot".into()))?;
    for (alias, symbol) in [
        ("rs", "rustEntry"),
        ("type_script", "tsEntry"),
        #[cfg(feature = "lang-systems")]
        ("power_shell", "psEntry"),
        ("   ", "rustEntry"),
    ] {
        let req = ContextRequestV2 {
            symbols: vec![symbol.into()],
            lang: Some(alias.into()),
            ..Default::default()
        };
        let store = context_pack(ContextView::Store(&ro), &req)?;
        let resident = context_pack(ContextView::Resident(&snap), &req)?;
        assert_eq!(store.anchors.len(), 1, "{alias}");
        assert_eq!(store, resident, "{alias}");
        assert_blank_kind_matches(&ro, &snap, symbol, alias)?;
    }
    Ok(())
}

mod r1_1;

#[test]
fn closed_wal_header_refused_without_writes() -> Result<(), Box<dyn std::error::Error>> {
    let ws = TempWorkspace::new("closed-wal-header")?;
    ws.write("lib.rs", "pub fn leaf() {}")?;
    let id = VerifiedProjectIdentity::bind(&ws.root)?;
    drop(RustGraph::open_or_sync(&ws.hub, &id)?);
    let path = rustgraph_dir_for(&ws.hub, &id).join("graph.sqlite");
    let conn = rusqlite::Connection::open(&path)?;
    assert_eq!(
        conn.query_row("PRAGMA journal_mode=WAL", [], |row| row.get::<_, String>(0))?,
        "wal"
    );
    conn.close().map_err(|(_, e)| e)?;
    let snapshot = || -> std::io::Result<_> {
        for suffix in ["wal", "shm", "journal"] {
            assert!(
                !path
                    .with_extension(format!("sqlite-{suffix}"))
                    .try_exists()?
            );
        }
        let meta = fs::metadata(&path)?;
        Ok((
            meta.len(),
            meta.modified()?,
            t3_core::sha256_hex(&fs::read(&path)?),
        ))
    };
    let before = snapshot()?;
    assert!(
        RustGraph::open_readonly_offline(&ws.hub, &id)
            .is_err_and(|e| e.to_string().contains("WAL"))
    );
    assert_eq!(before, snapshot()?);
    assert!(
        crate::schema::open_readonly_offline(&path).is_err_and(|e| e.to_string().contains("WAL"))
    );
    assert_eq!(before, snapshot()?);
    Ok(())
}

#[test]
fn short_header_is_not_a_wal_diagnosis() -> T3Result<()> {
    let ws = TempWorkspace::new("short-header")?;
    let path = ws.hub.join("graph.sqlite");
    for bytes in [b"".as_slice(), b"SQLite format 3\0\x10\0\x02"] {
        fs::write(&path, bytes)?;
        if let Err(e) = crate::schema::open_readonly_offline(&path) {
            assert!(!e.to_string().contains("WAL"), "{e}");
            assert!(!matches!(e, t3_core::T3Error::Io(_)));
        }
    }
    Ok(())
}
