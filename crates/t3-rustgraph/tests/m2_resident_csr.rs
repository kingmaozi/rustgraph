use rusqlite::Connection;
use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
    time::Instant,
};
use t3_core::VerifiedProjectIdentity as Identity;
use t3_rustgraph::CodeGraph;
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
            "m2-resident-{}-{}",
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
use std::sync::{Arc, Barrier, atomic::AtomicBool};
use t3_rustgraph::resident::{GraphSnapshot, MemoryBudget, ResidentGraphPool};

fn snapshot(g: &CodeGraph) -> Result<Arc<GraphSnapshot>> {
    Ok(g.build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("unexpected fallback")?)
}
fn compare(g: &CodeGraph, targets: &[&str]) -> Result {
    let s = snapshot(g)?;
    assert_eq!(s.status(), g.status()?);
    assert_eq!(s.project_skeleton(8, 8), g.project_skeleton(8, 8)?);
    assert_eq!(s.detect_cycles(), g.detect_cycles()?);
    assert_eq!(s.bloat_signals(), g.bloat_signals()?);
    for &q in targets {
        let ids = |mut hits: Vec<t3_rustgraph::SymbolHit>| {
            for h in &mut hits {
                h.score = None
            }
            hits.sort_by(|a, b| a.id.cmp(&b.id));
            hits
        };
        assert_eq!(
            ids(s.search(q, None, None, 20)),
            ids(g.search(q, None, None, 20)?),
            "{q}"
        );
        assert_eq!(s.callers(q, 3, 50), g.callers(q, 3, 50)?, "incoming {q}");
        assert_eq!(s.callees(q, 3, 50), g.callees(q, 3, 50)?, "outgoing {q}");
        assert_eq!(s.impact(q, 3), g.impact(q, 3)?, "impact {q}");
    }
    Ok(())
}
#[test]
fn csr_matches_sqlite_on_multilang_base_repo() -> Result {
    let f = Fixture::new()?;
    for (file, body) in [
        (
            "app.ts",
            "interface Shape {} class Square implements Shape { draw(){paint()} } function paint(){}",
        ),
        (
            "util.py",
            "def run_task():\n    helper()\ndef helper(): pass",
        ),
        (
            "x.go",
            "package x\nfunc Start(){ Finish() }\nfunc Finish(){}",
        ),
        ("db.sql", "CREATE TABLE users(id integer);"),
        (
            "ext.js",
            "import pkg from 'ext'; function invoke(){pkg.foo()}",
        ),
    ] {
        fs::write(f.root.join(file), body)?;
    }
    let g = f.sync()?;
    compare(
        &g,
        &[
            "needle", "entry", "Shape", "paint", "Square", "run_task", "helper", "Start", "users",
            "invoke", "foo", "nee", "run task", "entry.rs",
        ],
    )?;
    assert_eq!(
        snapshot(&g)?.search("needle", Some("Rust"), Some("function"), 5),
        g.search("needle", Some("Rust"), Some("function"), 5)?
    );
    Ok(())
}
#[test]
fn csr_matches_sqlite_on_linked_worktree_overlay() -> Result {
    let f = Fixture::new()?;
    fs::write(f.root.join("gone.rs"), "fn gone(){}")?;
    let id = f.linked()?;
    let base = f.sync()?;
    fs::write(f.wt.join("a.rs"), "\n\npub fn needle(){ added(); }")?;
    fs::write(f.wt.join("added.rs"), "fn added(){}")?;
    fs::remove_file(f.wt.join("gone.rs"))?;
    let wt = CodeGraph::open_or_sync(&f.hub, &id)?.0;
    assert_ne!(base.resident_key(), wt.resident_key());
    assert!(!wt.callers("needle", 1, 10)?.is_empty());
    compare(&wt, &["needle", "entry", "gone", "added"])?;
    compare(&base, &["needle", "entry", "gone", "added"])
}
fn zero_write(f: &Fixture) -> Result {
    let g = f.ro(&Identity::bind(&f.root)?)?;
    let before = (fingerprint(&g)?, fs::read(g.db_path())?);
    compare(&g, &["needle", "entry"])?;
    assert_eq!(before, (fingerprint(&g)?, fs::read(g.db_path())?));
    Ok(())
}
#[test]
fn csr_read_build_is_strictly_zero_write() -> Result {
    let f = Fixture::new()?;
    drop(f.sync()?);
    zero_write(&f)
}
#[test]
fn csr_legacy_v1_v2_db_builds_safely_zero_write() -> Result {
    for v in [1, 2] {
        let f = Fixture::new()?;
        let path = f.sync()?.db_path().to_owned();
        let db = Connection::open(path)?;
        db.execute_batch(&format!("DROP TABLE cg_symbols_fts_tokens; DROP TABLE cg_pagerank; UPDATE cg_meta SET value='{v}' WHERE key='schema_version'"))?;
        if v == 1 {
            db.execute_batch("ALTER TABLE cg_edges DROP COLUMN dst_qualifier; ALTER TABLE cg_edges DROP COLUMN dst_scope_rel")?;
        }
        drop(db);
        zero_write(&f)?;
    }
    Ok(())
}
#[test]
fn pool_enforces_hard_memory_budget_with_lru_eviction_and_fallback() -> Result {
    let fixtures = (0..4).map(|_| Fixture::new()).collect::<Result<Vec<_>>>()?;
    let gs = fixtures
        .iter()
        .map(Fixture::sync)
        .collect::<Result<Vec<_>>>()?;
    let size = snapshot(&gs[0])?.managed_bytes();
    assert_eq!(
        gs[0]
            .build_resident_snapshot(&MemoryBudget::new(size))?
            .ok_or("exact fit")?
            .managed_bytes(),
        size
    );
    let pool = ResidentGraphPool::new(size * 2 + 256);
    let first = pool.load_or_refresh(&gs[0])?.ok_or("missing")?;
    drop(pool.load_or_refresh(&gs[1])?.ok_or("missing")?);
    drop(first);
    assert!(pool.get_snapshot(&gs[0].resident_key()).is_some());
    drop(pool.load_or_refresh(&gs[2])?.ok_or("missing")?);
    assert!(pool.get_snapshot(&gs[1].resident_key()).is_none());
    assert_eq!(pool.stats().evictions, 1);
    let first = pool
        .get_snapshot(&gs[0].resident_key())
        .ok_or("LRU removed hot project")?;
    pool.invalidate(&gs[0].resident_key());
    drop(pool.load_or_refresh(&gs[3])?.ok_or("missing")?);
    assert!(pool.stats().used_bytes <= pool.stats().max_bytes);
    pool.invalidate(&gs[3].resident_key());
    assert_eq!(pool.stats().used_bytes, first.managed_bytes());
    drop(first);
    assert_eq!(pool.stats().used_bytes, 0);
    assert!(
        ResidentGraphPool::new(size - 1)
            .load_or_refresh(&gs[0])?
            .is_none()
    );
    let budget = MemoryBudget::new(size);
    let pinned = gs[0]
        .build_resident_snapshot(&budget)?
        .ok_or("first generation")?;
    assert!(gs[0].build_resident_snapshot(&budget)?.is_none());
    assert_eq!(budget.used_bytes(), size);
    drop(pinned);
    assert_eq!(budget.used_bytes(), 0);
    let budget = MemoryBudget::new(10);
    let p = budget.try_acquire(10).ok_or("permit")?;
    assert!(budget.try_acquire(usize::MAX).is_none());
    drop(p);
    assert_eq!(budget.used_bytes(), 0);
    Ok(())
}
#[test]
fn pool_reuses_snapshot_on_unchanged_stamp_and_refreshes_after_edit() -> Result {
    let f = Fixture::new()?;
    let g = f.sync()?;
    let p = ResidentGraphPool::default();
    let a = p.load_or_refresh(&g)?.ok_or("missing")?;
    assert!(Arc::ptr_eq(&a, &p.load_or_refresh(&g)?.ok_or("miss")?));
    fs::write(f.root.join("entry.rs"), "fn updated(){ needle(); }")?;
    let b = p.load_or_refresh(&f.sync()?)?.ok_or("missing")?;
    assert_eq!(b.callers("needle", 1, 5)[0].src_name, "updated");
    assert_eq!(a.callers("needle", 1, 5)[0].src_name, "entry");
    assert_eq!(p.stats().used_bytes, a.managed_bytes() + b.managed_bytes());
    drop(a);
    assert_eq!(p.stats().used_bytes, b.managed_bytes());
    Ok(())
}
#[test]
fn csr_concurrent_16_readers_1_writer_never_tears_generation() -> Result {
    let f = Fixture::new()?;
    let g = f.sync()?;
    let p = ResidentGraphPool::default();
    let key = g.resident_key();
    let count = p
        .load_or_refresh(&g)?
        .ok_or("missing")?
        .status()
        .symbol_count;
    let barrier = Barrier::new(17);
    let finished = AtomicBool::new(false);
    std::thread::scope(|scope| -> Result {
        for _ in 0..16 {
            scope.spawn(|| {
                barrier.wait();
                let mut generations = std::collections::HashSet::new();
                while !finished.load(Ordering::Acquire) {
                    let Some(s) = p.get_snapshot(&key) else {
                        unreachable!()
                    };
                    let name = if s.status().symbol_count == count {
                        "entry"
                    } else {
                        "updated"
                    };
                    assert_eq!(s.callers("needle", 1, 5)[0].src_name, name);
                    assert_eq!(s.search(name, None, None, 1)[0].name, name);
                    generations.insert(name);
                    std::thread::yield_now();
                }
                assert_eq!(generations.len(), 2);
            });
        }
        barrier.wait();
        let result = (|| -> Result {
            for i in 0..8 {
                fs::write(
                    f.root.join("entry.rs"),
                    if i % 2 == 0 {
                        "fn updated(){needle()} fn extra(){}"
                    } else {
                        "fn entry(){needle()}"
                    },
                )?;
                assert!(p.load_or_refresh(&f.sync()?)?.is_some());
            }
            Ok(())
        })();
        finished.store(true, Ordering::Release);
        result
    })
}
#[test]
fn csr_scale_and_sub_millisecond_perf_probe() -> Result {
    let f = Fixture::new()?;
    for i in 0..210 {
        let mut body = String::new();
        for j in 0..25 {
            body += &format!("fn item_{i}_{j}(){{item_{i}_{}()}}\n", (j + 1) % 25);
        }
        fs::write(f.root.join(format!("file{i}.rs")), body)?;
    }
    let g = f.sync()?;
    let pool = ResidentGraphPool::default();
    let s = pool.load_or_refresh(&g)?.ok_or("fallback")?;
    assert!(s.status().symbol_count >= 5000 && s.status().file_count >= 200);
    assert!(s.managed_bytes() < 5_000_000);
    assert_eq!(s.callers("item_100_12", 3, 10).len(), 3);
    assert_eq!(
        s.search("item_100_12", None, None, 10),
        g.search("item_100_12", None, None, 10)?
    );
    assert_eq!(s.impact("item_100_12", 3), g.impact("item_100_12", 3)?);
    for n in [10, 24, 25, 53, 400] {
        assert_eq!(s.project_skeleton(10, n), g.project_skeleton(10, n)?);
    }
    eprintln!(
        "managed_bytes={} symbols={} edges={}",
        s.managed_bytes(),
        s.status().symbol_count,
        s.status().edge_count
    );
    fn bench<T>(label: &str, run: impl Fn() -> T) {
        let mut ns = Vec::new();
        for _ in 0..301 {
            let t = Instant::now();
            std::hint::black_box(run());
            ns.push(t.elapsed().as_nanos());
        }
        ns.sort_unstable();
        eprintln!(
            "{label} P50={:.3}µs P95={:.3}µs",
            ns[150] as f64 / 1000.,
            ns[285] as f64 / 1000.
        );
        if !cfg!(debug_assertions) {
            assert!(ns[285] < 1_000_000, "{label}");
        }
    }
    bench("search", || s.search("item_100_12", None, None, 10));
    bench("callers", || s.callers("item_100_12", 3, 10));
    bench("impact", || s.impact("item_100_12", 3));
    bench("skeleton", || s.project_skeleton(10, 10));
    bench("stamp", || {
        assert!(matches!(pool.load_or_refresh(&g), Ok(Some(ref hit)) if Arc::ptr_eq(hit,&s)))
    });
    Ok(())
}

