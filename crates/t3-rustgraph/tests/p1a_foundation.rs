use rusqlite::Connection;
use std::sync::Arc;
use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
    time::Instant,
};
use t3_core::VerifiedProjectIdentity as Identity;
use t3_rustgraph::CodeGraph;
use t3_rustgraph::context::*;
use t3_rustgraph::resident::{GraphSnapshot, MemoryBudget};
use t3_rustgraph::types::*;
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
            "p1a-{}-{}",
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

fn snapshot(g: &CodeGraph) -> Result<Arc<GraphSnapshot>> {
    Ok(g.build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("unexpected fallback")?)
}
#[test]
fn facts_exist() -> Result {
    let f = Fixture::new()?;
    let g = f.sync()?;
    let db = Connection::open_with_flags(g.db_path(), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM cg_decl_facts WHERE body_fp IS NOT NULL",
            [],
            |r| r.get::<_, u32>(0)
        )?,
        2
    );
    Ok(())
}
fn probe(path: &str, name: &str) -> AnchorProbe {
    AnchorProbe {
        rel_path: path.into(),
        symbol: Some(name.into()),
        prev_file_sha: None,
        prev_sig_fp: None,
        prev_body_fp: None,
    }
}
fn checks(g: &CodeGraph, p: &[AnchorProbe]) -> Result<Vec<AnchorCheckResult>> {
    let s = snapshot(g)?;
    let a = verify_anchors(ContextView::Store(g), p)?;
    assert_eq!(a, verify_anchors(ContextView::Resident(&s), p)?);
    Ok(a)
}
#[test]
fn drift() -> Result {
    use AnchorDriftState::*;
    let f = Fixture::new()?;
    fs::write(
        f.root.join("a.rs"),
        r#"fn getter()->i32 {
 1 }
 fn text(){print!("a  b")}
 fn arg(x:i32){}
 fn moved(){unique();}
 fn wrap(){common();}
 #[inline] pub fn stable(){ /*hey*/ foo(); }
 trait T { fn empty(&self); }"#,
    )?;
    let mut p: Vec<_> = ["getter", "text", "arg", "moved", "wrap", "stable", "empty"]
        .iter()
        .map(|n| probe("a.rs", n))
        .collect();
    let g = f.sync()?;
    for (i, c) in checks(&g, &p)?.into_iter().enumerate() {
        assert_eq!(c.state, FilePresent);
        assert_eq!(c.current_body_fp.is_some(), i != 6);
        assert_eq!(c.current_sig_fp.as_ref().map(String::len), Some(32));
        p[i].prev_sig_fp = c.current_sig_fp;
        p[i].prev_body_fp = c.current_body_fp;
    }
    drop(g);
    fs::write(
        f.root.join("a.rs"),
        r#"fn getter()->i32 { 2 }
 fn text(){print!("a b")}
 fn arg(x:u64)->bool{true}
 fn other(){common();}
 fn also(){common();}
 #[inline] pub fn stable() {foo ( );}
 trait T { fn empty(&self); }"#,
    )?;
    fs::write(f.root.join("b.rs"), "fn renamed(){unique();}")?;
    let g = f.sync()?;
    let a = checks(&g, &p)?;
    assert_eq!(a[3].current_rel_path.as_deref(), Some("b.rs"));
    assert_eq!(
        a.iter().map(|c| c.state).collect::<Vec<_>>(),
        [
            BodyChanged,
            BodyChanged,
            SignatureChanged,
            RenamedCandidate,
            Ambiguous,
            Unchanged,
            Unchanged
        ]
    );
    let s = snapshot(&g)?;
    let hundred = vec![p[0].clone(); 100];
    let start = Instant::now();
    let rows = verify_anchors(ContextView::Resident(&s), &hundred)?;
    let elapsed = start.elapsed();
    eprintln!("100 anchors {} us", elapsed.as_micros());
    assert_eq!(rows.len(), 100);
    assert!(elapsed.as_millis() < 20);
    Ok(())
}
#[test]
fn overlay_and_legacy() -> Result {
    let f = Fixture::new()?;
    let id = f.linked()?;
    let g = f.sync()?;
    fs::remove_file(f.wt.join("a.rs"))?;
    let p = probe("a.rs", "needle");
    let wt = CodeGraph::open_or_sync(&f.hub, &id)?.0;
    assert_eq!(
        checks(&wt, std::slice::from_ref(&p))?[0].state,
        AnchorDriftState::Deleted
    );
    assert_eq!(
        checks(&g, std::slice::from_ref(&p))?[0].blast_caller_count,
        1
    );
    let db = g.db_path().to_owned();
    drop(wt);
    drop(g);
    Connection::open(db)?
        .execute_batch("DROP TABLE cg_decl_facts; DROP TABLE cg_contract_sites;")?;
    let ro = f.ro(&Identity::bind(&f.root)?)?;
    let before = fingerprint(&ro)?;
    assert_eq!(
        checks(&ro, std::slice::from_ref(&p))?[0].state,
        AnchorDriftState::Unknown
    );
    assert!(contract_peers(ContextView::Store(&ro), "needle")?.is_empty());
    assert_eq!(before, fingerprint(&ro)?);
    drop(ro);
    assert_eq!(
        checks(&f.sync()?, &[p])?[0].state,
        AnchorDriftState::FilePresent
    );
    Ok(())
}
#[test]
fn bridges_and_recall() -> Result {
    let f = Fixture::new()?;
    fs::write(
        f.root.join("server.rs"),
        r#"fn dispatch(x:&str){ match x { "rustgraph:health"=>needle(), _=>() } }
 fn routes(){router.route("/api/users/:id",get(list));}
 fn query(){db.execute("SELECT * FROM Users");}"#,
    )?;
    fs::write(
        f.root.join("client.ts"),
        r#"function client(){ hubRpc("rustgraph:health",{});fetch("/api/users/{id}");db.run("SELECT * FROM USERS"); }
 function logOnly(){console.log("rustgraph:health");}
 function dynamic(){hubRpc(`rustgraph:${x}`);invoke(key);}"#,
    )?;
    fs::write(f.root.join("schema.sql"), "CREATE TABLE Users(id int);")?;
    drop(f.sync()?);
    let g = f.ro(&Identity::bind(&f.root)?)?;
    let before = fingerprint(&g)?;
    let s = snapshot(&g)?;
    let (a, b) = (ContextView::Store(&g), ContextView::Resident(&s));
    for (key, n) in [
        ("rpc:rustgraph:health", 2),
        ("dispatch", 1),
        ("client", 3),
        ("route:GET:/api/users/*", 2),
        ("sql:users", 3),
        ("logOnly", 0),
        ("dynamic", 0),
    ] {
        let hits = contract_peers(a, key)?;
        assert_eq!(hits, contract_peers(b, key)?);
        assert_eq!(hits.len(), n, "{key} {hits:?}");
    }
    assert_eq!(Connection::open_with_flags(g.db_path(),rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?.query_row("SELECT count(*) FROM cg_contract_sites WHERE contract_key='rpc:<dynamic>' AND evidence_kind='dynamic_unknown'",[],|r|r.get::<_,u32>(0))?,2);
    let req = MultiSeedRequest {
        targets: vec!["needle".into()],
        incoming: true,
        max_depth: 2,
        max_nodes: 20,
        include_contract_peers: true,
    };
    let walk = multi_source_bfs(a, &req)?;
    assert_eq!(walk, multi_source_bfs(b, &req)?);
    assert_eq!(walk.contract_peers.len(), 1);
    let prompt = Some("`needle` `dispatch` `needle`");
    let hits = hook_recall_readonly(a, prompt, 5, 5, 8)?;
    assert_eq!(hits, hook_recall_readonly(b, prompt, 5, 5, 8)?);
    for name in ["needle", "dispatch"] {
        assert_eq!(
            hits.hits
                .iter()
                .filter(|h| h.qualified_name == name)
                .count(),
            1
        );
    }
    assert_eq!(before, fingerprint(&g)?);
    Ok(())
}
#[test]
fn masks() -> Result {
    let f = Fixture::new()?;
    let targets: Vec<_> = (0..65).map(|i| format!("seed{i}")).collect();
    let mut code = String::from("fn root(){shared();seed0();}\nfn shared(){");
    for n in &targets {
        code.push_str(&format!("{n}();"));
    }
    code.push_str("}\n");
    for n in &targets {
        code.push_str(&format!("fn {n}(){{}}\n"));
    }
    fs::write(f.root.join("many.rs"), code)?;
    let g = f.sync()?;
    let s = snapshot(&g)?;
    let run = |req: &MultiSeedRequest| -> Result<MultiSeedTraversal> {
        let w = multi_source_bfs(ContextView::Store(&g), req)?;
        assert_eq!(w, multi_source_bfs(ContextView::Resident(&s), req)?);
        Ok(w)
    };
    let mut req = MultiSeedRequest {
        targets,
        incoming: true,
        max_depth: 4,
        max_nodes: 100,
        include_contract_peers: false,
    };
    let w = run(&req)?;
    assert!(w.seeds_truncated);
    assert_eq!(w.seeds.len(), 64);
    let root = w
        .nodes
        .iter()
        .find(|n| n.qualified_name == "root")
        .ok_or("root")?;
    assert_eq!((root.seed_mask, root.min_depth), (u64::MAX, 1));
    assert_eq!(w.evidence_edges.len(), 128);
    req.targets.truncate(8);
    req.max_nodes = 8;
    assert_eq!(run(&req)?.truncated_seed_mask, 255);
    req.targets = vec!["root".into()];
    req.incoming = false;
    req.max_nodes = 100;
    assert_eq!(run(&req)?.nodes.len(), 67);
    Ok(())
}
#[test]
fn wide_file_and_depth_limits() -> Result {
    let f = Fixture::new()?;
    let mut text = String::new();
    for i in 0..300 {
        text.push_str(&format!("fn wide{i}()->u32{{{i}}}\n"));
    }
    fs::write(f.root.join("wide.rs"), text)?;
    let g = f.sync()?;
    let s = snapshot(&g)?;
    let probes: Vec<_> = (0..300)
        .map(|i| probe("wide.rs", &format!("wide{i}")))
        .collect();
    let start = Instant::now();
    let checked = verify_anchors(ContextView::Resident(&s), &probes[..100])?;
    let t = start.elapsed();
    eprintln!("100 distinct anchors {} us", t.as_micros());
    assert!(
        checked
            .iter()
            .all(|r| r.state == AnchorDriftState::FilePresent)
    );
    assert!(t.as_millis() < 20);
    assert_eq!(
        verify_anchors(ContextView::Resident(&s), &probes)?.len(),
        256
    );
    let req = MultiSeedRequest {
        targets: vec!["wide.rs".into()],
        ..Default::default()
    };
    let walk = multi_source_bfs(ContextView::Resident(&s), &req)?;
    assert_eq!(walk.seeds.len(), 64);
    assert!(walk.seeds_truncated);
    assert_eq!(walk, multi_source_bfs(ContextView::Store(&g), &req)?);
    let mut p = AnchorProbe {
        rel_path: "wide.rs".into(),
        ..Default::default()
    };
    let c = checks(&g, std::slice::from_ref(&p))?.remove(0);
    assert_eq!(c.state, AnchorDriftState::FilePresent);
    p.prev_file_sha = c.current_file_sha;
    assert_eq!(
        checks(&g, std::slice::from_ref(&p))?[0].state,
        AnchorDriftState::Unchanged
    );
    p.prev_file_sha = Some("old".into());
    assert_eq!(checks(&g, &[p])?[0].state, AnchorDriftState::BodyChanged);
    Ok(())
}
#[test]
fn aliases_and_protocols() -> Result {
    let f = Fixture::new()?;
    fs::write(
        f.root.join("__init__.py"),
        "from .service import internal as exported\ndef remote():\n    rpc('ns:run')\n",
    )?;
    fs::write(
        f.root.join("main.go"),
        "package main\nfunc Client(){sendRpc(\"ns:run\")}\n",
    )?;
    fs::write(
        f.root.join("serve.rs"),
        r#"fn handler(){register("ns:run",do_it);router.route("/v1/a/<name>", service);}"#,
    )?;
    fs::write(
        f.root.join("http.js"),
        r#"function consume(){axios.post("/v1/a/:slug",{});}"#,
    )?;
    fs::write(
        f.root.join("q.sql"),
        "CREATE VIEW list AS SELECT * FROM widgets; SELECT * FROM list; SELECT * FROM refs;",
    )?;
    let g = f.sync()?;
    let s = snapshot(&g)?;
    for (key, count) in [
        ("rpc:ns:run", 3),
        ("route:POST:/v1/a/*", 2),
        ("route:ANY:/v1/a/*", 2),
        ("sql:list", 2),
        ("sql:refs", 1),
    ] {
        let hits = contract_peers(ContextView::Store(&g), key)?;
        assert_eq!(hits, contract_peers(ContextView::Resident(&s), key)?);
        assert_eq!(hits.len(), count, "{key} {hits:?}");
    }
    let db = Connection::open_with_flags(g.db_path(), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let missing=db.prepare("SELECT s.qualified_name FROM cg_symbols s LEFT JOIN cg_decl_facts d ON d.qname=s.qualified_name AND d.rel_path=s.rel_path AND s.line_start=d.line_start WHERE d.qname IS NULL")?.query_map([],|r|r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    assert!(missing.is_empty(), "{missing:?}");
    Ok(())
}
#[test]
fn inherited_rebind_and_stale() -> Result {
    let f = Fixture::new()?;
    let id = f.linked()?;
    drop(f.sync()?);
    fs::write(f.wt.join("a.rs"), "\npub fn needle() { changed(); }")?;
    let g = CodeGraph::open_or_sync(&f.hub, &id)?.0;
    let s = snapshot(&g)?;
    for (target, incoming) in [("entry", false), ("needle", true)] {
        let req = MultiSeedRequest {
            targets: vec![target.into()],
            incoming,
            ..Default::default()
        };
        let walk = multi_source_bfs(ContextView::Store(&g), &req)?;
        assert_eq!(walk, multi_source_bfs(ContextView::Resident(&s), &req)?);
        assert_eq!(walk.nodes.len(), 2);
    }
    fs::write(f.root.join("base.rs"), "fn base(){}")?;
    drop(f.sync()?);
    assert_eq!(
        checks(&g, &[probe("a.rs", "needle")])?[0].state,
        AnchorDriftState::Stale
    );
    let s = snapshot(&g)?;
    let h = hook_recall_readonly(ContextView::Store(&g), None, 4, 4, 2)?;
    assert!(h.stale);
    assert_eq!(
        h,
        hook_recall_readonly(ContextView::Resident(&s), None, 4, 4, 2)?
    );
    Ok(())
}
#[test]
fn signatures_and_overloads() -> Result {
    let f = Fixture::new()?;
    let long = "T".repeat(220);
    let original = format!(
        "#[inline]\npub fn long(arg: {long})->u32 {{ 1 }}\nstruct A; struct B;\nimpl A {{fn read(&self,x:i64){{}}}}\nimpl B {{fn read(&self,y:u32){{}}}}"
    );
    fs::write(f.root.join("a.rs"), &original)?;
    fs::write(
        f.root.join("api.ts"),
        "export interface Api { ping(x: string): void; }",
    )?;
    let g = f.sync()?;
    let mut p = probe("a.rs", "long");
    let mut short = probe("a.rs", "read");
    let rows = checks(
        &g,
        &[
            p.clone(),
            short.clone(),
            probe("a.rs", "A::read"),
            probe("api.ts", "ping"),
        ],
    )?;
    assert_eq!(rows[1].state, AnchorDriftState::Ambiguous);
    assert_eq!(rows[3].state, AnchorDriftState::FilePresent);
    assert!(rows[3].current_body_fp.is_none());
    short.prev_sig_fp = rows[2].current_sig_fp.clone();
    let hit = checks(&g, &[short])?.remove(0);
    assert_eq!(hit.state, AnchorDriftState::Unchanged);
    assert_eq!(hit.current_symbol.as_deref(), Some("A::read"));
    p.prev_sig_fp = rows[0].current_sig_fp.clone();
    drop(g);
    for code in [
        original.replace("u32 { 1", "i64 { 1"),
        original.replace("inline", "cold"),
    ] {
        fs::write(f.root.join("a.rs"), code)?;
        assert_eq!(
            checks(&f.sync()?, std::slice::from_ref(&p))?[0].state,
            AnchorDriftState::SignatureChanged
        );
    }
    Ok(())
}
#[test]
fn depth_and_unresolved_edges() -> Result {
    let f = Fixture::new()?;
    fs::write(
        f.root.join("calls.rs"),
        "fn caller(){needle();}\nfn outer(){caller();}\nfn top(){outer();}\nfn last(){top();}\nfn too_far(){last();}\nfn detached(){}",
    )?;
    let db = f.sync()?.db_path().to_owned();
    Connection::open(db)?.execute_batch(
        "UPDATE cg_edges SET dst_symbol_id=NULL,dst_rel_path=NULL WHERE dst_name='needle';",
    )?;
    let g = f.ro(&Identity::bind(&f.root)?)?;
    let s = snapshot(&g)?;
    for (max_depth, expected) in [(1, 1), (10, 4)] {
        let req = MultiSeedRequest {
            targets: vec!["detached".into(), "needle".into()],
            max_depth,
            ..Default::default()
        };
        let walk = multi_source_bfs(ContextView::Store(&g), &req)?;
        assert_eq!(walk, multi_source_bfs(ContextView::Resident(&s), &req)?);
        assert_eq!(walk.truncated_seed_mask, 2);
        assert_eq!(
            walk.evidence_edges.iter().map(|e| e.depth).max(),
            Some(expected)
        );
        assert!(walk.nodes.iter().any(|n| n.qualified_name == "caller"));
    }
    Ok(())
}

#[test]
fn default_limits_and_mixed_evidence() -> Result {
    let req: MultiSeedRequest = serde_json::from_str(
        r#"{"targets":["dispatch"],"incoming":true,"maxDepth":2,"includeContractPeers":true}"#,
    )?;
    assert_eq!(req.max_nodes, 2048);
    let f = Fixture::new()?;
    fs::write(
        f.root.join("srv.rs"),
        r#"fn dispatch(s:&str){match s { "svc:go" => needle(), _ => () }}"#,
    )?;
    fs::write(
        f.root.join("c.ts"),
        r#"function good(){invoke("svc:go");}
 function bad(){invoke("svc:" + op); console.log("svc:go"); console.log("SELECT * FROM dummy");}"#,
    )?;
    let g = f.sync()?;
    let s = snapshot(&g)?;
    let walk = multi_source_bfs(ContextView::Store(&g), &req)?;
    assert_eq!(walk, multi_source_bfs(ContextView::Resident(&s), &req)?);
    assert_eq!(walk.contract_peers.len(), 1);
    assert_eq!(walk.contract_peers[0].owner_qualified_name, "good");
    assert!(contract_peers(ContextView::Store(&g), "sql:dummy")?.is_empty());
    assert!(contract_peers(ContextView::Resident(&s), "rpc:<dynamic>")?.is_empty());
    let stamp = fingerprint(&g)?;
    let t = Instant::now();
    let h = hook_recall_readonly(
        ContextView::Store(&g),
        Some("`good` `bad` `dispatch` `entry` `needle`"),
        8,
        8,
        16,
    )?;
    eprintln!("4-token Store hook {} us", t.elapsed().as_micros());
    assert!(h.hits.iter().all(|s| s.qualified_name != "needle"));
    assert_eq!(stamp, fingerprint(&g)?);
    Ok(())
}

#[test]
fn r2_forward_contract_direction() -> Result {
    let f = Fixture::new()?;
    fs::write(
        f.root.join("server.rs"),
        r#"fn dispatch(x:&str){match x {"ns:run"=>(),_=>()}}"#,
    )?;
    fs::write(
        f.root.join("client.ts"),
        r#"function client(){hubRpc("ns:run");}"#,
    )?;
    let g = f.sync()?;
    let s = snapshot(&g)?;
    for v in [ContextView::Store(&g), ContextView::Resident(&s)] {
        let mut req = MultiSeedRequest {
            targets: vec!["client".into()],
            incoming: false,
            include_contract_peers: true,
            ..Default::default()
        };
        let hits = multi_source_bfs(v, &req)?.contract_peers;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].owner_qualified_name, "dispatch");
        assert_eq!(hits[0].role, "provider");
        req.targets = vec!["dispatch".into()];
        assert!(multi_source_bfs(v, &req)?.contract_peers.is_empty());
    }
    Ok(())
}

#[cfg(any(feature = "lang-jvm", feature = "lang-apple"))]
fn extended_sql(path: &str, source: &str) -> Result {
    let f = Fixture::new()?;
    fs::write(f.root.join(path), source)?;
    let g = f.sync()?;
    let s = snapshot(&g)?;
    let hits = contract_peers(ContextView::Store(&g), "sql:users")?;
    assert_eq!(
        hits,
        contract_peers(ContextView::Resident(&s), "sql:users")?
    );
    assert_eq!(hits.len(), 2, "{hits:?}");
    assert!(
        hits.iter()
            .all(|h| h.role == "consumer" && h.rel_path == path)
    );
    let db = Connection::open_with_flags(g.db_path(), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM cg_contract_sites WHERE contract_key='sql:users'",
            [],
            |r| r.get::<_, u32>(0)
        )?,
        2
    );
    Ok(())
}
#[cfg(feature = "lang-jvm")]
#[test]
fn r2_kotlin_literals() -> Result {
    extended_sql(
        "Api.kt",
        r#"fun query() {
 val a = "SELECT * FROM users"
 val b = """SELECT * FROM users"""
 val c = "SELECT * FROM users WHERE id = ${id}"
}"#,
    )
}
#[cfg(feature = "lang-apple")]
#[test]
fn r2_swift_literals() -> Result {
    extended_sql(
        "Api.swift",
        r#"func query() {
 let a = "SELECT * FROM users"
 let b = """
 SELECT * FROM users
 """
 let c = "SELECT * FROM users WHERE id = \(id)"
}"#,
    )
}

