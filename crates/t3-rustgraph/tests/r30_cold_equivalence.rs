use rusqlite::{Connection, OpenFlags};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};
use t3_core::VerifiedProjectIdentity as Identity;
use t3_rustgraph::{
    EdgeHit, ImpactReport, RustGraph, SymbolHit, SyncReport,
    context::{ContextView, hook_recall_readonly},
    resident::{GraphSnapshot, MemoryBudget},
};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;
type NormSym = (String, String, String, String, String, u32, u32);
type NormEdge = (String, String, String, String, String, bool);
type NormImpact = (
    String,
    Vec<NormSym>,
    Vec<NormEdge>,
    Vec<String>,
    Vec<String>,
);
type DbEdgeRow = (String, String, String, String, bool, String);

struct Fixture {
    base: PathBuf,
    repo: PathBuf,
    wt: PathBuf,
}

impl Fixture {
    fn new() -> R<Self> {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let base = std::env::temp_dir().join(format!(
            "r30-cold-eq-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let repo = base.join("repo");
        let wt = base.join("wt");
        fs::create_dir_all(&repo)?;
        let f = Self { base, repo, wt };
        f.git(&["init", "-q"])?;
        Ok(f)
    }

    fn git(&self, args: &[&str]) -> R {
        let status = Command::new("git")
            .current_dir(&self.repo)
            .args([
                "-c",
                "user.name=r30",
                "-c",
                "user.email=r30@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .status()?;
        assert!(status.success(), "git {args:?} failed");
        Ok(())
    }

    fn commit(&self, msg: &str) -> R {
        self.git(&["add", "-A"])?;
        self.git(&["commit", "-qm", msg])
    }

    fn add_worktree(&self) -> R {
        let wt_str = self.wt.to_str().ok_or("non-utf8 wt path")?;
        self.git(&["worktree", "add", "--detach", "-q", wt_str])
    }

    fn write_at(&self, root: &Path, rel: &str, content: &str) -> R {
        let p = root.join(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(p, content)?;
        Ok(())
    }

    fn hub(&self, name: &str) -> PathBuf {
        self.base.join(name)
    }

    fn sync_at(&self, hub_name: &str, root: &Path) -> R<(RustGraph, SyncReport)> {
        let id = Identity::bind(root)?;
        Ok(RustGraph::open_or_sync(&self.hub(hub_name), &id)?)
    }

    fn open_ro(&self, hub_name: &str, root: &Path) -> R<RustGraph> {
        let id = Identity::bind(root)?;
        Ok(RustGraph::open_readonly_offline(&self.hub(hub_name), &id)?.ok_or("missing ro db")?)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn norm_symbols(hits: Vec<SymbolHit>) -> Vec<NormSym> {
    let mut out: Vec<NormSym> = hits
        .into_iter()
        .map(|s| {
            (
                s.rel_path,
                s.name,
                s.qualified_name,
                s.kind,
                s.lang,
                s.caller_count,
                s.callee_count,
            )
        })
        .collect();
    out.sort();
    out
}

fn norm_edges(hits: Vec<EdgeHit>) -> Vec<NormEdge> {
    let mut out: Vec<NormEdge> = hits
        .into_iter()
        .map(|e| {
            (
                e.src_name,
                e.src_rel_path,
                e.dst_name,
                e.dst_rel_path.unwrap_or_default(),
                e.edge_kind,
                e.dst_symbol_id.is_some(),
            )
        })
        .collect();
    out.sort();
    out
}

fn norm_impact(r: ImpactReport) -> NormImpact {
    let mut files = r.affected_files;
    files.sort();
    let mut modules = r.affected_modules;
    modules.sort();
    (
        r.risk_level,
        norm_symbols(r.matched_symbols),
        norm_edges(r.affected_symbols),
        files,
        modules,
    )
}

type Battery = (
    Vec<(String, Vec<NormSym>)>,
    Vec<(String, Vec<NormEdge>, Vec<NormEdge>)>,
);

fn store_battery(g: &RustGraph, search_qs: &[&str], edge_qs: &[&str]) -> R<Battery> {
    let mut searches = Vec::with_capacity(search_qs.len());
    for &q in search_qs {
        searches.push((q.to_owned(), norm_symbols(g.search(q, None, None, 32)?)));
    }
    let mut edges = Vec::with_capacity(edge_qs.len());
    for &q in edge_qs {
        edges.push((
            q.to_owned(),
            norm_edges(g.callers(q, 2, 64)?),
            norm_edges(g.callees(q, 2, 64)?),
        ));
    }
    Ok((searches, edges))
}

fn dump_db_edges(db_path: &Path, overlay_only: bool) -> R<Vec<DbEdgeRow>> {
    let conn = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let filter = if overlay_only {
        "e.worktree_id <> ''"
    } else {
        "e.worktree_id = ''"
    };
    let sql = format!(
        "SELECT COALESCE(src.qualified_name, e.src_rel_path), \
                COALESCE(dst.qualified_name, e.dst_rel_path, ''), \
                e.dst_name, \
                e.edge_kind, \
                CASE WHEN e.dst_symbol_id IS NOT NULL THEN 1 ELSE 0 END, \
                COALESCE(s.lines, '') \
         FROM cg_edges e \
         LEFT JOIN cg_symbols src ON src.id = e.src_symbol_id \
         LEFT JOIN cg_symbols dst ON dst.id = e.dst_symbol_id \
         LEFT JOIN cg_edge_sites s ON s.edge_id = e.id \
         WHERE {filter}"
    );
    let mut stmt = conn.prepare(&sql)?;
    let mut rows: Vec<DbEdgeRow> = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, i64>(4)? != 0,
                row.get::<_, String>(5)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.sort();
    Ok(rows)
}

#[derive(Debug, PartialEq)]
struct DirSnap {
    dir_mtime: std::time::SystemTime,
    entries: Vec<(String, Vec<u8>, std::time::SystemTime)>,
}

fn snapshot_dir(root: &Path) -> R<DirSnap> {
    let dir_mtime = fs::metadata(root)?.modified()?;
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            let ft = entry.file_type()?;
            if ft.is_dir() {
                stack.push(path);
            } else if ft.is_file() {
                let rel = path
                    .strip_prefix(root)?
                    .to_string_lossy()
                    .replace('\\', "/");
                let bytes = fs::read(&path)?;
                let mtime = fs::metadata(&path)?.modified()?;
                out.push((rel, bytes, mtime));
            }
        }
    }
    out.sort();
    Ok(DirSnap {
        dir_mtime,
        entries: out,
    })
}

fn assert_snapshot_matches_store(g: &RustGraph, snap: &GraphSnapshot, queries: &[&str]) -> R {
    for &q in queries {
        assert_eq!(
            norm_symbols(snap.search(q, None, None, 32)),
            norm_symbols(g.search(q, None, None, 32)?),
            "resident search mismatch for {q}"
        );
        assert_eq!(
            norm_edges(snap.callers(q, 2, 64)),
            norm_edges(g.callers(q, 2, 64)?),
            "resident callers mismatch for {q}"
        );
        assert_eq!(
            norm_edges(snap.callees(q, 2, 64)),
            norm_edges(g.callees(q, 2, 64)?),
            "resident callees mismatch for {q}"
        );
        assert_eq!(
            norm_impact(snap.impact(q, 2)),
            norm_impact(g.impact(q, 2)?),
            "resident impact mismatch for {q}"
        );
    }
    Ok(())
}

const JS_LIB_V1: &str = "export function jsLeaf(alpha) { return alpha + 1; }\n";
const JS_LIB_FINAL: &str = "\
export function jsLeaf(alpha) { return alpha + 1; }
export function jsMiddle(beta) {
  jsLeaf(beta);
  return jsLeaf(beta + 1);
}
export function jsTop(gamma) { return jsMiddle(gamma); }
// ghostR30Symbol() must stay unindexed
";
const JS_APP: &str = "\
const { jsLeaf: jsLeafAlias, jsMiddle } = require('./lib');
function jsEntry(v) {
  return jsLeafAlias(v) + jsMiddle(v);
}
module.exports = { jsEntry };
";

const TS_LIB_V1: &str = "export function tsLeaf(alpha: number): number { return alpha + 1; }\n";
const TS_LIB_FINAL: &str = "\
export function tsLeaf(alpha: number): number { return alpha + 1; }
export function tsMiddle(beta: number): number {
  tsLeaf(beta);
  return tsLeaf(beta + 1);
}
export interface TsRunner { run(): void; }
export class TsWorker implements TsRunner {
  run(): void { tsMiddle(1); }
}
";
const TS_APP: &str = "\
import { tsLeaf as tsAlias, tsMiddle } from './lib';
import type { TsRunner } from './lib';
export function tsEntry(v: number): number {
  return tsAlias(v) + tsMiddle(v);
}
export function tsRun(r: TsRunner): void {
  r.run();
}
";

const RS_API_V1: &str = "pub fn rsLeaf(alpha: i32) -> i32 { alpha + 1 }\n";
const RS_API_FINAL: &str = "\
pub fn rsLeaf(alpha: i32) -> i32 { alpha + 1 }
pub fn rsMiddle(beta: i32) -> i32 {
    let a = rsLeaf(beta);
    a + rsLeaf(beta + 1)
}
";
const RS_APP: &str = "\
use crate::api::rsLeaf as rsAlias;
fn rsEntry(v: i32) -> i32 {
    rsAlias(v) + crate::api::rsMiddle(v)
}
";

#[test]
fn cold_index_equals_stepwise_incremental_and_readonly_hook_is_zero_write() -> R {
    let f = Fixture::new()?;
    let search_qs = [
        "jsLeaf", "jsMiddle", "jsTop", "jsEntry", "tsLeaf", "tsMiddle", "tsEntry", "TsWorker",
        "rsLeaf", "rsMiddle", "rsEntry",
    ];
    let edge_qs = [
        "jsLeaf", "jsMiddle", "jsTop", "tsLeaf", "tsMiddle", "tsEntry", "rsLeaf", "rsMiddle",
    ];

    // 1. v1 subset + initial commit + sync hub A (#1)
    f.write_at(&f.repo, "js/lib.js", JS_LIB_V1)?;
    f.write_at(&f.repo, "ts/lib.ts", TS_LIB_V1)?;
    f.write_at(&f.repo, "rs/api.rs", RS_API_V1)?;
    f.commit("v1")?;
    drop(f.sync_at("hub_a", &f.repo)?);

    // 2. Stepwise incremental upgrades (sync #2..#7)
    for (rel, body) in [
        ("js/app.js", JS_APP),
        ("js/lib.js", JS_LIB_FINAL),
        ("ts/app.ts", TS_APP),
        ("ts/lib.ts", TS_LIB_FINAL),
        ("rs/app.rs", RS_APP),
        ("rs/api.rs", RS_API_FINAL),
    ] {
        f.write_at(&f.repo, rel, body)?;
        drop(f.sync_at("hub_a", &f.repo)?);
    }

    // 3. Comment-only step: logical projections + DB edge-sites unchanged
    let (g_before_comment, _) = f.sync_at("hub_a", &f.repo)?;
    let before_comment_bat = store_battery(&g_before_comment, &search_qs, &edge_qs)?;
    let before_comment_edges = dump_db_edges(g_before_comment.db_path(), false)?;
    drop(g_before_comment);

    f.write_at(
        &f.repo,
        "ts/lib.ts",
        &format!("{TS_LIB_FINAL}// trailing comment only\n"),
    )?;
    let (g_after_comment, _) = f.sync_at("hub_a", &f.repo)?;
    assert_eq!(
        store_battery(&g_after_comment, &search_qs, &edge_qs)?,
        before_comment_bat
    );
    assert_eq!(
        dump_db_edges(g_after_comment.db_path(), false)?,
        before_comment_edges
    );
    drop(g_after_comment);

    // 4. Add & delete js/extra.js
    f.write_at(
        &f.repo,
        "js/extra.js",
        "export function jsExtraUnique() { return 42; }\n",
    )?;
    let (g_extra, _) = f.sync_at("hub_a", &f.repo)?;
    let extra_hits = g_extra.search("jsExtraUnique", None, None, 10)?;
    assert!(
        extra_hits.iter().any(|h| h.rel_path == "js/extra.js"),
        "expected jsExtraUnique in js/extra.js: {extra_hits:?}"
    );
    drop(g_extra);

    fs::remove_file(f.repo.join("js/extra.js"))?;
    let (g_a, _) = f.sync_at("hub_a", &f.repo)?;
    assert!(
        g_a.search("jsExtraUnique", None, None, 10)?.is_empty(),
        "deleted jsExtraUnique should be absent"
    );

    // Capture final A projections + DB edge dump
    let a_bat = store_battery(&g_a, &search_qs, &edge_qs)?;
    let a_edges = dump_db_edges(g_a.db_path(), false)?;
    let a_db_path = g_a.db_path().to_path_buf();

    // 6. Concrete positives & negatives on final A
    let js_leaf_callers = g_a.callers("jsLeaf", 1, 20)?;
    assert!(js_leaf_callers.iter().any(|e| e.src_name == "jsMiddle"));
    assert!(js_leaf_callers.iter().any(|e| e.src_name == "jsEntry"));
    assert!(
        g_a.callees("jsTop", 1, 20)?
            .iter()
            .any(|e| e.dst_name == "jsMiddle")
    );
    let js_entry_callees = g_a.callees("jsEntry", 1, 20)?;
    assert!(
        js_entry_callees
            .iter()
            .any(|e| e.dst_rel_path.as_deref() == Some("js/lib.js")
                && e.dst_symbol_id.is_some()
                && (e.dst_name == "jsLeaf" || e.dst_name == "jsLeafAlias")),
        "expected jsEntry -> jsLeaf (alias-resolved): {js_entry_callees:?}"
    );
    assert!(js_entry_callees.iter().any(|e| e.dst_name == "jsMiddle"));

    let ts_leaf_callers = g_a.callers("tsLeaf", 1, 20)?;
    assert!(ts_leaf_callers.iter().any(|e| e.src_name == "tsMiddle"));
    assert!(ts_leaf_callers.iter().any(|e| e.src_name == "tsEntry"));
    assert!(
        g_a.callees("tsEntry", 1, 20)?
            .iter()
            .any(|e| e.dst_name == "tsMiddle")
    );

    let rs_leaf_callers = g_a.callers("rsLeaf", 1, 20)?;
    assert!(rs_leaf_callers.iter().any(|e| e.src_name == "rsMiddle"));
    assert!(rs_leaf_callers.iter().any(|e| e.src_name == "rsEntry"));
    assert!(
        g_a.search("TsWorker", None, None, 10)?
            .iter()
            .any(|s| s.rel_path == "ts/lib.ts")
    );

    // Concrete negatives
    assert!(g_a.search("ghostR30Symbol", None, None, 10)?.is_empty());
    assert!(g_a.search("absentR30TokenZz", None, None, 10)?.is_empty());
    assert!(!g_a.callees("jsLeaf", 1, 20)?.iter().any(|e| {
        e.edge_kind == "calls" && e.dst_rel_path.as_deref().unwrap_or("").ends_with(".js")
    }));
    assert!(g_a.callers("absentR30TokenZz", 1, 20)?.is_empty());

    // 7. FTS + CSR explicit equivalence on A
    let snap_a = g_a
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("missing resident snapshot")?;
    assert_snapshot_matches_store(&g_a, &snap_a, &["jsMiddle", "tsLeaf", "rsLeaf", "jsLeaf"])?;
    drop(snap_a);
    drop(g_a);

    // 5. Cold hub B on same repo at final state
    let (g_b, _) = f.sync_at("hub_b", &f.repo)?;
    let b_bat = store_battery(&g_b, &search_qs, &edge_qs)?;
    let b_edges = dump_db_edges(g_b.db_path(), false)?;
    assert_eq!(a_bat, b_bat, "incremental hub A != cold hub B battery");
    assert_eq!(a_edges, b_edges, "incremental hub A != cold hub B db edges");
    drop(g_b);

    // 8. RO hook zero-write check on hub A (RW handle already dropped)
    let scope_dir = a_db_path.parent().ok_or("scope dir")?.to_path_buf();
    let meta_path = scope_dir.join("_meta.json");
    let csr_path = scope_dir.join("graph.csr.bin");
    assert!(
        fs::metadata(&csr_path).is_ok_and(|m| m.is_file() && m.len() > 0),
        "graph.csr.bin must exist and be non-empty before RO check: {}",
        csr_path.display()
    );
    let before_snap = snapshot_dir(&scope_dir)?;
    let before_meta = fs::read(&meta_path)?;

    let ro = f.open_ro("hub_a", &f.repo)?;
    let store_hook =
        hook_recall_readonly(ContextView::Store(&ro), Some("jsMiddle tsLeaf"), 4, 4, 4)?;
    assert!(!store_hook.hits.is_empty());
    assert!(
        store_hook.hits.iter().any(|h| {
            h.qualified_name.contains("jsMiddle") || h.qualified_name.contains("tsLeaf")
        })
    );

    let ro_snap = ro
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("missing ro resident snapshot")?;
    let res_hook = hook_recall_readonly(
        ContextView::Resident(&ro_snap),
        Some("jsMiddle tsLeaf"),
        4,
        4,
        4,
    )?;
    assert!(!res_hook.hits.is_empty());
    assert!(
        res_hook.hits.iter().any(|h| {
            h.qualified_name.contains("jsMiddle") || h.qualified_name.contains("tsLeaf")
        })
    );

    assert!(!ro.search("jsMiddle", None, None, 10)?.is_empty());
    assert!(!ro.callers("jsLeaf", 1, 10)?.is_empty());
    drop(ro_snap);
    drop(ro);

    let after_snap = snapshot_dir(&scope_dir)?;
    let after_meta = fs::read(&meta_path)?;
    assert_eq!(before_snap, after_snap, "RO operations modified scope dir");
    assert_eq!(before_meta, after_meta, "RO operations modified _meta.json");
    for suffix in ["-journal", "-wal", "-shm"] {
        assert!(
            !PathBuf::from(format!("{}{suffix}", a_db_path.display())).exists(),
            "unexpected sqlite sidecar {suffix}"
        );
    }
    Ok(())
}

const WT_SHARED: &str = "pub fn sharedLeaf() {}\npub fn sharedMiddle() { sharedLeaf(); }\n";
const WT_OVER_BASE: &str = "pub fn overTarget() { overLeaf(); }\npub fn overLeaf() {}\n";
const WT_OVER_OVERRIDE: &str = "\
pub fn overTarget() {
    overLeaf();
    overLeaf();
}
pub fn overLeaf() {}
pub fn overNewUnique() {}
";
const WT_GONE: &str = "pub fn tombSymbol() {}\n";
const WT_ENTRY: &str = "pub fn wtEntry() { sharedMiddle(); overTarget(); tombSymbol(); }\n";

#[test]
fn first_cold_build_from_linked_worktree_overlay_isolated_and_restores() -> R {
    let f = Fixture::new()?;
    f.write_at(&f.repo, "shared.rs", WT_SHARED)?;
    f.write_at(&f.repo, "over.rs", WT_OVER_BASE)?;
    f.write_at(&f.repo, "gone.rs", WT_GONE)?;
    f.write_at(&f.repo, "entry.rs", WT_ENTRY)?;
    f.commit("base")?;
    f.add_worktree()?;

    // Mutate linked worktree BEFORE any sync
    f.write_at(&f.wt, "over.rs", WT_OVER_OVERRIDE)?;
    fs::remove_file(f.wt.join("gone.rs"))?;

    // 1. First-ever sync from linked worktree
    let (g_wt, report) = f.sync_at("hub1", &f.wt)?;
    assert!(report.is_worktree_overlay);

    // Positives
    assert!(
        g_wt.search("overNewUnique", None, None, 10)?
            .iter()
            .any(|s| s.rel_path == "over.rs")
    );
    assert!(!g_wt.search("sharedLeaf", None, None, 10)?.is_empty());
    assert!(
        g_wt.callers("sharedLeaf", 1, 20)?
            .iter()
            .any(|e| e.src_name == "sharedMiddle")
    );
    assert!(
        g_wt.callees("sharedMiddle", 1, 20)?
            .iter()
            .any(|e| e.dst_symbol_id.is_some() && e.dst_rel_path.as_deref() == Some("shared.rs"))
    );
    let wt_entry_callees = g_wt.callees("wtEntry", 1, 20)?;
    assert!(
        wt_entry_callees
            .iter()
            .any(|e| e.dst_name == "sharedMiddle")
    );
    assert!(wt_entry_callees.iter().any(|e| e.dst_name == "overTarget"));

    // Negatives: tombstoned symbol is hidden from search/callers, and any syntactic call site
    // from entry.rs to tombSymbol stays unresolved (never pointing at gone.rs).
    assert!(g_wt.search("tombSymbol", None, None, 10)?.is_empty());
    assert!(g_wt.callers("tombSymbol", 1, 20)?.is_empty());
    assert!(
        !wt_entry_callees
            .iter()
            .any(|e| e.dst_rel_path.as_deref() == Some("gone.rs")
                || (e.dst_name == "tombSymbol" && e.dst_symbol_id.is_some())),
        "tombstoned tombSymbol must stay unresolved: {wt_entry_callees:?}"
    );
    drop(g_wt);

    // 2. Base not contaminated + overlay survives base sync
    let (g_base, _) = f.sync_at("hub1", &f.repo)?;
    assert!(g_base.search("overNewUnique", None, None, 10)?.is_empty());
    assert!(
        g_base
            .search("tombSymbol", None, None, 10)?
            .iter()
            .any(|s| s.rel_path == "gone.rs")
    );
    assert!(
        g_base
            .callers("tombSymbol", 1, 20)?
            .iter()
            .any(|e| e.src_name == "wtEntry")
    );
    drop(g_base);

    let ro_wt = f.open_ro("hub1", &f.wt)?;
    assert!(
        ro_wt
            .search("overNewUnique", None, None, 10)?
            .iter()
            .any(|s| s.rel_path == "over.rs")
    );
    assert!(ro_wt.search("tombSymbol", None, None, 10)?.is_empty());
    drop(ro_wt);

    // 3. Incremental restore in wt
    f.write_at(&f.wt, "gone.rs", WT_GONE)?;
    let (g_wt2, _) = f.sync_at("hub1", &f.wt)?;
    assert!(
        g_wt2
            .search("tombSymbol", None, None, 10)?
            .iter()
            .any(|s| s.rel_path == "gone.rs")
    );
    assert!(
        g_wt2
            .callers("tombSymbol", 1, 20)?
            .iter()
            .any(|e| e.src_name == "wtEntry")
    );
    drop(g_wt2);

    f.write_at(&f.wt, "over.rs", WT_OVER_BASE)?;
    let (g_wt_final, _) = f.sync_at("hub1", &f.wt)?;
    assert!(
        g_wt_final
            .search("overNewUnique", None, None, 10)?
            .is_empty()
    );
    assert!(!g_wt_final.search("tombSymbol", None, None, 10)?.is_empty());
    assert!(!g_wt_final.search("sharedLeaf", None, None, 10)?.is_empty());

    let wt_search_qs = [
        "overNewUnique",
        "overTarget",
        "overLeaf",
        "sharedLeaf",
        "sharedMiddle",
        "tombSymbol",
        "wtEntry",
    ];
    let wt_edge_qs = ["overLeaf", "sharedLeaf", "tombSymbol", "wtEntry"];
    let hub1_bat = store_battery(&g_wt_final, &wt_search_qs, &wt_edge_qs)?;
    let hub1_wt_edges = dump_db_edges(g_wt_final.db_path(), true)?;
    drop(g_wt_final);

    // 4. Cold equivalence for overlay final state on fresh hub2
    let (g_hub2_wt, _) = f.sync_at("hub2", &f.wt)?;
    let hub2_bat = store_battery(&g_hub2_wt, &wt_search_qs, &wt_edge_qs)?;
    let hub2_wt_edges = dump_db_edges(g_hub2_wt.db_path(), true)?;
    assert_eq!(hub1_bat, hub2_bat, "hub1 wt != hub2 cold wt battery");
    assert_eq!(
        hub1_wt_edges, hub2_wt_edges,
        "hub1 wt != hub2 cold wt db edges"
    );
    drop(g_hub2_wt);
    Ok(())
}