#[test]
fn rejected_refresh_retains_old_generation() -> Result {
    let f = Fixture::new()?;
    let g = f.sync()?;
    let pool = ResidentGraphPool::new(snapshot(&g)?.managed_bytes() + 512);
    let key = g.resident_key();
    let old = pool
        .load_or_refresh(&g)?
        .ok_or("missing initial snapshot")?;
    drop(g);
    fs::write(
        f.root.join("large.rs"),
        (0..500)
            .map(|n| format!("fn large_{n}(){{}}\n"))
            .collect::<String>(),
    )?;
    let g = f.sync()?;
    let (next, outcome) = pool.load_or_refresh_detailed(&g)?;
    assert!(next.is_none());
    assert_eq!(outcome, t3_rustgraph::resident::CacheOutcome::Store);
    assert!(
        pool.get_snapshot(&key)
            .is_some_and(|s| Arc::ptr_eq(&old, &s))
    );
    Ok(())
}

#[test]
fn cold_requests_share_one_build_and_version_changes_expire_it() -> Result {
    use t3_rustgraph::resident::CacheOutcome;
    let f = Fixture::new()?;
    let g = f.sync()?;
    let pool = ResidentGraphPool::default();
    assert!(pool.try_get(&g)?.is_none());
    let barrier = Barrier::new(8);
    let graphs = (0..8)
        .map(|_| f.ro(&Identity::bind(&f.root)?))
        .collect::<Result<Vec<_>>>()?;
    let outcomes = std::thread::scope(|scope| {
        let threads = graphs
            .into_iter()
            .map(|graph| {
                let (pool, barrier) = (&pool, &barrier);
                scope.spawn(move || {
                    barrier.wait();
                    pool.load_or_refresh_detailed(&graph).map(|(_, o)| o)
                })
            })
            .collect::<Vec<_>>();
        threads
            .into_iter()
            .map(|t| Ok(t.join().map_err(|_| "worker")??))
            .collect::<Result<Vec<_>>>()
    })?;
    assert_eq!(
        outcomes
            .iter()
            .filter(|&&o| o == CacheOutcome::Built)
            .count(),
        1
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|&&o| o == CacheOutcome::Warm)
            .count(),
        7
    );
    assert_eq!((pool.stats().hits, pool.stats().misses), (7, 2));
    for key in ["extractor_version", "edge_resolver_version"] {
        Connection::open(g.db_path())?.execute(
            "INSERT OR REPLACE INTO cg_meta(key,value) VALUES(?1,'future')",
            [key],
        )?;
        assert!(pool.try_get(&g)?.is_none());
        assert_eq!(pool.load_or_refresh_detailed(&g)?.1, CacheOutcome::Built);
    }
    Ok(())
}

