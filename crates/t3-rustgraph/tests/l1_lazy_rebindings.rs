use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::SystemTime;

use rusqlite::Connection;
use t3_core::VerifiedProjectIdentity as Identity;
use t3_rustgraph::CodeGraph;
use t3_rustgraph::context::{
    ArchitectureRequest, BlastRequest, ChangedRange, ContextRequestV2, ContextView, DiffChangeKind,
    DiffImpactRequest, architecture_slice, blast_radius_and_siblings, context_pack, impact_diff,
};
use t3_rustgraph::resident::MemoryBudget;

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Fixture {
    root: PathBuf,
    hub: PathBuf,
    wts: Vec<PathBuf>,
}

impl Fixture {
    fn new() -> Result<Self> {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "l1-lazy-rebindings-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir)?;
        let f = Self {
            root: dir.join("repo"),
            hub: dir.join("hub"),
            wts: Vec::new(),
        };
        fs::create_dir_all(&f.root)?;
        Ok(f)
    }

    fn write(&self, rel: &str, content: &str) -> Result {
        write_rel(&self.root, rel, content)
    }

    fn git_commit_all(&self, msg: &str) -> Result {
        for args in [
            vec!["init", "-q"],
            vec!["add", "."],
            vec![
                "-c",
                "user.email=l1@example.invalid",
                "-c",
                "user.name=l1",
                "commit",
                "-qm",
                msg,
            ],
        ] {
            let status = Command::new("git")
                .current_dir(&self.root)
                .args(args)
                .status()?;
            assert!(status.success());
        }
        Ok(())
    }

    fn add_worktree(&mut self, name: &str) -> Result<(PathBuf, Identity)> {
        let wt = self.root.parent().ok_or("missing parent")?.join(name);
        let status = Command::new("git")
            .current_dir(&self.root)
            .args([
                "worktree",
                "add",
                "--detach",
                "-q",
                wt.to_str().ok_or("wt path")?,
            ])
            .status()?;
        assert!(status.success());
        let id = Identity::bind(&wt)?;
        self.wts.push(wt.clone());
        Ok((wt, id))
    }

    fn sync_base(&self) -> Result<CodeGraph> {
        Ok(CodeGraph::open_or_sync(&self.hub, &Identity::bind(&self.root)?)?.0)
    }

    fn sync_wt(&self, id: &Identity) -> Result<CodeGraph> {
        Ok(CodeGraph::open_or_sync(&self.hub, id)?.0)
    }

    fn ro(&self, id: &Identity) -> Result<CodeGraph> {
        Ok(CodeGraph::open_readonly_offline(&self.hub, id)?.ok_or("missing db")?)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(parent) = self.root.parent() {
            let _ = fs::remove_dir_all(parent);
        }
    }
}

fn write_rel(base: &std::path::Path, rel: &str, content: &str) -> Result {
    let path = base.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, content)?;
    Ok(())
}

fn fingerprint(g: &CodeGraph) -> Result<(u64, SystemTime)> {
    let path = g.db_path();
    for suffix in ["-journal", "-wal", "-shm"] {
        assert!(!PathBuf::from(format!("{}{suffix}", path.display())).exists());
    }
    let meta = fs::metadata(path)?;
    Ok((meta.len(), meta.modified()?))
}

fn storage_scope(g: &CodeGraph) -> Result<String> {
    let conn =
        Connection::open_with_flags(g.db_path(), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    Ok(conn.query_row(
        "SELECT coalesce((SELECT slot FROM cg_worktrees WHERE worktree_id=?1),?1)",
        [g.status()?.worktree_id],
        |r| r.get(0),
    )?)
}

fn extract_const_str<'a>(src: &'a str, name: &str) -> Result<&'a str> {
    let marker = format!("pub(crate) const {name}: &str =");
    let (_, after) = src
        .split_once(&marker)
        .ok_or_else(|| format!("missing {name}"))?;
    let (_, inside) = after.split_once('"').ok_or("missing opening quote")?;
    let (sql, _) = inside.split_once('"').ok_or("missing closing quote")?;
    Ok(sql)
}

fn explain(conn: &Connection, sql: &str, params: &[&str]) -> Result<String> {
    let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
    let n = stmt.parameter_count();
    let bound = rusqlite::params_from_iter(params.iter().take(n).copied());
    let plan = stmt
        .query_map(bound, |r| r.get::<_, String>(3))?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .join(" | ");
    Ok(plan)
}

