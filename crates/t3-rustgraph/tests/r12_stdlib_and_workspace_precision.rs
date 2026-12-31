use std::{fs, path::PathBuf};
use t3_core::VerifiedProjectIdentity as Identity;
use t3_rustgraph::{context::*, *};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
// Keep the RO latency sample independent of concurrent fixture rebuilds.
static INDEX_LOAD: std::sync::RwLock<()> = std::sync::RwLock::new(());
struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl Temp {
    fn new() -> Result<Self> {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let p = std::env::temp_dir().join(format!(
            "r12-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir(&p)?;
        Ok(Self(p))
    }
    fn repo(&self) -> PathBuf {
        self.0.join("repo")
    }
    fn write(&self, file: &str, source: &str) -> Result {
        let path = self.repo().join(file);
        fs::create_dir_all(path.parent().ok_or("parent")?)?;
        fs::write(path, source)?;
        Ok(())
    }
    fn sync(&self) -> Result<RustGraph> {
        Ok(RustGraph::open_or_sync(&self.0.join("hub"), &Identity::bind(self.repo())?)?.0)
    }
}
fn check(lang: Language, path: &str, code: &str, imports: usize, expected: &[&str]) -> Result {
    let edges = extract::extract_file("", path, lang, code)?.edges;
    assert_eq!(
        edges
            .iter()
            .filter(|e| e.edge_kind == EdgeKind::Imports)
            .count(),
        imports,
        "{edges:?}"
    );
    let calls = edges
        .iter()
        .filter(|e| e.edge_kind == EdgeKind::Calls)
        .map(|e| e.dst_name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(calls, expected, "{path}");
    Ok(())
}
#[test]
fn node_bindings() -> Result {
    check(
        Language::TypeScript,
        "a.ts",
        r#"
import fs from 'node:fs'; import * as path from 'node:path';
import assert from 'node:assert'; import {test as it} from 'node:test';
import {createHash} from 'node:crypto'; import {rmSync} from 'fs';
const {readFileSync:read}=require('node:fs'); const bare=require('fs');
function f(){fs.promises.readFile();path.join();assert.equal();assert.strict.equal();it();createHash();rmSync();read();bare.writeFileSync();structuredClone();s.toLowerCase();Array.isArray();customObj.equal();x.repeat<T>();}
"#,
        8,
        &["equal", "repeat"],
    )?;
    check(
        Language::JavaScript,
        "b.js",
        "import fs from './fs'; import {test} from 'test'; export {foo} from 'node:fs';function structuredClone(){} function f(){fs.readFile();structuredClone();test();foo();}",
        3,
        &["fs.readFile", "structuredClone", "test", "foo"],
    )?;
    check(
        Language::JavaScript,
        "local.js",
        "import {rmSync} from 'node:fs'; import {rmSync} from './local'; function run(structuredClone){rmSync(); structuredClone();}",
        2,
        &["rmSync", "structuredClone"],
    )?;
    check(
        Language::Tsx,
        "c.tsx",
        "import fs from 'fs'; function f(fs){fs.readFile();fs.promises.readFile();}",
        1,
        &["fs.readFile", "readFile"],
    )
}
#[test]
fn python_bindings() -> Result {
    check(
        Language::Python,
        "a.py",
        r#"import os.path, json as j, tempfile, unittest
from pathlib import Path
from subprocess import run
from unittest.mock import patch as mock
def f():
    os.path.exists("")
    os.path.join("")
    j.loads("")
    tempfile.TemporaryDirectory()
    unittest.mock.patch()
    mock()
    run()
    p = Path(".")
    p.read_text()
    other.loads()
"#,
        7,
        &["loads"],
    )?;
    check(
        Language::Python,
        "b.py",
        "from .os import run\nimport json\nimport my_json as json\ndef open(): pass\ndef f():\n    run()\n    json.loads()\n    open()\n",
        3,
        &["run", "json.loads", "open"],
    )?;
    check(
        Language::Python,
        "c.py",
        "import os\nfrom .helpers import *\ndef f():\n    os.path.exists()\n    open()\n",
        2,
        &["exists", "open"],
    )?;
    check(
        Language::Python,
        "local.py",
        "import os\ndef os(): pass\ndef f():\n    os.path.exists()\n    os()\n",
        1,
        &["exists", "os"],
    )?;
    check(
        Language::Python,
        "d.py",
        "import os\ndef f(os):\n    os.path.exists()\n    os.run()\n",
        1,
        &["exists", "os.run"],
    )
}
fn workspace() -> Result<Temp> {
    let f = Temp::new()?;
    f.write(
        "Cargo.toml",
        "[workspace]\nmembers=[\"core-lib\",\"bridge\",\"client\"]",
    )?;
    for p in ["core-lib", "bridge", "client"] {
        f.write(
            &format!("{p}/Cargo.toml"),
            &format!("[package]\nname = \"{p}\"\nversion = \"0.1.0\""),
        )?;
    }
    f.write("core-lib/src/lib.rs",r#"pub struct RustGraph;
pub type CodeGraph = RustGraph;
pub enum View<'a>{Store(&'a RustGraph)}
impl RustGraph{pub fn open_or_sync()->Result<(Self,usize),Error>{loop{}} pub fn open_readonly_offline()->Result<Option<Self>,Error>{loop{}} pub fn search(&self){} pub fn callers(&self){} pub fn db_path(&self){}}
"#)?;
    f.write("bridge/src/lib.rs","use core_lib::RustGraph as G; pub type Via = G; pub type Direct = core_lib::RustGraph; pub type Wrong = RustGraph; use core_lib as lib; pub type ViaModule = lib::RustGraph;")?;
    f.write("client/src/lib.rs","use bridge::{Via,Direct,Wrong,ViaModule}; use core_lib::RustGraph as Alias;
fn run(a:&Alias,b:Via,c:&Direct){a.search();b.db_path();c.callers();Alias::open_or_sync();Via::open_or_sync();Direct::open_or_sync();}
fn bad(w:Wrong){w.search();RustGraph::open_or_sync();}
fn module(m:ViaModule){m.search();}")?;
    f.write("client/tests/api.rs","use bridge::Direct; #[test] fn test_api(){let (g,_)=Direct::open_or_sync()?;g.search();g.db_path();}")?;
    f.write("core-lib/tests/api.rs","use core_lib::*;
#[test] fn test_graph(){let (graph,_)=CodeGraph::open_or_sync()?;graph.search();let g=RustGraph::open_readonly_offline()?.unwrap();g.callers();}
fn check(g:&CodeGraph){g.db_path();}
fn view(v:View){match v{View::Store(g)=>g.search()}}
fn closure(){let sync=||RustGraph::open_or_sync();sync()?.0.db_path();}")?;
    Ok(f)
}
fn resolved(g: &RustGraph) -> Result<Vec<String>> {
    let c = rusqlite::Connection::open(g.db_path())?;
    let mut stmt=c.prepare("SELECT src_rel_path||':'||line||':'||dst_name||':'||s.qualified_name FROM cg_edges e JOIN cg_symbols s ON s.id=e.dst_symbol_id WHERE edge_kind='calls' AND dst_rel_path='core-lib/src/lib.rs' ORDER BY 1")?;
    Ok(stmt
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}
#[test]
fn aliases_and_factories() -> Result {
    let _load = INDEX_LOAD.read().map_err(|_| "fixture lock")?;
    let f = workspace()?;
    let g = f.sync()?;
    let hits = resolved(&g)?;
    for (path, n) in [
        ("client/src/lib.rs:2:", 6),
        ("client/src/lib.rs:3:", 0),
        ("client/src/lib.rs:4:", 1),
        ("client/tests/api.rs:", 3),
        ("core-lib/tests/api.rs:2:", 4),
        ("core-lib/tests/api.rs:3:", 1),
        ("core-lib/tests/api.rs:4:", 1),
        ("core-lib/tests/api.rs:5:", 2),
    ] {
        assert_eq!(
            hits.iter().filter(|x| x.starts_with(path)).count(),
            n,
            "{path} {hits:?}"
        );
    }
    let s = g
        .build_resident_snapshot(&resident::MemoryBudget::default())?
        .ok_or("snapshot")?;
    let callers = g.callers("RustGraph::search", 1, 50)?;
    assert!(
        callers
            .iter()
            .any(|e| e.src_rel_path == "client/tests/api.rs")
    );
    assert_eq!(
        serde_json::to_vec(&callers)?,
        serde_json::to_vec(&s.callers("RustGraph::search", 1, 50))?
    );
    let plan = |view| select_minimal_tests(view, &[], &["core-lib/src/lib.rs".into()], None, 10);
    let p = plan(ContextView::Store(&g))?;
    assert_eq!(
        serde_json::to_vec(&p)?,
        serde_json::to_vec(&plan(ContextView::Resident(&s))?)?
    );
    assert!(
        p.selected_tests
            .iter()
            .any(|t| t.rel_path.contains("/tests/") && t.evidence_reason == "direct_call")
    );
    Ok(())
}
#[test]
fn upgrade_and_readonly() -> Result {
    let _load = INDEX_LOAD.write().map_err(|_| "fixture lock")?;
    let f = workspace()?;
    let g = f.sync()?;
    let path = g.db_path().to_owned();
    drop(g);
    let c = rusqlite::Connection::open(&path)?;
    c.execute_batch("UPDATE cg_meta SET value='13' WHERE key='extractor_version'; UPDATE cg_meta SET value='10' WHERE key='edge_resolver_version'; UPDATE cg_edges SET dst_symbol_id=NULL,dst_rel_path=NULL WHERE edge_kind='calls';")?;
    drop(c);
    let stamp = || -> Result<_> {
        let m = fs::metadata(&path)?;
        Ok((
            m.len(),
            m.modified()?,
            fs::read_dir(path.parent().ok_or("parent")?)?.count(),
        ))
    };
    let before = stamp()?;
    let id = Identity::bind(f.repo())?;
    let mut times = Vec::new();
    for _ in 0..41 {
        let start = std::time::Instant::now();
        drop(RustGraph::open_readonly_offline(&f.0.join("hub"), &id)?.ok_or("old")?);
        times.push(start.elapsed());
        assert_eq!(before, stamp()?);
    }
    times.sort();
    assert!(times[38] < std::time::Duration::from_millis(5), "{times:?}");
    let g = f.sync()?;
    assert!(!resolved(&g)?.is_empty());
    let c = rusqlite::Connection::open(&path)?;
    for (key, want) in [
        ("extractor_version", "16"),
        ("edge_resolver_version", "12"),
        ("schema_version", "3"),
    ] {
        let v: String = c.query_row("SELECT value FROM cg_meta WHERE key=?1", [key], |r| {
            r.get(0)
        })?;
        assert_eq!(v.split(':').next(), Some(want));
    }
    Ok(())
}

#[test]
fn incremental_alias_retargeting_matches_cold_index() -> Result {
    let _load = INDEX_LOAD.read().map_err(|_| "fixture lock")?;
    let f = workspace()?;
    drop(f.sync()?);
    let lib = fs::read_to_string(f.repo().join("core-lib/src/lib.rs"))?;
    for (i, source) in [
        lib.replace("fn search", "fn renamed"),
        lib.clone(),
        lib.replace("RustGraph", "NewGraph"),
        lib,
    ]
    .iter()
    .enumerate()
    {
        f.write("core-lib/src/lib.rs", source)?;
        let warm = resolved(&f.sync()?)?;
        let cold =
            RustGraph::open_or_sync(&f.0.join(format!("cold{i}")), &Identity::bind(f.repo())?)?.0;
        assert_eq!(warm, resolved(&cold)?, "edit {i}");
    }
    Ok(())
}

#[test]
fn selector_follows_imported_alias_to_integration_test() -> Result {
    let _load = INDEX_LOAD.read().map_err(|_| "fixture lock")?;
    let f = workspace()?;
    fs::remove_file(f.repo().join("core-lib/tests/api.rs"))?;
    let g = f.sync()?;
    let s = g
        .build_resident_snapshot(&resident::MemoryBudget::default())?
        .ok_or("snapshot")?;
    let file = "core-lib/src/lib.rs".to_owned();
    let obligation = ChangeObligation {
        id: "open".into(),
        kind: ObligationKind::CallerUpdate,
        priority: "high".into(),
        source_path: file.clone(),
        source_symbol: "RustGraph::open_or_sync".into(),
        target_path: file.clone(),
        target_symbol: None,
        line: 0,
        reason: String::new(),
        satisfied: false,
        contract_key: None,
    };
    let plan = |view| {
        select_minimal_tests(
            view,
            std::slice::from_ref(&obligation),
            std::slice::from_ref(&file),
            None,
            10,
        )
    };
    let p = plan(ContextView::Store(&g))?;
    assert_eq!(
        serde_json::to_vec(&p)?,
        serde_json::to_vec(&plan(ContextView::Resident(&s))?)?
    );
    assert!(
        p.selected_tests
            .iter()
            .any(|t| t.rel_path == "client/tests/api.rs" && t.evidence_reason == "direct_call"),
        "{p:?}"
    );
    Ok(())
}

#[test]
fn variant_no_lexical_fallback() -> Result {
    let _load = INDEX_LOAD.read().map_err(|_| "fixture lock")?;
    let f = workspace()?;
    let remote = "pub struct Remote; impl Remote {pub fn spin(&self){}} pub fn free(){}";
    f.write("client/src/lib.rs","struct Local; impl Local {fn spin(&self){}} fn probe(poll:Poll){match poll { Poll::Ready(v)=>{v.spin();v.free();}, _=>{} }}")?;
    let path = "bridge/src/remote.rs";
    f.write(path, remote)?;
    let g = f.sync()?;
    let s = g
        .build_resident_snapshot(&Default::default())?
        .ok_or("snapshot")?;
    let c = rusqlite::Connection::open(g.db_path())?;
    assert_eq!(c.query_row("SELECT count(*) FROM cg_edges WHERE dst_scope_rel='@variant:Poll::Ready' AND dst_symbol_id IS NULL",[],|r|r.get::<_,i64>(0))?,2);
    let valid = g.callers("RustGraph::search", 1, 20)?;
    assert!(
        valid
            .iter()
            .any(|e| e.src_name == "view" && e.dst_symbol_id.is_some())
    );
    assert_eq!(
        serde_json::to_vec(&valid)?,
        serde_json::to_vec(&s.callers("RustGraph::search", 1, 20))?
    );
    for q in ["Local::spin", "Remote::spin", "free"] {
        let calls = g.callers(q, 1, 20)?;
        assert_eq!(
            serde_json::to_vec(&calls)?,
            serde_json::to_vec(&s.callers(q, 1, 20))?
        );
        assert!(calls.is_empty(), "{q} {calls:?}");
        let hits = g.search(q, None, None, 20)?;
        assert_eq!(
            serde_json::to_vec(&hits)?,
            serde_json::to_vec(&s.search(q, None, None, 20))?
        );
        assert!(
            hits.iter()
                .any(|h| h.qualified_name == q && h.caller_count == 0),
            "{q} {hits:?}"
        );
        let impact = g.impact(q, 2)?;
        assert_eq!(
            serde_json::to_vec(&impact)?,
            serde_json::to_vec(&s.impact(q, 2))?
        );
        assert!(impact.affected_symbols.is_empty(), "{q} {impact:?}");
    }
    drop(c);
    drop(g);
    fs::remove_file(f.repo().join(path))?;
    let g = f.sync()?;
    let s = g
        .build_resident_snapshot(&Default::default())?
        .ok_or("snapshot")?;
    let req = ReviewBriefRequest {
        changes: vec![ChangedRange {
            rel_path: path.into(),
            old_line_start: 0,
            old_line_end: 0,
            new_line_start: 0,
            new_line_end: 0,
            kind: DiffChangeKind::Deleted,
        }],
        base_files: [(path.into(), remote.into())].into(),
        ..Default::default()
    };
    let brief = review_brief(ContextView::Store(&g), None, &req)?;
    assert_eq!(
        serde_json::to_vec(&brief)?,
        serde_json::to_vec(&review_brief(ContextView::Resident(&s), None, &req)?)?
    );
    assert!(
        !brief.baseline_degraded && brief.unmodified_callers.is_empty(),
        "{brief:?}"
    );
    Ok(())
}

fn assert_search_targets(f: &Temp, step: usize, want: &[&str]) -> Result {
    let targets = |g: RustGraph| -> Result<Vec<String>> {
        let c = rusqlite::Connection::open(g.db_path())?;
        let mut stmt=c.prepare("SELECT coalesce(s.qualified_name,'missing') FROM cg_edges e LEFT JOIN cg_symbols s ON s.id=e.dst_symbol_id WHERE e.edge_kind='calls' AND e.dst_name LIKE '%search' ORDER BY e.src_rel_path,e.line")?;
        Ok(stmt
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    };
    let warm = targets(f.sync()?)?;
    let cold = targets(
        RustGraph::open_or_sync(
            &f.0.join(format!("fresh{step}")),
            &Identity::bind(f.repo())?,
        )?
        .0,
    )?;
    assert_eq!(cold, want, "cold {step}");
    assert_eq!(warm, cold, "incremental {step}");
    Ok(())
}
const GRAPHS: &str = "pub struct GraphA; pub struct GraphB; impl GraphA{pub fn search(&self){}} impl GraphB{pub fn search(&self){}}";
#[test]
fn variant_alias_reexport_switch() -> Result {
    let _load = INDEX_LOAD.read().map_err(|_| "fixture lock")?;
    let f = Temp::new()?;
    f.write(
        "src/lib.rs",
        "pub mod reexport;pub mod defs;pub mod aliases;mod consumer;",
    )?;
    f.write("src/defs.rs", GRAPHS)?;
    f.write("src/aliases.rs", "pub type Handle=crate::reexport::Active;")?;
    f.write(
        "src/consumer.rs",
        "use crate::aliases::Handle;fn call(g:&Handle){g.search();}",
    )?;
    for (i, name) in ["GraphA", "GraphB"].iter().enumerate() {
        f.write(
            "src/reexport.rs",
            &format!("pub use crate::defs::{name} as Active;"),
        )?;
        assert_search_targets(&f, i, &[&format!("{name}::search")])?;
    }
    Ok(())
}
#[test]
fn variant_alias_restored() -> Result {
    let _load = INDEX_LOAD.read().map_err(|_| "fixture lock")?;
    let f = Temp::new()?;
    f.write("src/lib.rs", "pub mod defs;pub mod aliases;mod consumer;")?;
    f.write("src/aliases.rs", "pub type Handle=crate::defs::RustGraph;")?;
    f.write(
        "src/consumer.rs",
        "use crate::aliases::Handle;fn call(g:&Handle){g.search();}",
    )?;
    f.write("src/impls.rs", "impl RustGraph{pub fn search(&self){}}")?;
    for (i, name) in ["RustGraph", "Other", "RustGraph"].iter().enumerate() {
        f.write("src/defs.rs", &format!("pub struct {name};"))?;
        assert_search_targets(
            &f,
            i,
            &[if i == 1 {
                "missing"
            } else {
                "RustGraph::search"
            }],
        )?;
    }
    Ok(())
}
#[test]
fn variant_cross_crate_retarget() -> Result {
    let _load = INDEX_LOAD.read().map_err(|_| "fixture lock")?;
    let f = Temp::new()?;
    f.write(
        "Cargo.toml",
        "[workspace]\nmembers=[\"bridge\",\"view\",\"client\",\"defs\"]",
    )?;
    for p in ["bridge", "view", "client", "defs"] {
        f.write(
            &format!("{p}/Cargo.toml"),
            &format!("[package]\nname = \"{p}\"\nversion = \"0.1.0\""),
        )?;
    }
    f.write("defs/src/lib.rs", GRAPHS)?;
    f.write(
        "view/src/lib.rs",
        "pub enum View<'a>{Store(&'a bridge::Target)}",
    )?;
    f.write(
        "client/src/lib.rs",
        "fn call(v:view::View){match v{view::View::Store(g)=>g.search()}}",
    )?;
    f.write(
        "client/src/other.rs",
        "use view::View;fn call(v:View){match v{View::Store(g)=>g.search()}}",
    )?;
    for (i, name) in ["GraphA", "GraphB"].iter().enumerate() {
        f.write(
            "bridge/src/lib.rs",
            &format!("pub use defs::{name} as Target;"),
        )?;
        assert_search_targets(&f, i, &[format!("{name}::search").as_str(); 2])?;
    }
    Ok(())
}

#[test]
fn qualified_alias_without_use_rebinds_incrementally() -> Result {
    let _load = INDEX_LOAD.read().map_err(|_| "fixture lock")?;
    let f = Temp::new()?;
    f.write(
        "src/lib.rs",
        "pub mod reexport;pub mod defs;pub mod aliases;mod consumer;pub type RootHandle=crate::reexport::Active;",
    )?;
    f.write(
        "src/defs.rs",
        "pub struct GraphA; pub struct GraphB; impl GraphA{pub fn search(&self){} pub fn open_or_sync(){}} impl GraphB{pub fn search(&self){} pub fn open_or_sync(){}}",
    )?;
    f.write("src/aliases.rs", "pub type Handle=crate::reexport::Active;")?;
    f.write(
        "src/consumer.rs",
        "fn call(g:&crate::aliases::Handle, r:&crate::RootHandle){g.search();crate::aliases::Handle::open_or_sync();r.search();}",
    )?;
    let calls = |g: RustGraph| -> Result<Vec<String>> {
        let c = rusqlite::Connection::open(g.db_path())?;
        let mut stmt = c.prepare("SELECT coalesce(s.qualified_name,'missing') FROM cg_edges e LEFT JOIN cg_symbols s ON s.id=e.dst_symbol_id WHERE e.edge_kind='calls' AND e.src_rel_path='src/consumer.rs' ORDER BY e.id")?;
        Ok(stmt
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    };
    for (i, name) in ["GraphA", "GraphB"].iter().enumerate() {
        f.write(
            "src/reexport.rs",
            &format!("pub use crate::defs::{name} as Active;"),
        )?;
        let warm = calls(f.sync()?)?;
        let cold = calls(
            RustGraph::open_or_sync(
                &f.0.join(format!("cold_sw_{i}")),
                &Identity::bind(f.repo())?,
            )?
            .0,
        )?;
        let want = vec![
            format!("{name}::search"),
            format!("{name}::open_or_sync"),
            format!("{name}::search"),
        ];
        assert_eq!(cold, want, "cold switch {i}");
        assert_eq!(warm, cold, "warm switch {i}");
    }

    let g = Temp::new()?;
    g.write("src/lib.rs", "pub mod defs;pub mod aliases;mod consumer;")?;
    g.write("src/aliases.rs", "pub type Handle=crate::defs::RustGraph;")?;
    g.write(
        "src/consumer.rs",
        "fn call(g:&crate::aliases::Handle){g.search();}",
    )?;
    g.write("src/impls.rs", "impl RustGraph{pub fn search(&self){}}")?;
    for (i, name) in ["RustGraph", "Other", "RustGraph"].iter().enumerate() {
        g.write("src/defs.rs", &format!("pub struct {name};"))?;
        assert_search_targets(
            &g,
            i,
            &[if i == 1 {
                "missing"
            } else {
                "RustGraph::search"
            }],
        )?;
    }
    Ok(())
}
