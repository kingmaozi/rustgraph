use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::SystemTime;

use rusqlite::Connection;
use t3_core::VerifiedProjectIdentity as Identity;
use t3_rustgraph::context::{
    ArchitectureRequest, BlastRequest, ChangedRange, ContextRequestV2, ContextView, DiffChangeKind,
    DiffImpactRequest, TestPlan, architecture_slice, blast_radius_and_siblings, context_pack,
    impact_diff,
};
use t3_rustgraph::resident::{GraphSnapshot, MemoryBudget};
use t3_rustgraph::{CodeGraph, codegraph_dir_for};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Fixture {
    root: PathBuf,
    hub: PathBuf,
    wt: PathBuf,
}

impl Fixture {
    fn new() -> Result<Self> {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "m3-context-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir)?;
        let f = Self {
            root: dir.join("repo"),
            hub: dir.join("hub"),
            wt: dir.join("wt"),
        };
        fs::create_dir_all(&f.root)?;
        Ok(f)
    }

    fn write(&self, rel: &str, content: &str) -> Result {
        let path = self.root.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, content)?;
        Ok(())
    }

    fn write_wt(&self, rel: &str, content: &str) -> Result {
        let path = self.wt.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, content)?;
        Ok(())
    }

    fn git_commit_all(&self, msg: &str) -> Result {
        for args in [
            vec!["init", "-q"],
            vec!["add", "."],
            vec![
                "-c",
                "user.email=m3@example.invalid",
                "-c",
                "user.name=m3",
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

    fn linked(&self) -> Result<Identity> {
        self.git_commit_all("base")?;
        let status = Command::new("git")
            .current_dir(&self.root)
            .args([
                "worktree",
                "add",
                "--detach",
                "-q",
                self.wt.to_str().ok_or("wt path")?,
            ])
            .status()?;
        assert!(status.success());
        Ok(Identity::bind(&self.wt)?)
    }

    fn sync(&self) -> Result<CodeGraph> {
        Ok(CodeGraph::open_or_sync(&self.hub, &Identity::bind(&self.root)?)?.0)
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

fn fingerprint(g: &CodeGraph) -> Result<(u64, SystemTime)> {
    let path = g.db_path();
    for suffix in ["-journal", "-wal", "-shm"] {
        assert!(!PathBuf::from(format!("{}{suffix}", path.display())).exists());
    }
    let meta = fs::metadata(path)?;
    Ok((meta.len(), meta.modified()?))
}

#[test]
fn context_pack_respects_budget_and_extracts_chinese_prompt_anchors() -> Result {
    let f = Fixture::new()?;
    f.write(
        "auth.rs",
        "pub fn verify_token(token: &str) -> bool { check_token(token) }\n\
         pub fn check_token(token: &str) -> bool { !token.is_empty() }\n\
         pub fn login() { verify_token(\"x\"); }\n",
    )?;
    f.write("lib.rs", "pub fn handler() { login(); }\n")?;
    drop(f.sync()?);

    let id = Identity::bind(&f.root)?;
    let ro = f.ro(&id)?;
    let fp_before = fingerprint(&ro)?;

    let req = ContextRequestV2 {
        query: Some("修复 `verify_token` 鉴权逻辑".to_owned()),
        ..Default::default()
    };
    let pack = context_pack(ContextView::Store(&ro), &req)?;
    assert!(
        pack.anchors
            .iter()
            .any(|a| a.qualified_name == "verify_token"
                || a.qualified_name.ends_with("verify_token"))
    );
    assert!(pack.call_chains.iter().any(|c| {
        c.callees.iter().any(|e| e.dst_name.contains("check_token"))
            || c.callers.iter().any(|e| e.src_name.contains("login"))
    }));
    assert!(!pack.truncated);
    assert!(serde_json::to_string(&pack).is_ok_and(|s| s.len() == pack.estimated_chars));

    let tight_req = ContextRequestV2 {
        query: Some("修复 `verify_token` 鉴权逻辑".to_owned()),
        budget_chars: 600,
        ..Default::default()
    };
    let tight = context_pack(ContextView::Store(&ro), &tight_req)?;
    assert!(tight.truncated);
    assert!(
        tight
            .anchors
            .iter()
            .any(|a| a.qualified_name == "verify_token"
                || a.qualified_name.ends_with("verify_token"))
    );
    assert!(tight.estimated_chars <= 600);
    assert!(serde_json::to_string(&tight).is_ok_and(|s| s.len() <= 600));
    assert!(serde_json::to_string(&tight).is_ok_and(|s| s.len() == tight.estimated_chars));

    assert_eq!(fp_before, fingerprint(&ro)?);
    Ok(())
}

#[test]
fn blast_radius_finds_isomorphic_siblings_across_trait_implementations() -> Result {
    let f = Fixture::new()?;
    f.write(
        "app.ts",
        "interface Shape { draw(): number }\n\
         class Square implements Shape { draw(): number { return paint(); } }\n\
         class Circle implements Shape { draw(): number { return paint(); } }\n\
         class Triangle implements Shape { draw(): number { return paint(); } }\n\
         function paint(): number { return 1; }\n",
    )?;
    drop(f.sync()?);

    let id = Identity::bind(&f.root)?;
    let ro = f.ro(&id)?;

    let mut req = BlastRequest {
        targets: vec!["Square.draw".to_owned()],
        ..Default::default()
    };
    let mut report = blast_radius_and_siblings(ContextView::Store(&ro), &req)?;
    if report.matched_symbols.is_empty() {
        req.targets = vec!["Square".to_owned()];
        report = blast_radius_and_siblings(ContextView::Store(&ro), &req)?;
    }

    assert!(
        report
            .siblings
            .iter()
            .any(|s| s.qualified_name.contains("Circle"))
    );
    assert!(
        report
            .siblings
            .iter()
            .any(|s| s.qualified_name.contains("Triangle"))
    );
    for sib in &report.siblings {
        assert!(!sib.reasons.is_empty());
        assert!(sib.score >= 0.30);
    }
    for pair in report.siblings.windows(2) {
        assert!(pair[0].score >= pair[1].score);
    }

    let missing = blast_radius_and_siblings(
        ContextView::Store(&ro),
        &BlastRequest {
            targets: vec!["definitely_missing_symbol_xyz".to_owned()],
            ..Default::default()
        },
    )?;
    assert_eq!(missing.risk_level, "unknown");
    assert!(!missing.unknowns.is_empty());
    Ok(())
}

#[test]
fn impact_diff_maps_changed_hunks_and_escalates_schema_to_full_regression() -> Result {
    let f = Fixture::new()?;
    f.write(
        "src/util.rs",
        "pub fn helper_fn() -> i32 { 41 }\n\
         pub fn caller_fn() { helper_fn(); }\n",
    )?;
    f.write(
        "src/util_test.rs",
        "pub fn test_helper() { helper_fn(); }\n",
    )?;
    f.write("src/schema.rs", "pub fn schema_fn() -> i32 { 1 }\n")?;
    drop(f.sync()?);

    let id = Identity::bind(&f.root)?;
    let ro = f.ro(&id)?;

    let diff1 = impact_diff(
        ContextView::Store(&ro),
        &DiffImpactRequest {
            changes: vec![ChangedRange {
                rel_path: "src/util.rs".to_owned(),
                old_line_start: 1,
                old_line_end: 1,
                new_line_start: 1,
                new_line_end: 1,
                kind: DiffChangeKind::Modified,
            }],
            ..Default::default()
        },
    )?;
    assert!(
        diff1
            .changed_symbols
            .iter()
            .any(|s| s.qualified_name.contains("helper_fn"))
    );
    assert!(matches!(
        diff1.test_plan,
        TestPlan::Targeted { ref tests }
            if tests.iter().any(|t| t.rel_path.contains("util_test"))
    ));

    let diff2 = impact_diff(
        ContextView::Store(&ro),
        &DiffImpactRequest {
            changes: vec![ChangedRange {
                rel_path: "src/schema.rs".to_owned(),
                old_line_start: 1,
                old_line_end: 1,
                new_line_start: 1,
                new_line_end: 1,
                kind: DiffChangeKind::Modified,
            }],
            ..Default::default()
        },
    )?;
    assert!(matches!(diff2.test_plan, TestPlan::FullRegression { .. }));
    Ok(())
}

#[test]
fn architecture_slice_topology_digest_stable_across_body_only_edits() -> Result {
    let f = Fixture::new()?;
    f.write("a.rs", "pub fn alpha() -> i32 { beta() }\n")?;
    f.write("b.rs", "pub fn beta() -> i32 { 1 }\n")?;
    drop(f.sync()?);

    let id = Identity::bind(&f.root)?;
    let ro1 = f.ro(&id)?;
    let slice1 = architecture_slice(ContextView::Store(&ro1), &ArchitectureRequest::default())?;
    assert_eq!(slice1.topology_digest.len(), 64);
    drop(ro1);

    f.write(
        "a.rs",
        "// body-only comment\npub fn alpha() -> i32 { let _x = 1; beta() }\n",
    )?;
    drop(f.sync()?);

    let ro2 = f.ro(&id)?;
    let slice2 = architecture_slice(ContextView::Store(&ro2), &ArchitectureRequest::default())?;
    assert_eq!(slice2.topology_digest, slice1.topology_digest);
    drop(ro2);

    f.write(
        "a.rs",
        "// body-only comment\npub fn alpha() -> i32 { let _x = 1; beta() }\npub fn gamma() -> i32 { beta() }\n",
    )?;
    drop(f.sync()?);

    let ro3 = f.ro(&id)?;
    let slice3 = architecture_slice(ContextView::Store(&ro3), &ArchitectureRequest::default())?;
    assert_ne!(slice3.topology_digest, slice1.topology_digest);
    Ok(())
}

#[test]
fn context_compiler_resident_csr_matches_store_and_zero_write() -> Result {
    let f = Fixture::new()?;
    f.write(
        "auth.rs",
        "pub fn verify_token(token: &str) -> bool { check_token(token) }\n\
         pub fn check_token(token: &str) -> bool { !token.is_empty() }\n\
         pub fn login() { verify_token(\"x\"); }\n",
    )?;
    f.write("lib.rs", "pub fn handler() { login(); }\n")?;
    drop(f.sync()?);

    let id = Identity::bind(&f.root)?;
    let ro = f.ro(&id)?;
    let fp_before = fingerprint(&ro)?;
    let snap: std::sync::Arc<GraphSnapshot> = ro
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("unexpected fallback")?;

    let pack_req = ContextRequestV2 {
        query: Some("verify_token".to_owned()),
        ..Default::default()
    };
    let pack_res = context_pack(ContextView::Resident(&snap), &pack_req)?;
    let pack_store = context_pack(ContextView::Store(&ro), &pack_req)?;
    let qnames_res: Vec<String> = pack_res
        .anchors
        .iter()
        .map(|a| a.qualified_name.clone())
        .collect();
    let qnames_store: Vec<String> = pack_store
        .anchors
        .iter()
        .map(|a| a.qualified_name.clone())
        .collect();
    assert_eq!(qnames_res, qnames_store);

    let blast_req = BlastRequest {
        targets: vec!["verify_token".to_owned()],
        ..Default::default()
    };
    let blast_res = blast_radius_and_siblings(ContextView::Resident(&snap), &blast_req)?;
    let blast_store = blast_radius_and_siblings(ContextView::Store(&ro), &blast_req)?;
    let sibs_res: Vec<String> = blast_res
        .siblings
        .iter()
        .map(|s| s.qualified_name.clone())
        .collect();
    let sibs_store: Vec<String> = blast_store
        .siblings
        .iter()
        .map(|s| s.qualified_name.clone())
        .collect();
    assert_eq!(sibs_res, sibs_store);

    let diff_req = DiffImpactRequest {
        changes: vec![ChangedRange {
            rel_path: "auth.rs".to_owned(),
            old_line_start: 1,
            old_line_end: 1,
            new_line_start: 1,
            new_line_end: 1,
            kind: DiffChangeKind::Modified,
        }],
        ..Default::default()
    };
    let diff_res = impact_diff(ContextView::Resident(&snap), &diff_req)?;
    let diff_store = impact_diff(ContextView::Store(&ro), &diff_req)?;
    let changed_res: Vec<String> = diff_res
        .changed_symbols
        .iter()
        .map(|s| s.qualified_name.clone())
        .collect();
    let changed_store: Vec<String> = diff_store
        .changed_symbols
        .iter()
        .map(|s| s.qualified_name.clone())
        .collect();
    assert_eq!(changed_res, changed_store);

    assert_eq!(fp_before, fingerprint(&ro)?);
    Ok(())
}

#[test]
fn context_compiler_respects_worktree_overlay_isolation() -> Result {
    let f = Fixture::new()?;
    f.write("base.rs", "pub fn base_fn() -> i32 { 1 }\n")?;
    f.write("caller.rs", "pub fn run_base() { base_fn(); }\n")?;
    let wt_id = f.linked()?;
    drop(f.sync()?);

    fs::remove_file(f.wt.join("base.rs"))?;
    f.write_wt("wt.rs", "pub fn wt_fn() -> i32 { 2 }\n")?;
    f.write_wt("caller2.rs", "pub fn run_wt() { wt_fn(); }\n")?;
    drop(CodeGraph::open_or_sync(&f.hub, &wt_id)?.0);

    let wt_ro = f.ro(&wt_id)?;
    let pack_wt = context_pack(
        ContextView::Store(&wt_ro),
        &ContextRequestV2 {
            query: Some("`wt_fn`".to_owned()),
            ..Default::default()
        },
    )?;
    assert!(
        pack_wt
            .anchors
            .iter()
            .any(|a| a.qualified_name == "wt_fn" || a.qualified_name.ends_with("wt_fn"))
    );
    assert!(
        !pack_wt
            .anchors
            .iter()
            .any(|a| a.qualified_name.ends_with("base_fn"))
    );

    let blast_wt = blast_radius_and_siblings(
        ContextView::Store(&wt_ro),
        &BlastRequest {
            targets: vec!["wt_fn".to_owned()],
            ..Default::default()
        },
    )?;
    assert!(!blast_wt.matched_symbols.is_empty());

    let pack_base = context_pack(
        ContextView::Store(&wt_ro),
        &ContextRequestV2 {
            query: Some("`base_fn`".to_owned()),
            ..Default::default()
        },
    )?;
    assert!(
        !pack_base
            .anchors
            .iter()
            .any(|a| a.qualified_name.ends_with("base_fn"))
    );
    Ok(())
}

#[test]
fn context_compiler_handles_empty_and_legacy_v1_db_gracefully() -> Result {
    // (a) Empty repo with zero indexed source files.
    let f_empty = Fixture::new()?;
    f_empty.write("README.md", "# empty repo\n")?;
    f_empty.git_commit_all("empty")?;
    drop(f_empty.sync()?);

    let empty_id = Identity::bind(&f_empty.root)?;
    let ro = f_empty.ro(&empty_id)?;
    let fp_before = fingerprint(&ro)?;

    let pack = context_pack(ContextView::Store(&ro), &ContextRequestV2::default())?;
    assert!(pack.anchors.is_empty());

    let blast = blast_radius_and_siblings(
        ContextView::Store(&ro),
        &BlastRequest {
            targets: vec!["missing_symbol".to_owned()],
            ..Default::default()
        },
    )?;
    assert_eq!(blast.risk_level, "unknown");

    let diff = impact_diff(ContextView::Store(&ro), &DiffImpactRequest::default())?;
    assert!(diff.changed_symbols.is_empty());

    let slice = architecture_slice(ContextView::Store(&ro), &ArchitectureRequest::default())?;
    assert_eq!(slice.coverage, "empty");
    assert_eq!(slice.topology_digest.len(), 64);

    assert_eq!(fp_before, fingerprint(&ro)?);

    // (b) Minimal legacy v1-style DB with only cg_meta(schema_version='1').
    let f_legacy = Fixture::new()?;
    f_legacy.write("README.md", "# legacy\n")?;
    let legacy_id = Identity::bind(&f_legacy.root)?;
    let db_dir = codegraph_dir_for(&f_legacy.hub, &legacy_id);
    fs::create_dir_all(&db_dir)?;
    let db_path = db_dir.join("graph.sqlite");
    {
        let conn = Connection::open(&db_path)?;
        conn.execute_batch(
            "CREATE TABLE cg_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);\n\
             INSERT INTO cg_meta(key, value) VALUES ('schema_version', '1');",
        )?;
    }
    let bytes_before = fs::read(&db_path)?;
    let entries_before: Vec<PathBuf> = fs::read_dir(&db_dir)?
        .collect::<std::io::Result<Vec<_>>>()?
        .into_iter()
        .map(|e| e.path())
        .collect();

    if let Some(legacy_ro) = CodeGraph::open_readonly_offline(&f_legacy.hub, &legacy_id)? {
        let legacy_pack =
            context_pack(ContextView::Store(&legacy_ro), &ContextRequestV2::default())?;
        assert!(legacy_pack.anchors.is_empty());
    }

    let bytes_after = fs::read(&db_path)?;
    let entries_after: Vec<PathBuf> = fs::read_dir(&db_dir)?
        .collect::<std::io::Result<Vec<_>>>()?
        .into_iter()
        .map(|e| e.path())
        .collect();
    assert_eq!(bytes_before, bytes_after);
    assert_eq!(entries_before, entries_after);
    Ok(())
}

// ---------- R1 BLOCK regression tests (added for cross-family review fixes) ----------

#[test]
fn r1_block1_resident_matches_store_on_resolved_cross_module_imports() -> Result {
    let f = Fixture::new()?;
    f.write("src/alpha/mod.rs", "pub fn alpha_fn() -> i32 { 1 }\n")?;
    f.write(
        "src/beta/mod.rs",
        "use crate::alpha::alpha_fn;\npub fn beta_fn() -> i32 { alpha_fn() }\n",
    )?;
    drop(f.sync()?);
    let id = Identity::bind(&f.root)?;
    let ro = f.ro(&id)?;
    let snap = ro
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("unexpected fallback")?;
    let req = ArchitectureRequest::default();
    let store_slice = architecture_slice(ContextView::Store(&ro), &req)?;
    let res_slice = architecture_slice(ContextView::Resident(&snap), &req)?;
    assert_eq!(store_slice.dependencies, res_slice.dependencies);
    assert_eq!(store_slice.coverage, res_slice.coverage);
    assert_eq!(store_slice.topology_digest, res_slice.topology_digest);
    assert_eq!(store_slice.modules, res_slice.modules);
    assert_eq!(store_slice.hubs, res_slice.hubs);
    assert!(
        store_slice
            .dependencies
            .iter()
            .any(|d| d.src_module == "src/beta" && d.dst_module == "src/alpha"),
        "fixture must produce a real cross-module dependency: {:?}",
        store_slice.dependencies
    );
    Ok(())
}

#[test]
fn r1_block2_mixed_and_pure_added_diffs_escalate_by_combined_file_count() -> Result {
    let f = Fixture::new()?;
    f.write(
        "a.rs",
        "pub fn helper_fn() -> i32 { 41 }\npub fn caller_fn() { helper_fn(); }\n",
    )?;
    for i in 1..=8 {
        f.write(
            &format!("add{i}.rs"),
            &format!("pub fn added_fn_{i}() {{}}\n"),
        )?;
    }
    drop(f.sync()?);
    let id = Identity::bind(&f.root)?;
    let ro = f.ro(&id)?;

    let mut changes = vec![ChangedRange {
        rel_path: "a.rs".to_owned(),
        old_line_start: 1,
        old_line_end: 1,
        new_line_start: 1,
        new_line_end: 1,
        kind: DiffChangeKind::Modified,
    }];
    for i in 1..=7 {
        changes.push(ChangedRange {
            rel_path: format!("add{i}.rs"),
            old_line_start: 0,
            old_line_end: 0,
            new_line_start: 1,
            new_line_end: 1,
            kind: DiffChangeKind::Added,
        });
    }
    let mixed = impact_diff(
        ContextView::Store(&ro),
        &DiffImpactRequest {
            changes,
            ..Default::default()
        },
    )?;
    assert!(
        matches!(mixed.test_plan, TestPlan::FullRegression { .. }),
        "1 modified + 7 added (8 files) must escalate, got {:?}",
        mixed.test_plan
    );

    let pure_changes: Vec<ChangedRange> = (1..=8)
        .map(|i| ChangedRange {
            rel_path: format!("add{i}.rs"),
            old_line_start: 0,
            old_line_end: 0,
            new_line_start: 1,
            new_line_end: 1,
            kind: DiffChangeKind::Added,
        })
        .collect();
    let pure = impact_diff(
        ContextView::Store(&ro),
        &DiffImpactRequest {
            changes: pure_changes,
            ..Default::default()
        },
    )?;
    assert!(
        matches!(pure.test_plan, TestPlan::FullRegression { .. }),
        "pure-added 8 files must escalate, got {:?}",
        pure.test_plan
    );
    Ok(())
}

#[test]
fn r1_block3_partial_context_pack_never_returns_targeted_plan() -> Result {
    let f = Fixture::new()?;
    f.write("lib.rs", "pub fn plain_fn() -> i32 { 1 }\n")?;
    drop(f.sync()?);
    let id = Identity::bind(&f.root)?;
    let ro = f.ro(&id)?;
    let pack = context_pack(
        ContextView::Store(&ro),
        &ContextRequestV2 {
            symbols: vec!["plain_fn".to_owned()],
            files: vec!["auth.rs".to_owned()],
            ..Default::default()
        },
    )?;
    assert_eq!(pack.coverage, "partial");
    assert!(
        matches!(pack.required_tests, TestPlan::FullRegression { .. }),
        "partial coverage must escalate, got {:?}",
        pack.required_tests
    );
    Ok(())
}

#[test]
fn r1_block4_budget_hard_cap_with_oversized_unmatched_term() -> Result {
    let f = Fixture::new()?;
    f.write("lib.rs", "pub fn plain_fn() -> i32 { 1 }\n")?;
    drop(f.sync()?);
    let id = Identity::bind(&f.root)?;
    let ro = f.ro(&id)?;
    let long_term = "长".repeat(400);
    let pack = context_pack(
        ContextView::Store(&ro),
        &ContextRequestV2 {
            symbols: vec![long_term],
            budget_chars: 600,
            ..Default::default()
        },
    )?;
    assert!(pack.truncated);
    assert!(
        pack.estimated_chars <= 600,
        "estimated {}",
        pack.estimated_chars
    );
    let serialized = serde_json::to_string(&pack)?;
    assert!(serialized.len() <= 600, "serialized {}", serialized.len());
    assert!(matches!(
        pack.required_tests,
        TestPlan::FullRegression { .. }
    ));
    Ok(())
}

#[test]
fn r1_block5_legacy_core_tables_without_module_deps_all_primitives_ok() -> Result {
    let f = Fixture::new()?;
    f.write(
        "a.rs",
        "pub fn alpha_fn() -> i32 { beta_fn() }\npub fn beta_fn() -> i32 { 1 }\n",
    )?;
    let db_path = {
        let g = f.sync()?;
        let p = g.db_path().to_path_buf();
        drop(g);
        p
    };
    {
        let conn = Connection::open(&db_path)?;
        conn.execute_batch(
            "DROP TABLE IF EXISTS cg_module_deps;\n\
             DROP TABLE IF EXISTS cg_hook_summary;\n\
             DROP TABLE IF EXISTS cg_pagerank;\n\
             DROP TABLE IF EXISTS cg_symbols_fts_tokens;\n\
             DROP TABLE IF EXISTS cg_arch_slice;\n\
             DROP TABLE IF EXISTS cg_type_facts;\n\
             DROP TABLE IF EXISTS cg_symbol_keys;\n\
             DROP TABLE IF EXISTS cg_meta;",
        )?;
    }
    let id = Identity::bind(&f.root)?;
    let ro = f.ro(&id)?;
    let fp_before = fingerprint(&ro)?;
    let bytes_before = fs::read(&db_path)?;
    let pack = context_pack(
        ContextView::Store(&ro),
        &ContextRequestV2 {
            symbols: vec!["alpha_fn".to_owned()],
            ..Default::default()
        },
    )?;
    assert!(
        pack.anchors
            .iter()
            .any(|a| a.qualified_name.ends_with("alpha_fn"))
    );
    let blast = blast_radius_and_siblings(
        ContextView::Store(&ro),
        &BlastRequest {
            targets: vec!["beta_fn".to_owned()],
            ..Default::default()
        },
    )?;
    assert_eq!(blast.risk_level, "low");
    let diff = impact_diff(
        ContextView::Store(&ro),
        &DiffImpactRequest {
            changes: vec![ChangedRange {
                rel_path: "a.rs".to_owned(),
                old_line_start: 1,
                old_line_end: 1,
                new_line_start: 1,
                new_line_end: 1,
                kind: DiffChangeKind::Modified,
            }],
            ..Default::default()
        },
    )?;
    assert!(
        diff.changed_symbols
            .iter()
            .any(|s| s.qualified_name.ends_with("alpha_fn"))
    );
    let slice = architecture_slice(ContextView::Store(&ro), &ArchitectureRequest::default())?;
    assert_eq!(slice.topology_digest.len(), 64);
    assert_eq!(fp_before, fingerprint(&ro)?);
    assert_eq!(bytes_before, fs::read(&db_path)?);
    Ok(())
}

#[test]
fn r1_block6_overlay_slice_window_independent_digest_matches_resident() -> Result {
    let f = Fixture::new()?;
    f.write("src/m1/mod.rs", "pub fn alpha_fn() -> i32 { 1 }\n")?;
    f.write(
        "src/m2/mod.rs",
        "use crate::m1::alpha_fn;\npub fn beta_fn() -> i32 { alpha_fn() }\n",
    )?;
    let wt_id = f.linked()?;
    f.write_wt("src/m3/mod.rs", "pub fn gamma_fn() -> i32 { 3 }\n")?;
    drop(CodeGraph::open_or_sync(&f.hub, &wt_id)?.0);
    let ro = f.ro(&wt_id)?;
    let snap = ro
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("unexpected fallback")?;
    let req = ArchitectureRequest {
        max_modules: 1,
        max_hubs: 12,
        max_deps: 1,
        max_cycles: 3,
    };
    let store_slice = architecture_slice(ContextView::Store(&ro), &req)?;
    let res_slice = architecture_slice(ContextView::Resident(&snap), &req)?;
    assert_eq!(store_slice.dependencies, res_slice.dependencies);
    assert_eq!(store_slice.modules, res_slice.modules);
    assert_eq!(store_slice.topology_digest, res_slice.topology_digest);
    let digest_before = store_slice.topology_digest;

    f.write_wt(
        "src/m1/mod.rs",
        "pub fn alpha_fn() -> i32 { 1 }\npub fn delta_fn() -> i32 { 4 }\n",
    )?;
    drop(CodeGraph::open_or_sync(&f.hub, &wt_id)?.0);
    let ro2 = f.ro(&wt_id)?;
    let slice2 = architecture_slice(ContextView::Store(&ro2), &req)?;
    assert_ne!(
        digest_before, slice2.topology_digest,
        "export outside max_modules/max_deps window must still change full-project digest"
    );
    Ok(())
}

#[test]
fn r1_block7_siblings_never_cross_language_family() -> Result {
    let f = Fixture::new()?;
    f.write(
        "proc.rs",
        "pub fn process_item(a: i32, b: i32) -> i32 { a + b }\n",
    )?;
    f.write(
        "other.rs",
        "pub fn process_item(a: i32, b: i32) -> i32 { a - b }\n",
    )?;
    f.write("proc.py", "def process_item(a, b):\n    return a + b\n")?;
    drop(f.sync()?);
    let id = Identity::bind(&f.root)?;
    let ro = f.ro(&id)?;
    let blast = blast_radius_and_siblings(
        ContextView::Store(&ro),
        &BlastRequest {
            targets: vec!["proc.rs".to_owned()],
            ..Default::default()
        },
    )?;
    assert!(
        blast.siblings.iter().all(|s| s.rel_path != "proc.py"),
        "python sibling must never be recalled for rust seed: {:?}",
        blast.siblings
    );
    assert!(
        blast.siblings.iter().any(|s| s.rel_path == "other.rs"),
        "same-language rust sibling should still be recalled: {:?}",
        blast.siblings
    );
    Ok(())
}

#[test]
fn r1_note2_rel_path_normalization_matches_dotted_and_backslash_files() -> Result {
    let f = Fixture::new()?;
    f.write("src/plain.rs", "pub fn plain_fn() -> i32 { 1 }\n")?;
    drop(f.sync()?);
    let id = Identity::bind(&f.root)?;
    let ro = f.ro(&id)?;
    for raw in ["./src/plain.rs", "src\\plain.rs"] {
        let pack = context_pack(
            ContextView::Store(&ro),
            &ContextRequestV2 {
                files: vec![raw.to_owned()],
                ..Default::default()
            },
        )?;
        assert!(
            pack.anchors
                .iter()
                .any(|a| a.qualified_name.ends_with("plain_fn")),
            "file {raw} must match src/plain.rs anchors: {:?}",
            pack.anchors
        );
        assert!(
            pack.unknowns
                .iter()
                .all(|u| !u.starts_with("unmatched_file")),
            "file {raw} must not be unmatched: {:?}",
            pack.unknowns
        );
    }
    Ok(())
}

fn synced_views(f: &Fixture) -> Result<(CodeGraph, std::sync::Arc<GraphSnapshot>)> {
    drop(f.sync()?);
    let ro = f.ro(&Identity::bind(&f.root)?)?;
    let snap = ro
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("unexpected fallback")?;
    Ok((ro, snap))
}

#[test]
fn r2_block1_max_anchors_truncation_preserves_high_risk_full_regression() -> Result {
    let f = Fixture::new()?;
    let files: Vec<_> = (0..8)
        .map(|i| format!("src/independent_component_{i}.rs"))
        .collect();
    for (i, path) in files.iter().enumerate() {
        f.write(path, &format!("pub fn independent_{i}() {{}}\n"))?;
    }
    let (ro, snap) = synced_views(&f)?;
    for view in [ContextView::Resident(&snap), ContextView::Store(&ro)] {
        let mut req = ContextRequestV2 {
            files: files.clone(),
            max_anchors: 1,
            max_tests: 0,
            ..Default::default()
        };
        let pack = context_pack(view, &req)?;
        assert_eq!(pack.coverage, "ok");
        assert_eq!(pack.anchors.len(), 1);
        assert!(
            matches!(pack.required_tests, TestPlan::FullRegression { .. }),
            "eight independent files must escalate, got {:?}",
            pack.required_tests
        );
        assert_eq!(pack.affected_files, files);

        req.budget_chars = 600;
        let tight = context_pack(view, &req)?;
        assert!(tight.truncated);
        assert!(matches!(
            tight.required_tests,
            TestPlan::FullRegression { .. }
        ));
        assert_eq!(serde_json::to_string(&tight)?.len(), tight.estimated_chars);
        assert!(tight.estimated_chars <= req.budget_chars);

        req.files.pop();
        let below_threshold = context_pack(view, &req)?;
        assert!(matches!(
            below_threshold.required_tests,
            TestPlan::Module { .. }
        ));

        req.files.clear();
        req.query = Some("`independent_`".to_owned());
        let query_only = context_pack(view, &req)?;
        assert_eq!(query_only.anchors.len(), 1);
        assert_eq!(query_only.coverage, "ok");
        assert!(matches!(
            query_only.required_tests,
            TestPlan::FullRegression { .. }
        ));
    }
    Ok(())
}

#[test]
fn r2_block1_truncated_explicit_seed_callers_escalate_risk() -> Result {
    let f = Fixture::new()?;
    f.write("a.rs", "pub fn front_entry() {}\n")?;
    f.write("b.rs", "pub fn fanout_origin() {}\n")?;
    let callers: Vec<_> = (0..8).map(|i| format!("client{i}.rs")).collect();
    for (i, path) in callers.iter().enumerate() {
        f.write(
            path,
            &format!("pub fn client_{i}() {{ fanout_origin(); }}\n"),
        )?;
    }
    let (ro, snap) = synced_views(&f)?;
    for view in [ContextView::Resident(&snap), ContextView::Store(&ro)] {
        let req = ContextRequestV2 {
            query: Some("`front_entry`".to_owned()),
            files: vec!["a.rs".to_owned(), "b.rs".to_owned()],
            max_anchors: 1,
            ..Default::default()
        };
        let pack = context_pack(view, &req)?;
        assert_eq!(pack.coverage, "ok");
        assert_eq!(pack.anchors.len(), 1);
        assert_eq!(pack.anchors[0].rel_path, "a.rs");
        assert!(
            matches!(pack.required_tests, TestPlan::FullRegression { .. }),
            "hidden b.rs has eight callers, got {:?}",
            pack.required_tests
        );
        assert!(
            callers
                .iter()
                .all(|path| pack.affected_files.contains(path))
        );

        // A prefix match in explicit symbols ranks below the exact query hit.
        let by_symbol = context_pack(
            view,
            &ContextRequestV2 {
                files: Vec::new(),
                symbols: vec!["fanout_origi".to_owned()],
                ..req
            },
        )?;
        assert_eq!(by_symbol.coverage, "ok");
        assert_eq!(by_symbol.anchors.len(), 1);
        assert_eq!(by_symbol.anchors[0].rel_path, "a.rs");
        assert!(matches!(
            by_symbol.required_tests,
            TestPlan::FullRegression { .. }
        ));
        assert!(
            callers
                .iter()
                .all(|path| by_symbol.affected_files.contains(path))
        );
    }
    Ok(())
}

#[test]
fn r2_block2_missing_file_not_masked_by_substring_search() -> Result {
    let f = Fixture::new()?;
    f.write("src/foobar.rs", "pub fn bar_rs() {}\n")?;
    let (ro, snap) = synced_views(&f)?;
    let req = ContextRequestV2 {
        files: vec!["bar.rs".to_owned()],
        ..Default::default()
    };
    let resident = context_pack(ContextView::Resident(&snap), &req)?;
    let store = context_pack(ContextView::Store(&ro), &req)?;
    let db_path = ro.db_path().to_path_buf();
    drop(ro);

    // Reduce this fixture to the legacy core tables, including removal of both FTS indexes.
    {
        let conn = Connection::open(&db_path)?;
        conn.execute_batch(
            "DROP TABLE cg_symbols_fts;
             DROP TABLE cg_symbols_fts_tokens;
             DROP TABLE cg_module_deps;
             DROP TABLE cg_hook_summary;
             DROP TABLE cg_pagerank;
             DROP TABLE cg_arch_slice;
             DROP TABLE cg_type_facts;
             DROP TABLE cg_symbol_keys;
             DROP TABLE cg_memory_links;
             DROP TABLE cg_meta;",
        )?;
    }
    let bytes = fs::read(&db_path)?;
    let legacy = f.ro(&Identity::bind(&f.root)?)?;
    let before = fingerprint(&legacy)?;
    let legacy_pack = context_pack(ContextView::Store(&legacy), &req)?;
    assert_eq!(before, fingerprint(&legacy)?);
    assert_eq!(bytes, fs::read(&db_path)?);
    for pack in [legacy_pack, store, resident] {
        assert!(
            pack.unknowns.iter().any(|u| u == "unmatched_file:bar.rs"),
            "missing bar.rs must not match src/foobar.rs, got {pack:?}"
        );
        assert_eq!(pack.coverage, "partial");
        assert!(pack.anchors.is_empty());
        assert!(matches!(
            pack.required_tests,
            TestPlan::FullRegression { .. }
        ));
    }
    Ok(())
}

#[test]
fn r2_block1_extra_explicit_blast_target_marks_incomplete_coverage() -> Result {
    let f = Fixture::new()?;
    // Top-level calls count as incoming edges but have no caller symbol in impact.
    // This keeps risk low so only incomplete coverage can require full regression.
    let seeds: String = (0..64)
        .map(|i| format!("def seed_{i}(): pass\nseed_{i}()\n"))
        .collect();
    f.write("seeds.py", &seeds)?;
    f.write("extra.py", "def extra_entry(): pass\n")?;
    let (ro, snap) = synced_views(&f)?;
    for view in [ContextView::Resident(&snap), ContextView::Store(&ro)] {
        let mut req = ContextRequestV2 {
            files: vec!["seeds.py".to_owned()],
            max_anchors: 1,
            max_siblings: 0,
            max_tests: 0,
            ..Default::default()
        };
        let at_limit = context_pack(view, &req)?;
        assert_eq!(at_limit.coverage, "ok");
        assert_eq!(at_limit.anchors[0].caller_count, 1);
        assert!(matches!(at_limit.required_tests, TestPlan::Module { .. }));

        req.query = Some("`extra_entry`".to_owned());
        let over_limit = context_pack(view, &req)?;
        assert_eq!(over_limit.anchors[0].rel_path, "extra.py");
        assert_eq!(over_limit.coverage, "partial");
        assert!(
            over_limit
                .unknowns
                .iter()
                .any(|u| u == "explicit_blast_truncated")
        );
        assert!(matches!(
            over_limit.required_tests,
            TestPlan::FullRegression { .. }
        ));
    }
    Ok(())
}

#[test]
fn r2_block2_explicit_file_without_symbols_is_uncovered_even_on_empty_index() -> Result {
    let f = Fixture::new()?;
    f.write("src/empty.rs", "// no declarations\n")?;
    let (ro, snap) = synced_views(&f)?;
    for view in [ContextView::Resident(&snap), ContextView::Store(&ro)] {
        let mut req = ContextRequestV2::default();
        assert_eq!(context_pack(view, &req)?.coverage, "empty");
        req.files.push("./src/empty.rs".to_owned());
        let pack = context_pack(view, &req)?;
        assert_eq!(pack.coverage, "partial");
        assert_eq!(pack.unknowns, ["unmatched_file:src/empty.rs"]);
        assert!(matches!(
            pack.required_tests,
            TestPlan::FullRegression { .. }
        ));
    }
    Ok(())
}

// ---------- Live E2E defects: output caps, exact sym.id, honesty markers ----------

#[test]
fn m3_impact_diff_caps_large_blast_and_preserves_full_risk() -> Result {
    let f = Fixture::new()?;
    let mut target = String::new();
    for i in 0..16 {
        target.push_str(&format!("pub fn exported_{i}() {{}}\n"));
    }
    target.push_str("// detached maintenance note\n");
    f.write("src/zz_target.rs", &target)?;
    // exported_0..7 each gain 10 callers (80 files); exported_8..15 gain 1 each.
    let mut caller_specs: Vec<usize> = Vec::new();
    for exp in 0..8 {
        for _ in 0..10 {
            caller_specs.push(exp);
        }
    }
    for exp in 8..16 {
        caller_specs.push(exp);
    }
    for (n, exp) in caller_specs.iter().enumerate() {
        f.write(
            &format!("src/caller_{n}.rs"),
            &format!("pub fn caller_{n}() {{ exported_{exp}(); }}\n"),
        )?;
    }
    let (ro, snap) = synced_views(&f)?;
    let fp_before = fingerprint(&ro)?;
    let req = DiffImpactRequest {
        changes: vec![ChangedRange {
            rel_path: "src/zz_target.rs".to_owned(),
            old_line_start: 17,
            old_line_end: 17,
            new_line_start: 17,
            new_line_end: 17,
            kind: DiffChangeKind::Modified,
        }],
        ..Default::default()
    };
    let store = impact_diff(ContextView::Store(&ro), &req)?;
    let res = impact_diff(ContextView::Resident(&snap), &req)?;
    for report in [&store, &res] {
        assert!(
            report.affected_symbols.len() <= 50,
            "affected_symbols must be capped at 50, got {}",
            report.affected_symbols.len()
        );
        assert!(
            report.affected_files.len() <= 64,
            "affected_files must be capped at 64, got {}",
            report.affected_files.len()
        );
        assert!(
            matches!(report.test_plan, TestPlan::FullRegression { .. }),
            "truncated fallback must fail closed, got {:?}",
            report.test_plan
        );
        assert_eq!(report.risk_level.as_deref(), Some("high"));
        assert!(
            report.total_affected_symbols.is_some_and(|n| n > 50),
            "total_affected_symbols must preserve the full count, got {:?}",
            report.total_affected_symbols
        );
        assert!(
            report.total_affected_files.is_some_and(|n| n > 64),
            "total_affected_files must preserve the full count, got {:?}",
            report.total_affected_files
        );
        assert!(
            report
                .unknowns
                .iter()
                .any(|u| u.starts_with("fallback_exported_truncated:")),
            "fallback truncation marker required: {:?}",
            report.unknowns
        );
        assert!(
            report
                .unknowns
                .iter()
                .any(|u| u.starts_with("affected_symbols_truncated:")),
            "affected_symbols truncation marker required: {:?}",
            report.unknowns
        );
        assert!(
            report
                .unknowns
                .iter()
                .any(|u| u.starts_with("affected_files_truncated:")),
            "affected_files truncation marker required: {:?}",
            report.unknowns
        );
    }
    let edge_keys = |report: &t3_rustgraph::context::DiffImpactReport| {
        report
            .affected_symbols
            .iter()
            .map(|e| {
                (
                    e.src_rel_path.clone(),
                    e.src_name.clone(),
                    e.dst_name.clone(),
                    e.depth,
                    e.line,
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(edge_keys(&store), edge_keys(&res));
    assert_eq!(store.affected_files, res.affected_files);
    assert_eq!(store.unknowns, res.unknowns);
    let changed_ids = |report: &t3_rustgraph::context::DiffImpactReport| {
        report
            .changed_symbols
            .iter()
            .map(|s| s.id.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(changed_ids(&store), changed_ids(&res));
    assert_eq!(fp_before, fingerprint(&ro)?);
    Ok(())
}

#[test]
fn m3_blast_caps_large_fanin_and_preserves_primary_files_and_risk() -> Result {
    let f = Fixture::new()?;
    f.write("zz_hot.rs", "pub fn hot_fn() -> i32 { 1 }\n")?;
    for i in 0..72 {
        f.write(
            &format!("caller_{i}.rs"),
            &format!("pub fn caller_{i}() {{ hot_fn(); }}\n"),
        )?;
    }
    let (ro, snap) = synced_views(&f)?;
    let fp_before = fingerprint(&ro)?;
    let req = BlastRequest {
        targets: vec!["hot_fn".to_owned()],
        ..Default::default()
    };
    let store = blast_radius_and_siblings(ContextView::Store(&ro), &req)?;
    let res = blast_radius_and_siblings(ContextView::Resident(&snap), &req)?;
    for report in [&store, &res] {
        assert!(
            report.affected_symbols.len() <= 50,
            "affected_symbols must be capped at 50, got {}",
            report.affected_symbols.len()
        );
        assert!(
            report.affected_files.len() <= 64,
            "affected_files must be capped at 64, got {}",
            report.affected_files.len()
        );
        assert!(
            report.affected_files.iter().any(|p| p == "zz_hot.rs"),
            "primary file zz_hot.rs must survive truncation: {:?}",
            report.affected_files
        );
        assert_eq!(report.risk_level, "high");
        assert!(
            report.total_affected_symbols.is_some_and(|n| n > 50),
            "total_affected_symbols must preserve the full count, got {:?}",
            report.total_affected_symbols
        );
        assert!(
            report.total_affected_files.is_some_and(|n| n > 64),
            "total_affected_files must preserve the full count, got {:?}",
            report.total_affected_files
        );
        assert!(
            matches!(report.test_plan, TestPlan::FullRegression { .. }),
            "high risk must escalate, got {:?}",
            report.test_plan
        );
        assert!(
            report
                .unknowns
                .iter()
                .any(|u| u.starts_with("affected_symbols_truncated:")),
            "affected_symbols truncation marker required: {:?}",
            report.unknowns
        );
        assert!(
            report
                .unknowns
                .iter()
                .any(|u| u.starts_with("affected_files_truncated:")),
            "affected_files truncation marker required: {:?}",
            report.unknowns
        );
    }
    assert_eq!(store.affected_files, res.affected_files);
    assert_eq!(store.unknowns, res.unknowns);
    assert_eq!(store.risk_level, res.risk_level);
    assert_eq!(store.test_plan, res.test_plan);
    let edge_keys = |report: &t3_rustgraph::context::BlastReport| {
        report
            .affected_symbols
            .iter()
            .map(|e| {
                (
                    e.src_rel_path.clone(),
                    e.src_name.clone(),
                    e.dst_name.clone(),
                    e.depth,
                    e.line,
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(edge_keys(&store), edge_keys(&res));
    assert_eq!(fp_before, fingerprint(&ro)?);
    Ok(())
}

#[test]
fn m3_impact_diff_uses_exact_symbol_id_for_same_named_functions() -> Result {
    let f = Fixture::new()?;
    f.write(
        "src/a.ts",
        "export function sharedHelper(): number { return 1; }\n",
    )?;
    f.write(
        "src/b.ts",
        "export function sharedHelper(): number { return 2; }\n",
    )?;
    f.write(
        "src/useA.ts",
        "import { sharedHelper } from \"./a\";\nexport function callerA(): number { return sharedHelper(); }\n",
    )?;
    f.write(
        "src/useB.ts",
        "import { sharedHelper } from \"./b\";\nexport function callerB(): number { return sharedHelper(); }\n",
    )?;
    let (ro, snap) = synced_views(&f)?;
    let fp_before = fingerprint(&ro)?;
    let req = DiffImpactRequest {
        changes: vec![ChangedRange {
            rel_path: "src/a.ts".to_owned(),
            old_line_start: 1,
            old_line_end: 1,
            new_line_start: 1,
            new_line_end: 1,
            kind: DiffChangeKind::Modified,
        }],
        ..Default::default()
    };
    let store = impact_diff(ContextView::Store(&ro), &req)?;
    let res = impact_diff(ContextView::Resident(&snap), &req)?;
    for report in [&store, &res] {
        assert!(
            report
                .affected_symbols
                .iter()
                .any(|e| e.src_rel_path == "src/useA.ts"),
            "caller of a.ts sharedHelper must be included: {:?}",
            report.affected_symbols
        );
        assert!(
            report
                .affected_symbols
                .iter()
                .all(|e| e.src_rel_path != "src/useB.ts"),
            "same-named b.ts caller must not be pulled in: {:?}",
            report.affected_symbols
        );
        assert!(
            !report.affected_files.iter().any(|p| p == "src/useB.ts"),
            "src/useB.ts must not appear in affected_files: {:?}",
            report.affected_files
        );
    }
    let src_paths = |report: &t3_rustgraph::context::DiffImpactReport| {
        report
            .affected_symbols
            .iter()
            .map(|e| e.src_rel_path.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(src_paths(&store), src_paths(&res));
    assert_eq!(fp_before, fingerprint(&ro)?);
    Ok(())
}

#[test]
fn m3_architecture_slice_single_bucket_and_disjoint_modules_report_ok() -> Result {
    // Single-bucket repo: root files share one bucket and have no module deps.
    let f_single = Fixture::new()?;
    f_single.write("a.rs", "pub fn alpha_fn() -> i32 { beta_fn() }\n")?;
    f_single.write("b.rs", "pub fn beta_fn() -> i32 { 1 }\n")?;
    let (ro_single, snap_single) = synced_views(&f_single)?;
    let req = ArchitectureRequest::default();
    let store_single = architecture_slice(ContextView::Store(&ro_single), &req)?;
    let res_single = architecture_slice(ContextView::Resident(&snap_single), &req)?;
    assert_eq!(store_single.coverage, "ok");
    assert_eq!(res_single.coverage, "ok");
    assert_eq!(store_single.modules, res_single.modules);
    assert_eq!(store_single.dependencies, res_single.dependencies);
    assert_eq!(store_single.topology_digest, res_single.topology_digest);
    drop(ro_single);
    drop(snap_single);

    // Disjoint modules: crates/ internal edge only, scripts/ isolated, no cross deps.
    let f_disjoint = Fixture::new()?;
    f_disjoint.write(
        "crates/one.rs",
        "pub fn crate_entry() -> i32 { crate_leaf() }\n",
    )?;
    f_disjoint.write("crates/two.rs", "pub fn crate_leaf() -> i32 { 1 }\n")?;
    f_disjoint.write(
        "scripts/run.ts",
        "export function scriptEntry(): number { return 1; }\n",
    )?;
    let (ro_disjoint, snap_disjoint) = synced_views(&f_disjoint)?;
    let store_disjoint = architecture_slice(ContextView::Store(&ro_disjoint), &req)?;
    let res_disjoint = architecture_slice(ContextView::Resident(&snap_disjoint), &req)?;
    assert_eq!(store_disjoint.coverage, "ok");
    assert_eq!(res_disjoint.coverage, "ok");
    assert_eq!(store_disjoint.modules, res_disjoint.modules);
    assert_eq!(store_disjoint.dependencies, res_disjoint.dependencies);
    assert_eq!(store_disjoint.topology_digest, res_disjoint.topology_digest);
    Ok(())
}

#[test]
fn m3_legacy_v1_schema_reports_stale_freshness_and_partial_slice() -> Result {
    let f = Fixture::new()?;
    f.write("src/m1/mod.rs", "pub fn alpha_fn() -> i32 { 1 }\n")?;
    f.write(
        "src/m2/mod.rs",
        "use crate::m1::alpha_fn;\npub fn beta_fn() -> i32 { alpha_fn() }\n",
    )?;
    let db_path = {
        let g = f.sync()?;
        let p = g.db_path().to_path_buf();
        drop(g);
        p
    };
    let id = Identity::bind(&f.root)?;

    // Variant A: schema_version='1' but cg_module_deps still present (with a row).
    {
        let conn = Connection::open(&db_path)?;
        conn.execute(
            "UPDATE cg_meta SET value = '1' WHERE key = 'schema_version'",
            [],
        )?;
    }
    {
        let ro = f.ro(&id)?;
        let fp_before = fingerprint(&ro)?;
        let bytes_before = fs::read(&db_path)?;
        let pack = context_pack(ContextView::Store(&ro), &ContextRequestV2::default())?;
        assert_eq!(
            pack.freshness, "stale",
            "v1 schema with cg_module_deps must report stale freshness"
        );
        let slice = architecture_slice(ContextView::Store(&ro), &ArchitectureRequest::default())?;
        assert_eq!(
            slice.coverage, "partial",
            "v1 schema with cg_module_deps must report partial slice"
        );
        assert_eq!(fp_before, fingerprint(&ro)?);
        assert_eq!(bytes_before, fs::read(&db_path)?);
    }

    // Variant B: schema_version='1' and cg_module_deps dropped.
    {
        let conn = Connection::open(&db_path)?;
        conn.execute_batch("DROP TABLE IF EXISTS cg_module_deps;")?;
    }
    {
        let ro = f.ro(&id)?;
        let fp_before = fingerprint(&ro)?;
        let bytes_before = fs::read(&db_path)?;
        let pack = context_pack(ContextView::Store(&ro), &ContextRequestV2::default())?;
        assert_eq!(
            pack.freshness, "stale",
            "v1 schema without cg_module_deps must report stale freshness"
        );
        let slice = architecture_slice(ContextView::Store(&ro), &ArchitectureRequest::default())?;
        assert_eq!(
            slice.coverage, "partial",
            "v1 schema without cg_module_deps must report partial slice"
        );
        assert_eq!(fp_before, fingerprint(&ro)?);
        assert_eq!(bytes_before, fs::read(&db_path)?);
    }
    Ok(())
}

// ---------- R1 BLOCK: single-target >80 edges must keep exact totals/cycles ----------

#[test]
fn r1_single_target_90_callers_exact_totals_and_late_module_cycle() -> Result {
    let f = Fixture::new()?;
    f.write("hot90.rs", "pub fn hot90_fn() -> i32 { 1 }\n")?;
    for i in 1..=88 {
        f.write(
            &format!("caller_{i}.rs"),
            &format!("pub fn caller_{i}() {{ hot90_fn(); }}\n"),
        )?;
    }
    // Callers 89 and 90 live in modules with a bidirectional import cycle.
    f.write(
        "src/m_z89/mod.rs",
        "use crate::m_z90::peer90;\n\
         pub fn peer89() -> i32 { 1 }\n\
         pub fn caller89() -> i32 { hot90_fn() + peer90() }\n",
    )?;
    f.write(
        "src/m_z90/mod.rs",
        "use crate::m_z89::peer89;\n\
         pub fn peer90() -> i32 { 2 }\n\
         pub fn caller90() -> i32 { hot90_fn() + peer89() }\n",
    )?;
    let (ro, snap) = synced_views(&f)?;
    let fp_before = fingerprint(&ro)?;

    let blast_req = BlastRequest {
        targets: vec!["hot90_fn".to_owned()],
        ..Default::default()
    };
    let blast_store = blast_radius_and_siblings(ContextView::Store(&ro), &blast_req)?;
    let blast_res = blast_radius_and_siblings(ContextView::Resident(&snap), &blast_req)?;
    for report in [&blast_store, &blast_res] {
        assert_eq!(report.total_affected_symbols, Some(90));
        assert_eq!(report.total_affected_files, Some(91));
        assert_eq!(report.affected_symbols.len(), 50);
        assert_eq!(report.affected_files.len(), 64);
        assert!(
            report
                .unknowns
                .iter()
                .any(|u| u == "affected_symbols_truncated:50/90"),
            "exact affected_symbols marker required: {:?}",
            report.unknowns
        );
        assert!(
            report
                .unknowns
                .iter()
                .any(|u| u == "affected_files_truncated:64/91"),
            "exact affected_files marker required: {:?}",
            report.unknowns
        );
    }
    assert_eq!(
        blast_store.total_affected_symbols,
        blast_res.total_affected_symbols
    );
    assert_eq!(
        blast_store.total_affected_files,
        blast_res.total_affected_files
    );
    assert_eq!(blast_store.affected_files, blast_res.affected_files);
    assert_eq!(blast_store.unknowns, blast_res.unknowns);

    let diff_req = DiffImpactRequest {
        changes: vec![ChangedRange {
            rel_path: "hot90.rs".to_owned(),
            old_line_start: 1,
            old_line_end: 1,
            new_line_start: 1,
            new_line_end: 1,
            kind: DiffChangeKind::Modified,
        }],
        ..Default::default()
    };
    let diff_store = impact_diff(ContextView::Store(&ro), &diff_req)?;
    let diff_res = impact_diff(ContextView::Resident(&snap), &diff_req)?;
    for report in [&diff_store, &diff_res] {
        assert_eq!(report.total_affected_symbols, Some(90));
        assert_eq!(report.total_affected_files, Some(91));
        assert_eq!(report.affected_symbols.len(), 50);
        assert_eq!(report.affected_files.len(), 64);
        assert!(
            report
                .unknowns
                .iter()
                .any(|u| u == "affected_symbols_truncated:50/90"),
            "exact affected_symbols marker required: {:?}",
            report.unknowns
        );
        assert!(
            report
                .unknowns
                .iter()
                .any(|u| u == "affected_files_truncated:64/91"),
            "exact affected_files marker required: {:?}",
            report.unknowns
        );
        assert!(
            report.touched_cycles.iter().any(|c| {
                c.modules.iter().any(|m| m.contains("m_z89"))
                    && c.modules.iter().any(|m| m.contains("m_z90"))
            }),
            "late m_z89<->m_z90 cycle must be touched: {:?}",
            report.touched_cycles
        );
    }
    assert_eq!(diff_store.affected_files, diff_res.affected_files);
    assert_eq!(diff_store.unknowns, diff_res.unknowns);
    let cycle_keys = |report: &t3_rustgraph::context::DiffImpactReport| {
        report
            .touched_cycles
            .iter()
            .map(|c| c.modules.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(cycle_keys(&diff_store), cycle_keys(&diff_res));
    assert_eq!(fp_before, fingerprint(&ro)?);
    Ok(())
}

#[test]
fn r1_empty_legacy_v1_db_coverage_and_freshness_contract() -> Result {
    let f = Fixture::new()?;
    f.write("README.md", "# empty legacy repo\n")?;
    f.git_commit_all("empty")?;
    let db_path = {
        let g = f.sync()?;
        let p = g.db_path().to_path_buf();
        drop(g);
        p
    };
    {
        let conn = Connection::open(&db_path)?;
        conn.execute(
            "UPDATE cg_meta SET value = '1' WHERE key = 'schema_version'",
            [],
        )?;
    }
    let id = Identity::bind(&f.root)?;
    let ro = f.ro(&id)?;
    let st = ro.status()?;
    assert!(st.available);
    assert_eq!(st.symbol_count, 0);
    assert_eq!(st.schema_version, 1);
    let fp_before = fingerprint(&ro)?;
    let snap = ro
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("unexpected fallback")?;
    let snap_status = snap.status();
    assert!(snap_status.available);
    assert_eq!(snap_status.symbol_count, 0);
    assert_eq!(snap_status.schema_version, 1);
    for view in [ContextView::Resident(&snap), ContextView::Store(&ro)] {
        let slice = architecture_slice(view, &ArchitectureRequest::default())?;
        assert_eq!(
            slice.coverage, "empty",
            "empty legacy v1 db must report empty slice coverage"
        );
        let pack = context_pack(view, &ContextRequestV2::default())?;
        assert_eq!(
            pack.freshness, "stale",
            "empty legacy v1 db must report stale freshness"
        );
    }
    assert_eq!(fp_before, fingerprint(&ro)?);
    Ok(())
}

#[test]
fn r2_mixed_filtered_and_valid_edges_over_step_limit_sets_traversal_capped() -> Result {
    let f = Fixture::new()?;
    f.write("src/target.js", "export function hotTarget() {}\n")?;
    // Distinct namespace aliases keep the extractor from coalescing file-level calls.
    // These calls sort before the function callers and consume raw probe slots.
    let mut noise = String::new();
    for i in 0..25 {
        noise.push_str(&format!(
            "import * as ns{i} from './target.js';\nns{i}.hotTarget();\n"
        ));
    }
    f.write("src/top_noise.js", &noise)?;
    for start in (0..2040).step_by(100) {
        let mut source = String::new();
        for i in start..(start + 100).min(2040) {
            source.push_str(&format!("function caller{i}() {{ hotTarget(); }}\n"));
        }
        f.write(&format!("src/valid_{start}.js"), &source)?;
    }
    let (ro, snap) = synced_views(&f)?;
    let fp_before = fingerprint(&ro)?;
    let compile = |view: ContextView<'_>| -> Result<_> {
        let blast = blast_radius_and_siblings(
            view,
            &BlastRequest {
                targets: vec!["hotTarget".to_owned()],
                depth: 1,
                max_siblings: 0,
                ..Default::default()
            },
        )?;
        let diff = impact_diff(
            view,
            &DiffImpactRequest {
                changes: vec![ChangedRange {
                    rel_path: "src/target.js".to_owned(),
                    old_line_start: 1,
                    old_line_end: 1,
                    new_line_start: 1,
                    new_line_end: 1,
                    kind: DiffChangeKind::Modified,
                }],
                max_depth: 1,
                max_siblings: 0,
                ..Default::default()
            },
        )?;
        let pack = context_pack(
            view,
            &ContextRequestV2 {
                symbols: vec!["hotTarget".to_owned()],
                budget_chars: 32_000,
                max_siblings: 0,
                ..Default::default()
            },
        )?;
        Ok((blast, diff, pack))
    };
    let store = compile(ContextView::Store(&ro))?;
    let resident = compile(ContextView::Resident(&snap))?;
    for (blast, diff, pack) in [&store, &resident] {
        assert_eq!(
            blast.matched_symbols.first().map(|s| s.caller_count),
            Some(2065)
        );
        assert!(matches!(blast.total_affected_symbols, Some(2024..=2040)));
        for (api, unknowns, plan) in [
            ("blast", &blast.unknowns, &blast.test_plan),
            ("diff", &diff.unknowns, &diff.test_plan),
            ("pack", &pack.unknowns, &pack.required_tests),
        ] {
            assert!(
                unknowns
                    .iter()
                    .any(|u| u.starts_with("impact_traversal_capped:")),
                "{api} must report the raw step cap after filtering: {unknowns:?}"
            );
            assert!(
                matches!(plan, TestPlan::FullRegression { .. }),
                "{api}: {plan:?}"
            );
        }
        assert_eq!(pack.coverage, "partial");
        assert_eq!(blast.risk_level, "high");
        assert_eq!(diff.risk_level.as_deref(), Some("high"));
    }
    let (blast, diff, pack) = store;
    let (resident_blast, resident_diff, resident_pack) = resident;
    assert_eq!(blast.unknowns, resident_blast.unknowns);
    assert_eq!(diff.unknowns, resident_diff.unknowns);
    assert_eq!(pack.unknowns, resident_pack.unknowns);
    assert_eq!(blast.test_plan, resident_blast.test_plan);
    assert_eq!(diff.test_plan, resident_diff.test_plan);
    assert_eq!(pack.required_tests, resident_pack.required_tests);
    assert_eq!(blast.risk_level, resident_blast.risk_level);
    assert_eq!(diff.risk_level, resident_diff.risk_level);
    assert_eq!(fp_before, fingerprint(&ro)?);
    Ok(())
}

#[test]
fn store_session_overlay_plan_and_context_parity() -> Result {
    let f = Fixture::new()?;
    for i in 0..120 {
        let callee = i % 100;
        f.write(&format!("src/m{i}.rs"), &format!(
            "pub fn target{i}() -> i32 {{ 1 }}\npub fn caller{i}() -> i32 {{ target{callee}() }}\npub fn old{i}() {{}}\npub fn overload{i}() {{}}\n"
        ))?;
    }
    let id = f.linked()?;
    drop(f.sync()?);
    for i in 0..99 {
        f.write_wt(&format!("src/m{i}.rs"), &format!(
            "pub fn target{i}() -> i32 {{ 2 }}\npub fn caller{i}() -> i32 {{ target{i}() }}\npub fn overload{i}() {{}}\npub fn overload{i}(x: i32) {{}}\n"
        ))?;
    }
    fs::remove_file(f.wt.join("src/m99.rs"))?;
    drop(CodeGraph::open_or_sync(&f.hub, &id)?);
    let ro = f.ro(&id)?;
    let snap = ro
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("fallback")?;
    let store = ContextView::Store(&ro);
    let resident = ContextView::Resident(&snap);
    let pack = ContextRequestV2 {
        files: vec!["src/m0.rs".into(), "src/m1.rs".into()],
        ..Default::default()
    };
    let diff = DiffImpactRequest {
        changes: (0..16)
            .map(|i| ChangedRange {
                rel_path: format!("src/m{i}.rs"),
                old_line_start: 1,
                old_line_end: 1,
                new_line_start: 1,
                new_line_end: 1,
                kind: DiffChangeKind::Modified,
            })
            .collect(),
        ..Default::default()
    };
    let start = std::time::Instant::now();
    let actual_diff = impact_diff(store, &diff)?;
    let symbol_pack = context_pack(
        store,
        &ContextRequestV2 {
            symbols: vec!["target0".into(), "target1".into()],
            ..Default::default()
        },
    )?;
    let elapsed = start.elapsed();
    eprintln!("Store impact_diff + context_pack: {elapsed:?}");

    // Explain the actual loader literals so a change in production SQL cannot leave a stale copy here.
    let conn =
        Connection::open_with_flags(ro.db_path(), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let wt = storage_scope(&ro)?;
    let loader = include_str!("../src/store/scope.rs")
        .split_once("impl InheritedRebindings")
        .ok_or("loader")?
        .1;
    let mut plans = Vec::new();
    for sql in loader
        .split('"')
        .filter(|s| s.starts_with("SELECT ") && s.contains("cg_symbols"))
    {
        let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
        let plan = stmt
            .query_map([&wt], |row| row.get::<_, String>(3))?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .join(" | ");
        assert!(
            !plan.contains("CORRELATED SCALAR SUBQUERY") && !plan.contains("idx_cg_symbols_kind"),
            "{plan}"
        );
        plans.push(plan);
    }
    assert_eq!(plans.len(), 2);
    assert!(
        plans.iter().all(|p| p.contains("idx_cg_symbols_wt_file")),
        "{plans:?}"
    );
    assert!(elapsed < std::time::Duration::from_secs(2), "{elapsed:?}");
    assert_eq!(actual_diff.changed_symbols.len(), 16);
    assert_eq!(actual_diff, impact_diff(resident, &diff)?);
    // File anchors avoid the two backends' distinct BM25 corpus statistics.
    assert_eq!(context_pack(store, &pack)?, context_pack(resident, &pack)?);
    for name in ["target0", "target1"] {
        assert!(symbol_pack.anchors.iter().any(|a| a.qualified_name == name));
    }
    let blast = BlastRequest {
        targets: vec!["target0".into(), "target1".into()],
        ..Default::default()
    };
    assert_eq!(
        blast_radius_and_siblings(store, &blast)?,
        blast_radius_and_siblings(resident, &blast)?
    );
    let slice = ArchitectureRequest::default();
    assert_eq!(
        architecture_slice(store, &slice)?,
        architecture_slice(resident, &slice)?
    );
    assert!(
        ro.callers("target0", 1, 20)?
            .iter()
            .any(|edge| edge.src_rel_path == "src/m100.rs")
    );
    assert!(ro.impact("target99", 1)?.matched_symbols.is_empty());
    Ok(())
}

#[test]
fn store_session_offline_overlay_and_v1_zero_writes() -> Result {
    let f = Fixture::new()?;
    f.write("a.rs", "pub fn alpha() -> i32 { 1 }\n")?;
    f.write("b.rs", "pub fn beta() -> i32 { alpha() }\n")?;
    let id = f.linked()?;
    drop(f.sync()?);
    f.write_wt("a.rs", "pub fn alpha() -> i32 { 2 }\n")?;
    let path = CodeGraph::open_or_sync(&f.hub, &id)?.0.db_path().to_owned();
    for legacy in [false, true] {
        if legacy {
            Connection::open(&path)?.execute_batch(
                "DROP TABLE cg_meta; DROP TABLE cg_module_deps; DROP TABLE cg_symbols_fts;",
            )?;
        }
        let hash = t3_core::sha256_hex(&fs::read(&path)?);
        let meta = fs::metadata(&path)?;
        let ro = f.ro(&id)?;
        let view = ContextView::Store(&ro);
        let pack = context_pack(
            view,
            &ContextRequestV2 {
                symbols: vec!["alpha".into(), "beta".into()],
                files: vec!["a.rs".into()],
                ..Default::default()
            },
        )?;
        assert!(!pack.anchors.is_empty());
        if legacy {
            assert_eq!(pack.freshness, "stale");
        }
        let blast = blast_radius_and_siblings(
            view,
            &BlastRequest {
                targets: vec!["alpha".into(), "beta".into()],
                ..Default::default()
            },
        )?;
        assert_eq!(blast.matched_symbols.len(), 2);
        assert_eq!(fingerprint(&ro)?, (meta.len(), meta.modified()?));
        drop(ro);
        assert_eq!(hash, t3_core::sha256_hex(&fs::read(&path)?));
    }
    Ok(())
}

#[test]
fn linked_hot_plans_probe_edge_keys() -> Result {
    let f = Fixture::new()?;
    f.write("a.rs", "fn leaf() {}\nfn root() { leaf(); }")?;
    let id = f.linked()?;
    drop(f.sync()?);
    let (g, _) = CodeGraph::open_or_sync(&f.hub, &id)?;
    let conn =
        Connection::open_with_flags(g.db_path(), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let wt = storage_scope(&g)?;
    assert!(!wt.is_empty());
    let probes = t3_rustgraph::query::edge_probe_sql(&wt, true);
    for (sql, index) in probes.into_iter().zip([
        "wt_src", "dst_id", "dst_name", "wt_src", "dst_id", "dst_name",
    ]) {
        let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
        let plan = stmt
            .query_map(
                rusqlite::params_from_iter(std::iter::repeat_n(&wt, stmt.parameter_count())),
                |r| r.get::<_, String>(3),
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .join(" | ");
        assert!(
            plan.contains(&format!("SEARCH e USING INDEX idx_cg_edges_{index} ("))
                || plan.contains(&format!(
                    "SEARCH e USING COVERING INDEX idx_cg_edges_{index} ("
                )),
            "{plan}"
        );
        assert!(
            !plan.contains("idx_cg_edges_wt_target")
                && !plan.contains("MERGE (UNION)")
                && !plan.contains("UNION USING TEMP B-TREE")
                && !plan.contains("SCAN e "),
            "{plan}"
        );
    }
    Ok(())
}

#[test]
fn linked_hot_shadow_isolation_and_repeated_ranges() -> Result {
    check_linked_shadow("leaf();\n", true)?;
    check_linked_shadow("export function stale() { leaf(); }\n", false)
}

fn check_linked_shadow(original: &str, same_fts_corpus: bool) -> Result {
    let f = Fixture::new()?;
    f.write("a.ts","export class Parent {}\nexport class Child extends Parent {}\nexport function leaf() {}\nexport function alt() {}\n")?;
    f.write("b.ts", "export function root() { leaf(); }\n")?;
    f.write("c.ts", original)?;
    let id = f.linked()?;
    drop(f.sync()?);
    f.write_wt("c.ts", "export function fresh() { leaf(); }\n")?;
    let (g, _) = CodeGraph::open_or_sync(&f.hub, &id)?;
    let wt = storage_scope(&g)?;
    let db = g.db_path().to_owned();
    drop(g);
    let conn = Connection::open(db)?;
    conn.execute(
        "DELETE FROM cg_edges WHERE worktree_id=?1 AND src_rel_path='b.ts'",
        [&wt],
    )?;
    assert_eq!(
        conn.query_row(
            "SELECT count(*) FROM cg_files WHERE worktree_id=?1 AND rel_path='b.ts'",
            [&wt],
            |r| r.get::<_, i64>(0)
        )?,
        0
    );
    for (scope, name) in [(&*wt, "alt"), ("wt2", "leaf")] {
        assert_eq!(conn.execute("INSERT INTO cg_edges(worktree_id,src_symbol_id,src_rel_path,dst_name,dst_symbol_id,dst_rel_path,edge_kind,line)
            SELECT ?1,s.id,s.rel_path,t.name,t.id,t.rel_path,'calls',9 FROM cg_symbols s,cg_symbols t
            WHERE s.worktree_id='' AND t.worktree_id='' AND s.name='root' AND t.name=?2", [scope,name])?,1);
    }
    drop(conn);
    let ro = f.ro(&id)?;
    let before = fingerprint(&ro)?;
    let snap = ro
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("fallback")?;
    for name in ["leaf", "root", "alt", "Parent"] {
        let hits = ro.search(name, None, None, 20)?;
        let resident = snap.search(name, None, None, 20);
        // Store BM25 includes hidden definitions. Compare scores when the corpora agree.
        if same_fts_corpus {
            assert_eq!(hits, resident);
        }
        assert_eq!(
            hits.iter()
                .map(|s| (&s.id, s.caller_count, s.callee_count))
                .collect::<Vec<_>>(),
            resident
                .iter()
                .map(|s| (&s.id, s.caller_count, s.callee_count))
                .collect::<Vec<_>>()
        );
        if name == "Parent" {
            assert!(hits.iter().any(|s| s.name == "Child"));
        }
        if name == "root" {
            assert_eq!(hits[0].callee_count, 1);
        }
        if name == "leaf" || name == "alt" {
            assert_eq!(hits[0].caller_count, 1);
        }
        assert_eq!(ro.callers(name, 1, 20)?, snap.callers(name, 1, 20));
        assert_eq!(ro.callees(name, 1, 20)?, snap.callees(name, 1, 20));
    }
    assert_eq!(ro.callees("root", 1, 20)?[0].dst_name, "alt");
    assert_eq!(ro.callers("leaf", 1, 20)?[0].src_rel_path, "c.ts");
    let req = DiffImpactRequest {
        changes: [1, 2, 3, 4, 3]
            .into_iter()
            .map(|n| ChangedRange {
                rel_path: "a.ts".into(),
                old_line_start: n,
                old_line_end: n,
                new_line_start: n,
                new_line_end: n,
                kind: DiffChangeKind::Modified,
            })
            .collect(),
        ..Default::default()
    };
    let store = ContextView::Store(&ro);
    let resident = ContextView::Resident(&snap);
    assert_eq!(impact_diff(store, &req)?, impact_diff(resident, &req)?);
    let blast = BlastRequest {
        targets: vec!["Parent".into(), "Child".into()],
        ..Default::default()
    };
    assert_eq!(
        blast_radius_and_siblings(store, &blast)?,
        blast_radius_and_siblings(resident, &blast)?
    );
    assert_eq!(before, fingerprint(&ro)?);
    Ok(())
}

#[test]
fn linked_hot_only_visible_rows_consume_step_limit() -> Result {
    let f = Fixture::new()?;
    f.write("a.rs", "pub fn leaf() {}\npub fn root() {}")?;
    f.write("hidden.rs", "pub fn hidden() { leaf(); }")?;
    let id = f.linked()?;
    drop(f.sync()?);
    fs::remove_file(f.wt.join("hidden.rs"))?;
    let (g, _) = CodeGraph::open_or_sync(&f.hub, &id)?;
    let db = g.db_path().to_owned();
    drop(g);
    let conn = Connection::open(db)?;
    assert_eq!(conn.query_row("SELECT count(*) FROM cg_edges WHERE worktree_id='' AND src_rel_path='hidden.rs' AND dst_symbol_id IS NOT NULL",[],|r|r.get::<_,i64>(0))?,1);
    for (start, end) in [(1, 2048), (2049, 2049), (2050, 2050)] {
        conn.execute("WITH RECURSIVE n(i) AS (VALUES (?1) UNION ALL SELECT i+1 FROM n WHERE i<?2)
        INSERT INTO cg_edges(worktree_id,src_symbol_id,src_rel_path,dst_name,dst_symbol_id,dst_rel_path,edge_kind,line)
        SELECT '',s.id,s.rel_path,t.name,t.id,t.rel_path,'calls',i FROM n,cg_symbols s,cg_symbols t WHERE s.name='root' AND t.name='leaf' AND s.worktree_id='' AND t.worktree_id=''",[start,end])?;
        let ro = f.ro(&id)?;
        let before = fingerprint(&ro)?;
        let snap = ro
            .build_resident_snapshot(&MemoryBudget::default())?
            .ok_or("fallback")?;
        for view in [ContextView::Store(&ro), ContextView::Resident(&snap)] {
            let blast = blast_radius_and_siblings(
                view,
                &BlastRequest {
                    targets: vec!["leaf".into()],
                    depth: 1,
                    max_siblings: 0,
                    ..Default::default()
                },
            )?;
            assert_eq!(blast.matched_symbols[0].caller_count, end as u32);
            assert_eq!(
                blast
                    .unknowns
                    .iter()
                    .any(|u| u.starts_with("impact_traversal_capped:")),
                end > 2048
            );
        }
        assert_eq!(before, fingerprint(&ro)?);
    }
    Ok(())
}

#[test]
fn linked_hot_large_offline_store() -> Result {
    // Match the observed scope sizes without depending on a user's database.
    let f = Fixture::new()?;
    let source = |i: usize, rev: usize| {
        (0..10)
            .map(|j| format!("pub fn fn_{i}_{j}() -> usize {{ {rev} }}\n"))
            .collect::<String>()
    };
    for i in 0..74 {
        f.write(&format!("src/m{i}.rs"), &source(i, 1))?;
    }
    let id = f.linked()?;
    drop(f.sync()?);
    for i in 2..553 {
        f.write_wt(&format!("src/m{i}.rs"), &source(i, 2))?;
    }
    let (g, _) = CodeGraph::open_or_sync(&f.hub, &id)?;
    let wt = storage_scope(&g)?;
    let db = g.db_path().to_owned();
    drop(g);
    let conn = Connection::open(db)?;
    for (scope, n) in [("", 15195), (&*wt, 49560)] {
        // Spread the calls across files, using a local chain of ten functions per file.
        let inserted=conn.execute("WITH RECURSIVE n(i) AS (VALUES (1) UNION ALL SELECT i+1 FROM n WHERE i<21)
            INSERT INTO cg_edges(worktree_id,src_symbol_id,src_rel_path,dst_name,dst_symbol_id,dst_rel_path,edge_kind,line)
            SELECT s.worktree_id,s.id,s.rel_path,t.name,t.id,t.rel_path,'calls',i
            FROM n CROSS JOIN cg_symbols s JOIN cg_symbols t ON s.worktree_id=t.worktree_id AND s.rel_path=t.rel_path
            WHERE s.worktree_id=?1 AND t.line_start=s.line_start%10+1 LIMIT ?2",rusqlite::params![scope,i64::try_from(n)?])?;
        assert_eq!(inserted, n);
    }
    drop(conn);
    let ro = f.ro(&id)?;
    let before = fingerprint(&ro)?;
    let store = ContextView::Store(&ro);
    let target = "fn_12_1";
    let blast = BlastRequest {
        targets: vec![target.into()],
        ..Default::default()
    };
    let pack = ContextRequestV2 {
        files: (2..6).map(|i| format!("src/m{i}.rs")).collect(),
        ..Default::default()
    };
    let diff = DiffImpactRequest {
        changes: (2..55)
            .flat_map(|i| {
                (1..=4).map(move |n| ChangedRange {
                    rel_path: format!("src/m{i}.rs"),
                    old_line_start: n,
                    old_line_end: n,
                    new_line_start: n,
                    new_line_end: n,
                    kind: DiffChangeKind::Modified,
                })
            })
            .collect(),
        ..Default::default()
    };
    let slice = ArchitectureRequest::default();
    let mut start = std::time::Instant::now();
    let mut elapsed = |label: &str| {
        eprintln!("synthetic linked Store {label} {:?}", start.elapsed());
        start = std::time::Instant::now();
    };
    let hits = ro.search(target, None, None, 10)?;
    elapsed("search");
    let callers = ro.callers(target, 1, 20)?;
    elapsed("callers");
    let radius = blast_radius_and_siblings(store, &blast)?;
    elapsed("blast");
    let architecture = architecture_slice(store, &slice)?;
    elapsed("architecture_slice");
    let context = context_pack(store, &pack)?;
    elapsed("context_pack");
    let impact = impact_diff(store, &diff)?;
    elapsed("impact_diff");
    assert_eq!(hits[0].name, target);
    assert!(!callers.is_empty());
    let snap = ro
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("fallback")?;
    let resident = ContextView::Resident(&snap);
    assert_eq!(callers, snap.callers(target, 1, 20));
    assert_eq!(radius, blast_radius_and_siblings(resident, &blast)?);
    assert_eq!(architecture, architecture_slice(resident, &slice)?);
    assert_eq!(context, context_pack(resident, &pack)?);
    assert_eq!(impact, impact_diff(resident, &diff)?);
    assert_eq!(before, fingerprint(&ro)?);
    Ok(())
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