#[test]
fn l1_explain_query_plans_hit_v3_indexes() -> Result {
    let mut f = Fixture::new()?;
    f.write(
        "src/a.rs",
        "pub fn alpha() -> i32 { 1 }\npub fn beta() -> i32 { alpha() }\n",
    )?;
    f.git_commit_all("base")?;
    let (wt_path, wt_id) = f.add_worktree("wt-plan")?;
    drop(f.sync_base()?);
    write_rel(
        &wt_path,
        "src/a.rs",
        "pub fn alpha() -> i32 { 2 }\npub fn beta() -> i32 { alpha() }\n",
    )?;
    let g = f.sync_wt(&wt_id)?;
    let wt = storage_scope(&g)?;
    let conn =
        Connection::open_with_flags(g.db_path(), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;

    let scope_src = include_str!("../src/store/scope.rs")
        .split_once("impl InheritedRebindings")
        .ok_or("missing impl InheritedRebindings")?
        .0;

    let paths_json = r#"["src/a.rs"]"#;
    let names_json = r#"["alpha"]"#;
    let ids_json = r#"["sym-1"]"#;

    let cases: [(&str, &[&str], &str); 9] = [
        ("SQL_OWNED_FILES", &[&wt], "cg_files"),
        ("SQL_SHARED_PATHS", &[&wt], "cg_wt_shares"),
        (
            "SQL_EDGE_OVERRIDE_EXISTS",
            &[&wt, "src/a.rs"],
            "idx_cg_edges_wt_file",
        ),
        ("SQL_EDGE_OVERRIDE_ALL", &[&wt], "idx_cg_edges_wt_file"),
        ("SQL_MISSING_PATHS", &[&wt], "cg_wt_shares"),
        ("SQL_LAZY_SYMBOL_GROUPS_BY_IDS", &[ids_json], "cg_symbols"),
        (
            "SQL_LAZY_OWNED_LIVE_SYMBOLS",
            &[&wt, paths_json, names_json],
            "idx_cg_symbols_wt_file",
        ),
        (
            "SQL_LAZY_BASE_SYMBOLS",
            &[paths_json, names_json],
            "idx_cg_symbols_wt_file",
        ),
        (
            "SQL_LAZY_SHARED_SYMBOLS",
            &[&wt, paths_json, names_json],
            "idx_cg_symbols_wt_file",
        ),
    ];

    for (name, args, required) in cases {
        let sql = extract_const_str(scope_src, name)?;
        let plan = explain(&conn, sql, args)?;
        eprintln!("{name}: {plan}");
        assert!(
            plan.contains(required),
            "{name} expected {required} in plan: {plan}"
        );
        assert!(
            !plan.contains("CORRELATED SCALAR SUBQUERY"),
            "{name} has correlated scalar subquery: {plan}"
        );
        assert!(
            !plan.contains("SCAN s ") && !plan.contains("SCAN b ") && !plan.contains("SCAN f "),
            "{name} has full table scan: {plan}"
        );
    }
    Ok(())
}

#[test]
fn l1_store_equals_resident_and_strict_ro_across_scenarios() -> Result {
    let mut f = Fixture::new()?;
    f.write(
        "src/core.rs",
        "pub trait Service { fn run(&self) -> i32; }\n\
         pub struct ImplA;\n\
         impl Service for ImplA { fn run(&self) -> i32 { helper(1) } }\n\
         pub fn helper(x: i32) -> i32 { x + 1 }\n\
         pub fn mid() -> i32 { helper(2) }\n\
         pub fn top() -> i32 { mid() }\n\
         pub fn root() -> i32 { top() }\n",
    )?;
    f.write(
        "src/obsolete.rs",
        "pub fn deleted_fn() -> i32 { helper(9) }\n",
    )?;
    f.write(
        "src/overload.ts",
        "export function parse(v: string): string;\n\
         export function parse(v: number): number;\n\
         export function parse(v: string | number): string | number { return v; }\n",
    )?;
    f.write(
        "src/caller.rs",
        "use crate::core::helper;\n\
         pub fn ext_caller() -> i32 { helper(3) }\n",
    )?;
    f.git_commit_all("base")?;
    let (wt_path, wt_id) = f.add_worktree("wt-diff")?;
    drop(f.sync_base()?);

    // Tombstone deletion, signature change, test attr change, and overload swap.
    fs::remove_file(wt_path.join("src/obsolete.rs"))?;
    write_rel(
        &wt_path,
        "src/core.rs",
        "pub trait Service { fn run(&self) -> i32; }\n\
         pub struct ImplA;\n\
         impl Service for ImplA { fn run(&self) -> i32 { helper(1, 2) } }\n\
         pub fn helper(x: i32, _y: i32) -> i32 { x + 2 }\n\
         #[test]\n\
         pub fn mid() -> i32 { helper(2, 0) }\n\
         pub fn top() -> i32 { mid() }\n\
         pub fn root() -> i32 { top() }\n",
    )?;
    write_rel(
        &wt_path,
        "src/overload.ts",
        "export function parse(v: number): number;\n\
         export function parse(v: string): string;\n\
         export function parse(v: string | number): string | number { return v; }\n",
    )?;
    drop(f.sync_wt(&wt_id)?);

    let ro = f.ro(&wt_id)?;
    let fp_before = fingerprint(&ro)?;
    let snap = ro
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("missing resident snapshot")?;
    let store = ContextView::Store(&ro);
    let resident = ContextView::Resident(&snap);

    // Multi-hop callers/callees/impact(depth=1..4) and empty misses.
    assert!(
        ro.search("definitely_missing_symbol_xyz", None, None, 10)?
            .is_empty()
    );
    assert!(
        ro.callers("definitely_missing_symbol_xyz", 2, 20)?
            .is_empty()
    );
    assert!(
        ro.callees("definitely_missing_symbol_xyz", 2, 20)?
            .is_empty()
    );
    assert!(
        ro.impact("definitely_missing_symbol_xyz", 3)?
            .matched_symbols
            .is_empty()
    );
    assert!(ro.callers("deleted_fn", 1, 20)?.is_empty());

    for depth in 1..=4 {
        let imp = ro.impact("helper", depth)?;
        assert!(!imp.matched_symbols.is_empty());
        assert!(!imp.affected_symbols.is_empty());
    }

    let diff_req = DiffImpactRequest {
        changes: vec![ChangedRange {
            rel_path: "src/core.rs".into(),
            old_line_start: 1,
            old_line_end: 10,
            new_line_start: 1,
            new_line_end: 10,
            kind: DiffChangeKind::Modified,
        }],
        ..Default::default()
    };
    assert_eq!(
        impact_diff(store, &diff_req)?,
        impact_diff(resident, &diff_req)?
    );

    let pack_req = ContextRequestV2 {
        files: vec!["src/core.rs".into()],
        ..Default::default()
    };
    assert_eq!(
        context_pack(store, &pack_req)?,
        context_pack(resident, &pack_req)?
    );

    let blast_req = BlastRequest {
        targets: vec!["helper".into(), "Service".into()],
        ..Default::default()
    };
    assert_eq!(
        blast_radius_and_siblings(store, &blast_req)?,
        blast_radius_and_siblings(resident, &blast_req)?
    );

    let arch_req = ArchitectureRequest::default();
    assert_eq!(
        architecture_slice(store, &arch_req)?,
        architecture_slice(resident, &arch_req)?
    );

    assert_eq!(fingerprint(&ro)?, fp_before);
    Ok(())
}

#[test]
fn l1_multi_worktree_isolation_and_over_64_group_promotion() -> Result {
    let mut f = Fixture::new()?;
    for i in 0..75 {
        f.write(
            &format!("src/m{i:02}.rs"),
            &if i == 0 {
                "pub fn chain0() -> i32 { 0 }\n".to_owned()
            } else {
                format!(
                    "pub fn chain{i}() -> i32 {{ crate::m{:02}::chain{}() }}\n",
                    i - 1,
                    i - 1
                )
            },
        )?;
    }
    f.git_commit_all("base")?;
    let (wt1_path, wt1_id) = f.add_worktree("wt-iso-1")?;
    let (wt2_path, wt2_id) = f.add_worktree("wt-iso-2")?;
    drop(f.sync_base()?);

    // wt1 modifies 75 files -> crosses 64-group promotion threshold!
    for i in 0..75 {
        write_rel(
            &wt1_path,
            &format!("src/m{i:02}.rs"),
            &if i == 0 {
                "pub fn chain0() -> i32 { 100 }\npub fn alpha_wt_one_only() -> i32 { 1 }\n"
                    .to_owned()
            } else {
                format!(
                    "pub fn chain{i}() -> i32 {{ crate::m{:02}::chain{}() + 1 }}\n",
                    i - 1,
                    i - 1
                )
            },
        )?;
    }
    // wt2 modifies only 3 files -> stays on lazy branch (<64 groups).
    for i in 0..3 {
        write_rel(
            &wt2_path,
            &format!("src/m{i:02}.rs"),
            &if i == 0 {
                "pub fn chain0() -> i32 { 200 }\npub fn zebra_wt_two_only() -> i32 { 2 }\n"
                    .to_owned()
            } else {
                format!(
                    "pub fn chain{i}() -> i32 {{ crate::m{:02}::chain{}() + 2 }}\n",
                    i - 1,
                    i - 1
                )
            },
        )?;
    }
    drop(f.sync_wt(&wt1_id)?);
    drop(f.sync_wt(&wt2_id)?);

    let ro1 = f.ro(&wt1_id)?;
    let ro2 = f.ro(&wt2_id)?;
    let ro1_hit = ro1.search("alpha_wt_one_only", None, None, 10)?;
    assert!(ro1_hit.iter().any(|s| s.name == "alpha_wt_one_only"));
    assert!(
        ro1.search("zebra_wt_two_only", None, None, 10)?
            .iter()
            .all(|s| s.name != "zebra_wt_two_only")
    );
    let ro2_hit = ro2.search("zebra_wt_two_only", None, None, 10)?;
    assert!(ro2_hit.iter().any(|s| s.name == "zebra_wt_two_only"));
    assert!(
        ro2.search("alpha_wt_one_only", None, None, 10)?
            .iter()
            .all(|s| s.name != "alpha_wt_one_only")
    );

    for ro in [&ro1, &ro2] {
        let snap = ro
            .build_resident_snapshot(&MemoryBudget::default())?
            .ok_or("missing resident snapshot")?;
        let blast = BlastRequest {
            targets: vec!["chain0".into()],
            ..Default::default()
        };
        assert_eq!(
            blast_radius_and_siblings(ContextView::Store(ro), &blast)?,
            blast_radius_and_siblings(ContextView::Resident(&snap), &blast)?
        );
        for depth in 1..=4 {
            let imp = ro.impact("chain0", depth)?;
            assert!(!imp.matched_symbols.is_empty());
        }
    }
    Ok(())
}

#[test]
fn l1_512_inheritance_truncation_matches_resident() -> Result {
    let mut f = Fixture::new()?;
    f.write(
        "src/base.ts",
        "export interface BaseIfc { id(): number; }\n",
    )?;
    for i in 0..530 {
        f.write(
            &format!("src/impls/c{i:04}.ts"),
            &format!(
                "import {{ BaseIfc }} from '../base';\n\
                 export class Child{i:04} implements BaseIfc {{ id(): number {{ return {i}; }} }}\n"
            ),
        )?;
    }
    f.git_commit_all("base")?;
    let (wt_path, wt_id) = f.add_worktree("wt-512")?;
    drop(f.sync_base()?);

    write_rel(
        &wt_path,
        "src/base.ts",
        "export interface BaseIfc { id(): number; tag(): string; }\n",
    )?;
    write_rel(
        &wt_path,
        "src/impls/c0005.ts",
        "import { BaseIfc } from '../base';\n\
         export class Child0005 implements BaseIfc { id(): number { return 55; } tag(): string { return 'wt'; } }\n",
    )?;
    drop(f.sync_wt(&wt_id)?);

    let ro = f.ro(&wt_id)?;
    let snap = ro
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("missing resident snapshot")?;
    let blast = BlastRequest {
        targets: vec!["BaseIfc".into()],
        ..Default::default()
    };
    assert_eq!(
        blast_radius_and_siblings(ContextView::Store(&ro), &blast)?,
        blast_radius_and_siblings(ContextView::Resident(&snap), &blast)?
    );
    let pack = ContextRequestV2 {
        files: vec!["src/base.ts".into()],
        ..Default::default()
    };
    assert_eq!(
        context_pack(ContextView::Store(&ro), &pack)?,
        context_pack(ContextView::Resident(&snap), &pack)?
    );
    Ok(())
}
