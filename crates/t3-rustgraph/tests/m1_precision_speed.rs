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
            "m1-precision-{}-{}",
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
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(p) = self.root.parent() {
            let _ = fs::remove_dir_all(p);
        }
    }
}
impl Fixture {
    fn put(&self, path: &str, body: &str) -> Result {
        let p = self.root.join(path);
        fs::create_dir_all(p.parent().ok_or("parent")?)?;
        fs::write(p, body)?;
        Ok(())
    }
}
#[test]
fn missing_import_blocks_global() -> Result {
    let f = Fixture::new()?;
    f.put(
        "a.ts",
        "import { parse } from './missing'; export function invoke(){ parse(); }",
    )?;
    f.put("unrelated.ts", "export function parse(){}")?;
    let g = f.sync()?;
    let edges = g.callees("invoke", 1, 10)?;
    assert_eq!(edges.len(), 1);
    assert!(edges[0].dst_symbol_id.is_none(), "{edges:?}");
    assert!(g.callers("parse", 1, 10)?.is_empty());
    assert_eq!(g.search("parse", None, None, 1)?[0].caller_count, 0);
    Ok(())
}
#[test]
fn manifest_imports() -> Result {
    let f = Fixture::new()?;
    f.put("Cargo.toml", "[workspace]\nmembers = [\"libs/impl\"]")?;
    f.put("libs/impl/Cargo.toml", "[package]\nname = \"svc-kit\"")?;
    f.put("libs/impl/src/lib.rs", "pub fn fetch(){}")?;
    f.put("other.rs", "pub fn fetch(){}")?;
    f.put("entry.rs", "use svc_kit::fetch; fn rust_entry(){fetch();}")?;
    f.put(
        "tsconfig.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["web/*"]}}}"#,
    )?;
    f.put("web/target.ts", "export function fetch(){}")?;
    f.put("other.ts", "export function fetch(){}")?;
    f.put(
        "entry.ts",
        "import {fetch} from '@/target'; function ts_entry(){fetch();}",
    )?;
    f.put(
        "go.mod",
        "module demo.test/mod\nreplace example.org/vendorlib => ./local",
    )?;
    f.put("local/lib.go", "package vendorlib\nfunc Fetch(){}")?;
    f.put(
        "main.go",
        "package main\nimport \"example.org/vendorlib\"\nfunc goentry(){ vendorlib.Fetch() }",
    )?;
    let g = f.sync()?;
    for (src, dst) in [
        ("rust_entry", "libs/impl/src/lib.rs"),
        ("ts_entry", "web/target.ts"),
        ("goentry", "local/lib.go"),
    ] {
        let edges = g.callees(src, 1, 10)?;
        assert!(
            edges.iter().any(|e| e.dst_rel_path.as_deref() == Some(dst)),
            "{src} {edges:?}"
        );
    }
    Ok(())
}
#[test]
fn factory_chain() -> Result {
    let f = Fixture::new()?;
    f.put("service.rs","pub struct Real; impl Real { pub fn run(&self){} } pub struct Wrong; impl Wrong {pub fn run(&self){} } pub fn make() -> Real {Real}")?;
    f.put("chain.rs","pub fn second(){make()} pub fn third(){second()} pub fn fourth(){third()} pub fn fifth(){fourth()} pub fn cycle(){cycle()}")?;
    f.put("consumer.rs","fn good(){ let x=fourth(); x.run(); } fn deep(){ let x=fifth(); x.run(); } fn loops(){let x=cycle(); x.run();}")?;
    let g = f.sync()?;
    for name in ["good", "deep", "loops"] {
        let edges = g.callees(name, 1, 10)?;
        assert_eq!(
            edges
                .iter()
                .any(|e| e.dst_name == "Real::run" && e.dst_symbol_id.is_some()),
            name == "good",
            "{edges:?}"
        );
    }
    Ok(())
}
#[test]
fn python_alias() -> Result {
    let f = Fixture::new()?;
    f.put("pkg/__init__.py", "from .core import parse as exposed")?;
    f.put("pkg/core.py", "def parse(): pass")?;
    let g = f.sync()?;
    assert!(!g.search("exposed", None, None, 10)?.is_empty());
    assert!(g.callers("parse", 1, 10)?.is_empty());
    Ok(())
}
#[test]
fn python_ctor() -> Result {
    let f = Fixture::new()?;
    f.put(
        "app.py",
        "class BetaProcessor: pass\ndef build(): return BetaProcessor()",
    )?;
    let g = f.sync()?;
    let edges = g.callers("BetaProcessor", 1, 10)?;
    assert_eq!(edges.len(), 1);
    assert_eq!(edges[0].edge_kind, "type_ref");
    Ok(())
}
#[test]
fn search_heritage() -> Result {
    let f = Fixture::new()?;
    f.put("app.ts","interface Runner {} interface AuditableRunner extends Runner {} class TypedService implements AuditableRunner {}")?;
    let g = f.sync()?;
    let hits = g.search("Runner", Some("typescript"), None, 10)?;
    assert!(hits.iter().any(|h| h.name == "TypedService"), "{hits:?}");
    Ok(())
}
#[test]
fn search_body() -> Result {
    let f = Fixture::new()?;
    f.put(
        "app.py",
        "def parse(x): return x\ndef noise(): return parse('proc')",
    )?;
    let hits = f.sync()?.search("parse", None, None, 10)?;
    assert_eq!(hits.len(), 1, "{hits:?}");
    Ok(())
}
#[test]
fn external_go() -> Result {
    let f = Fixture::new()?;
    f.put(
        "app.go",
        "package main\nimport \"fmt\"\nfunc display(){fmt.Println(1)}",
    )?;
    let g = f.sync()?;
    assert!(!g.search("display", None, None, 5)?.is_empty());
    assert!(g.callees("display", 1, 10)?.is_empty());
    Ok(())
}
#[test]
fn sql_depth() -> Result {
    let f = Fixture::new()?;
    f.put(
        "schema.sql",
        "CREATE TABLE users(id INT); CREATE TABLE orders(user_id INT REFERENCES users(id));",
    )?;
    f.put("other.sql", "SELECT * FROM orders;")?;
    let report = f.sync()?.impact("users", 3)?;
    assert!(
        report
            .affected_symbols
            .iter()
            .any(|e| e.src_name == "orders")
    );
    assert!(!report.affected_files.iter().any(|p| p == "other.sql"));
    Ok(())
}
#[test]
fn unchanged_topology() -> Result {
    let f = Fixture::new()?;
    let snapshot = |g: CodeGraph| -> Result<(String, f64, i64)> {
        Ok(Connection::open(g.db_path())?.query_row("SELECT value,rank,computed_at_ms FROM cg_meta,cg_pagerank WHERE key='pagerank_graph_hash' ORDER BY symbol_id LIMIT 1",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?)
    };
    let before = snapshot(f.sync()?)?;
    f.put("entry.rs", "pub fn entry() { let _a=123; needle(); }")?;
    assert_eq!(before, snapshot(f.sync()?)?);
    f.put("entry.rs", "pub fn entry() {}")?;
    assert_ne!(before.0, snapshot(f.sync()?)?.0);
    Ok(())
}
#[test]
fn overlay_counts() -> Result {
    let f = Fixture::new()?;
    let id = f.linked()?;
    let base = f.sync()?;
    fs::write(
        f.wt.join("a.rs"),
        "pub fn needle() { extra(); } fn extra(){}",
    )?;
    let overlay = CodeGraph::open_or_sync(&f.hub, &id)?.0;
    for (g, n) in [(&base, 0), (&overlay, 1)] {
        let hits = g.search("needle", None, None, 10)?;
        let h = &hits[0];
        assert_eq!((h.caller_count, h.callee_count), (1, n));
        // Independent single-row reference for the base and overridden leaf.
        let db = Connection::open(g.db_path())?;
        let expected=db.query_row("SELECT s.id,s.rel_path,f.lang,s.name,s.qualified_name,s.kind,s.signature,
            s.line_start,s.line_end,s.line_span,s.param_count,s.visibility,s.is_exported,
            (SELECT count(*) FROM cg_edges e JOIN cg_symbols d ON d.id=e.dst_symbol_id
              WHERE d.qualified_name=s.qualified_name AND d.rel_path=s.rel_path AND e.worktree_id IN ('',s.worktree_id)
              AND (e.worktree_id=s.worktree_id OR NOT EXISTS (SELECT 1 FROM cg_edges o WHERE o.worktree_id=s.worktree_id AND o.src_rel_path=e.src_rel_path))),
            (SELECT count(*) FROM cg_edges WHERE src_symbol_id=s.id)
            FROM cg_symbols s JOIN cg_files f ON f.worktree_id=s.worktree_id AND f.rel_path=s.rel_path WHERE s.id=?1",[&h.id],
            |r|Ok(t3_rustgraph::SymbolHit{id:r.get(0)?,rel_path:r.get(1)?,lang:r.get(2)?,name:r.get(3)?,qualified_name:r.get(4)?,kind:r.get(5)?,signature:r.get(6)?,line_start:r.get(7)?,line_end:r.get(8)?,line_span:r.get(9)?,param_count:r.get(10)?,visibility:r.get(11)?,is_exported:r.get(12)?,caller_count:r.get(13)?,callee_count:r.get(14)?,score:h.score}))?;
        assert_eq!(h, &expected);
        let mut seed = g.impact(&h.id, 1)?.matched_symbols.remove(0);
        seed.score = h.score;
        assert_eq!(seed, expected);
    }
    Ok(())
}
#[test]
fn git_trace() -> Result {
    if std::env::var_os("M1_TRACE_CHILD").is_none() {
        assert!(
            Command::new(std::env::current_exe()?)
                .args(["--exact", "git_trace"])
                .env("M1_TRACE_CHILD", "1")
                .env("GIT_TRACE", "1")
                .status()?
                .success()
        );
        return Ok(());
    }
    let f = Fixture::new()?;
    assert!(
        Command::new("git")
            .current_dir(&f.root)
            .args(["init", "-q"])
            .status()?
            .success()
    );
    let g = f.sync()?;
    let count: i64 = Connection::open(g.db_path())?.query_row(
        "SELECT count(*) FROM cg_meta WHERE key='extractor_version'",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(count, 1);
    Ok(())
}

#[test]
fn factory_retarget_and_repair() -> Result {
    let f = Fixture::new()?;
    f.put(
        "service.ts",
        "export class First { run(){} } export class Second { run(){} }",
    )?;
    f.put(
        "entry.ts",
        "import {build} from './factory'; function invoke(){const x=build(); x.run();}",
    )?;
    for target in ["First", "Second"] {
        f.put("factory.ts",&format!("import {{First,Second}} from './service'; export function build(){{return new {target}();}}"))?;
        let g = f.sync()?;
        let edges = g.callees("invoke", 1, 10)?;
        assert!(
            edges
                .iter()
                .any(|e| e.dst_name == format!("{target}.run") && e.dst_symbol_id.is_some()),
            "{edges:?}"
        );
    }
    let g = f.sync()?;
    Connection::open(g.db_path())?.execute_batch("DROP TABLE cg_type_facts")?;
    let edges = f.sync()?.callees("invoke", 1, 10)?;
    assert!(
        edges
            .iter()
            .any(|e| e.dst_name == "Second.run" && e.dst_symbol_id.is_some())
    );
    Ok(())
}
#[test]
fn route_and_overlay_heritage() -> Result {
    let f = Fixture::new()?;
    f.put("base.ts", "export interface Runner {}")?;
    f.put(
        "impl.ts",
        "import {Runner} from './base'; export class Impl implements Runner {}",
    )?;
    f.put(
        "routes.py",
        "@app.get('/fetch')\ndef endpoint(): pass\ndef noisy(): return 'fetch'",
    )?;
    let id = f.linked()?;
    let base = f.sync()?;
    assert!(
        base.search("Runner", None, None, 10)?
            .iter()
            .any(|h| h.name == "Impl")
    );
    let routes = base.search("/fetch", Some("python"), None, 10)?;
    assert_eq!(routes[0].name, "endpoint");
    assert!(!routes.iter().any(|h| h.name == "noisy"));
    fs::remove_file(f.wt.join("impl.ts"))?;
    let overlay = CodeGraph::open_or_sync(&f.hub, &id)?.0;
    assert!(
        !overlay
            .search("Runner", None, None, 10)?
            .iter()
            .any(|h| h.name == "Impl")
    );
    Ok(())
}

#[test]
fn manifest_only_edit() -> Result {
    let f = Fixture::new()?;
    f.put(
        "entry.ts",
        "import {parse} from '@/parser'; function invoke(){parse()}",
    )?;
    for dir in ["one", "two"] {
        f.put(&format!("{dir}/parser.ts"), "export function parse(){}")?;
    }
    for dir in ["one", "two"] {
        f.put(
            "tsconfig.json",
            &serde_json::json!({"compilerOptions":{"paths":{"@/*":[format!("{dir}/*")]}}})
                .to_string(),
        )?;
        let edges = f.sync()?.callees("invoke", 1, 10)?;
        assert_eq!(edges[0].dst_rel_path, Some(format!("{dir}/parser.ts")));
    }
    Ok(())
}
#[test]
fn r1_member_manifest() -> Result {
    let f = Fixture::new()?;
    f.put("Cargo.toml", "[workspace]\nmembers = [\"libs/impl\"]")?;
    f.put("entry.rs", "use svc::fetch; fn invoke(){fetch();}")?;
    for path in ["a.rs", "b.rs"] {
        f.put(&format!("libs/impl/{path}"), "pub fn fetch(){}")?;
    }
    for path in ["a.rs", "b.rs"] {
        f.put(
            "libs/impl/Cargo.toml",
            &format!("[package]\nname = \"svc\"\n[lib]\npath = \"{path}\""),
        )?;
        assert_eq!(
            f.sync()?.callees("invoke", 1, 10)?[0].dst_rel_path,
            Some(format!("libs/impl/{path}"))
        );
    }
    Ok(())
}
#[test]
fn r1_returns() -> Result {
    let f = Fixture::new()?;
    f.put("service.go","package main\ntype Service struct{}\ntype Other struct{}\nfunc(s *Service) Run(){}\nfunc(o *Other) Run(){}\nfunc NewService() (*Service,error){return nil,nil}\nfunc start(){x,err:=NewService(); x.Run()}")?;
    f.put("factory.ts","export class First {run(){}} class Other {run(){}} export const build=():First | null=>new First(); export const arrow=()=>new First(); export const expr=function(){return new First()}; export function odd(): {run():void} {return new First()}")?;
    f.put("main.ts","import {build,arrow,expr,odd} from './factory'; function one(){const x=build();x.run()} function two(){const x=arrow();x.run()} function three(){const x=expr();x.run()} function four(){const x=odd();x.run()}")?;
    f.put("consumer.rs","struct Real; impl Real {fn run(&self){} fn solo(&self){}} struct Other; impl Other {fn run(&self){}} pub fn make()->crate::Real{unreachable!()} fn unknown(){} fn good(){let x=make();x.run()} fn fallback(){let x=unknown();x.solo()}")?;
    let g = f.sync()?;
    for (src, expected) in [
        ("start", "Service::Run"),
        ("one", "First.run"),
        ("two", "First.run"),
        ("three", "First.run"),
        ("four", "First.run"),
        ("good", "Real::run"),
        ("fallback", "Real::solo"),
    ] {
        let edges = g.callees(src, 1, 20)?;
        assert!(
            edges
                .iter()
                .any(|e| e.dst_symbol_id.is_some() && e.dst_name == expected),
            "{src}: {edges:?}"
        );
    }
    Ok(())
}
#[test]
fn r1_top_level() -> Result {
    let f = Fixture::new()?;
    f.put(
        "types.ts",
        "export class First {run(){}} export class Second {run(){}}",
    )?;
    f.put(
        "bridge.ts",
        "import {build} from './factory'; export function wrap(){return build()}",
    )?;
    f.put(
        "app.ts",
        "import {wrap} from './bridge'; const x=wrap(); x.run();",
    )?;
    f.put(
        "models.py",
        "class First:\n def run(self): pass\nclass Second:\n def run(self): pass",
    )?;
    f.put(
        "bridge.py",
        "from factory import build\ndef wrap(): return build()",
    )?;
    f.put("app.py", "from bridge import wrap\nx=wrap()\nx.run()")?;
    for name in ["First", "Second"] {
        f.put(
            "factory.py",
            &format!("from models import First,Second\ndef build(): return {name}()"),
        )?;
        f.put("factory.ts",&format!("import {{First,Second}} from './types'; export function build(){{return new {name}()}}"))?;
        let db = Connection::open(f.sync()?.db_path())?;
        for path in ["app.ts", "app.py"] {
            let target:String=db.query_row("SELECT s.qualified_name FROM cg_edges e JOIN cg_symbols s ON s.id=e.dst_symbol_id WHERE e.src_rel_path=?1 AND e.dst_scope_rel LIKE '@factory:%'",[path],|r|r.get(0))?;
            assert_eq!(target, format!("{name}.run"), "{path}");
        }
    }
    let db = Connection::open(f.sync()?.db_path())?;
    db.execute_batch("DROP INDEX idx_cg_facts_file; ALTER TABLE cg_type_facts DROP COLUMN worktree_id; ALTER TABLE cg_type_facts DROP COLUMN rel_path;")?;
    f.sync()?;
    assert_eq!(db.query_row("SELECT count(*) FROM cg_type_facts WHERE worktree_id='' AND rel_path IN ('app.ts','app.py') AND has_receiver=1",[],|r|r.get::<_,i64>(0))?,2);
    fs::remove_file(f.root.join("app.ts"))?;
    let db = Connection::open(f.sync()?.db_path())?;
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM cg_type_facts WHERE rel_path='app.ts'",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        0
    );
    Ok(())
}
#[test]
fn r1_overloads() -> Result {
    let f = Fixture::new()?;
    f.put(
        "lib.rs",
        "use crate::util::dispatch; fn invoke(){dispatch();}",
    )?;
    f.put(
        "util.rs",
        "#[cfg(unix)]\npub fn dispatch(){}\n#[cfg(windows)]\npub fn dispatch(){}",
    )?;
    f.put("other.rs", "pub fn dispatch(){}")?;
    let g = f.sync()?;
    let hits = g.search("dispatch", None, None, 10)?;
    assert_eq!(hits.len(), 3);
    for h in hits {
        let local = h.rel_path == "util.rs";
        assert_eq!(h.caller_count, u32::from(local), "{h:?}");
        assert_eq!(
            g.callers(&h.id, 1, 10)?
                .iter()
                .any(|e| e.src_name == "invoke"),
            local
        );
        assert_eq!(
            g.impact(&h.id, 1)?
                .affected_files
                .iter()
                .any(|p| p == "lib.rs"),
            local
        );
    }
    Ok(())
}
#[test]
fn r1_external_js() -> Result {
    let f = Fixture::new()?;
    for ext in ["ts", "tsx", "js", "jsx", "mts", "cts", "mjs", "cjs"] {
        f.put(&format!("app.{ext}"),&format!("import React from 'react'; function render_{ext}(){{ React.createElement('div'); }}"))?;
    }
    let g = f.sync()?;
    for ext in ["ts", "tsx", "js", "jsx", "mts", "cts", "mjs", "cjs"] {
        let name = format!("render_{ext}");
        assert!(!g.search(&name, None, None, 1)?.is_empty(), "{ext}");
        assert!(g.callees(&name, 1, 10)?.is_empty(), "{ext}");
    }
    Ok(())
}

#[test]
fn m1_c2_hydration_plan_and_counts() -> Result {
    let f = Fixture::new()?;
    f.put(
        "a.rs",
        "pub fn needle() {} struct Boxed; impl Boxed { fn nested() {} }",
    )?;
    let g = f.sync()?;
    let db = Connection::open(g.db_path())?;
    db.execute_batch("UPDATE cg_edges SET dst_symbol_id=NULL,dst_rel_path=NULL;
        INSERT INTO cg_edges(worktree_id,src_symbol_id,src_rel_path,dst_name,edge_kind,line)
        SELECT '',cg_symbols.id,'entry.rs',value,'calls',1 FROM cg_symbols,json_each('[\"nested\",\"Boxed::nested\"]') WHERE name='entry'")?;
    for (name, q, n) in [("needle", "needle", 1), ("nested", "Boxed::nested", 2)] {
        let hits = g.search(name, None, None, 10)?;
        let hit = hits
            .iter()
            .find(|h| h.qualified_name == q)
            .ok_or("missing target")?;
        assert_eq!(hit.caller_count, n);
    }
    let sql = t3_rustgraph::query::unresolved_counts_sql("", true);
    let plan = db
        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?
        .query_map(["[]", ""], |r| r.get::<_, String>(3))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    assert!(
        plan.iter()
            .any(|s| s.contains("SEARCH e USING INDEX idx_cg_edges_dst_name"))
            && !plan.iter().any(|s| s.starts_with("SCAN e ")
                || s == "SCAN e"
                || s.starts_with("SCAN cg_edges")),
        "{plan:?}"
    );
    assert!(
        plan.iter()
            .any(|s| s.contains("idx_cg_edges_unresolved_imports")),
        "{plan:?}"
    );
    db.execute_batch("DROP INDEX idx_cg_edges_unresolved_imports; DROP INDEX idx_cg_edges_wt_dst_nn; CREATE INDEX idx_cg_edges_wt_dst ON cg_edges(worktree_id,dst_symbol_id)")?;
    let ro =
        CodeGraph::open_readonly_offline(&f.hub, &Identity::bind(&f.root)?)?.ok_or("offline")?;
    assert_eq!(ro.search("needle", None, None, 1)?[0].caller_count, 1);
    let indexes = || {
        db.query_row("SELECT count(*) FROM sqlite_master WHERE name IN ('idx_cg_edges_wt_dst_nn','idx_cg_edges_unresolved_imports')",[],|r|r.get::<_,i64>(0))
    };
    assert_eq!(indexes()?, 0);
    f.sync()?;
    assert_eq!(indexes()?, 2);
    Ok(())
}

#[test]
fn m1_c2_body_edit_reuses_summary() -> Result {
    let f = Fixture::new()?;
    f.put("a.rs", "pub fn needle() {} pub fn second() {}")?;
    let db = Connection::open(f.sync()?.db_path())?;
    let snapshot = || {
        db.query_row("SELECT json_array(total_symbols,total_edges,hub_symbols_json,computed_at_ms),
        (SELECT json_group_array(json_array(symbol_id,rank,fan_in,community_id,computed_at_ms) ORDER BY symbol_id) FROM cg_pagerank)
        FROM cg_hook_summary",[],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?)))
    };
    db.execute_batch("UPDATE cg_hook_summary SET computed_at_ms=-1")?;
    let before = snapshot()?;
    f.put("entry.rs", "pub fn entry() { let _a=123; needle(); }")?;
    let g = f.sync()?;
    assert_eq!(g.status()?.symbol_count, 3);
    assert_eq!(before, snapshot()?);
    f.put("entry.rs", "pub fn entry() { needle(); second(); }")?;
    let g = f.sync()?;
    let after = snapshot()?;
    assert_ne!(before.0, after.0);
    assert_ne!(before.1, after.1);
    assert_eq!(g.callers("second", 1, 10)?.len(), 1);
    assert_eq!(g.project_skeleton(5, 5)?.total_edges, 2);
    db.execute_batch(
        "CREATE TRIGGER keep_edges BEFORE DELETE ON cg_edges
        BEGIN SELECT RAISE(ABORT,'isolated function changed bindings'); END;",
    )?;
    f.put(
        "entry.rs",
        "pub fn entry() { needle(); second(); } fn isolated() -> u32 { 42 }",
    )?;
    assert_eq!(f.sync()?.project_skeleton(5, 5)?.total_symbols, 4);
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM cg_pagerank", [], |r| r
            .get::<_, i64>(0))?,
        4
    );
    Ok(())
}

#[test]
fn m1_c2_edge_order_independent_hash() -> Result {
    let f = Fixture::new()?;
    f.put(
        "entry.rs",
        "pub fn entry() { needle(); } fn second() { needle(); }",
    )?;
    let db = Connection::open(f.sync()?.db_path())?;
    let hash = || {
        db.query_row(
            "SELECT value FROM cg_meta WHERE key='pagerank_graph_hash'",
            [],
            |r| r.get::<_, String>(0),
        )
    };
    let before = hash()?;
    // Equal destinations leave rowid as the tie breaker even for an index scan.
    db.execute_batch(
        "CREATE TEMP TABLE reversed AS SELECT * FROM cg_edges ORDER BY id DESC;
        DELETE FROM cg_edges; UPDATE reversed SET id=NULL;",
    )?;
    assert_eq!(
        db.execute(
            "INSERT INTO cg_edges SELECT * FROM reversed ORDER BY rowid",
            []
        )?,
        2
    );
    db.execute_batch(
        "DELETE FROM cg_meta WHERE key IN ('pagerank_version','pagerank_graph_hash')",
    )?;
    f.sync()?;
    assert_eq!(hash()?, before);
    assert_eq!(before.len(), 32);
    Ok(())
}
