use rusqlite::Connection;
use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc::RecvTimeoutError,
    },
    time::{Duration, Instant},
};
use t3_core::{FlockGuard, SafePathGuard, T3Error, VerifiedProjectIdentity as Identity};
use t3_rustgraph::{CodeGraph, codegraph_dir_for};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
// Only the timed Hook sample needs to run without competing suite I/O.
static LOAD: std::sync::RwLock<()> = std::sync::RwLock::new(());

struct Fixture {
    root: PathBuf,
    hub: PathBuf,
    wt: PathBuf,
}
impl Fixture {
    fn new() -> Result<Self> {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "m1-overlay-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir)?;
        let f = Self {
            root: dir.join("repo"),
            hub: dir.join("hub"),
            wt: dir.join("wt"),
        };
        fs::create_dir(&f.root)?;
        fs::write(f.root.join("a.rs"), "pub fn needle() {}")?;
        fs::write(f.root.join("entry.rs"), "pub fn entry() { needle(); }")?;
        Ok(f)
    }
    fn linked(&self) -> Result<Identity> {
        for args in [
            vec!["init", "-q"],
            vec!["add", "."],
            vec![
                "-c",
                "user.email=m1@example.invalid",
                "-c",
                "user.name=m1",
                "commit",
                "-qm",
                "base",
            ],
            vec![
                "worktree",
                "add",
                "--detach",
                "-q",
                self.wt.to_str().ok_or("path")?,
            ],
        ] {
            assert!(
                Command::new("git")
                    .current_dir(&self.root)
                    .args(args)
                    .status()?
                    .success()
            );
        }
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
        if let Some(p) = self.root.parent() {
            let _ = fs::remove_dir_all(p);
        }
    }
}
fn fingerprint(g: &CodeGraph) -> Result<(u64, std::time::SystemTime)> {
    let path = g.db_path();
    for suffix in ["-journal", "-wal", "-shm"] {
        assert!(!PathBuf::from(format!("{}{suffix}", path.display())).exists());
    }
    let m = fs::metadata(path)?;
    Ok((m.len(), m.modified()?))
}
#[test]
fn overlay_tombstone_never_resurrects_base_symbol() -> Result {
    let _load = LOAD.read().map_err(|e| e.to_string())?;
    let f = Fixture::new()?;
    let wt = f.linked()?;
    let base = f.sync()?;
    assert!(!base.callers("needle", 1, 10)?.is_empty());
    fs::remove_file(f.wt.join("a.rs"))?;
    let g = CodeGraph::open_or_sync(&f.hub, &wt)?.0;
    assert!(g.search("needle", None, None, 5)?.is_empty());
    assert!(g.callers("needle", 1, 10)?.is_empty());
    Ok(())
}
#[test]
fn snapshot_stamp_detects_base_advance_after_wt_sync() -> Result {
    let _load = LOAD.read().map_err(|e| e.to_string())?;
    let f = Fixture::new()?;
    let wt = f.linked()?;
    let base = f.sync()?;
    let check = |expected| -> Result {
        let before = fingerprint(&base)?;
        assert_eq!(f.ro(&wt)?.is_stale(), expected);
        assert_eq!(before, fingerprint(&base)?);
        Ok(())
    };
    check(true)?;
    CodeGraph::open_or_sync(&f.hub, &wt)?;
    check(false)?;
    fs::write(f.root.join("b.rs"), "fn newer() {}")?;
    f.sync()?;
    check(true)
}
#[test]
fn inherited_rebinding_maps_base_edge_to_overlay_symbol() -> Result {
    let _load = LOAD.read().map_err(|e| e.to_string())?;
    let f = Fixture::new()?;
    fs::copy(f.root.join("a.rs"), f.root.join("b.rs"))?;
    let wt = f.linked()?;
    let base = f.sync()?;
    let unresolved = || -> Result {
        assert!(base.callees("entry", 1, 10)?[0].dst_symbol_id.is_none());
        Ok(())
    };
    unresolved()?;
    fs::remove_file(f.wt.join("b.rs"))?;
    let g = CodeGraph::open_or_sync(&f.hub, &wt)?.0;
    let hit = &g.search("needle", None, None, 5)?[0];
    assert_eq!(
        g.callees("entry", 1, 10)?[0].dst_symbol_id.as_ref(),
        Some(&hit.id)
    );
    assert_eq!(g.callers("needle", 1, 10)?.len(), 1);
    assert_eq!(hit.caller_count, 1);
    unresolved()?;
    fs::copy(f.root.join("b.rs"), f.wt.join("b.rs"))?;
    assert!(
        CodeGraph::open_or_sync(&f.hub, &wt)?
            .0
            .callees("entry", 1, 10)?[0]
            .dst_symbol_id
            .is_none()
    );
    Ok(())
}
#[test]
fn first_build_lock_busy_returns_bounded_not_hang() -> Result {
    let _load = LOAD.read().map_err(|e| e.to_string())?;
    let f = Fixture::new()?;
    let id = Identity::bind(&f.root)?;
    let state = SafePathGuard::open_or_create_dir_no_follow(
        &codegraph_dir_for(&f.hub, &id).join("_state"),
    )?;
    let lock = FlockGuard::try_lock_exclusive_in_guard(&state, t3_rustgraph::LOCK_FILE_NAME)?;
    let (send, recv) = std::sync::mpsc::channel();
    let hub = f.hub.clone();
    let handle = std::thread::spawn(move || {
        let _ = send.send(matches!(
            CodeGraph::open_or_sync(&hub, &id),
            Err(T3Error::LockBusy { .. })
        ));
    });
    let result = recv.recv_timeout(Duration::from_secs(2));
    drop(lock);
    assert!(handle.join().is_ok());
    assert_eq!(result, Ok(true));
    Ok(())
}
#[test]
fn read_snapshot_isolated_from_concurrent_commit() -> Result {
    let _load = LOAD.read().map_err(|e| e.to_string())?;
    let f = Fixture::new()?;
    let base = f.sync()?;
    let ro = f.ro(&Identity::bind(&f.root)?)?;
    let db = base.db_path().to_owned();
    let before = fingerprint(&ro)?;
    assert_eq!(ro.status()?.file_count, 2);
    assert_eq!(before, fingerprint(&ro)?);
    Connection::open(&db)?.execute_batch("WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<500) INSERT INTO cg_files SELECT '',printf('f%d.rs',i),'rust','',1,0,1,0,0 FROM n")?;
    let reads = Arc::new(AtomicUsize::new(0));
    let writer_reads = Arc::clone(&reads);
    let (reader_guard, reader_closed) = std::sync::mpsc::channel::<()>();
    let writer = std::thread::spawn(move || -> rusqlite::Result<()> {
        let c = Connection::open(db)?;
        c.execute_batch("PRAGMA synchronous = NORMAL; PRAGMA busy_timeout = 5000;")?;
        for n in 0..61 {
            let commit_start = Instant::now();
            c.execute_batch(if n%2==0 {"BEGIN IMMEDIATE; UPDATE cg_files SET deleted=1 WHERE rel_path='a.rs'; UPDATE cg_meta SET value='one' WHERE key='base_git_head'; COMMIT"}else{"BEGIN IMMEDIATE; UPDATE cg_files SET deleted=0; UPDATE cg_meta SET value='two' WHERE key='base_git_head'; COMMIT"})?;
            let commit_elapsed = commit_start.elapsed();
            if n == 0 {
                let seen = writer_reads.load(Ordering::Acquire);
                while writer_reads.load(Ordering::Acquire) == seen {
                    if matches!(
                        reader_closed.recv_timeout(Duration::from_millis(2)),
                        Err(RecvTimeoutError::Disconnected)
                    ) {
                        return Ok(());
                    }
                }
            }
            std::thread::sleep(
                commit_elapsed
                    .saturating_mul(2)
                    .clamp(Duration::from_millis(2), Duration::from_millis(100)),
            );
        }
        Ok(())
    });
    while !writer.is_finished() {
        let s = ro.status()?;
        assert_eq!(
            s.file_count,
            if s.indexed_head == "one" { 501 } else { 502 }
        );
        reads.fetch_add(1, Ordering::Release);
    }
    drop(reader_guard);
    writer.join().map_err(|_| "writer")??;
    assert!(reads.load(Ordering::Acquire) > 0);
    assert_eq!(ro.status()?.file_count, 501);
    Ok(())
}
#[test]
fn stable_key_survives_line_shift_legacy_id_changes() -> Result {
    let _load = LOAD.read().map_err(|e| e.to_string())?;
    let f = Fixture::new()?;
    let db = Connection::open(f.sync()?.db_path())?;
    let read = || {
        db.query_row(
            "SELECT symbol_id,stable_key FROM cg_symbol_keys WHERE rel_path='a.rs'",
            [],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
    };
    let old = read()?;
    fs::write(
        f.root.join("a.rs"),
        format!("{}pub fn needle() {}", "// shift\n".repeat(5), "{}"),
    )?;
    f.sync()?;
    let new = read()?;
    assert_ne!(old.0, new.0);
    assert_eq!(old.1, new.1);
    assert_eq!(new.1.len(), 20);
    Ok(())
}
#[test]
fn hook_summary_fast_path_matches_legacy_skeleton() -> Result {
    let f = Fixture::new()?;
    let id = Identity::bind(&f.root)?;
    let base = f.sync()?;
    let db = Connection::open(base.db_path())?;
    assert_eq!(
        db.query_row("SELECT sum(file_count) FROM cg_arch_slice", [], |r| r
            .get::<_, u32>(0))?,
        2
    );
    let expected = base.project_skeleton(24, 24)?;
    assert_eq!(expected, base.project_skeleton(25, 25)?);
    let mut times = Vec::new();
    let before = fingerprint(&base)?;
    {
        let _quiet = LOAD.write().map_err(|e| e.to_string())?;
        for _ in 0..20 {
            let start = Instant::now();
            let actual = f.ro(&id)?.project_skeleton(24, 24)?;
            times.push(start.elapsed());
            assert_eq!(actual, expected);
        }
    }
    times.sort();
    eprintln!("Hook P50 {:?} P95 {:?}", times[9], times[18]);
    assert!(times[18] < Duration::from_millis(2));
    assert_eq!(before, fingerprint(&base)?);
    db.execute_batch("UPDATE cg_hook_summary SET total_files=999")?;
    assert_eq!(f.ro(&id)?.project_skeleton(1, 1)?.total_files, 999);
    assert_eq!(f.ro(&id)?.project_skeleton(25, 1)?.total_files, 2);
    db.execute_batch("DROP TABLE cg_hook_summary")?;
    assert_eq!(expected, f.ro(&id)?.project_skeleton(24, 24)?);
    Ok(())
}
#[test]
fn hook_summary_absent_on_v2_db_falls_back_without_writes() -> Result {
    let _load = LOAD.read().map_err(|e| e.to_string())?;
    let f = Fixture::new()?;
    let base = f.sync()?;
    let expected = base.project_skeleton(24, 24)?;
    let long_lived = f.ro(&Identity::bind(&f.root)?)?;
    Connection::open(base.db_path())?.execute_batch("DROP TABLE cg_pagerank; DROP TABLE cg_hook_summary; DROP TABLE cg_arch_slice; DROP TABLE cg_symbol_keys; UPDATE cg_meta SET value='2' WHERE key='schema_version'")?;
    let before = fingerprint(&base)?;
    assert_eq!(expected, long_lived.project_skeleton(24, 24)?);
    assert_eq!(
        expected,
        f.ro(&Identity::bind(&f.root)?)?.project_skeleton(24, 24)?
    );
    assert_eq!(before, fingerprint(&base)?);
    Ok(())
}
#[test]
fn file_observation_unreadable_and_truncated_never_create_false_tombstones() -> Result {
    let _load = LOAD.read().map_err(|e| e.to_string())?;
    let f = Fixture::new()?;
    let wt = f.linked()?;
    let base = f.sync()?;
    let db = Connection::open(base.db_path())?;
    fs::write(f.wt.join("a.rs"), "fn overlay_only() {}")?;
    let sync = || CodeGraph::open_or_sync(&f.hub, &wt);
    sync()?;
    db.execute(
        "DELETE FROM cg_meta WHERE key GLOB 'extractor_version:*'",
        [],
    )?;
    fs::write(f.wt.join("a.rs"), [255, 254])?;
    assert!(!sync()?.0.search("overlay_only", None, None, 5)?.is_empty());
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM cg_meta WHERE key GLOB 'extractor_version:*'",
            [],
            |r| r.get::<_, u32>(0)
        )?,
        0
    );
    fs::copy(f.root.join("a.rs"), f.wt.join("a.rs"))?;
    sync()?;
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM cg_files WHERE worktree_id<>''",
            [],
            |r| r.get::<_, u32>(0)
        )?,
        0
    );
    let other = Fixture::new()?;
    other.sync()?;
    fs::remove_file(other.root.join("a.rs"))?;
    fs::create_dir_all(other.root.join("nested/".repeat(19)))?;
    assert_eq!(other.sync()?.status()?.file_count, 2);
    Ok(())
}