#[test]
fn r2_sql_routine_spans() -> Result {
    let f = Fixture::new()?;
    let source = "CREATE TABLE users(id INT);\nCREATE FUNCTION f() RETURNS SETOF users LANGUAGE sql AS $$ SELECT * FROM users; $$";
    fs::write(f.root.join("api.sql"), source)?;
    let g = f.sync()?;
    let s = snapshot(&g)?;
    let db = Connection::open_with_flags(g.db_path(), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let bounds=db.prepare("SELECT start_byte,end_byte FROM cg_decl_facts WHERE rel_path='api.sql' ORDER BY start_byte")?.query_map([],|r|Ok((r.get::<_,u32>(0)?,r.get::<_,u32>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let expected = vec![
        (0, source.find(';').ok_or("table")? as u32),
        (
            source.find("CREATE FUNCTION").ok_or("routine")? as u32,
            source.rfind(';').ok_or("end")? as u32 + 1,
        ),
    ];
    assert_eq!(bounds, expected);
    for v in [ContextView::Store(&g), ContextView::Resident(&s)] {
        let sites = contract_peers(v, "sql:users")?;
        assert_eq!(
            sites
                .iter()
                .map(|h| (h.start_byte, h.end_byte))
                .collect::<Vec<_>>(),
            expected
        );
        assert!(
            sites
                .iter()
                .all(|h| h.start_byte <= h.end_byte && h.end_byte as usize <= source.len())
        );
    }
    Ok(())
}
#[test]
fn r2_python_alias_span() -> Result {
    let f = Fixture::new()?;
    let source = "from .service import PublicType as PublicType, _internal as exported";
    fs::write(f.root.join("__init__.py"), source)?;
    let g = f.sync()?;
    let db = Connection::open_with_flags(g.db_path(), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let (start, end) = db.query_row(
        "SELECT start_byte,end_byte FROM cg_decl_facts WHERE qname='exported'",
        [],
        |r| Ok((r.get::<_, u32>(0)?, r.get::<_, u32>(1)?)),
    )?;
    assert_eq!(
        &source[start as usize..end as usize],
        "_internal as exported"
    );
    Ok(())
}