#[test]
fn warm_project_does_not_queue_behind_other_build() -> Result {
    use t3_rustgraph::resident::CacheOutcome;
    let a = Fixture::new()?;
    let b = Fixture::new()?;
    fs::write(
        a.root.join("many.rs"),
        (0..4000)
            .map(|n| format!("fn item_{n}(){{}}\n"))
            .collect::<String>(),
    )?;
    let cold = a.sync()?;
    let hot = b.sync()?;
    let pool = ResidentGraphPool::default();
    let held = pool.load_or_refresh(&hot)?.ok_or("warm")?;
    std::thread::scope(|scope| -> Result {
        let p = &pool;
        let worker = scope.spawn(move || p.load_or_refresh_detailed(&cold));
        while pool.stats().used_bytes == held.managed_bytes() && !worker.is_finished() {
            std::thread::yield_now();
        }
        assert_eq!(pool.load_or_refresh_detailed(&hot)?.1, CacheOutcome::Warm);
        assert!(!worker.is_finished(), "hot read waited for cold build");
        assert_eq!(worker.join().map_err(|_| "worker")??.1, CacheOutcome::Built);
        Ok(())
    })
}

#[test]
fn older_generation_cannot_replace_published_snapshot() -> Result {
    use t3_rustgraph::resident::CacheOutcome;
    let f = Fixture::new()?;
    let g = f.sync()?;
    let pool = ResidentGraphPool::default();
    let db = Connection::open(g.db_path())?;
    db.execute(
        "INSERT OR REPLACE INTO cg_meta VALUES('base_sync_gen','20')",
        [],
    )?;
    let old = pool.load_or_refresh(&g)?.ok_or("missing")?;
    db.execute(
        "UPDATE cg_meta SET value='19' WHERE key='base_sync_gen'",
        [],
    )?;
    let (result, outcome) = pool.load_or_refresh_detailed(&g)?;
    assert!(result.is_none());
    assert_eq!(outcome, CacheOutcome::Busy);
    assert!(
        pool.get_snapshot(&g.resident_key())
            .is_some_and(|s| Arc::ptr_eq(&old, &s))
    );
    Ok(())
}
