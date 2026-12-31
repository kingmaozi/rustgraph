//! End-to-end adversarial fixtures. Each repository and hub lives in a private temp tree.
use rusqlite::Connection;
use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use t3_core::{FlockGuard, SafePathGuard, T3Error, T3Result, VerifiedProjectIdentity};
use t3_rustgraph::{CodeGraph, SymbolHit, SyncReport};

// Keep the timed Hook sample free of CPU and disk contention from this suite.
// All other scenarios run concurrently, including the four-reader stress test.
static LOAD: std::sync::RwLock<()> = std::sync::RwLock::new(());

fn err(e: impl ToString) -> T3Error {
    T3Error::Other(e.to_string())
}
struct Repo {
    base: PathBuf,
    root: PathBuf,
    hub: PathBuf,
}
impl Repo {
    fn new() -> T3Result<Self> {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let base = std::env::temp_dir().join(format!(
            "rg-adv-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(err)?
                .as_nanos(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&base)?;
        let repo = Self {
            root: base.join("repo"),
            hub: base.join("hub"),
            base,
        };
        fs::create_dir(&repo.root)?;
        fs::create_dir(&repo.hub)?;
        Ok(repo)
    }
    fn put(&self, p: &str, s: impl AsRef<[u8]>) -> T3Result<()> {
        let path = self.root.join(p);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, s)?;
        Ok(())
    }
    fn git(&self, args: &[&str]) -> T3Result<()> {
        let out = Command::new("git")
            .current_dir(&self.root)
            .args([
                "-c",
                "user.name=Simulation",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .output()?;
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        Ok(())
    }
    fn commit(&self) -> T3Result<()> {
        self.git(&["add", "-A"])?;
        self.git(&["commit", "-qm", "fixture"])
    }
    fn init(&self) -> T3Result<()> {
        self.git(&["init", "-q"])?;
        self.commit()
    }
    fn sync(&self) -> T3Result<(CodeGraph, SyncReport)> {
        self.at(&self.root)
    }
    fn at(&self, path: &Path) -> T3Result<(CodeGraph, SyncReport)> {
        CodeGraph::open_or_sync(&self.hub, &VerifiedProjectIdentity::bind(path)?)
    }
    fn read(&self) -> T3Result<CodeGraph> {
        read(&self.hub, &VerifiedProjectIdentity::bind(&self.root)?)
    }
}
impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}
fn read(hub: &Path, id: &VerifiedProjectIdentity) -> T3Result<CodeGraph> {
    CodeGraph::open_readonly_offline(hub, id)?.ok_or_else(|| err("missing index"))
}
fn hit(g: &CodeGraph, name: &str) -> T3Result<SymbolHit> {
    g.search(name, None, None, 20)?
        .into_iter()
        .find(|s| s.name == name)
        .ok_or_else(|| err(format!("missing {name}")))
}
fn absent(g: &CodeGraph, name: &str) -> T3Result<()> {
    assert!(
        !g.search(name, None, None, 50)?
            .iter()
            .any(|s| s.name == name),
        "unexpected {name}"
    );
    Ok(())
}
fn snapshot(p: &Path) -> T3Result<(SystemTime, Vec<u8>)> {
    Ok((fs::metadata(p)?.modified()?, fs::read(p)?))
}
fn clean(p: &Path) -> T3Result<()> {
    for suffix in ["wal", "shm", "journal"] {
        let path = p.with_extension(format!("sqlite-{suffix}"));
        assert!(
            fs::symlink_metadata(&path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound),
            "{path:?}"
        );
    }
    Ok(())
}
fn scalar(g: &CodeGraph, sql: &str) -> T3Result<i64> {
    Connection::open_with_flags(g.db_path(), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(err)?
        .query_row(sql, [], |r| r.get(0))
        .map_err(err)
}

#[test]
fn adv_symlink_file_and_dir_cycle_never_escape_or_hang() -> T3Result<()> {
    let _load = LOAD.read().map_err(err)?;
    let w = Repo::new()?;
    w.put("sub/good.rs", "fn allowed(){}")?;
    let secret = w.base.join("secret.rs");
    fs::write(&secret, "fn escaped(){}")?;
    symlink(secret, w.root.join("bad.rs"))?;
    symlink("..", w.root.join("sub/loop"))?;
    let start = Instant::now();
    let (g, r) = w.sync()?;
    assert!(start.elapsed() < Duration::from_secs(3));
    assert_eq!(r.indexed_files, 1);
    assert_eq!(hit(&g, "allowed")?.rel_path, "sub/good.rs");
    absent(&g, "escaped")
}
#[test]
fn adv_hostile_wal_and_symlink_sidecar_fail_closed() -> T3Result<()> {
    let _load = LOAD.read().map_err(err)?;
    let w = Repo::new()?;
    w.put("lib.rs", "fn anchor(){}")?;
    let db = w.sync()?.0.db_path().to_owned();
    clean(&db)?;
    let before = snapshot(&db)?;
    let wal = db.with_extension("sqlite-wal");
    let target = w.base.join("victim");
    fs::write(&target, "private")?;
    let saved = snapshot(&target)?;
    for link in [false, true] {
        if link {
            symlink(&target, &wal)?;
        } else {
            fs::write(&wal, [42; 4096])?;
        }
        let state = snapshot(&wal)?;
        assert!(
            CodeGraph::open_readonly_offline(&w.hub, &VerifiedProjectIdentity::bind(&w.root)?)
                .is_err()
        );
        assert_eq!(snapshot(&db)?, before);
        assert_eq!(snapshot(&wal)?, state);
        assert_eq!(snapshot(&target)?, saved);
        assert_eq!(wal.is_symlink(), link);
        fs::remove_file(&wal)?;
        clean(&db)?;
    }
    hit(&w.read()?, "anchor")?;
    Ok(())
}
#[test]
fn adv_path_and_sql_injection_filenames_and_queries() -> T3Result<()> {
    let _load = LOAD.read().map_err(err)?;
    let w = Repo::new()?;
    let p = "src/a'b c/中文.rs";
    w.put(p, "fn guarded(){}")?;
    w.put("'; DROP TABLE cg_symbols; --.rs", "fn intact(){guarded()}")?;
    let (g, _) = w.sync()?;
    let bomb = "\"\"\"*** NEAR/ (AND OR NOT)".repeat(25);
    for q in [
        "'; DROP TABLE cg_symbols; --",
        p,
        &bomb[..500],
        "* OR NOT (",
        "a' OR 1=1 --",
    ] {
        g.search(q, None, None, 10)?;
        g.callers(q, 1, 10)?;
        g.impact(q, 1)?;
    }
    assert_eq!(hit(&g, "guarded")?.rel_path, p);
    assert_eq!(g.callers("guarded", 1, 10)?.len(), 1);
    assert_eq!(g.status()?.symbol_count, 2);
    Ok(())
}
#[test]
fn adv_binary_corrupt_utf8_empty_and_oversized_files() -> T3Result<()> {
    let _load = LOAD.read().map_err(err)?;
    let w = Repo::new()?;
    w.put("zero.rs", "")?;
    for (p, src) in [
        ("bad.rs", "fn corrupt(){}"),
        ("bad.ts", "function corrupt(){}"),
        ("bad.py", "def corrupt(): pass"),
    ] {
        w.put(p, [src.as_bytes(), &[0xff, 0xfe]].concat())?;
    }
    w.put(
        "huge.rs",
        format!("fn monster(){{}}//{}", "a".repeat(600 * 1024)),
    )?;
    w.put(
        "broken.rs",
        format!("fn broken(){{let _={}1", "(".repeat(100)),
    )?;
    w.put("ok.rs", "fn healthy(){}")?;
    let (g, _) = w.sync()?;
    assert_eq!(hit(&g, "healthy")?.rel_path, "ok.rs");
    absent(&g, "monster")?;
    absent(&g, "corrupt")?;
    assert_eq!(
        scalar(
            &g,
            "SELECT count(*) FROM cg_files WHERE rel_path LIKE 'bad.%' OR rel_path='huge.rs'"
        )?,
        0
    );
    Ok(())
}
#[test]
fn adv_hostile_sql_lexer_comments_and_dollar_quotes() -> T3Result<()> {
    let _load = LOAD.read().map_err(err)?;
    let w = Repo::new()?;
    w.put(
        "tables.sql",
        "CREATE TABLE accounts(id int); CREATE TABLE logs(id int);",
    )?;
    w.put("ops.sql",r#"SELECT '-- /* CREATE TABLE ghost1(z int); */';
CREATE FUNCTION demo() RETURNS void AS $标签$ BEGIN CREATE TABLE ghost2(v int); END; $标签$ LANGUAGE plpgsql;
WITH RECURSIVE chain AS (SELECT id FROM accounts UNION ALL SELECT id FROM chain) SELECT * FROM chain JOIN logs ON true;
ALTER TABLE accounts ADD x int; INSERT INTO logs VALUES(1); UPDATE accounts SET x=1; DELETE FROM logs;
SELECT * FROM logs JOIN accounts ON true; /* CREATE TABLE ghost3(a int);"#)?;
    let (g, _) = w.sync()?;
    for n in ["ghost1", "ghost2", "ghost3", "chain"] {
        absent(&g, n)?;
    }
    assert_eq!(
        scalar(
            &g,
            "SELECT count(*) FROM cg_symbols WHERE rel_path='tables.sql' AND is_exported=1 AND name IN ('accounts','logs')"
        )?,
        2
    );
    assert_eq!(
        scalar(
            &g,
            "SELECT count(DISTINCT s.name) FROM cg_edges e JOIN cg_symbols s ON s.id=e.dst_symbol_id WHERE e.src_rel_path='ops.sql' AND s.rel_path='tables.sql' AND e.edge_kind='sql_table'"
        )?,
        2
    );
    assert_eq!(
        scalar(
            &g,
            "SELECT count(*) FROM cg_edges WHERE src_symbol_id=dst_symbol_id"
        )?,
        0
    );
    Ok(())
}

#[test]
fn adv_cte_scope_preserves_qualified_and_later_physical_tables() -> T3Result<()> {
    let _load = LOAD.read().map_err(err)?;
    let w = Repo::new()?;
    w.put(
        "q.sql",
        "WITH RECURSIVE chain(id) AS (
        SELECT id FROM public.chain UNION ALL SELECT id FROM chain
    ), tail AS (SELECT * FROM chain) SELECT * FROM tail;
    SELECT * FROM chain;
    WITH plain AS (SELECT * FROM plain) SELECT * FROM plain;
    SELECT * FROM (WITH nested AS (SELECT 1) SELECT * FROM nested) x JOIN nested ON true;",
    )?;
    let (g, _) = w.sync()?;
    absent(&g, "tail")?;
    for name in ["plain", "nested"] {
        assert_eq!(
            scalar(
                &g,
                &format!("SELECT count(*) FROM cg_edges WHERE dst_name='{name}'")
            )?,
            1
        );
    }
    assert_eq!(
        scalar(&g, "SELECT count(*) FROM cg_edges WHERE dst_name='chain'")?,
        2
    );
    Ok(())
}

fn pair() -> T3Result<Repo> {
    let w = Repo::new()?;
    w.put("core.rs", "pub fn handleUserLogin(){}")?;
    w.put("app.rs", "fn entry(){handleUserLogin()}")?;
    Ok(w)
}
fn linked(g: &CodeGraph, caller: &str, callee: &str) -> T3Result<()> {
    let src = hit(g, caller)?;
    let dst = hit(g, callee)?;
    assert!(
        g.callers(&dst.id, 1, 30)?
            .iter()
            .any(|e| e.src_symbol_id == src.id),
        "{caller} -> {callee}"
    );
    assert!(
        g.callees(&src.id, 1, 30)?
            .iter()
            .any(|e| e.dst_symbol_id.as_ref() == Some(&dst.id)),
        "{caller} -> {callee}"
    );
    assert!(g.impact(&dst.id, 1)?.affected_files.contains(&src.rel_path));
    Ok(())
}
#[test]
fn adv_lock_busy_fail_open_to_stale_readonly() -> T3Result<()> {
    let _load = LOAD.read().map_err(err)?;
    let w = pair()?;
    let db = w.sync()?.0.db_path().to_owned();
    let before = snapshot(&db)?;
    let guard = SafePathGuard::open_existing_dir_no_follow(&db.with_file_name("_state"))?;
    let held =
        FlockGuard::lock_exclusive_in_guard(&guard, Path::new(t3_rustgraph::LOCK_FILE_NAME))?;
    w.put("fresh.rs", "fn newArrival(){}")?;
    thread::scope(|scope| -> T3Result<()> {
        let (tx, rx) = std::sync::mpsc::channel();
        let repo = &w;
        scope.spawn(move || {
            let result = repo.sync().and_then(|(g, r)| {
                assert!(r.skipped_lock_busy && g.is_stale() && g.is_read_only());
                absent(&g, "newArrival")?;
                linked(&g, "entry", "handleUserLogin")?;
                assert_eq!(g.project_skeleton(12, 6)?.total_files, 2);
                Ok(())
            });
            let _ = tx.send(result);
        });
        let result = rx.recv_timeout(Duration::from_secs(2));
        drop(held);
        result.map_err(err)?
    })?;
    assert_eq!(snapshot(&db)?, before);
    hit(&w.sync()?.0, "newArrival")?;
    Ok(())
}
#[test]
fn adv_concurrent_readers_and_writer_visibility_no_immutable() -> T3Result<()> {
    let _load = LOAD.read().map_err(err)?;
    let w = pair()?;
    w.put("state.rs", "fn revision0(){}")?;
    w.sync()?;
    let live = w.read()?;
    let ready = std::sync::Barrier::new(5);
    thread::scope(|scope| -> T3Result<()> {
        let mut workers = Vec::new();
        for _ in 0..4 {
            workers.push(scope.spawn(|| -> T3Result<()> {
                ready.wait();
                for _ in 0..25 {
                    let g = w.read()?;
                    linked(&g, "entry", "handleUserLogin")?;
                    assert!((3..=4).contains(&g.project_skeleton(12, 6)?.total_files));
                }
                Ok(())
            }));
        }
        ready.wait();
        for i in 1..=5 {
            w.put("state.rs", format!("fn revision{i}(){{}}"))?;
            if i % 2 == 1 {
                w.put("extra.rs", "fn transient(){}")?;
            } else {
                fs::remove_file(w.root.join("extra.rs"))?;
            }
            w.sync()?;
            hit(&live, &format!("revision{i}"))?;
            absent(&live, &format!("revision{}", i - 1))?;
            assert_eq!(live.status()?.file_count, 3 + i % 2);
            clean(live.db_path())?;
        }
        for worker in workers {
            worker.join().map_err(|_| err("reader thread failed"))??;
        }
        Ok(())
    })?;
    assert_eq!(
        scalar(
            &live,
            "SELECT count(*) FROM pragma_integrity_check WHERE integrity_check <> 'ok'"
        )?,
        0
    );
    Ok(())
}

fn branch(w: &Repo, name: &str) -> T3Result<PathBuf> {
    let path = w.base.join(name);
    w.git(&["worktree", "add", "-q", "-b", name, &path.to_string_lossy()])?;
    Ok(path)
}
fn hubs(g: &CodeGraph, yes: &str, no: &str, files: u32) -> T3Result<()> {
    let s = g.project_skeleton(12, 20)?;
    assert_eq!(s.total_files, files);
    assert!(s.hub_symbols.iter().any(|h| h.contains(yes)), "{s:?}");
    assert!(!s.hub_symbols.iter().any(|h| h.contains(no)));
    absent(g, no)
}
#[test]
fn adv_git_worktree_overlay_modify_add_delete_revert_isolation() -> T3Result<()> {
    let _load = LOAD.read().map_err(err)?;
    let w = pair()?;
    w.put("gone.rs", "fn legacy(){}")?;
    w.init()?;
    let base = w.sync()?.0;
    let wt = branch(&w, "topic")?;
    fs::write(wt.join("core.rs"), "fn featureOnly(){}")?;
    fs::write(wt.join("added.rs"), "fn featureCall(){featureOnly()}")?;
    fs::remove_file(wt.join("gone.rs"))?;
    let (g, r) = w.at(&wt)?;
    assert!(r.is_worktree_overlay);
    linked(&g, "featureCall", "featureOnly")?;
    absent(&g, "legacy")?;
    hubs(&g, "featureOnly", "handleUserLogin", 3)?;
    linked(&base, "entry", "handleUserLogin")?;
    hit(&base, "legacy")?;
    hubs(&base, "handleUserLogin", "featureOnly", 3)?;
    fs::copy(w.root.join("core.rs"), wt.join("core.rs"))?;
    let (g, _) = w.at(&wt)?;
    linked(&g, "entry", "handleUserLogin")?;
    hubs(&g, "handleUserLogin", "featureOnly", 3)?;
    absent(&g, "legacy")?;
    assert_eq!(
        scalar(
            &g,
            "SELECT count(*) FROM cg_files WHERE worktree_id<>'' AND rel_path='core.rs'"
        )?,
        0
    );
    w.put("late.rs", "fn baseLate(){handleUserLogin()}")?;
    w.sync()?;
    let (g, _) = w.at(&wt)?;
    absent(&g, "baseLate")?;
    absent(&g, "legacy")?;
    absent(&base, "featureCall")?;
    linked(&base, "baseLate", "handleUserLogin")?;
    assert_eq!(g.callers("handleUserLogin", 1, 20)?.len(), 1);
    assert!(
        !g.impact("handleUserLogin", 1)?
            .affected_files
            .contains(&"late.rs".to_owned())
    );
    hubs(&g, "handleUserLogin", "featureOnly", 3)?;
    hubs(&base, "handleUserLogin", "featureOnly", 4)?;
    Ok(())
}
#[test]
fn adv_git_sibling_tombstones_do_not_mask_other_scopes() -> T3Result<()> {
    let _load = LOAD.read().map_err(err)?;
    let w = pair()?;
    w.init()?;
    let base = w.sync()?.0;
    let left = branch(&w, "left")?;
    let right = branch(&w, "right")?;
    fs::remove_file(left.join("app.rs"))?;
    fs::write(right.join("app.rs"), "fn rightEntry(){handleUserLogin()}")?;
    let a = w.at(&left)?.0;
    let b = w.at(&right)?.0;
    assert!(a.callers("handleUserLogin", 1, 10)?.is_empty());
    absent(&a, "rightEntry")?;
    absent(&b, "entry")?;
    linked(&b, "rightEntry", "handleUserLogin")?;
    linked(&base, "entry", "handleUserLogin")?;
    fs::copy(w.root.join("app.rs"), left.join("app.rs"))?;
    linked(&w.at(&left)?.0, "entry", "handleUserLogin")?;
    linked(&b, "rightEntry", "handleUserLogin")
}
#[test]
fn adv_git_same_second_same_size_double_edit_and_revert() -> T3Result<()> {
    let _load = LOAD.read().map_err(err)?;
    let w = Repo::new()?;
    w.put("file.rs", "fn alpha(){}")?;
    w.init()?;
    w.sync()?;
    let p = w.root.join("file.rs");
    let time = SystemTime::now();
    for (new, old) in [("bravo", "alpha"), ("delta", "bravo")] {
        w.put("file.rs", format!("fn {new}(){{}}"))?;
        fs::File::options()
            .write(true)
            .open(&p)?
            .set_modified(time)?;
        let (g, r) = w.sync()?;
        assert_eq!(r.indexed_files, 1);
        hit(&g, new)?;
        absent(&g, old)?;
    }
    w.git(&["checkout", "--", "file.rs"])?;
    let (g, _) = w.sync()?;
    hit(&g, "alpha")?;
    absent(&g, "delta")
}
#[test]
fn adv_git_gitignore_toggle_space_rename_and_over64_overflow() -> T3Result<()> {
    let _load = LOAD.read().map_err(err)?;
    let w = Repo::new()?;
    let old = "sub dir/old name.rs";
    let new = "sub dir/new name.rs";
    w.put(old, "fn moved(){}")?;
    w.put(".gitignore", "hidden.rs\n")?;
    w.init()?;
    w.put("hidden.rs", "fn hidden(){}")?;
    absent(&w.sync()?.0, "hidden")?;
    w.put(".gitignore", "")?;
    hit(&w.sync()?.0, "hidden")?;
    w.put(".gitignore", "hidden.rs\n")?;
    absent(&w.sync()?.0, "hidden")?;
    w.git(&["mv", old, new])?;
    let g = w.sync()?.0;
    assert_eq!(hit(&g, "moved")?.rel_path, new);
    assert_eq!(g.status()?.file_count, 1);
    for i in 0..70 {
        w.put(&format!("many/f{i}.rs"), format!("fn dirty{i}(){{}}"))?;
    }
    let (g, _) = w.sync()?;
    assert_eq!(g.status()?.file_count, 71);
    for i in 0..70 {
        assert_eq!(
            hit(&g, &format!("dirty{i}"))?.rel_path,
            format!("many/f{i}.rs")
        );
    }
    w.commit()?;
    w.sync()?;
    let before = snapshot(g.db_path())?;
    let (g, r) = w.sync()?;
    assert_eq!(r.indexed_files, 0);
    assert_eq!(g.status()?.file_count, 71);
    assert_eq!(snapshot(g.db_path())?, before);
    Ok(())
}

fn downgrade(w: &Repo, version: u32) -> T3Result<PathBuf> {
    let db = w.sync()?.0.db_path().to_owned();
    let c = Connection::open(&db).map_err(err)?;
    if version == 1 {
        c.execute_batch("ALTER TABLE cg_files DROP COLUMN mtime_ns; ALTER TABLE cg_edges DROP COLUMN dst_qualifier; ALTER TABLE cg_edges DROP COLUMN dst_scope_rel;").map_err(err)?;
    }
    if version <= 2 {
        c.execute_batch("DROP TABLE cg_symbols_fts_tokens; DROP TABLE cg_pagerank;")
            .map_err(err)?;
    } else {
        c.execute_batch("ALTER TABLE cg_pagerank DROP COLUMN fan_in")
            .map_err(err)?;
    }
    c.execute(
        "UPDATE cg_meta SET value=? WHERE key='schema_version'",
        [version.to_string()],
    )
    .map_err(err)?;
    Ok(db)
}
fn token(g: &CodeGraph, q: &str, name: &str) -> T3Result<()> {
    assert_eq!(
        g.search(q, None, None, 1)?.first().map(|h| h.name.as_str()),
        Some(name),
        "{q}"
    );
    Ok(())
}
#[test]
fn adv_legacy_v1_v2_and_partial_v3_readonly_zero_write_and_upgrade() -> T3Result<()> {
    let _load = LOAD.read().map_err(err)?;
    for v in 1..=3 {
        let w = pair()?;
        let db = downgrade(&w, v)?;
        clean(&db)?;
        let before = snapshot(&db)?;
        let ro = w.read()?;
        assert_eq!(ro.status()?.schema_version, v);
        linked(&ro, "entry", "handleUserLogin")?;
        assert_eq!(ro.project_skeleton(12, 6)?.total_symbols, 2);
        let original = hit(&ro, "handleUserLogin")?.id;
        drop(ro);
        clean(&db)?;
        assert_eq!(snapshot(&db)?, before);
        let g = w.sync()?.0;
        assert_eq!(g.status()?.schema_version, 3);
        assert_eq!(hit(&g, "handleUserLogin")?.id, original);
        linked(&g, "entry", "handleUserLogin")?;
        token(&g, "user login", "handleUserLogin")?;
        assert_eq!(
            scalar(
                &g,
                "SELECT count(*) FROM cg_pagerank p JOIN cg_symbols s ON p.symbol_id=s.id WHERE s.name='handleUserLogin' AND p.rank>0 AND p.fan_in=1"
            )?,
            1
        );
        assert!(
            g.project_skeleton(12, 1)?
                .hub_symbols
                .first()
                .is_some_and(|h| h.contains("handleUserLogin"))
        );
        clean(&db)?;
    }
    Ok(())
}
#[test]
fn adv_legacy_locked_upgrade_preserves_old_snapshot_until_retry() -> T3Result<()> {
    let _load = LOAD.read().map_err(err)?;
    let w = pair()?;
    let db = downgrade(&w, 2)?;
    let before = snapshot(&db)?;
    let guard = SafePathGuard::open_existing_dir_no_follow(&db.with_file_name("_state"))?;
    let held =
        FlockGuard::lock_exclusive_in_guard(&guard, Path::new(t3_rustgraph::LOCK_FILE_NAME))?;
    w.put("app.rs", "fn replacement(){handleUserLogin()}")?;
    let (g, r) = w.sync()?;
    assert!(r.skipped_lock_busy);
    assert_eq!(g.status()?.schema_version, 2);
    linked(&g, "entry", "handleUserLogin")?;
    absent(&g, "replacement")?;
    assert_eq!(snapshot(&db)?, before);
    clean(&db)?;
    drop(held);
    let upgraded = w.sync()?.0;
    assert_eq!(upgraded.status()?.schema_version, 3);
    linked(&upgraded, "replacement", "handleUserLogin")?;
    absent(&upgraded, "entry")
}

#[test]
fn adv_polyglot_six_lang_zero_cross_leak_and_alias_precision() -> T3Result<()> {
    let _load = LOAD.read().map_err(err)?;
    let w = Repo::new()?;
    for (p, s) in [
        (
            "rs/api.rs",
            "pub fn parse(){} pub fn run(){} pub fn open(){}",
        ),
        (
            "rs/app.rs",
            "use crate::api::parse as decode; fn rustEntry(){decode();crate::api::run();crate::api::open()}",
        ),
        (
            "ts/api.ts",
            "export function parse(){} export function run(){} export function open(){} export abstract class BaseProcessor {protected submit(){} } export class Worker extends BaseProcessor { send(){this.submit()} }",
        ),
        (
            "ts/app.ts",
            "import {parse as decode, run, open} from './api'; function tsEntry(){run();open();return `${decode()}`;}",
        ),
        (
            "js/api.js",
            "function parse(){} function run(){} function open(){} module.exports={parse,run,open};",
        ),
        (
            "js/app.js",
            "const {parse: decode, run, open}=require('./api'); function jsEntry(){decode();run();open()}",
        ),
        ("py/__init__.py", "from .api import parse as public_parse"),
        (
            "py/api.py",
            "@app.get('/parse')\ndef parse(): pass\ndef run(): pass\ndef open(): pass\nclass Parent:\n def process(self): pass\nclass Child(Parent):\n def pyEntry(self): run(); open(); return f'{parse()}-{super().process()}'",
        ),
        (
            "go/pkg/store/api.go",
            "package store\ntype Store struct{}\nfunc (s Store) Open(){}",
        ),
        (
            "go/main.go",
            "package main\nimport st \"example.com/pkg/store\"\ntype Runner interface{Open()}\nfunc parse(){}\nfunc run(){}\nfunc open(){}\nfunc goEntry(){parse();run();open();(&st.Store{}).Open()}\nfunc dispatch(r Runner){r.Open()}",
        ),
        (
            "sql/api.sql",
            "CREATE TABLE parse(id int); CREATE TABLE run(id int); CREATE TABLE open(id int);",
        ),
        (
            "sql/app.sql",
            "CREATE VIEW sqlEntry AS SELECT * FROM parse; UPDATE run SET id=1; DELETE FROM open;",
        ),
    ] {
        w.put(p, s)?;
    }
    let (g, _) = w.sync()?;
    assert_eq!(g.status()?.languages.len(), 6);
    for (prefix, entry) in [
        ("rs", "rustEntry"),
        ("ts", "tsEntry"),
        ("js", "jsEntry"),
        ("py", "pyEntry"),
        ("go", "goEntry"),
        ("sql", "sqlEntry"),
    ] {
        let local = |p: &str| p.split('/').next() == Some(prefix);
        for name in ["parse", "run", "open"] {
            let dst = g
                .search(name, None, None, 100)?
                .into_iter()
                .find(|h| local(&h.rel_path) && h.name == name && h.visibility != "ref")
                .ok_or_else(|| err(format!("missing {prefix}/{name}")))?;
            let callers = g.callers(&dst.id, 2, 100)?;
            assert!(
                callers.iter().all(|e| local(&e.src_rel_path)),
                "{prefix}/{name}: {callers:?}"
            );
            assert!(!callers.is_empty(), "no callers for {prefix}/{name}");
            let imp = g.impact(&dst.id, 2)?;
            assert!(imp.affected_files.iter().all(|p| local(p)), "{imp:?}");
            if name == "parse" || prefix != "sql" {
                let src = hit(&g, entry)?;
                let edges = g.callees(&src.id, 1, 40)?;
                assert!(
                    edges
                        .iter()
                        .any(|e| e.dst_symbol_id.as_ref() == Some(&dst.id)),
                    "{prefix}: {edges:?}"
                );
                assert!(
                    edges
                        .iter()
                        .filter_map(|e| e.dst_rel_path.as_deref())
                        .all(local)
                );
                assert!(callers.iter().any(|e| e.src_symbol_id == src.id));
                assert!(imp.affected_files.contains(&src.rel_path));
            }
        }
    }
    linked(&g, "send", "submit")?;
    linked(&g, "pyEntry", "process")?;
    assert!(hit(&g, "public_parse")?.is_exported);
    assert!(
        g.callees("parse", 1, 100)?
            .iter()
            .any(|e| e.edge_kind == "route_handler" && e.dst_name == "/parse")
    );
    for (entry, target) in [("dispatch", "Runner::Open"), ("goEntry", "Store::Open")] {
        assert!(
            g.callees(entry, 1, 20)?
                .iter()
                .any(|e| e.dst_name == target && e.dst_symbol_id.is_some()),
            "{entry}"
        );
    }
    Ok(())
}

#[test]
fn adv_realistic_arch_cycles_bloat_pagerank_and_hook_sla() -> T3Result<()> {
    let w = Repo::new()?;
    for (a, b) in [("a", "b"), ("b", "c"), ("c", "a")] {
        w.put(
            &format!("src/mod_{a}/{a}.rs"),
            format!("use crate::mod_{b}::{b}::node_{b}; pub fn node_{a}(){{node_{b}()}}"),
        )?;
    }
    w.put(
        "src/core.rs",
        "pub fn handleUserLogin(){} fn open_readonly_offline(){} struct HTTPServer;",
    )?;
    for i in 0..60 {
        let (dir, name) = if i < 24 {
            ("src/routes", "handleUserLogin")
        } else {
            ("tests", "testHelper")
        };
        w.put(
            &format!("{dir}/f{i}.rs"),
            format!("fn consumer{i}(){{{name}()}}"),
        )?;
    }
    w.put("tests/support.rs", "fn testHelper(){}")?;
    let body = "    let x=x.saturating_add(5);\n".repeat(12);
    w.put("src/heavy.rs",format!("fn wheelA(x:u32)->u32{{\n{body}x\n}}\nfn wheelB(x:u32)->u32{{\n{body}x\n}}\nfn many(a:i32,b:i32,c:i32,d:i32,e:i32,f:i32,g:i32,h:i32){{}}\nfn massive(){{\n{}\n}}","let _value=10;\n".repeat(610)))?;
    let (g, _) = w.sync()?;
    let cycles = g.detect_cycles()?;
    assert_eq!(cycles.len(), 1);
    assert_eq!(cycles[0].size, 3);
    for m in ["src/mod_a", "src/mod_b", "src/mod_c"] {
        assert!(cycles[0].modules.iter().any(|s| s == m));
    }
    let b = g.bloat_signals()?;
    assert_eq!(b.module_cycles.len(), 1);
    assert!(
        b.oversized_files
            .iter()
            .any(|s| s.rel_path == "src/heavy.rs")
    );
    assert!(
        b.oversized_functions
            .iter()
            .any(|s| s.qualified_name == "massive")
    );
    assert!(
        b.high_param_functions
            .iter()
            .any(|s| s.qualified_name == "many")
    );
    assert!(
        b.duplicate_wheels.iter().any(|d| ["wheelA", "wheelB"]
            .iter()
            .all(|n| d.locations.iter().any(|l| l.contains(n)))),
        "{:?}",
        b.duplicate_wheels
    );
    for (q, n) in [
        ("user login", "handleUserLogin"),
        ("readonly offline", "open_readonly_offline"),
        ("http server", "HTTPServer"),
    ] {
        token(&g, q, n)?;
    }
    let s = g.project_skeleton(12, 6)?;
    assert_eq!(s.total_files, 66);
    let pos = |name: &str| {
        s.hub_symbols
            .iter()
            .position(|h| h.contains(name))
            .ok_or_else(|| err(format!("missing {name} in {s:?}")))
    };
    assert!(pos("handleUserLogin")? < pos("testHelper")?);
    let db = g.db_path().to_owned();
    drop(g);
    let id = VerifiedProjectIdentity::bind(&w.root)?;
    let before = snapshot(&db)?;
    let _quiet = LOAD.write().map_err(err)?;
    let mut times = Vec::new();
    for _ in 0..20 {
        let start = Instant::now();
        let ro = read(&w.hub, &id)?;
        let got = ro.project_skeleton(12, 6)?;
        times.push(start.elapsed());
        assert_eq!(got.hub_symbols, s.hub_symbols);
        clean(&db)?;
        assert_eq!(snapshot(&db)?, before);
    }
    times.sort();
    eprintln!(
        "Hook (20 rounds) p50={:?} p95={:?} max={:?}",
        times[9], times[18], times[19]
    );
    assert!(times[18] < Duration::from_millis(5));
    Ok(())
}

#[test]
fn adv_cte_union_expires_sibling_before_nonrecursive_body() -> T3Result<()> {
    let _load = LOAD.read().map_err(err)?;
    let w = Repo::new()?;
    let union = "(WITH plain AS (SELECT id FROM accounts) SELECT * FROM plain)
        UNION ALL (WITH plain AS (SELECT id FROM plain) SELECT * FROM plain);";
    w.put(
        "schema.sql",
        "CREATE TABLE accounts(id int); CREATE TABLE plain(id int);",
    )?;
    w.put("view.sql", format!("CREATE VIEW combined AS {union}"))?;
    w.put("query.sql", union)?;
    let (g, _) = w.sync()?;
    for path in ["view.sql", "query.sql"] {
        for name in ["plain", "accounts"] {
            assert_eq!(
                scalar(
                    &g,
                    &format!(
                        "SELECT count(*) FROM cg_edges e JOIN cg_symbols s ON s.id=e.dst_symbol_id WHERE e.src_rel_path='{path}' AND e.edge_kind='sql_table' AND s.rel_path='schema.sql' AND s.name='{name}'"
                    )
                )?,
                1,
                "{path} -> {name}"
            );
        }
    }
    Ok(())
}

#[test]
fn adv_cte_routine_semicolon_ends_local_binding() -> T3Result<()> {
    let _load = LOAD.read().map_err(err)?;
    let w = Repo::new()?;
    w.put(
        "schema.sql",
        "CREATE TABLE accounts(id int); CREATE TABLE staging(id int);",
    )?;
    w.put(
        "routine.sql",
        "CREATE FUNCTION flush_rows() RETURNS void AS $$ BEGIN
        WITH staging AS (SELECT id FROM accounts) SELECT * FROM staging;
        DELETE FROM staging;
        END; $$ LANGUAGE plpgsql;
        CREATE PROCEDURE read_rows() AS BEGIN
        WITH staging AS (SELECT id FROM accounts) SELECT * FROM staging;
        SELECT * FROM staging;
        END;",
    )?;
    let (g, _) = w.sync()?;
    for (name, staging_line) in [("flush_rows", 3), ("read_rows", 7)] {
        let edges = g.callees(name, 1, 10)?;
        for table in ["accounts", "staging"] {
            assert!(
                edges.iter().any(|e| e.edge_kind == "sql_table"
                    && e.dst_name == table
                    && (table != "staging" || e.line == staging_line)
                    && e.dst_rel_path.as_deref() == Some("schema.sql")),
                "{name} -> {table}: {edges:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn adv_cte_embedded_recursive_sql_never_binds_physical_shadow() -> T3Result<()> {
    let _load = LOAD.read().map_err(err)?;
    let w = Repo::new()?;
    w.put(
        "schema.sql",
        "CREATE TABLE accounts(id int); CREATE TABLE chain(id int);",
    )?;
    let query = "WITH RECURSIVE chain AS (SELECT id FROM accounts UNION ALL SELECT id FROM chain) SELECT * FROM chain";
    w.put(
        "app.rs",
        format!(r#"fn rust_query() {{ conn.execute("{query}"); }}"#),
    )?;
    w.put(
        "app.ts",
        format!(r#"function ts_query() {{ conn.execute("{query}"); }}"#),
    )?;
    w.put(
        "app.py",
        format!(r#"def py_query(): conn.execute("{query}")"#),
    )?;
    w.put(
        "app.js",
        format!(r#"function js_query() {{ conn.execute("{query}"); }}"#),
    )?;
    w.put(
        "app.go",
        format!("package app\nfunc go_query() {{ conn.Execute(\"{query}\") }}"),
    )?;
    let (g, _) = w.sync()?;
    for name in ["rust_query", "ts_query", "py_query", "js_query", "go_query"] {
        let edges = g.callees(name, 1, 20)?;
        let tables: Vec<_> = edges
            .iter()
            .filter(|e| e.edge_kind == "sql_table")
            .map(|e| (e.dst_name.as_str(), e.dst_rel_path.as_deref()))
            .collect();
        assert_eq!(tables, [("accounts", Some("schema.sql"))], "{name}");
    }
    assert!(g.callers("chain", 1, 20)?.is_empty());
    Ok(())
}

#[test]
fn adv_future_schema_refuses_downgrade_write() -> T3Result<()> {
    let _load = LOAD.read().map_err(err)?;
    let w = pair()?;
    let db = w.sync()?.0.db_path().to_owned();
    for marker in ["99", "3future", "0", "-1", "", "4294967296"] {
        Connection::open(&db)
            .map_err(err)?
            .execute(
                "UPDATE cg_meta SET value=? WHERE key='schema_version'",
                [marker],
            )
            .map_err(err)?;
        let before = snapshot(&db)?;
        if marker == "99" {
            assert_eq!(w.read()?.status()?.schema_version, 99);
            clean(&db)?;
            assert_eq!(snapshot(&db)?, before);
        }
        assert!(matches!(w.sync(), Err(T3Error::Sqlite(_))), "{marker:?}");
        clean(&db)?;
        assert_eq!(snapshot(&db)?, before);
        let stored: String = Connection::open(&db)
            .map_err(err)?
            .query_row(
                "SELECT value FROM cg_meta WHERE key='schema_version'",
                [],
                |r| r.get(0),
            )
            .map_err(err)?;
        assert_eq!(stored, marker);
    }
    Ok(())
}

#[test]
fn adv_v1_downgraded_db_readonly_ignores_stale_v3_caches() -> T3Result<()> {
    let _load = LOAD.read().map_err(err)?;
    let w = pair()?;
    w.put("retired.rs", "fn retired(){handleUserLogin()}")?;
    let g = w.sync()?.0;
    hubs(&g, "handleUserLogin", "ghost", 3)?;
    let db = g.db_path().to_owned();
    drop(g);
    // A legacy writer removes a caller but leaves v3 caches attached to live IDs.
    let c = Connection::open(&db).map_err(err)?;
    c.execute_batch(
        "DELETE FROM cg_files WHERE rel_path='retired.rs';
         DELETE FROM cg_symbols WHERE rel_path='retired.rs';
         INSERT INTO cg_symbols_fts(cg_symbols_fts) VALUES('rebuild');
         DELETE FROM cg_edges WHERE src_rel_path='retired.rs';
         UPDATE cg_meta SET value='1' WHERE key='schema_version';
         UPDATE cg_meta SET value='{\"retired.rs\":42}' WHERE key='base_file_counts';
         UPDATE cg_meta SET value='999' WHERE key='base_edge_count';
         UPDATE cg_pagerank SET fan_in=999;
         INSERT INTO cg_symbols_fts_tokens(cg_symbols_fts_tokens) VALUES('delete-all');
         INSERT INTO cg_symbols_fts_tokens(rowid,name_tokens,path_tokens) SELECT rowid,'ghost phrase','' FROM cg_symbols;",
    )
    .map_err(err)?;
    let actual: (u32, u32, u32) = c
        .query_row(
            "SELECT (SELECT count(*) FROM cg_files WHERE deleted=0),
                    (SELECT count(*) FROM cg_symbols), (SELECT count(*) FROM cg_edges)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map_err(err)?;
    assert_eq!(actual, (2, 2, 1));
    drop(c);
    let before = snapshot(&db)?;
    let ro = w.read()?;
    let status = ro.status()?;
    let s = ro.project_skeleton(12, 6)?;
    assert_eq!(status.schema_version, 1);
    assert_eq!(
        (status.file_count, status.symbol_count, status.edge_count),
        actual
    );
    assert_eq!((s.total_files, s.total_symbols, s.total_edges), actual);
    assert_eq!(s.hub_symbols, ["handleUserLogin (core.rs:1, 1 refs)"]);
    assert!(ro.search("ghost phrase", None, None, 10)?.is_empty());
    absent(&ro, "retired")?;
    drop(ro);
    clean(&db)?;
    assert_eq!(snapshot(&db)?, before);
    Ok(())
}

#[test]
fn adv_dormant_worktree_readonly_after_base_upgrade_keeps_hubs_and_search() -> T3Result<()> {
    let _load = LOAD.read().map_err(err)?;
    let w = pair()?;
    w.init()?;
    let db = w.sync()?.0.db_path().to_owned();
    let wt = branch(&w, "dormant")?;
    fs::write(
        wt.join("overlay.rs"),
        "fn overlayHot(data: OverlayPayload){} fn overlayEntry(){overlayHot(data)}",
    )?;
    let id = VerifiedProjectIdentity::bind(&wt)?;
    let overlay = w.at(&wt)?.0;
    linked(&overlay, "overlayEntry", "overlayHot")?;
    hubs(&overlay, "overlayHot", "ghost", 3)?;
    drop(overlay);
    Connection::open(&db)
        .map_err(err)?
        .execute_batch("UPDATE cg_meta SET value='1' WHERE key='schema_version'")
        .map_err(err)?;
    let base = w.sync()?.0;
    hubs(&base, "handleUserLogin", "overlayHot", 2)?;
    assert_eq!(
        scalar(
            &base,
            "SELECT count(*) FROM cg_pagerank WHERE worktree_id<>''"
        )?,
        0
    );
    drop(base);
    let before = snapshot(&db)?;
    let ro = read(&w.hub, &id)?;
    let s = ro.project_skeleton(12, 6)?;
    for name in ["overlayHot", "handleUserLogin"] {
        assert!(s.hub_symbols.iter().any(|h| h.contains(name)), "{s:?}");
    }
    hit(&ro, "overlayHot")?;
    // Only the legacy FTS signature contains this type, not the symbol name.
    token(&ro, "OverlayPayload", "overlayHot")?;
    drop(ro);
    clean(&db)?;
    assert_eq!(snapshot(&db)?, before);
    Ok(())
}

#[cfg(all(feature = "lang-systems", not(feature = "lang-apple")))]
#[test]
fn adv_systems_headers_keep_c_and_cpp_with_objc_guards() -> T3Result<()> {
    use t3_rustgraph::{Language, extract::extract_file};
    for (declaration, name) in [
        ("int render_frame(void);", "render_frame"),
        ("class Engine {};", "Engine"),
    ] {
        let source = format!("#ifdef __OBJC__\n@class NSWindow;\n#endif\n{declaration}\n");
        let result = extract_file("", "render.h", Language::C, &source)?;
        assert!(
            result.symbols.iter().any(|s| s.name == name),
            "{name}: {result:?}"
        );
    }
    Ok(())
}

#[cfg(all(feature = "lang-systems", not(feature = "lang-apple")))]
#[test]
fn adv_systems_reextracts_headers_indexed_without_objc_parser() -> T3Result<()> {
    let _load = LOAD.read().map_err(err)?;
    let w = Repo::new()?;
    w.put(
        "render.h",
        "#ifdef __OBJC__\n@class NSWindow;\n#endif\nint render_frame(void);\n",
    )?;
    let db = w.sync()?.0.db_path().to_owned();
    let previous = if cfg!(feature = "lang-jvm") {
        "6:systems+jvm"
    } else {
        "6:systems"
    };
    // The old systems-only build persisted the file hash with an empty extraction.
    let c = Connection::open(&db).map_err(err)?;
    c.execute_batch(
        "DELETE FROM cg_symbols; INSERT INTO cg_symbols_fts(cg_symbols_fts) VALUES('rebuild'); INSERT INTO cg_symbols_fts_tokens(cg_symbols_fts_tokens) VALUES('delete-all');
         DELETE FROM cg_pagerank; DELETE FROM cg_edges;",
    )
    .map_err(err)?;
    c.execute(
        "UPDATE cg_meta SET value=?1 WHERE key='extractor_version'",
        [previous],
    )
    .map_err(err)?;
    drop(c);
    let (g, report) = w.sync()?;
    assert_eq!(report.indexed_files, 1);
    hit(&g, "render_frame")?;
    assert_eq!(w.sync()?.1.indexed_files, 0);
    Ok(())
}

#[test]
fn adv_optional_grammar_dispatch_matches_features() -> T3Result<()> {
    use t3_rustgraph::{Language, extract::extract_file};
    let systems = cfg!(feature = "lang-systems");
    let apple = cfg!(feature = "lang-apple");
    let jvm = cfg!(feature = "lang-jvm");
    for (ext, source, enabled) in [
        ("sh", "run() { echo OK; }", systems),
        ("ps1", "function run { Write-Host OK }", systems),
        ("zig", "fn run() void {}", systems),
        ("c", "int run(void) { return 1; }", systems),
        ("cpp", "class run {};", systems),
        ("h", "int run(void);", systems),
        ("h", "class run {};", systems),
        ("h", "@interface run\n@end", apple),
        ("m", "@interface run\n@end", apple),
        ("swift", "func run() {}", apple),
        ("java", "class run {}", jvm),
        ("kt", "fun run() {}", jvm),
    ] {
        let lang = Language::from_extension(ext).ok_or_else(|| err(ext))?;
        let file = extract_file("", &format!("sample.{ext}"), lang, source)?;
        assert_eq!(
            file.symbols.iter().any(|s| s.name == "run"),
            enabled,
            "{ext}: {source}"
        );
    }
    Ok(())
}

#[test]
fn adv_readonly_ignores_caches_without_current_schema_or_scope_markers() -> T3Result<()> {
    let _load = LOAD.read().map_err(err)?;
    let w = pair()?;
    let db = w.sync()?.0.db_path().to_owned();
    let c = Connection::open(&db).map_err(err)?;
    c.execute_batch(
        "UPDATE cg_meta SET value='999' WHERE key='base_edge_count';
         UPDATE cg_pagerank SET fan_in=0;
         INSERT INTO cg_symbols_fts_tokens(cg_symbols_fts_tokens) VALUES('delete-all');
         INSERT INTO cg_symbols_fts_tokens(rowid,name_tokens,path_tokens) SELECT rowid,'ghost phrase','' FROM cg_symbols;",
    )
    .map_err(err)?;
    for change in [
        "UPDATE cg_meta SET value='2' WHERE key='schema_version'",
        "UPDATE cg_meta SET value='99' WHERE key='schema_version'",
        "UPDATE cg_meta SET value='3future' WHERE key='schema_version'",
        "UPDATE cg_meta SET value=CAST(X'33FF' AS TEXT) WHERE key='schema_version'",
        "DELETE FROM cg_meta WHERE key='schema_version'",
        "INSERT INTO cg_meta VALUES ('schema_version','3');
         DELETE FROM cg_meta WHERE key IN ('extractor_version','pagerank_version')",
        "DROP TABLE cg_meta",
    ] {
        c.execute_batch(change).map_err(err)?;
        let before = snapshot(&db)?;
        let ro = w.read()?;
        hubs(&ro, "handleUserLogin", "ghost", 2)?;
        assert_eq!(ro.project_skeleton(12, 6)?.total_edges, 1, "{change}");
        assert!(
            ro.search("ghost phrase", None, None, 10)?.is_empty(),
            "{change}"
        );
        assert_eq!(ro.status()?.edge_count, 1, "{change}");
        drop(ro);
        clean(&db)?;
        assert_eq!(snapshot(&db)?, before);
    }
    Ok(())
}

#[test]
fn adv_readonly_worktree_checks_both_extractor_markers() -> T3Result<()> {
    let _load = LOAD.read().map_err(err)?;
    let w = pair()?;
    w.init()?;
    let db = w.sync()?.0.db_path().to_owned();
    let wt = branch(&w, "uninitialized")?;
    let id = VerifiedProjectIdentity::bind(&wt)?;
    hubs(&read(&w.hub, &id)?, "handleUserLogin", "ghost", 2)?;
    fs::write(wt.join("local.rs"), "fn overlayOnly(){}")?;
    w.at(&wt)?;
    let c = Connection::open(&db).map_err(err)?;
    c.execute_batch("INSERT INTO cg_symbols_fts_tokens(cg_symbols_fts_tokens) VALUES('delete-all');
         INSERT INTO cg_symbols_fts_tokens(rowid,name_tokens,path_tokens) SELECT rowid,'ghost phrase','' FROM cg_symbols")
        .map_err(err)?;
    let overlay_key: String = c
        .query_row(
            "SELECT 'extractor_version:'||slot FROM cg_worktrees WHERE worktree_id=?1",
            [&id.worktree().worktree_id],
            |r| r.get(0),
        )
        .map_err(err)?;
    for key in [overlay_key.as_str(), "extractor_version"] {
        let value: String = c
            .query_row(
                "DELETE FROM cg_meta WHERE key=?1 RETURNING value",
                [key],
                |r| r.get(0),
            )
            .map_err(err)?;
        let ro = read(&w.hub, &id)?;
        assert!(
            ro.search("ghost phrase", None, None, 10)?.is_empty(),
            "{key}"
        );
        hit(&ro, "overlayOnly")?;
        c.execute("INSERT INTO cg_meta VALUES (?1, ?2)", [key, &value])
            .map_err(err)?;
    }
    Ok(())
}

#[test]
fn adv_mixed_v1_writer_downgrade_triggers_full_v3_self_heal() -> T3Result<()> {
    let _load = LOAD.read().map_err(err)?;
    let w = pair()?;
    let db = w.sync()?.0.db_path().to_owned();
    // Exercise both the legacy rank marker and the current, apparently fresh one.
    for rank_marker in ["1", "2"] {
        let c = Connection::open(&db).map_err(err)?;
        c.execute_batch(
            "UPDATE cg_meta SET value='1' WHERE key='schema_version';
            INSERT OR REPLACE INTO cg_meta VALUES
            ('extractor_version','6'),('edge_resolver_version','6'),
            ('extractor_version:dormant','6'),('edge_resolver_version:dormant','6'),
            ('pagerank_version:dormant','1');
            UPDATE cg_symbols SET name='corrupt' WHERE name='handleUserLogin';
            UPDATE cg_edges SET dst_symbol_id=NULL, dst_name='corrupt';
            INSERT INTO cg_symbols_fts_tokens(cg_symbols_fts_tokens) VALUES('delete-all');
         INSERT INTO cg_symbols_fts_tokens(rowid,name_tokens,path_tokens) SELECT rowid,'corrupt','' FROM cg_symbols;
            UPDATE cg_pagerank SET rank=0,fan_in=999;",
        )
        .map_err(err)?;
        c.execute(
            "INSERT OR REPLACE INTO cg_meta VALUES ('pagerank_version',?)",
            [rank_marker],
        )
        .map_err(err)?;
        drop(c);
        let g = w.sync()?.0;
        assert_eq!(g.status()?.schema_version, 3);
        token(&g, "user login", "handleUserLogin")?;
        linked(&g, "entry", "handleUserLogin")?;
        assert_eq!(
            scalar(
                &g,
                "SELECT count(*) FROM cg_pagerank p JOIN cg_symbols s ON p.symbol_id=s.id WHERE s.name='handleUserLogin' AND p.rank>0 AND p.fan_in=1"
            )?,
            1
        );
        assert_eq!(
            scalar(
                &g,
                "SELECT count(*) FROM cg_meta WHERE key GLOB '*:dormant'"
            )?,
            0
        );
    }
    Ok(())
}

#[cfg(not(any(feature = "lang-systems", feature = "lang-apple", feature = "lang-jvm")))]
#[test]
fn adv_disabled_grammars_keep_line_counts_only() -> T3Result<()> {
    use t3_rustgraph::{Language, extract::extract_file};
    for (lang, source) in [
        (Language::Shell, "run() { call; }"),
        (Language::C, "void run() { call(); }"),
        (Language::Cpp, "class Run {};"),
        (Language::PowerShell, "function Run { Call }"),
        (Language::Zig, "fn run() void { call(); }"),
        (Language::Swift, "func run() { call() }"),
        (Language::ObjC, "@interface Run\n@end"),
        (Language::Java, "class Run {}"),
        (Language::Kotlin, "fun run() { call() }"),
    ] {
        let result = extract_file("", "sample", lang, source)?;
        assert_eq!(result.line_count as usize, source.lines().count());
        assert!(
            result.symbols.is_empty() && result.edges.is_empty(),
            "{lang:?}"
        );
    }
    Ok(())
}

#[test]
fn adv_v1_reused_rowid_and_orphaned_tokens() -> T3Result<()> {
    let _load = LOAD.read().map_err(err)?;
    let w = pair()?;
    w.put("zz.rs", "pub fn ghostTail() {}")?;
    let db = w.sync()?.0.db_path().to_owned();
    fs::remove_file(w.root.join("zz.rs"))?;
    // A v1 writer replaces the first symbol and removes the tail without
    // maintaining v3 tokens, rank, or materialized counts.
    Connection::open(&db)
        .map_err(err)?
        .execute_batch(
            "DROP TABLE cg_symbols_fts_tokens;
         CREATE VIRTUAL TABLE cg_symbols_fts_tokens USING fts5(symbol_id UNINDEXED,worktree_id UNINDEXED,name_tokens,path_tokens);
         INSERT INTO cg_symbols_fts_tokens(rowid,symbol_id,worktree_id,name_tokens,path_tokens)
         SELECT rowid,id,worktree_id,name,rel_path FROM cg_symbols;
         CREATE TEMP TABLE replacement AS SELECT * FROM cg_symbols WHERE rowid=1;
         UPDATE replacement SET id='replacement',name='oldWriter';
         DELETE FROM cg_symbols;
         INSERT INTO cg_symbols SELECT * FROM replacement;
         INSERT INTO cg_symbols_fts(cg_symbols_fts) VALUES('rebuild');
         DELETE FROM cg_edges;
         DELETE FROM cg_files WHERE rel_path='zz.rs';
         UPDATE cg_meta SET value='1' WHERE key='schema_version';",
        )
        .map_err(err)?;
    let ro = w.read()?;
    assert_eq!(
        scalar(
            &ro,
            "SELECT count(*) FROM cg_symbols s JOIN cg_symbols_fts_tokens t ON t.rowid=s.rowid WHERE s.rowid=1 AND s.id<>t.symbol_id"
        )?,
        1
    );
    drop(ro);
    let g = w.sync()?.0;
    token(&g, "user login", "handleUserLogin")?;
    linked(&g, "entry", "handleUserLogin")?;
    absent(&g, "ghostTail")?;
    absent(&g, "oldWriter")?;
    assert_eq!(
        scalar(
            &g,
            "SELECT count(*) FROM cg_symbols_fts_tokens t LEFT JOIN cg_symbols s ON s.rowid=t.rowid WHERE s.id IS NULL
             OR (s.name='entry' AND t.rowid NOT IN (SELECT rowid FROM cg_symbols_fts_tokens WHERE cg_symbols_fts_tokens MATCH 'entry'))
             OR (s.name='handleUserLogin' AND t.rowid NOT IN (SELECT rowid FROM cg_symbols_fts_tokens WHERE cg_symbols_fts_tokens MATCH 'handle AND user AND login'))
             OR t.rowid IN (SELECT rowid FROM cg_symbols_fts_tokens WHERE cg_symbols_fts_tokens MATCH 'ghost OR ghostTail OR oldWriter')"
        )?,
        0
    );
    assert_eq!(scalar(&g, "SELECT count(*) FROM cg_pagerank")?, 2);
    assert_eq!(
        scalar(
            &g,
            "SELECT count(*) FROM cg_pagerank p JOIN cg_symbols s ON p.symbol_id=s.id WHERE s.name='handleUserLogin' AND p.rank>0 AND p.fan_in=1"
        )?,
        1
    );
    assert_eq!(
        scalar(
            &g,
            "SELECT count(*) FROM cg_meta,json_each(cg_meta.value) WHERE cg_meta.key='base_file_counts' AND json_each.key='zz.rs'"
        )?,
        0
    );
    assert_eq!(
        scalar(
            &g,
            "SELECT CAST(value AS INTEGER) FROM cg_meta WHERE key='base_edge_count'"
        )?,
        scalar(&g, "SELECT count(*) FROM cg_edges")?
    );
    Ok(())
}

#[cfg(all(feature = "lang-systems", feature = "lang-apple", feature = "lang-jvm"))]
#[test]
fn adv_core_to_full_reextracts_unchanged_c() -> T3Result<()> {
    let _load = LOAD.read().map_err(err)?;
    let w = Repo::new()?;
    w.put("lib.c", "int compute(void){return 1;}")?;
    w.put("main.c", "int run(void){return compute();}")?;
    let db = w.sync()?.0.db_path().to_owned();
    Connection::open(&db)
        .map_err(err)?
        .execute_batch(
            "DELETE FROM cg_symbols; INSERT INTO cg_symbols_fts(cg_symbols_fts) VALUES('rebuild'); INSERT INTO cg_symbols_fts_tokens(cg_symbols_fts_tokens) VALUES('delete-all');
         DELETE FROM cg_edges; DELETE FROM cg_pagerank;
         UPDATE cg_meta SET value='6:core' WHERE key='extractor_version';",
        )
        .map_err(err)?;
    let (g, report) = w.sync()?;
    assert_eq!(report.indexed_files, 2);
    linked(&g, "run", "compute")?;
    assert_eq!(
        scalar(
            &g,
            "SELECT count(*) FROM cg_meta WHERE key='extractor_version' AND value='15'"
        )?,
        1
    );
    Ok(())
}

#[cfg(not(any(feature = "lang-systems", feature = "lang-apple", feature = "lang-jvm")))]
#[test]
fn adv_core_empty_c_index_has_distinct_marker() -> T3Result<()> {
    let _load = LOAD.read().map_err(err)?;
    let w = Repo::new()?;
    w.put("lib.c", "int compute(void){return 1;}")?;
    let g = w.sync()?.0;
    absent(&g, "compute")?;
    assert_eq!(
        scalar(
            &g,
            "SELECT count(*) FROM cg_files WHERE rel_path='lib.c' AND content_sha<>''"
        )?,
        1
    );
    assert_eq!(
        scalar(
            &g,
            "SELECT count(*) FROM cg_meta WHERE key='extractor_version' AND value='15:core'"
        )?,
        1
    );
    Ok(())
}
