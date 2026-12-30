use rusqlite::Connection;
use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};
use t3_core::VerifiedProjectIdentity as Identity;
use t3_rustgraph::{CodeGraph, resident::ResidentGraphPool};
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
            "r12-slim-{}-{}",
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
fn fingerprint(g: &CodeGraph) -> Result<(u64, std::time::SystemTime, String)> {
    let path = g.db_path();
    for suffix in ["-journal", "-wal", "-shm"] {
        assert!(!PathBuf::from(format!("{}{suffix}", path.display())).exists());
    }
    let m = fs::metadata(path)?;
    Ok((
        m.len(),
        m.modified()?,
        t3_core::sha256_hex(&fs::read(path)?),
    ))
}
fn parity(g: &CodeGraph, queries: &[&str]) -> Result {
    let s = g
        .build_resident_snapshot(&Default::default())?
        .ok_or("snapshot")?;
    assert_eq!(s.status(), g.status()?);
    assert_eq!(s.project_skeleton(8, 8), g.project_skeleton(8, 8)?);
    for q in queries {
        assert_eq!(
            s.search(q, None, None, 20),
            g.search(q, None, None, 20)?,
            "{q}"
        );
    }
    Ok(())
}
fn integrity(c: &Connection) -> Result {
    c.execute_batch(
        "INSERT INTO cg_symbols_fts(cg_symbols_fts,rank) VALUES('integrity-check',1);
 INSERT INTO cg_symbols_fts_tokens(cg_symbols_fts_tokens) VALUES('integrity-check');",
    )?;
    assert_eq!(c.query_row("SELECT count(*) FROM sqlite_master WHERE name IN ('cg_symbols_fts_content','cg_symbols_fts_tokens_content','idx_cg_decl_facts_wt_file','idx_cg_contract_sites_wt_file')",[],|r|r.get::<_,i64>(0))?,0);
    Ok(())
}
#[test]
fn lifecycle() -> Result {
    let f = Fixture::new()?;
    let id = f.linked()?;
    let g = f.sync()?;
    let c = Connection::open(g.db_path())?;
    integrity(&c)?;
    for table in ["cg_decl_facts", "cg_contract_sites"] {
        let plan: String = c.query_row(
            &format!(
                "EXPLAIN QUERY PLAN SELECT * FROM {table} WHERE worktree_id='' AND rel_path='a.rs'"
            ),
            [],
            |r| r.get(3),
        )?;
        assert!(
            if table == "cg_decl_facts" {
                plan.contains("USING PRIMARY KEY (worktree_id=? AND rel_path=?)")
            } else {
                plan.contains(&format!("sqlite_autoindex_{table}_1"))
            },
            "{plan}"
        );
    }
    let fast = include_str!("../src/query.rs")
        .split('"')
        .find(|sql| sql.starts_with("SELECT s.id FROM cg_symbols_fts_tokens"))
        .ok_or("token fast path")?;
    let plan = c
        .prepare(&format!("EXPLAIN QUERY PLAN {fast}"))?
        .query_map(
            rusqlite::params!["user", "", 20, None::<String>, None::<String>, 0],
            |r| r.get::<_, String>(3),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .join(" ");
    assert!(
        plan.contains("VIRTUAL TABLE INDEX")
            && plan.contains("SEARCH s USING INTEGER PRIMARY KEY (rowid=?)"),
        "{plan}"
    );
    let path = f.root.join("more.rs");
    for source in [
        "fn twice(){} fn twice(){}\nfn handleUserLogin(){}",
        "fn snake_case_name(){}",
    ] {
        fs::write(&path, source)?;
        parity(
            &f.sync()?,
            &["twice", "handleUser", "user login", "snake case"],
        )?;
        integrity(&c)?;
    }
    let renamed = f.root.join("renamed.rs");
    fs::rename(path, &renamed)?;
    parity(&f.sync()?, &["snake_case_name"])?;
    fs::remove_file(renamed)?;
    assert!(f.sync()?.search("snake case", None, None, 20)?.is_empty());
    integrity(&c)?;
    fs::write(f.wt.join("a.rs"), "fn overlayOnly(){}")?;
    let overlay = CodeGraph::open_or_sync(&f.hub, &id)?.0;
    assert_eq!(overlay.status()?.worktree_id, id.worktree().worktree_id);
    assert_eq!(
        overlay.resident_key().worktree_id,
        id.worktree().worktree_id
    );
    assert_eq!(slot(&c, &id)?, "w1");
    parity(&f.ro(&id)?, &["overlayOnly", "needle"])?;
    assert!(overlay.search("needle", None, None, 20)?.is_empty());
    Ok(())
}
fn slot(c: &Connection, id: &Identity) -> Result<String> {
    Ok(c.query_row(
        "SELECT slot FROM cg_worktrees WHERE worktree_id=?1",
        [&id.worktree().worktree_id],
        |r| r.get(0),
    )?)
}
fn scopes(c: &Connection) -> Result<Vec<String>> {
    Ok(c.prepare("SELECT name FROM sqlite_master WHERE type='table' AND name LIKE 'cg_%' AND name NOT LIKE '%fts%' AND name!='cg_worktrees' AND sql LIKE '%worktree_id%'")?.query_map([],|r|r.get(0))?.collect::<rusqlite::Result<_>>()?)
}
fn gone(c: &Connection, id: &str) -> Result {
    for table in scopes(c)? {
        assert_eq!(
            c.query_row(
                &format!("SELECT count(*) FROM {table} WHERE worktree_id=?1"),
                [id],
                |r| r.get::<_, i64>(0)
            )?,
            0,
            "{table}"
        );
    }
    assert_eq!(c.query_row("SELECT (SELECT count(*) FROM cg_meta WHERE substr(key,instr(key,':')+1)=?1)+(SELECT count(*) FROM cg_worktrees WHERE slot=?1)",[id],|r|r.get::<_,i64>(0))?,0);
    integrity(c)
}
#[test]
fn isolation_and_gc() -> Result {
    let f = Fixture::new()?;
    let a = f.linked()?;
    let other = f.wt.with_file_name("other");
    assert!(
        Command::new("git")
            .current_dir(&f.root)
            .args(["worktree", "add", "--detach", "-q"])
            .arg(&other)
            .status()?
            .success()
    );
    let b = Identity::bind(&other)?;
    fs::write(f.wt.join("a.rs"), "fn alphaLocal(){}")?;
    fs::remove_file(f.wt.join("entry.rs"))?;
    fs::write(other.join("a.rs"), "fn betaLocal(){}")?;
    let mut base = f.sync()?;
    let c = Connection::open(base.db_path())?;
    let sync = |id| CodeGraph::open_or_sync(&f.hub, id);
    sync(&a)?;
    sync(&b)?;
    assert_eq!(slot(&c, &a)?, "w1");
    assert_eq!(slot(&c, &b)?, "w2");
    for (id, yes, no) in [
        (&a, "alphaLocal", "betaLocal"),
        (&b, "betaLocal", "alphaLocal"),
    ] {
        let g = f.ro(id)?;
        parity(&g, &[yes, no, "entry"])?;
        assert!(!g.search(yes, None, None, 10)?.is_empty());
        assert!(g.search(no, None, None, 10)?.is_empty());
        assert_eq!(
            g.search("entry", None, None, 10)?.is_empty(),
            yes == "alphaLocal"
        );
    }
    assert_eq!(
        base.prune_worktrees(&[a.worktree().worktree_id.clone()].into())?,
        1
    );
    gone(&c, "w2")?;
    sync(&b)?;
    assert_eq!(slot(&c, &b)?, "w3");
    assert_eq!(base.prune_worktrees(&["w3".into()].into())?, 1);
    gone(&c, "w1")?;
    assert_eq!(slot(&c, &b)?, "w3");
    assert!(
        Command::new("git")
            .current_dir(&f.root)
            .args(["worktree", "remove", "--force"])
            .arg(&other)
            .status()?
            .success()
    );
    f.sync()?;
    gone(&c, "w3")?;
    c.execute_batch(
        "INSERT INTO cg_meta VALUES('wt_git_head:w15','orphan'),('wt_git_head:dormant','custom')",
    )?;
    sync(&a)?;
    assert_eq!(slot(&c, &a)?, "w16");
    gone(&c, "w15")?;
    assert_eq!(
        c.query_row(
            "SELECT value FROM cg_meta WHERE key='wt_git_head:dormant'",
            [],
            |r| r.get::<_, String>(0)
        )?,
        "custom"
    );
    Ok(())
}

fn legacy(c: &Connection, raw: &str) -> Result {
    c.execute_batch(
        "DROP TABLE cg_symbols_fts; DROP TABLE cg_symbols_fts_tokens;
 DROP TABLE cg_worktrees; DELETE FROM cg_meta WHERE key='worktree_slot_seq';
 CREATE INDEX idx_cg_decl_facts_wt_file ON cg_decl_facts(worktree_id,rel_path);
 CREATE INDEX idx_cg_contract_sites_wt_file ON cg_contract_sites(worktree_id,rel_path);",
    )?;
    for table in scopes(c)? {
        c.execute(
            &format!("UPDATE {table} SET worktree_id=?1 WHERE worktree_id='w1'"),
            [raw],
        )?;
    }
    c.execute(
        "UPDATE cg_meta SET key=replace(key,':w1',':'||?1) WHERE key LIKE '%:w1'",
        [raw],
    )?;
    // Reproduce the old writer's hash inputs for the sole overlay declaration.
    let (old, path, qname, kind, line): (String, String, String, String, u32) = c.query_row(
        "SELECT id,rel_path,qualified_name,kind,line_start FROM cg_symbols WHERE worktree_id=?1",
        [raw],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
    )?;
    let input = format!("{raw}\0{path}\0{qname}\0{kind}");
    let id = &t3_core::sha256_hex(format!("{input}\0{line}").as_bytes())[..20];
    c.execute(
        "UPDATE cg_symbol_keys SET stable_key=?1 WHERE symbol_id=?2",
        [&t3_core::sha256_hex(input.as_bytes())[..20], &old],
    )?;
    for (table, key) in [
        ("cg_symbols", "id"),
        ("cg_symbol_keys", "symbol_id"),
        ("cg_pagerank", "symbol_id"),
        ("cg_type_facts", "symbol_id"),
        ("cg_edges", "src_symbol_id"),
        ("cg_edges", "dst_symbol_id"),
        ("cg_contract_sites", "owner_symbol_id"),
    ] {
        c.execute(
            &format!("UPDATE {table} SET {key}=?1 WHERE {key}=?2"),
            [id, &old],
        )?;
    }
    c.execute_batch("CREATE VIRTUAL TABLE cg_symbols_fts USING fts5(symbol_id UNINDEXED,worktree_id UNINDEXED,name,qualified_name,rel_path,signature,tokenize=\"unicode61 tokenchars '_-'\");
 INSERT INTO cg_symbols_fts SELECT id,worktree_id,name,qualified_name,rel_path,signature FROM cg_symbols;
 CREATE VIRTUAL TABLE cg_symbols_fts_tokens USING fts5(symbol_id UNINDEXED,worktree_id UNINDEXED,name_tokens,path_tokens,tokenize='unicode61');
 INSERT INTO cg_symbols_fts_tokens(rowid,symbol_id,worktree_id,name_tokens,path_tokens)
 SELECT rowid,id,worktree_id,CASE name WHEN 'handleUserLogin' THEN 'handle user login handle user login' WHEN 'localAccountLedger' THEN 'local account ledger local account ledger' ELSE name||' '||qualified_name END,rel_path FROM cg_symbols;
 PRAGMA auto_vacuum=NONE; VACUUM;")?;
    Ok(())
}

#[test]
fn v3_readonly_and_upgrade() -> Result {
    use std::fmt::Write;
    let f = Fixture::new()?;
    fs::write(f.root.join("login.rs"), "pub fn handleUserLogin(){}")?;
    let mut code = String::new();
    for i in 0..1800 {
        writeln!(
            code,
            "pub fn indexed_storage_fixture_with_repeated_long_signature_{i}(){{}}"
        )?;
    }
    fs::write(f.root.join("bulk.rs"), code)?;
    let linked = f.linked()?;
    let base = Identity::bind(&f.root)?;
    let raw = &linked.worktree().worktree_id;
    assert_eq!(raw.len(), 65);
    fs::write(
        f.wt.join("local.rs"),
        "pub fn localAccountLedger(){needle();}",
    )?;
    let g = CodeGraph::open_or_sync(&f.hub, &linked)?.0;
    let c = Connection::open(g.db_path())?;
    legacy(&c, raw)?;
    let before = fingerprint(&g)?;
    for id in [&base, &linked] {
        let ro = f.ro(id)?;
        assert_eq!(
            ro.status()?.worktree_id,
            if id.worktree().is_linked_worktree {
                raw.as_str()
            } else {
                ""
            }
        );
        assert!(!ro.callers("needle", 1, 10)?.is_empty());
        assert!(!ro.impact("needle", 1)?.affected_files.is_empty());
        assert!(!ro.search("user login", None, None, 20)?.is_empty());
        assert_eq!(
            !ro.search("account ledger", None, None, 20)?.is_empty(),
            id.worktree().is_linked_worktree
        );
        parity(
            &ro,
            &["needle", "handleUser", "user login", "account ledger"],
        )?;
        drop(ro);
        assert_eq!(before, fingerprint(&g)?);
    }
    // Fail after mapping insertion. No mapping or partial deletion may escape.
    c.execute_batch("CREATE TRIGGER abort_overlay BEFORE INSERT ON cg_files WHEN NEW.worktree_id!='' BEGIN SELECT raise(ABORT,'rollback'); END;")?;
    assert!(CodeGraph::open_or_sync(&f.hub, &linked).is_err());
    assert_eq!(
        c.query_row("SELECT count(*) FROM cg_worktrees", [], |r| r
            .get::<_, u32>(0))?,
        0
    );
    assert!(
        !f.ro(&linked)?
            .search("account ledger", None, None, 20)?
            .is_empty()
    );
    c.execute_batch("DROP TRIGGER abort_overlay")?;
    let upgraded = CodeGraph::open_or_sync(&f.hub, &linked)?.0;
    assert_eq!(slot(&c, &linked)?, "w1");
    gone(&c, raw)?;
    assert_eq!(
        c.query_row("PRAGMA auto_vacuum", [], |r| r.get::<_, i64>(0))?,
        2
    );
    assert_eq!(
        c.query_row("PRAGMA journal_mode", [], |r| r.get::<_, String>(0))?,
        "delete"
    );
    parity(
        &upgraded,
        &["needle", "handleUser", "user login", "account ledger"],
    )?;
    assert!(!upgraded.search("user login", None, None, 20)?.is_empty());
    let after = fingerprint(&upgraded)?;
    eprintln!("v3 bytes {} -> {}", before.0, after.0);
    assert!(after.0 * 100 < before.0 * 95);
    let (again, report) = CodeGraph::open_or_sync(&f.hub, &linked)?;
    assert_eq!(report.indexed_files, 0);
    assert_eq!(after, fingerprint(&again)?);
    Ok(())
}

#[test]
fn live_slot() -> Result {
    let f = Fixture::new()?;
    let id = f.linked()?;
    let mut base = f.sync()?;
    let ro = f.ro(&id)?;
    let pool = ResidentGraphPool::default();
    pool.load_or_refresh(&ro)?.ok_or("initial snapshot")?;
    fs::remove_file(f.wt.join("entry.rs"))?;
    fs::write(f.wt.join("caller.rs"), "pub fn localCaller(){needle();}")?;
    for (expected, name) in [("w1", "firstOverlay"), ("w2", "secondOverlay")] {
        fs::write(
            f.wt.join("a.rs"),
            format!("pub fn needle(){{}}\npub fn {name}(){{}}"),
        )?;
        CodeGraph::open_or_sync(&f.hub, &id)?;
        assert_eq!(slot(&Connection::open(base.db_path())?, &id)?, expected);
        let before = fingerprint(&ro)?;
        let snap = pool.load_or_refresh(&ro)?.ok_or("snapshot")?;
        assert!(!ro.search(name, None, None, 10)?.is_empty(), "{name}");
        assert!(ro.search("entry", None, None, 10)?.is_empty());
        assert_eq!(ro.callers("needle", 1, 10)?[0].src_name, "localCaller");
        assert_eq!(ro.status()?.worktree_id, id.worktree().worktree_id);
        assert!(!ro.status()?.stale);
        assert_eq!(snap.status(), ro.status()?);
        assert_eq!(
            snap.search(name, None, None, 10),
            ro.search(name, None, None, 10)?
        );
        assert!(snap.search("entry", None, None, 10).is_empty());
        assert_eq!(before, fingerprint(&ro)?);
        if expected == "w1" {
            assert_eq!(base.prune_worktrees(&Default::default())?, 1);
        }
    }
    Ok(())
}

fn bulk_fixture() -> Result<(Fixture, Identity)> {
    let f = Fixture::new()?;
    let code = (0..2000)
        .map(|i| format!("pub fn longStorageFixtureExample{i}(){{}}\n"))
        .collect::<String>();
    fs::write(f.root.join("bulk.rs"), code)?;
    let linked = f.linked()?;
    fs::write(
        f.wt.join("local.rs"),
        "pub fn localAccountLedger(){needle();}",
    )?;
    CodeGraph::open_or_sync(&f.hub, &linked)?;
    Ok((f, linked))
}

#[test]
fn live_layout() -> Result {
    let (f, id) = bulk_fixture()?;
    let base = Identity::bind(&f.root)?;
    legacy(
        &Connection::open(f.sync()?.db_path())?,
        &id.worktree().worktree_id,
    )?;
    let handles = [f.ro(&base)?, f.ro(&id)?];
    let pool = ResidentGraphPool::default();
    for upgraded in [false, true] {
        if upgraded {
            CodeGraph::open_or_sync(&f.hub, &id)?;
        }
        for (i, g) in handles.iter().enumerate() {
            let before = fingerprint(g)?;
            assert!(!g.search("needle", None, None, 10)?.is_empty());
            assert_eq!(
                !g.search("account ledger", None, None, 10)?.is_empty(),
                i == 1
            );
            assert_eq!(g.callers("needle", 1, 10)?.len(), i + 1);
            let snap = pool.load_or_refresh(g)?.ok_or("snapshot")?;
            assert_eq!(snap.status(), g.status()?);
            assert_eq!(snap.project_skeleton(8, 8), g.project_skeleton(8, 8)?);
            assert_eq!(
                snap.search("account ledger", None, None, 10),
                g.search("account ledger", None, None, 10)?
            );
            assert_eq!(before, fingerprint(g)?);
        }
    }
    Ok(())
}

fn vacuum_gap(upgrade: bool, simulate: bool) -> Result {
    let (f, id) = bulk_fixture()?;
    let mut g = f.sync()?;
    let c = Connection::open(g.db_path())?;
    if upgrade {
        legacy(&c, &id.worktree().worktree_id)?;
    } else {
        c.execute_batch("PRAGMA auto_vacuum=NONE; VACUUM;")?;
    }
    let min = || {
        c.query_row("SELECT min(rowid) FROM cg_symbols", [], |r| {
            r.get::<_, i64>(0)
        })
    };
    let first: String = c.query_row(
        "SELECT rel_path FROM cg_symbols ORDER BY rowid LIMIT 1",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(first, "a.rs");
    fs::remove_file(f.root.join(first))?;
    if upgrade {
        c.execute_batch("DELETE FROM cg_symbols_fts WHERE rel_path='a.rs'; DELETE FROM cg_symbols_fts_tokens WHERE rowid IN (SELECT rowid FROM cg_symbols WHERE rel_path='a.rs'); DELETE FROM cg_symbols WHERE rel_path='a.rs';")?;
    } else {
        g = f.sync()?;
        c.execute_batch(
            "INSERT INTO cg_memory_links VALUES('dead','m','s',hex(zeroblob(3000000)),'ref')",
        )?;
    }
    assert!(min()? > 1);
    // Bundled SQLite preserves rowids on indexed tables. Simulate an engine
    // renumbering them after FTS maintenance, immediately before reclamation.
    if simulate {
        if upgrade {
            c.execute_batch("CREATE TABLE padding(data BLOB) STRICT; INSERT INTO padding VALUES(zeroblob(2000000)); DROP TABLE padding;")?;
        }
        let event = if upgrade {
            "AFTER INSERT ON cg_meta WHEN NEW.key='schema_version'"
        } else {
            "AFTER DELETE ON cg_memory_links WHEN OLD.worktree_id='dead'"
        };
        c.execute_batch(&format!("CREATE TRIGGER compact_ids {event} BEGIN UPDATE cg_symbols SET rowid=-rowid; UPDATE cg_symbols SET rowid=-rowid-1; END;"))?;
    }
    if upgrade {
        g = f.sync()?;
    } else {
        g.prune_worktrees(&Default::default())?;
    }
    if simulate {
        c.execute_batch("DROP TRIGGER compact_ids")?;
    }
    assert_eq!(
        Connection::open(g.db_path())?
            .query_row("PRAGMA auto_vacuum", [], |r| r.get::<_, i64>(0))?,
        2
    );
    if simulate {
        assert_eq!(min()?, 1);
    } else {
        assert!(matches!(min()?, 1 | 2));
    }
    integrity(&c)?;
    for i in [0, 1000, 1999] {
        let name = format!("longStorageFixtureExample{i}");
        assert!(
            g.search(&name, None, None, 10)?
                .iter()
                .any(|h| h.name == name)
        );
        let indexed:String=c.query_row("SELECT s.name FROM cg_symbols_fts f JOIN cg_symbols s ON s.rowid=f.rowid WHERE cg_symbols_fts MATCH ?1",[&name],|r|r.get(0))?;
        assert_eq!(indexed, name);
    }
    for q in ["longStorageFi", "storage fixture"] {
        assert!(!g.search(q, None, None, 10)?.is_empty());
    }
    fs::write(f.root.join("bulk.rs"), "fn replacedBulk(){}")?;
    fs::remove_file(f.root.join("entry.rs"))?;
    fs::write(f.root.join("new.rs"), "fn freshAddition(){}")?;
    assert!(
        !f.sync()?
            .search("freshAddition", None, None, 10)?
            .is_empty()
    );
    integrity(&c)
}
#[test]
fn vacuum_upgrade() -> Result {
    vacuum_gap(true, false)?;
    vacuum_gap(true, true)
}
#[test]
fn vacuum_prune() -> Result {
    vacuum_gap(false, false)?;
    vacuum_gap(false, true)
}
