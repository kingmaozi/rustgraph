use rusqlite::Connection;
use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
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
            "golden-precision-{}-{}",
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
use t3_rustgraph::{
    context::{
        ArchitectureRequest, BlastRequest, ContextRequestV2, ContextView, architecture_slice,
        blast_radius_and_siblings, context_pack,
    },
    resident::MemoryBudget,
};
fn golden() -> Result<Fixture> {
    let f = Fixture::new()?;
    for (path, body) in [
        (
            "Cargo.toml",
            "[workspace]\nmembers=['crates/alpha','crates/beta']",
        ),
        (
            "crates/alpha/Cargo.toml",
            "[package]\nname='alpha'\nversion='0.1.0'\n[dependencies]\nbeta={path='../beta'}",
        ),
        (
            "crates/beta/Cargo.toml",
            "[package]\nname='beta'\nversion='0.1.0'",
        ),
        (
            "lib.rs",
            "fn join(){} pub fn wander(){} pub struct StringPool; impl StringPool { pub fn get(&self){} } struct Csr; impl Csr { fn find(&self){} }",
        ),
        (
            "caller.rs",
            "fn run(pool: StringPool,map: HashMap){path.join(); map.get(); iter.find(); x.wander(); pool.get();} fn explicit(){ StringPool::get();} fn scoped(){resolve::join();}",
        ),
        ("resolve.rs", "pub fn join(){}"),
        ("other.js", "function privateMember(){}"),
        (
            "app.js",
            "function launch(){ arr.includes(); onlyTest(); obj.privateMember(); }",
        ),
        (
            "tests/app.test.js",
            "export function onlyTest(){} function includes(){}",
        ),
        (
            "crates/alpha/src/lib.rs",
            "use beta::beta_run; pub fn alpha_run(){beta_run();}",
        ),
        (
            "crates/beta/src/lib.rs",
            "use alpha::alpha_run; pub fn beta_run(){alpha_run();}",
        ),
        ("tool.ts", "export function tune(){}"),
        (
            "main.ts",
            "import {tune} from './tool'; function startTs(){tune()}",
        ),
        (
            "widget.js",
            "export class Widget { constructor(){} } export function paint(){}",
        ),
        (
            "main.js",
            "import {paint,Widget} from './widget'; function startJs(){paint();new Widget()}",
        ),
        ("helper.py", "def compute(): pass"),
        (
            "main.py",
            "from helper import compute\ndef start_py(): compute()",
        ),
        (
            "main.go",
            "package main\nimport . \"pkg\"\nfunc Launch(){ Foo() }",
        ),
        ("pkg/a.go", "package pkg\nfunc Foo(){}"),
        ("other/b.go", "package other\nfunc Foo(){}"),
        ("schema.sql", "CREATE TABLE ledger(id INT);"),
        ("view.sql", "CREATE VIEW totals AS SELECT * FROM ledger;"),
    ] {
        let p = f.root.join(path);
        fs::create_dir_all(p.parent().ok_or("parent")?)?;
        fs::write(p, body)?;
    }
    Ok(f)
}
#[test]
fn lexical_leaks() -> Result {
    let f = golden()?;
    let g = f.sync()?;
    let s = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("budget")?;
    let mut bad = Vec::new();
    for q in ["wander", "onlyTest", "privateMember", "includes", "find"] {
        let req = ContextRequestV2 {
            symbols: vec![q.into()],
            ..Default::default()
        };
        for (label, edges, hits, impact, view) in [
            (
                "store",
                g.callers(q, 1, 50)?,
                g.search(q, None, None, 20)?,
                g.impact(q, 2)?,
                ContextView::Store(&g),
            ),
            (
                "csr",
                s.callers(q, 1, 50),
                s.search(q, None, None, 20),
                s.impact(q, 2),
                ContextView::Resident(&s),
            ),
        ] {
            let pack = context_pack(view, &req)?;
            let counts = (
                edges.len(),
                hits.iter()
                    .find(|h| h.name == q)
                    .ok_or("missing target")?
                    .caller_count,
                impact.affected_symbols.len(),
                pack.anchors
                    .first()
                    .ok_or(format!("no anchor {q}"))?
                    .caller_count,
            );
            if counts != (0, 0, 0, 0) {
                bad.push((q, label, counts));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
    Ok(())
}

fn parity(g: &CodeGraph, queries: &[&str]) -> Result {
    let s = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("budget")?;
    let arch = ArchitectureRequest::default();
    assert_eq!(
        serde_json::to_value(architecture_slice(ContextView::Store(g), &arch)?)?,
        serde_json::to_value(architecture_slice(ContextView::Resident(&s), &arch)?)?
    );
    for &q in queries {
        assert_eq!(
            g.search(q, None, None, 20)?,
            s.search(q, None, None, 20),
            "search {q}"
        );
        assert_eq!(g.callers(q, 3, 50)?, s.callers(q, 3, 50), "callers {q}");
        assert_eq!(g.callees(q, 3, 50)?, s.callees(q, 3, 50), "callees {q}");
        assert_eq!(g.impact(q, 3)?, s.impact(q, 3), "impact {q}");
        let req = ContextRequestV2 {
            symbols: vec![q.into()],
            ..Default::default()
        };
        assert_eq!(
            serde_json::to_value(context_pack(ContextView::Store(g), &req)?)?,
            serde_json::to_value(context_pack(ContextView::Resident(&s), &req)?)?,
            "context {q}"
        );
        let req = BlastRequest {
            targets: vec![q.into()],
            ..Default::default()
        };
        assert_eq!(
            serde_json::to_value(blast_radius_and_siblings(ContextView::Store(g), &req)?)?,
            serde_json::to_value(blast_radius_and_siblings(ContextView::Resident(&s), &req)?)?,
            "blast {q}"
        );
    }
    Ok(())
}
#[test]
fn multilang_parity() -> Result {
    let f = golden()?;
    let g = f.sync()?;
    parity(
        &g,
        &[
            "wander",
            "join",
            "get",
            "StringPool::get",
            "find",
            "privateMember",
            "includes",
            "onlyTest",
            "run",
            "explicit",
            "scoped",
            "alpha_run",
            "beta_run",
            "tune",
            "paint",
            "Widget",
            "constructor",
            "compute",
            "Foo",
            "ledger",
            "totals",
            "startTs",
            "startJs",
            "start_py",
            "Launch",
            "launch",
            "needle",
            "entry",
        ],
    )
}
#[test]
fn cross_file_precision() -> Result {
    let f = golden()?;
    let g = f.sync()?;
    let db = Connection::open(g.db_path())?;
    let expected = [
        ("caller.rs", "run", "lib.rs", "StringPool::get"),
        ("caller.rs", "explicit", "lib.rs", "StringPool::get"),
        ("caller.rs", "scoped", "resolve.rs", "join"),
        (
            "crates/alpha/src/lib.rs",
            "alpha_run",
            "crates/beta/src/lib.rs",
            "beta_run",
        ),
        (
            "crates/beta/src/lib.rs",
            "beta_run",
            "crates/alpha/src/lib.rs",
            "alpha_run",
        ),
        ("entry.rs", "entry", "a.rs", "needle"),
        ("main.go", "Launch", "pkg/a.go", "Foo"),
        ("main.js", "startJs", "widget.js", "paint"),
        ("main.py", "start_py", "helper.py", "compute"),
        ("main.ts", "startTs", "tool.ts", "tune"),
    ];
    let mut stmt=db.prepare("SELECT e.src_rel_path,s.qualified_name,d.rel_path,d.qualified_name FROM cg_edges e JOIN cg_symbols s ON s.id=e.src_symbol_id JOIN cg_symbols d ON d.id=e.dst_symbol_id WHERE edge_kind='calls' AND e.src_rel_path<>d.rel_path")?;
    let actual = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let tp = expected
        .iter()
        .filter(|&&edge| {
            actual
                .iter()
                .any(|(a, b, c, d)| (a.as_str(), b.as_str(), c.as_str(), d.as_str()) == edge)
        })
        .count();
    let precision = tp as f64 / actual.len().max(1) as f64;
    let recall = tp as f64 / expected.len() as f64;
    let f1 = 2. * tp as f64 / (expected.len() + actual.len()) as f64;
    eprintln!(
        "TP={tp} predicted={} expected={} P={precision:.4} R={recall:.4} F1={f1:.4}",
        actual.len(),
        expected.len()
    );
    assert!(
        precision >= 0.96 && recall >= 0.92 && f1 >= 0.94,
        "{actual:?}"
    );
    let getters = g.callers("StringPool::get", 1, 50)?;
    assert_eq!(getters.len(), 2);
    assert!(getters.iter().all(|e| e.dst_symbol_id.is_some()));
    assert_eq!(g.callers("join", 1, 50)?.len(), 1);
    assert_eq!(
        g.callers("ledger", 1, 50)?
            .iter()
            .filter(|e| e.edge_kind == "sql_table"
                && e.src_rel_path == "view.sql"
                && e.dst_rel_path.as_deref() == Some("schema.sql"))
            .count(),
        1
    );
    assert!(
        g.search("constructor", None, None, 10)?
            .iter()
            .any(|h| h.kind == "method" && h.rel_path == "widget.js")
    );
    assert!(
        g.detect_cycles()?
            .iter()
            .any(|c| c.modules == ["crates/alpha", "crates/beta"])
    );
    Ok(())
}
#[test]
fn linked_overlay() -> Result {
    let f = Fixture::new()?;
    let id = f.linked()?;
    let base = f.sync()?;
    fs::write(f.wt.join("a.rs"), "pub fn overlay_only(){}")?;
    fs::remove_file(f.wt.join("entry.rs"))?;
    drop(CodeGraph::open_or_sync(&f.hub, &id)?);
    let ro = f.ro(&id)?;
    assert!(ro.search("needle", None, None, 10)?.is_empty());
    assert!(ro.search("entry", None, None, 10)?.is_empty());
    assert_eq!(ro.search("overlay_only", None, None, 10)?.len(), 1);
    assert_eq!(base.callers("needle", 1, 10)?.len(), 1);
    assert!(base.search("overlay_only", None, None, 10)?.is_empty());
    parity(&ro, &["needle", "entry", "overlay_only"])?;
    drop(ro);
    let count = || -> Result<i64> {
        Ok(Connection::open(base.db_path())?.query_row(
            "SELECT count(*) FROM cg_files WHERE worktree_id<>''",
            [],
            |r| r.get(0),
        )?)
    };
    assert!(count()? > 0);
    assert!(
        Command::new("git")
            .current_dir(&f.root)
            .args(["worktree", "remove", "--force"])
            .arg(&f.wt)
            .status()?
            .success()
    );
    drop(f.sync()?);
    assert_eq!(count()?, 0);
    Ok(())
}

#[test]
fn lexical_scope_boundaries() -> Result {
    let f = Fixture::new()?;
    for (file, body) in [
        (
            "same.rs",
            "struct Local; impl Local { fn spin(&self){} } fn free(){} fn invoke(){}",
        ),
        (
            "other.rs",
            "struct Remote; impl Remote { fn spin(&self){} }",
        ),
        ("caller.js", "function caller(){}"),
        (
            "api.js",
            "function hiddenApi(){} export function openApi(){}",
        ),
        ("tests/from.js", "function testCaller(){}"),
        ("tests/to.js", "export function testTarget(){}"),
    ] {
        fs::create_dir_all(f.root.join(file).parent().ok_or("parent")?)?;
        fs::write(f.root.join(file), body)?;
    }
    let g = f.sync()?;
    let db = Connection::open(g.db_path())?;
    for (source, name, scope) in [
        ("invoke", "spin", "@method"),
        ("invoke", "free", "@method"),
        ("caller", "hiddenApi", "@method:generic"),
        ("caller", "openApi", "@method:generic"),
        ("caller", "testTarget", ""),
        ("testCaller", "testTarget", ""),
    ] {
        assert_eq!(db.execute("INSERT INTO cg_edges(worktree_id,src_symbol_id,src_rel_path,dst_name,dst_scope_rel,edge_kind,line)
            SELECT '',id,rel_path,?2,?3,'calls',1 FROM cg_symbols WHERE name=?1", [source,name,scope])?,1);
    }
    for (q, count) in [
        ("Local::spin", 1),
        ("Remote::spin", 0),
        ("free", 0),
        ("hiddenApi", 0),
        ("openApi", 1),
        ("testTarget", 1),
    ] {
        let hits = g.search(q, None, None, 10)?;
        assert_eq!(
            hits.iter()
                .find(|h| h.qualified_name == q)
                .ok_or(format!("missing {q}"))?
                .caller_count,
            count,
            "{q}"
        );
        let callers = g.callers(q, 1, 50)?;
        assert_eq!(callers.len(), count as usize, "{q}");
        if q == "testTarget" {
            assert_eq!(callers[0].src_name, "testCaller");
        }
        parity(&g, &[q])?;
    }
    Ok(())
}
