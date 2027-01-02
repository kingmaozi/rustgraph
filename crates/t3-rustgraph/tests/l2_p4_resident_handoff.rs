use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};
use t3_core::{VerifiedProjectIdentity, sha256_hex};
use t3_rustgraph::{
    ContextRequestV3, ReviewBriefRequest, RustGraph,
    context::{ChangedRange, ContextView, DiffChangeKind},
    context_pack_v3,
    resident::{CacheOutcome, GraphSnapshot, MemoryBudget, ResidentGraphPool},
    review_brief, rustgraph_dir_for,
};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Fixture {
    base: PathBuf,
    root: PathBuf,
    hub: PathBuf,
    worktrees: Vec<PathBuf>,
}

impl Fixture {
    fn new(label: &str) -> Result<Self> {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let base = std::env::temp_dir().join(format!(
            "rg-l2-p4-handoff-{label}-{}-{id}-{nanos}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("repo");
        let hub = base.join("hub");
        fs::create_dir_all(&root)?;
        fs::create_dir_all(&hub)?;
        Ok(Self {
            base,
            root,
            hub,
            worktrees: Vec::new(),
        })
    }

    fn write(&self, rel: &str, content: &str) -> Result {
        write_rel(&self.root, rel, content)
    }

    fn git(&self, args: &[&str]) -> Result {
        let mut cmd = Command::new("git");
        for (k, _) in std::env::vars_os() {
            if k.as_encoded_bytes().starts_with(b"GIT_") {
                cmd.env_remove(k);
            }
        }
        let out = cmd.current_dir(&self.root).args(args).output()?;
        if !out.status.success() {
            return Err(format!(
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&out.stderr)
            )
            .into());
        }
        Ok(())
    }

    fn init_git(&self) -> Result {
        self.git(&["init", "-q"])?;
        self.git(&["add", "."])?;
        self.git(&[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-qm",
            "initial",
        ])
    }

    fn add_worktree(&mut self, name: &str) -> Result<(PathBuf, VerifiedProjectIdentity)> {
        let wt = self.base.join(name);
        let wt_str = wt.to_string_lossy().into_owned();
        self.git(&["worktree", "add", "-q", "-b", name, &wt_str])?;
        self.worktrees.push(wt.clone());
        let id = VerifiedProjectIdentity::bind(&wt)?;
        Ok((wt, id))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for wt in &self.worktrees {
            let wt_str = wt.to_string_lossy().into_owned();
            let _ = Command::new("git")
                .current_dir(&self.root)
                .args(["worktree", "remove", "--force", &wt_str])
                .output();
        }
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn write_rel(base: &Path, rel: &str, content: &str) -> Result {
    let full = base.join(rel);
    if let Some(parent) = full.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(full, content)?;
    Ok(())
}

fn verify_csr_bin(csr_path: &Path) -> Result<Vec<u8>> {
    assert!(
        csr_path.is_file(),
        "missing graph.csr.bin at {}",
        csr_path.display()
    );
    let bytes = fs::read(csr_path)?;
    assert!(bytes.starts_with(b"RGCSR\x02\0\0"));
    assert!(bytes.len() > 64);
    let (body, digest) = bytes.split_at(bytes.len() - 64);
    assert_eq!(sha256_hex(body).as_bytes(), digest);
    Ok(bytes)
}

fn assert_store_equals_resident(
    reader: &RustGraph,
    snap: &GraphSnapshot,
    symbols: &[&str],
    changed_path: &str,
) -> Result {
    assert_eq!(snap.status(), reader.status()?);
    assert_eq!(
        snap.project_skeleton(10, 10),
        reader.project_skeleton(10, 10)?
    );
    assert_eq!(snap.detect_cycles(), reader.detect_cycles()?);
    assert_eq!(snap.bloat_signals(), reader.bloat_signals()?);
    for &sym in symbols {
        assert_eq!(
            snap.search(sym, None, None, 10),
            reader.search(sym, None, None, 10)?,
            "search mismatch for {sym}"
        );
        assert_eq!(
            snap.callers(sym, 2, 10),
            reader.callers(sym, 2, 10)?,
            "callers mismatch for {sym}"
        );
        assert_eq!(
            snap.callees(sym, 2, 10),
            reader.callees(sym, 2, 10)?,
            "callees mismatch for {sym}"
        );
        assert_eq!(
            snap.impact(sym, 2),
            reader.impact(sym, 2)?,
            "impact mismatch for {sym}"
        );
    }
    let pack_req = ContextRequestV3 {
        symbols: symbols.iter().map(|s| (*s).to_owned()).collect(),
        inline_snippets: true,
        ..Default::default()
    };
    assert_eq!(
        context_pack_v3(ContextView::Resident(snap), &pack_req)?,
        context_pack_v3(ContextView::Store(reader), &pack_req)?
    );
    let brief_req = ReviewBriefRequest {
        changes: vec![ChangedRange {
            rel_path: changed_path.to_owned(),
            kind: DiffChangeKind::Modified,
            new_line_start: 1,
            new_line_end: 5,
            old_line_start: 1,
            old_line_end: 5,
        }],
        inline_snippets: true,
        budget_bytes: 8192,
        ..Default::default()
    };
    assert_eq!(
        review_brief(ContextView::Resident(snap), None, &brief_req)?,
        review_brief(ContextView::Store(reader), None, &brief_req)?
    );
    Ok(())
}

#[test]
fn full_disk_publish_and_zero_reread_handoff_including_sparse_incremental() -> Result {
    let fx = Fixture::new("zero-reread")?;
    for i in 0..6 {
        fx.write(
            &format!("src/m{i}.rs"),
            &format!("pub fn leaf_{i}(x: i32) -> i32 {{ x + {i} }}\n"),
        )?;
    }
    fx.write(
        "src/entry.rs",
        "use crate::m0::leaf_0;\npub fn invoke_v1() -> i32 {\n    leaf_0(1)\n}\n",
    )?;
    let id = VerifiedProjectIdentity::bind(&fx.root)?;
    let csr_path = rustgraph_dir_for(&fx.hub, &id).join("graph.csr.bin");

    let pool = ResidentGraphPool::default();
    let (writer_v1, report_v1, snap_v1) =
        RustGraph::open_or_sync_with_pool(&fx.hub, &id, &pool)?;
    drop(writer_v1);
    assert!(!report_v1.skipped_lock_busy);
    let csr_v1 = verify_csr_bin(&csr_path)?;
    let snap_v1 = snap_v1.ok_or("missing v1 snapshot")?;
    let v1_bytes = snap_v1.managed_bytes();
    assert!(v1_bytes > 0);
    assert_eq!(pool.stats().used_bytes, v1_bytes);

    let reader_v1 = RustGraph::open_readonly_offline(&fx.hub, &id)?.ok_or("missing reader v1")?;
    assert!(pool.insert_verified(&reader_v1, snap_v1.clone())?);
    assert_eq!(pool.stats().used_bytes, v1_bytes);

    // Sparse edit: 1 indexed file vs 6 unchanged files (exercises the incremental condition).
    fx.write(
        "src/entry.rs",
        "use crate::m1::leaf_1;\npub fn invoke_v2() -> i32 {\n    leaf_1(2)\n}\n",
    )?;
    let (writer_v2, report_v2, snap_v2) =
        RustGraph::open_or_sync_with_pool(&fx.hub, &id, &pool)?;
    drop(writer_v2);
    assert_eq!(report_v2.indexed_files, 1);
    assert!(report_v2.unchanged_files > report_v2.indexed_files);

    // (a) graph.csr.bin must be atomically updated on disk and readable by a cold pool.
    let csr_v2 = verify_csr_bin(&csr_path)?;
    assert_ne!(csr_v1, csr_v2);
    let reader_v2 = RustGraph::open_readonly_offline(&fx.hub, &id)?.ok_or("missing reader v2")?;
    let cold_pool = ResidentGraphPool::default();
    let (cold_snap, cold_outcome) = cold_pool.load_or_refresh_detailed(&reader_v2)?;
    assert_eq!(cold_outcome, CacheOutcome::Built);
    assert_eq!(
        cold_snap
            .ok_or("missing cold snap")?
            .search("invoke_v2", None, None, 5)
            .len(),
        1
    );

    // (b) insert_verified binds snap_v2 to pool and releases v1 once v1's local Arc drops.
    drop(snap_v1);
    drop(reader_v1);
    let snap_v2 = snap_v2.ok_or("missing v2 snapshot")?;
    let v2_bytes = snap_v2.managed_bytes();
    assert!(pool.insert_verified(&reader_v2, snap_v2.clone())?);
    assert_eq!(pool.stats().used_bytes, v2_bytes);

    // (c) Delete graph.csr.bin from disk and verify load_or_refresh_detailed hits Warm with 0 diff.
    fs::remove_file(&csr_path)?;
    assert!(!csr_path.exists());
    let (warm_snap, outcome) = pool.load_or_refresh_detailed(&reader_v2)?;
    assert_eq!(outcome, CacheOutcome::Warm);
    let warm_snap = warm_snap.ok_or("missing warm snapshot")?;
    assert!(Arc::ptr_eq(&snap_v2, &warm_snap));
    assert!(!csr_path.exists());
    assert_store_equals_resident(
        &reader_v2,
        &warm_snap,
        &["invoke_v2", "invoke_v1", "leaf_1", "leaf_0"],
        "src/entry.rs",
    )?;
    Ok(())
}

#[test]
fn generation_stamp_and_foreign_budget_guards_prevent_stale_or_untracked_inserts() -> Result {
    let fx = Fixture::new("stamp-guard")?;
    fx.write("src/lib.rs", "pub fn gen_one() -> i32 { 1 }\n")?;
    let id = VerifiedProjectIdentity::bind(&fx.root)?;

    let pool = ResidentGraphPool::default();
    let (w1, _, snap_v1) = RustGraph::open_or_sync_with_pool(&fx.hub, &id, &pool)?;
    let db_path = w1.db_path().to_path_buf();
    drop(w1);
    let v1_db_bytes = fs::read(&db_path)?;
    let snap_v1 = snap_v1.ok_or("missing snap_v1")?;

    // Advance database to v2 before inserting snap_v1.
    fx.write(
        "src/lib.rs",
        "pub fn gen_two() -> i32 { 2 }\npub fn helper_two() -> i32 { gen_two() }\n",
    )?;
    let (w2, _, snap_v2) = RustGraph::open_or_sync_with_pool(&fx.hub, &id, &pool)?;
    drop(w2);
    let snap_v2 = snap_v2.ok_or("missing snap_v2")?;
    let reader_v2 = RustGraph::open_readonly_offline(&fx.hub, &id)?.ok_or("missing reader_v2")?;

    // Stale v1 snapshot against v2 reader must be rejected.
    assert!(!pool.insert_verified(&reader_v2, snap_v1.clone())?);
    assert_eq!(pool.stats().project_count, 0);

    // Foreign-budget snapshot must be rejected so pool.stats().used_bytes can never be bypassed.
    let foreign_budget = MemoryBudget::default();
    let foreign_snap = reader_v2
        .build_resident_snapshot(&foreign_budget)?
        .ok_or("missing foreign snap")?;
    assert!(!pool.insert_verified(&reader_v2, foreign_snap)?);
    assert_eq!(pool.stats().project_count, 0);

    // Valid v2 snapshot succeeds; duplicate same-generation insert reuses existing without double-charging.
    let v1_bytes = snap_v1.managed_bytes();
    let v2_bytes = snap_v2.managed_bytes();
    assert!(pool.insert_verified(&reader_v2, snap_v2.clone())?);
    assert_eq!(pool.stats().used_bytes, v1_bytes + v2_bytes);

    // Unchanged resync produces no duplicate or if rebuilt on same generation, deduplicates cleanly.
    let (_, _, unchanged_snap) = RustGraph::open_or_sync_with_pool(&fx.hub, &id, &pool)?;
    assert!(unchanged_snap.is_none());
    assert!(pool.insert_verified(&reader_v2, snap_v2.clone())?);
    assert_eq!(pool.stats().used_bytes, v1_bytes + v2_bytes);

    let (w3, _, snap_v3) = {
        fx.write("src/lib.rs", "pub fn gen_three() -> i32 { 3 }\n")?;
        RustGraph::open_or_sync_with_pool(&fx.hub, &id, &pool)?
    };
    drop(w3);
    let snap_v3 = snap_v3.ok_or("missing snap_v3")?;
    let reader_v3 = RustGraph::open_readonly_offline(&fx.hub, &id)?.ok_or("missing reader_v3")?;
    assert!(pool.insert_verified(&reader_v3, snap_v3.clone())?);
    drop(snap_v2);
    drop(reader_v2);
    drop(reader_v3);

    // Even if an older reader matches snap_v1's stamp, precedes(&existing.stamp) prevents downgrading v3 -> v1.
    fs::write(&db_path, v1_db_bytes)?;
    let reverted_reader_v1 =
        RustGraph::open_readonly_offline(&fx.hub, &id)?.ok_or("missing reverted reader_v1")?;
    assert!(!pool.insert_verified(&reverted_reader_v1, snap_v1)?);
    assert!(
        pool.get_snapshot(&reverted_reader_v1.resident_key())
            .is_some_and(|s| Arc::ptr_eq(&s, &snap_v3))
    );
    assert_eq!(pool.stats().used_bytes, snap_v3.managed_bytes());
    Ok(())
}

#[test]
fn small_budget_falls_back_cleanly_while_still_publishing_csr_bin_to_disk() -> Result {
    let fx = Fixture::new("small-budget")?;
    let body = (0..120)
        .map(|i| format!("pub fn fn_item_{i}(x: i32) -> i32 {{ x + {i} }}\n"))
        .collect::<String>();
    fx.write("src/lib.rs", &body)?;
    let id = VerifiedProjectIdentity::bind(&fx.root)?;
    let csr_path = rustgraph_dir_for(&fx.hub, &id).join("graph.csr.bin");

    // Measure full snapshot size first so we can test both tiny (1 KiB) and mid-load (half size) budgets.
    let full_pool = ResidentGraphPool::default();
    let (w0, _, full_snap) = RustGraph::open_or_sync_with_pool(&fx.hub, &id, &full_pool)?;
    drop(w0);
    let full_bytes = full_snap.ok_or("expected full snap")?.managed_bytes();

    for (idx, cap) in [1024_usize, full_bytes / 2].into_iter().enumerate() {
        fs::remove_file(&csr_path)?;
        assert!(!csr_path.exists());
        fx.write(
            "src/extra.rs",
            &format!("pub fn small_budget_probe_{idx}() -> usize {{ {cap} }}\n"),
        )?;
        let small_pool = ResidentGraphPool::new(cap);
        let (writer, report, snap) =
            RustGraph::open_or_sync_with_pool(&fx.hub, &id, &small_pool)?;
        drop(writer);
        assert!(!report.skipped_lock_busy);
        assert!(snap.is_none(), "expected None snapshot for budget {cap}");
        assert_eq!(small_pool.stats().used_bytes, 0);
        assert_eq!(small_pool.stats().project_count, 0);

        // Disk graph.csr.bin MUST still be atomically published for cold-start RO MCP!
        verify_csr_bin(&csr_path)?;
        let reader = RustGraph::open_readonly_offline(&fx.hub, &id)?.ok_or("missing reader")?;
        let cold_pool = ResidentGraphPool::default();
        let (cold_snap, outcome) = cold_pool.load_or_refresh_detailed(&reader)?;
        assert_eq!(outcome, CacheOutcome::Built);
        let sym = format!("small_budget_probe_{idx}");
        assert_eq!(
            cold_snap
                .ok_or("missing cold snap")?
                .search(&sym, None, None, 5)
                .len(),
            1
        );
    }
    Ok(())
}

#[test]
fn pool_lru_eviction_enforces_max_bytes_during_open_or_sync_with_pool() -> Result {
    let fx_a = Fixture::new("lru-a")?;
    let fx_b = Fixture::new("lru-b")?;
    fx_a.write("src/lib.rs", "pub fn alpha_sym() -> i32 { 10 }\n")?;
    fx_b.write("src/lib.rs", "pub fn beta_sym() -> i32 { 20 }\n")?;
    let id_a = VerifiedProjectIdentity::bind(&fx_a.root)?;
    let id_b = VerifiedProjectIdentity::bind(&fx_b.root)?;

    let probe_pool = ResidentGraphPool::default();
    let (wa, _, probe_a) = RustGraph::open_or_sync_with_pool(&fx_a.hub, &id_a, &probe_pool)?;
    drop(wa);
    let size_a = probe_a.ok_or("probe_a")?.managed_bytes();
    drop(probe_pool);

    // Budget fits 1 project snapshot, not 2 simultaneously.
    let pool = ResidentGraphPool::new(size_a + 1024);
    fx_a.write("src/lib.rs", "pub fn alpha_sym_v2() -> i32 { 11 }\n")?;
    let (wa2, _, snap_a) = RustGraph::open_or_sync_with_pool(&fx_a.hub, &id_a, &pool)?;
    drop(wa2);
    let reader_a = RustGraph::open_readonly_offline(&fx_a.hub, &id_a)?.ok_or("reader_a")?;
    assert!(pool.insert_verified(&reader_a, snap_a.ok_or("snap_a")?)?);
    assert!(pool.stats().used_bytes <= pool.stats().max_bytes);

    let (wb, _, snap_b) = RustGraph::open_or_sync_with_pool(&fx_b.hub, &id_b, &pool)?;
    drop(wb);
    let snap_b = snap_b.ok_or("snap_b")?;
    let reader_b = RustGraph::open_readonly_offline(&fx_b.hub, &id_b)?.ok_or("reader_b")?;
    assert!(pool.insert_verified(&reader_b, snap_b)?);
    assert_eq!(pool.stats().evictions, 1);
    assert!(pool.stats().used_bytes <= pool.stats().max_bytes);
    assert!(pool.get_snapshot(&reader_a.resident_key()).is_none());
    assert!(pool.get_snapshot(&reader_b.resident_key()).is_some());
    Ok(())
}

#[test]
fn linked_worktree_overlay_zero_reread_and_store_parity() -> Result {
    let mut fx = Fixture::new("linked-wt")?;
    fx.write(
        "src/shared.rs",
        "pub fn base_shared(v: i32) -> i32 { v + 1 }\n",
    )?;
    fx.write(
        "src/override_me.rs",
        "use crate::shared::base_shared;\npub fn base_only() -> i32 {\n    base_shared(3)\n}\n",
    )?;
    fx.write("src/remove_me.rs", "pub fn removed_in_wt() -> i32 { 9 }\n")?;
    fx.init_git()?;

    let base_id = VerifiedProjectIdentity::bind(&fx.root)?;
    let _ = RustGraph::open_or_sync(&fx.hub, &base_id)?;

    let (wt_dir, wt_id) = fx.add_worktree("feat-p4")?;
    write_rel(
        &wt_dir,
        "src/override_me.rs",
        "use crate::shared::base_shared;\npub fn wt_override_fn() -> i32 {\n    base_shared(42)\n}\n",
    )?;
    write_rel(
        &wt_dir,
        "src/wt_added.rs",
        "use crate::override_me::wt_override_fn;\npub fn wt_caller_fn() -> i32 {\n    wt_override_fn()\n}\n",
    )?;
    fs::remove_file(wt_dir.join("src/remove_me.rs"))?;

    let pool = ResidentGraphPool::default();
    let (wt_writer, wt_report, wt_snap) =
        RustGraph::open_or_sync_with_pool(&fx.hub, &wt_id, &pool)?;
    drop(wt_writer);
    assert!(wt_report.is_worktree_overlay);
    assert!(!wt_report.skipped_lock_busy);

    let csr_path = rustgraph_dir_for(&fx.hub, &wt_id).join("graph.csr.bin");
    verify_csr_bin(&csr_path)?;

    let wt_snap = wt_snap.ok_or("missing linked worktree snapshot")?;
    let wt_reader =
        RustGraph::open_readonly_offline(&fx.hub, &wt_id)?.ok_or("missing wt reader")?;
    assert!(pool.insert_verified(&wt_reader, wt_snap.clone())?);
    assert_eq!(pool.stats().used_bytes, wt_snap.managed_bytes());

    // Delete graph.csr.bin and prove linked worktree hits CacheOutcome::Warm with 0 diff vs Store.
    fs::remove_file(&csr_path)?;
    assert!(!csr_path.exists());
    let (warm_wt, outcome) = pool.load_or_refresh_detailed(&wt_reader)?;
    assert_eq!(outcome, CacheOutcome::Warm);
    let warm_wt = warm_wt.ok_or("missing warm wt snapshot")?;
    assert!(Arc::ptr_eq(&wt_snap, &warm_wt));
    assert!(warm_wt.search("removed_in_wt", None, None, 5).is_empty());
    assert!(warm_wt.search("base_only", None, None, 5).is_empty());
    assert_eq!(warm_wt.search("wt_override_fn", None, None, 5).len(), 1);
    assert_store_equals_resident(
        &wt_reader,
        &warm_wt,
        &[
            "base_shared",
            "wt_override_fn",
            "wt_caller_fn",
            "removed_in_wt",
            "base_only",
        ],
        "src/override_me.rs",
    )?;
    Ok(())
}
