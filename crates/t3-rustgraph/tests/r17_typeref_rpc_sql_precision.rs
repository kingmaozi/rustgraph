//! Mixed-language declaration, contract and incremental binding regressions.
use rusqlite::{Connection, OpenFlags};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use t3_core::VerifiedProjectIdentity as Identity;
use t3_rustgraph::CodeGraph;
use t3_rustgraph::resident::MemoryBudget;
use t3_rustgraph::{
    ArchRuleSet, ContextRequestV3, ReviewBriefRequest, check_arch_rules,
    context::{ChangedRange, ContextView, DiffChangeKind},
    context_pack_v3, review_brief, select_minimal_tests,
};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

struct TempRoot {
    path: PathBuf,
}

impl TempRoot {
    fn new(label: &str) -> Result<Self> {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "r17-{label}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir)?;
        Ok(Self { path: dir })
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_file(path: &Path, content: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, content)?;
    Ok(())
}

fn run_git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output()?;
    if !out.status.success() {
        return Err(format!(
            "git {args:?} failed in {}: {}",
            dir.display(),
            String::from_utf8_lossy(&out.stderr)
        )
        .into());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}
fn parity(g: &CodeGraph, targets: &[&str], files: &[&str]) -> Result {
    let snap = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("missing snapshot")?;
    for q in targets {
        let hits = g.search(q, None, None, 10)?;
        assert!(hits.iter().any(|s| s.name == *q), "{q}");
        assert_eq!(hits, snap.search(q, None, None, 10), "{q}");
        assert_eq!(g.callers(q, 2, 50)?, snap.callers(q, 2, 50), "{q}");
        assert_eq!(g.callees(q, 2, 50)?, snap.callees(q, 2, 50), "{q}");
        assert_eq!(g.impact(q, 2)?, snap.impact(q, 2), "{q}");
    }
    assert_eq!(g.project_skeleton(24, 24)?, snap.project_skeleton(24, 24));
    let store = ContextView::Store(g);
    let mem = ContextView::Resident(&snap);
    let req = ContextRequestV3 {
        symbols: targets.iter().map(|s| s.to_string()).collect(),
        files: files.iter().map(|s| s.to_string()).collect(),
        ..Default::default()
    };
    assert_eq!(context_pack_v3(store, &req)?, context_pack_v3(mem, &req)?);
    let rules = ArchRuleSet {
        max_file_lines: Some(4),
        ..Default::default()
    };
    assert_eq!(
        check_arch_rules(store, None, &rules)?,
        check_arch_rules(mem, None, &rules)?
    );
    assert_eq!(
        select_minimal_tests(store, &[], &req.files, None, 8)?,
        select_minimal_tests(mem, &[], &req.files, None, 8)?
    );
    let brief = ReviewBriefRequest {
        changes: req
            .files
            .into_iter()
            .map(|rel_path| ChangedRange {
                rel_path,
                old_line_start: 1,
                old_line_end: 15,
                new_line_start: 1,
                new_line_end: 15,
                kind: DiffChangeKind::Modified,
            })
            .collect(),
        ..Default::default()
    };
    assert_eq!(
        review_brief(store, None, &brief)?,
        review_brief(mem, None, &brief)?
    );
    let blast = BlastRequest {
        targets: req.symbols,
        ..Default::default()
    };
    assert_eq!(
        blast_radius_and_siblings(store, &blast)?,
        blast_radius_and_siblings(mem, &blast)?
    );
    let diff = ImpactBetweenRequest {
        changes: brief.changes,
        ..Default::default()
    };
    assert_eq!(
        impact_between(None, store, &diff)?,
        impact_between(None, mem, &diff)?
    );
    Ok(())
}
use t3_rustgraph::{
    ImpactBetweenRequest,
    context::{BlastRequest, blast_radius_and_siblings},
    impact_between,
};

impl TempRoot {
    fn sync(&self, repo: &str) -> Result<CodeGraph> {
        let hub = self.path.join("state");
        fs::create_dir_all(&hub)?;
        Ok(CodeGraph::open_or_sync(&hub, &Identity::bind(self.path.join(repo))?)?.0)
    }
    fn put(&self, path: &str, src: &str) -> Result {
        write_file(&self.path.join("repo").join(path), src)
    }
}
fn count(g: &CodeGraph, predicate: &str) -> Result<i64> {
    let c = Connection::open_with_flags(g.db_path(), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    Ok(
        c.query_row(&format!("SELECT count(*) FROM {predicate}"), [], |r| {
            r.get(0)
        })?,
    )
}
fn recall(g: &CodeGraph, file: &str, old: &str, target: &str, client: &str) -> Result {
    let view = ContextView::Store(g);
    let req = ReviewBriefRequest {
        budget_bytes: 8192,
        changes: vec![ChangedRange {
            rel_path: file.into(),
            old_line_start: 1,
            old_line_end: 10,
            new_line_start: 1,
            new_line_end: 10,
            kind: DiffChangeKind::Modified,
        }],
        base_files: [(file.into(), old.into())].into(),
        ..Default::default()
    };
    let brief = review_brief(view, None, &req)?;
    assert!(
        brief
            .unmodified_callers
            .iter()
            .any(|h| h.rel_path == client && h.target_symbol == target),
        "{brief:?}"
    );
    assert!(
        brief
            .unresolved_obligations
            .iter()
            .all(|o| o.target_path != "noise.ts")
    );
    let report = impact_between(
        None,
        view,
        &ImpactBetweenRequest {
            changes: req.changes,
            base_files: req.base_files,
            ..Default::default()
        },
    )?;
    assert!(
        report
            .unresolved_obligations
            .iter()
            .any(|o| o.target_path == client && o.source_symbol == target),
        "{report:?}"
    );
    let blast = blast_radius_and_siblings(
        view,
        &BlastRequest {
            targets: vec![target.into()],
            ..Default::default()
        },
    )?;
    assert!(blast.affected_files.iter().any(|p| p == client));
    Ok(())
}

#[test]
fn composite_types_and_incremental_shadow() -> Result {
    let w = TempRoot::new("types")?;
    w.put("src/dto/nested.rs","pub struct Widget { pub id:u32 } pub enum State { Ready } pub trait Render {} pub struct Error;")?;
    w.put(
        "src/dto/mod.rs",
        "pub use self::nested::{Widget, State, Render, Error};",
    )?;
    w.put("src/lib.rs",r#"use crate::dto::{Widget,State,Render,Error};
pub type Output = Option<Vec<crate::dto::nested::Widget>>;
struct Link<T: Render>{ next:Option<Box<Link<T>>>, data:&'static [Widget], state:(State,T) }
enum Event { Done(Widget), Failed{reason: Error} }
fn parse<T:Render>(arg:&[Widget], f:fn(State)->Error)->Result<Output, Error> where T:Render { let v: *const Widget; }
fn missing(v: UnknownWidget, db:ExternalConn, conn:Connection){}"#)?;
    w.put("model/types.ts","export interface Card { id:number } export type Flags = { ok:boolean }; export interface Record<T> { value:T }")?;
    w.put(
        "model/index.ts",
        "export type { Card } from './types'; export * from './types';",
    )?;
    w.put("view.ts",r#"import type {Card} from './model'; import {type Flags,Record} from './model'; import * as ns from './model';
export interface View<T> extends Record<Flags> { items: readonly (Card | T)[]; run(x:Card):Promise<ns.Flags> }
export type List = Partial<Card & Flags> | [ns.Card,Flags];
export const show = (c:Card): Promise<Record<ns.Flags>> => c;"#)?;
    let g = w.sync("repo")?;
    let total = count(&g, "cg_edges WHERE edge_kind='type_ref'")?;
    let resolved = count(
        &g,
        "cg_edges WHERE edge_kind='type_ref' AND dst_symbol_id IS NOT NULL",
    )?;
    assert!(resolved * 10 >= total * 7, "{resolved}/{total}");
    assert_eq!(
        count(
            &g,
            "cg_edges WHERE edge_kind='type_ref' AND dst_name IN ('Vec','Option','Promise','Partial','Box','T','Result')"
        )?,
        0
    );
    assert_eq!(
        count(
            &g,
            "cg_edges WHERE edge_kind='type_ref' AND dst_name IN ('UnknownWidget','ExternalConn','Connection') AND dst_symbol_id IS NULL"
        )?,
        3
    );
    assert_eq!(
        count(
            &g,
            "cg_edges WHERE edge_kind='type_ref' AND dst_symbol_id=src_symbol_id"
        )?,
        0
    );
    for (scope, path) in [
        ("crate::dto::nested::Widget", "src/dto/nested.rs"),
        ("ns.Card", "model/types.ts"),
        ("ns.Flags", "model/types.ts"),
        ("Record", "model/types.ts"),
        ("Error", "src/dto/nested.rs"),
        ("Render", "src/dto/nested.rs"),
        ("State", "src/dto/nested.rs"),
    ] {
        assert!(
            count(
                &g,
                &format!(
                    "cg_edges WHERE edge_kind='type_ref' AND dst_scope_rel='{scope}' AND dst_rel_path='{path}'"
                )
            )? > 0,
            "{scope}"
        );
    }
    assert!(
        g.callees("parse", 1, 25)?
            .iter()
            .all(|e| e.edge_kind != "type_ref")
    );
    parity(
        &g,
        &["Widget", "parse", "Card", "Flags", "show"],
        &["src/dto/nested.rs", "model/types.ts"],
    )?;
    for name in ["Widget", "State", "Render"] {
        recall(
            &g,
            "src/dto/nested.rs",
            "pub struct Widget; pub enum State { Init } pub trait Render {fn old();} pub struct Error;",
            name,
            "src/lib.rs",
        )?;
    }
    for name in ["Card", "Flags"] {
        recall(
            &g,
            "model/types.ts",
            "export interface Card{} export type Flags = string; export interface Record<T> { value:T }",
            name,
            "view.ts",
        )?;
    }
    drop(g);
    w.put("src/result.rs", "pub type Result<T,E> = (T,E);")?;
    let g = w.sync("repo")?;
    assert_eq!(
        count(
            &g,
            "cg_edges WHERE edge_kind='type_ref' AND dst_name='Result' AND dst_rel_path='src/result.rs'"
        )?,
        1
    );
    drop(g);
    fs::remove_file(w.path.join("repo/src/result.rs"))?;
    assert_eq!(
        count(
            &w.sync("repo")?,
            "cg_edges WHERE edge_kind='type_ref' AND dst_name='Result'"
        )?,
        0
    );
    Ok(())
}

const SERVICE: &str = r##"pub fn serve(k:&str){match k {"orders:billing:charge" | "memory:dream:run" => (), _ => ()} register("orders:list"); route("orders:save");}
pub const DDL:&str=r#"CREATE TEMP TABLE IF NOT EXISTS main.Orders(id int); CREATE VIEW recent AS SELECT * FROM Orders;"#;"##;

fn clients(w: &TempRoot) -> Result {
    w.put("service.rs", SERVICE)?;
    w.put("cli.rs",r#"fn cli(){send_rpc("orders:billing:charge");hub_rpc("orders:list");db("SELECT id FROM orders");}"#)?;
    w.put("client.ts",r#"export function load(){hubRpc("orders:billing:charge");invoke("memory:dream:run");db("UPDATE orders SET id=1");}"#)?;
    w.put("client.js", r#"function save(){sendRpc("orders:save");}"#)?;
    w.put(
        "job.py",
        "def job():\n    rpc_call('orders:list')\n    db('SELECT id FROM recent')\n",
    )?;
    w.put("worker.go","package worker\nfunc Work(){request_rpc(\"orders:list\"); db(`INSERT INTO orders VALUES(1)`)}")?;
    w.put("noise.ts",r#"function noise(){rpc("12:30:45");rpc("https://host");rpc("C:/file");rpc("x::y");rpc("hover:red");rpc("a:b:c:d");rpc("data:text");rpc(" a:b");console.log("CREATE TABLE ghost(id INT)");console.log("SELECT * FROM orders");}"#)
}
fn bound(g: &CodeGraph, caller: &str, key: &str) -> Result<Option<String>> {
    Ok(g.callees(caller, 1, 50)?
        .into_iter()
        .find(|e| e.dst_name == key)
        .ok_or_else(|| format!("missing {caller} -> {key}"))?
        .dst_rel_path)
}
#[test]
fn contracts_across_languages() -> Result {
    let w = TempRoot::new("sites")?;
    clients(&w)?;
    w.put("migration.ts","export const schema = `CREATE TABLE invoices(id int); CREATE TEMPORARY VIEW unpaid AS SELECT * FROM invoices;`;")?;
    w.put("batch.rs",r#"fn batch(){db.execute_batch("/*ddl*/ CREATE TABLE logbook(id int); INSERT INTO invoices VALUES(1); SELECT id FROM unpaid");}"#)?;
    let g = w.sync("repo")?;
    assert_eq!(count(&g, "cg_symbols WHERE kind IN ('table','view')")?, 0);
    assert_eq!(count(&g, "cg_contract_sites WHERE rel_path='noise.ts'")?, 0);
    assert_eq!(
        count(
            &g,
            "cg_edges WHERE edge_kind IN ('rpc_dispatch','sql_table') AND src_rel_path='noise.ts'"
        )?,
        0
    );
    assert_eq!(
        count(
            &g,
            "cg_edges WHERE edge_kind='rpc_dispatch' AND src_rel_path='service.rs'"
        )?,
        0
    );
    assert_eq!(
        count(
            &g,
            "cg_edges WHERE edge_kind='rpc_dispatch' AND dst_symbol_id IS NOT NULL"
        )?,
        7
    );
    assert_eq!(
        count(&g, "cg_contract_sites WHERE evidence_kind='sql_ddl'")?,
        5
    );
    assert_eq!(
        count(
            &g,
            "cg_edges WHERE dst_symbol_id=src_symbol_id AND edge_kind IN ('rpc_dispatch','sql_table')"
        )?,
        0
    );
    for (caller, key) in [
        ("cli", "orders"),
        ("load", "orders"),
        ("job", "recent"),
        ("Work", "orders"),
        ("save", "orders:save"),
        ("load", "memory:dream:run"),
        ("cli", "orders:billing:charge"),
    ] {
        assert_eq!(bound(&g, caller, key)?.as_deref(), Some("service.rs"));
    }
    assert_eq!(
        bound(&g, "batch", "unpaid")?.as_deref(),
        Some("migration.ts")
    );
    parity(
        &g,
        &[
            "serve", "DDL", "load", "cli", "job", "Work", "schema", "batch",
        ],
        &["service.rs", "migration.ts"],
    )?;
    recall(
        &g,
        "service.rs",
        "pub fn serve(k:&str){} pub const DDL:&str=\"CREATE TABLE orders(old int)\";",
        "serve",
        "client.ts",
    )?;
    recall(
        &g,
        "service.rs",
        "pub fn serve(k:&str){} pub const DDL:&str=\"CREATE TABLE orders(old int)\";",
        "DDL",
        "cli.rs",
    )?;
    recall(
        &g,
        "migration.ts",
        "export const schema = `CREATE TABLE invoices(old int);`;",
        "schema",
        "batch.rs",
    )?;
    drop(g);
    w.put("schema.sql", "CREATE TABLE Orders (id int);")?;
    w.put("second.rs", r#"fn other(){handle("orders:list");}"#)?;
    let g = w.sync("repo")?;
    assert_eq!(bound(&g, "cli", "orders:list")?, None);
    assert_eq!(bound(&g, "cli", "orders")?.as_deref(), Some("schema.sql"));
    recall(
        &g,
        "schema.sql",
        "CREATE TABLE Orders(old int);",
        "Orders",
        "client.ts",
    )?;
    drop(g);
    fs::remove_file(w.path.join("repo/schema.sql"))?;
    w.put("second.rs", r#"fn other(){handle("orders:other");}"#)?;
    let g = w.sync("repo")?;
    assert_eq!(
        bound(&g, "cli", "orders:list")?.as_deref(),
        Some("service.rs")
    );
    assert_eq!(bound(&g, "cli", "orders")?.as_deref(), Some("service.rs"));
    drop(g);
    w.put(
        "service.rs",
        &SERVICE
            .replace("orders:list", "orders:next")
            .replace("Orders", "Archived"),
    )?;
    let g = w.sync("repo")?;
    assert_eq!(bound(&g, "cli", "orders:list")?, None);
    assert_eq!(bound(&g, "cli", "orders")?, None);
    drop(g);
    fs::remove_file(w.path.join("repo/service.rs"))?;
    let g = w.sync("repo")?;
    assert_eq!(bound(&g, "cli", "orders:billing:charge")?, None);
    assert_eq!(bound(&g, "job", "recent")?, None);
    Ok(())
}

#[test]
fn upgrade_and_offline_are_separate() -> Result {
    let w = TempRoot::new("upgrade")?;
    clients(&w)?;
    let path = w.sync("repo")?.db_path().to_owned();
    let db = Connection::open(&path)?;
    db.execute_batch("UPDATE cg_meta SET value='16' WHERE key='extractor_version';UPDATE cg_meta SET value='12' WHERE key='edge_resolver_version'; DELETE FROM cg_edges WHERE edge_kind='rpc_dispatch';")?;
    drop(db);
    let bytes = fs::read(&path)?;
    let id = Identity::bind(w.path.join("repo"))?;
    let ro = CodeGraph::open_readonly_offline(&w.path.join("state"), &id)?.ok_or("offline")?;
    assert!(ro.is_read_only());
    drop(ro);
    assert_eq!(fs::read(&path)?, bytes);
    for ext in ["sqlite-wal", "sqlite-shm"] {
        assert!(!path.with_extension(ext).exists());
    }
    let g = w.sync("repo")?;
    assert_eq!(
        count(
            &g,
            "cg_meta WHERE (key='extractor_version' AND value GLOB '17*') OR (key='edge_resolver_version' AND value='14') OR (key='schema_version' AND value='3')"
        )?,
        3
    );
    assert_eq!(
        bound(&g, "cli", "orders:list")?.as_deref(),
        Some("service.rs")
    );
    Ok(())
}

#[test]
fn shared_providers_remain_isolated() -> Result {
    let w = TempRoot::new("shared")?;
    let repo = w.path.join("repo");
    fs::create_dir_all(&repo)?;
    run_git(&repo, &["init", "-q"])?;
    run_git(
        &repo,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "--allow-empty",
            "-m",
            "init",
        ],
    )?;
    clients(&w)?;
    let base = w.sync("repo")?;
    let changed = SERVICE
        .replace("serve", "dispatch")
        .replace("DDL", "MIGRATION");
    for slot in ["one", "two"] {
        run_git(
            &repo,
            &[
                "worktree",
                "add",
                "--detach",
                "--no-checkout",
                "-q",
                &format!("../{slot}"),
                "HEAD",
            ],
        )?;
        let dir = w.path.join(slot);
        for f in [
            "cli.rs",
            "client.ts",
            "client.js",
            "job.py",
            "worker.go",
            "noise.ts",
        ] {
            fs::copy(repo.join(f), dir.join(f))?;
        }
        write_file(&dir.join("service.rs"), &changed)?;
        let g = w.sync(slot)?;
        parity(&g, &["dispatch", "MIGRATION", "cli"], &["service.rs"])?;
        assert!(
            g.callers("dispatch", 1, 30)?
                .iter()
                .any(|e| e.src_name == "cli")
        );
    }
    assert!(count(&base, "cg_wt_shares WHERE rel_path='service.rs'")? >= 2);
    fs::remove_file(w.path.join("one/service.rs"))?;
    let g = w.sync("one")?;
    assert_eq!(bound(&g, "cli", "orders:list")?, None);
    assert_eq!(bound(&g, "cli", "orders")?, None);
    let other = w.sync("two")?;
    assert_eq!(
        bound(&other, "cli", "orders:list")?.as_deref(),
        Some("service.rs")
    );
    assert!(
        other
            .callers("MIGRATION", 1, 30)?
            .iter()
            .any(|e| e.src_name == "cli")
    );
    assert!(
        base.callers("serve", 1, 30)?
            .iter()
            .any(|e| e.src_name == "cli")
    );
    Ok(())
}

#[test]
fn ddl_owners_and_deleted_contracts() -> Result {
    let w = TempRoot::new("ddl")?;
    w.put(
        "schema.py",
        "SETUP = \"\"\"CREATE TABLE catalog(id int);\"\"\"\n",
    )?;
    w.put(
        "cache.go",
        "package cache\nconst CacheDDL = `CREATE TEMP VIEW cache AS SELECT * FROM catalog`",
    )?;
    w.put(
        "read.ts",
        "export function read(){db('SELECT * FROM cache JOIN catalog ON true');rpc('cache:load');}",
    )?;
    let old = r#"pub fn register_cache(){register("cache:load");}"#;
    w.put("register.rs", old)?;
    let g = w.sync("repo")?;
    assert_eq!(bound(&g, "read", "cache")?.as_deref(), Some("cache.go"));
    assert_eq!(bound(&g, "read", "catalog")?.as_deref(), Some("schema.py"));
    parity(
        &g,
        &["CacheDDL", "SETUP", "read"],
        &["cache.go", "schema.py"],
    )?;
    drop(g);
    fs::remove_file(w.path.join("repo/register.rs"))?;
    let g = w.sync("repo")?;
    assert_eq!(bound(&g, "read", "cache:load")?, None);
    let req = ReviewBriefRequest {
        changes: vec![ChangedRange {
            rel_path: "register.rs".into(),
            old_line_start: 1,
            old_line_end: 1,
            new_line_start: 0,
            new_line_end: 0,
            kind: DiffChangeKind::Deleted,
        }],
        base_files: [("register.rs".into(), old.into())].into(),
        ..Default::default()
    };
    let report = review_brief(ContextView::Store(&g), None, &req)?;
    assert!(
        report
            .unresolved_obligations
            .iter()
            .any(|o| o.target_path == "read.ts"
                && o.contract_key.as_deref() == Some("rpc:cache:load")),
        "{report:?}"
    );
    Ok(())
}

#[test]
fn ambiguity_and_external_type_paths() -> Result {
    let w = TempRoot::new("ambiguous")?;
    w.put("one.rs", "pub struct Shared;")?;
    w.put("two.rs", "pub struct Shared;")?;
    w.put(
        "lib.rs",
        "use vendor::Error; fn check<T>(x:Shared,a:Error,b:vendor::Result<T>,c:std::vec::Vec<T>){}",
    )?;
    w.put("one.ts", "export interface User {}")?;
    w.put("two.ts", "export interface User {}")?;
    w.put("use.ts", "function checkUser(user:User){}")?;
    let g = w.sync("repo")?;
    for name in ["Shared", "User", "Error", "Result"] {
        assert_eq!(
            count(
                &g,
                &format!(
                    "cg_edges WHERE edge_kind='type_ref' AND dst_name='{name}' AND dst_symbol_id IS NULL"
                )
            )?,
            1,
            "{name}"
        );
    }
    assert_eq!(
        count(
            &g,
            "cg_edges WHERE edge_kind='type_ref' AND dst_name IN ('T','Vec')"
        )?,
        0
    );
    Ok(())
}

#[test]
fn inline_module_and_late_view() -> Result {
    let w = TempRoot::new("nested")?;
    w.put(
        "src/lib.rs",
        "mod api; pub fn run(x:crate::api::model::Payload){}",
    )?;
    w.put("src/api.rs", "pub mod model { pub struct Payload; }")?;
    w.put("stats.sql", "CREATE VIEW stats AS SELECT * FROM Totals;")?;
    w.put("ui.tsx","import type {Item} from './types'; export function Ui(x:ReadonlyArray<Item>){return <div/>}")?;
    w.put("types.ts", "export interface Item { id:number }")?;
    let g = w.sync("repo")?;
    assert_eq!(
        count(
            &g,
            "cg_edges WHERE dst_name='Payload' AND edge_kind='type_ref' AND dst_rel_path='src/api.rs'"
        )?,
        1
    );
    assert_eq!(
        count(
            &g,
            "cg_edges WHERE dst_name='Item' AND edge_kind='type_ref' AND dst_rel_path='types.ts'"
        )?,
        1
    );
    assert_eq!(bound(&g, "stats", "Totals")?, None);
    drop(g);
    w.put(
        "schema.rs",
        "static SETUP:&str=\"CREATE TABLE totals(id int)\";",
    )?;
    let g = w.sync("repo")?;
    assert_eq!(bound(&g, "stats", "Totals")?.as_deref(), Some("schema.rs"));
    Ok(())
}

#[test]
fn production_contracts_exclude_mock_providers() -> Result {
    let w = TempRoot::new("production")?;
    w.put("schema.rs",r#"pub const INDEX:&str="CREATE VIRTUAL TABLE IF NOT EXISTS documents USING fts5(body); CREATE TABLE jobs(id int);";
pub fn serve(){register("jobs:list");}"#)?;
    w.put("tests/mock_schema.rs",r#"fn mock(){db("CREATE TABLE jobs(id int); CREATE TABLE fake(id int);");register("jobs:list");register("mock:only");}"#)?;
    w.put("tests/mock.sql", "CREATE TABLE jobs(id int);")?;
    for (path, name) in [("client.ts", "runJobs"), ("tests/client.ts", "testJobs")] {
        w.put(path,&format!(r#"export function {name}(){{db("SELECT * FROM documents JOIN jobs ON true JOIN fake ON true");invoke("jobs:list");invoke("mock:only");}}"#))?;
    }
    w.put(
        "words.rs",
        r#"const VERBS:&str="SELECT INSERT UPDATE DELETE REPLACE WITH ALTER";"#,
    )?;
    let g = w.sync("repo")?;
    assert_eq!(
        count(
            &g,
            "cg_edges WHERE edge_kind='sql_table' AND src_rel_path='words.rs'"
        )?,
        0
    );
    for caller in ["runJobs", "testJobs"] {
        for key in ["documents", "jobs", "jobs:list"] {
            assert_eq!(
                bound(&g, caller, key)?.as_deref(),
                Some("schema.rs"),
                "{caller} {key}"
            );
        }
    }
    for key in ["fake", "mock:only"] {
        assert_eq!(bound(&g, "runJobs", key)?, None);
        assert_eq!(
            bound(&g, "testJobs", key)?.as_deref(),
            Some("tests/mock_schema.rs")
        );
    }
    parity(
        &g,
        &["serve", "INDEX", "runJobs", "testJobs"],
        &["schema.rs"],
    )?;
    drop(g);
    w.put(
        "other.rs",
        r#"fn duplicate(){db("CREATE TABLE jobs(id int);");register("jobs:list");}"#,
    )?;
    let g = w.sync("repo")?;
    for caller in ["runJobs", "testJobs"] {
        for key in ["jobs", "jobs:list"] {
            assert_eq!(bound(&g, caller, key)?, None, "{caller} {key}");
        }
    }
    Ok(())
}

fn overlay_fixture(shared: bool) -> Result<TempRoot> {
    let w = TempRoot::new("mask")?;
    let repo = w.path.join("repo");
    let dto = "pub struct Reply { pub err: Option<Error> }";
    let error = "pub struct Error;";
    w.put("src/dto.rs", dto)?;
    w.put("src/error.rs", error)?;
    run_git(&repo, &["init", "-q"])?;
    run_git(&repo, &["add", "src"])?;
    run_git(
        &repo,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-m",
            "fixture",
        ],
    )?;
    drop(w.sync("repo")?);
    for name in ["two", "one"] {
        run_git(
            &repo,
            &[
                "worktree",
                "add",
                "--detach",
                "-q",
                &format!("../{name}"),
                "HEAD",
            ],
        )?;
        if shared {
            let root = w.path.join(name);
            write_file(&root.join("src/dto.rs"), &format!("// shared\n{dto}"))?;
            write_file(&root.join("src/other.rs"), error)?;
            drop(w.sync(name)?);
        }
    }
    Ok(w)
}
fn mask_case(shared: bool) -> Result {
    let w = overlay_fixture(shared)?;
    let root = w.path.join("one/src");
    if shared {
        let g = w.sync("two")?;
        assert_eq!(count(&g, "cg_wt_shares WHERE rel_path='src/dto.rs'")?, 2);
        assert_eq!(
            count(
                &g,
                "cg_edges WHERE worktree_id GLOB 's*' AND src_rel_path='src/dto.rs' AND dst_name='Error' AND dst_symbol_id IS NULL"
            )?,
            1
        );
        fs::remove_file(root.join("other.rs"))?;
    }
    fs::remove_file(root.join("error.rs"))?;
    let g = w.sync("one")?;
    assert_eq!(g.status()?.edge_count, 0, "inherited type_ref leaked");
    assert_eq!(g.project_skeleton(10, 10)?.total_edges, 0);
    assert!(g.callers("Error", 1, 10)?.is_empty());
    parity(&g, &["Reply"], &["src/dto.rs"])?;
    drop(g);
    assert_eq!(w.sync("two")?.status()?.edge_count, 1);
    write_file(&root.join("error.rs"), "pub struct Error;")?;
    let g = w.sync("one")?;
    assert_eq!(g.status()?.edge_count, 1);
    assert!(
        g.callers("Error", 1, 10)?
            .iter()
            .any(|e| e.src_name == "Reply" && e.dst_symbol_id.is_some())
    );
    parity(&g, &["Reply", "Error"], &["src/dto.rs"])?;
    drop(g);
    let mut base = w.sync("repo")?;
    base.prune_worktrees(&Default::default())?;
    for table in [
        "cg_files",
        "cg_symbols",
        "cg_edges",
        "cg_type_facts",
        "cg_wt_shares",
    ] {
        assert_eq!(
            count(&base, &format!("{table} WHERE worktree_id<>''"))?,
            0,
            "{table}"
        );
    }
    Ok(())
}
#[test]
fn r2_empty_base_mask() -> Result {
    mask_case(false)
}
#[test]
fn r2_empty_shared_mask() -> Result {
    mask_case(true)
}

fn deletion_case(
    path: &str,
    old: &str,
    other: &str,
    live: &str,
    key: &str,
    affected: bool,
) -> Result {
    let w = TempRoot::new("deletion")?;
    w.put(path, old)?;
    w.put(other, live)?;
    w.put(
        "client.ts",
        r#"export function read(){db("SELECT id, amount FROM orders");invoke("orders:list");}"#,
    )?;
    let base = w
        .sync("repo")?
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("baseline")?;
    fs::remove_file(w.path.join("repo").join(path))?;
    let g = w.sync("repo")?;
    let snap = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("snapshot")?;
    let (store, mem) = (ContextView::Store(&g), ContextView::Resident(&snap));
    let req = ReviewBriefRequest {
        changes: vec![ChangedRange {
            rel_path: path.into(),
            old_line_start: 1,
            old_line_end: 1,
            new_line_start: 0,
            new_line_end: 0,
            kind: DiffChangeKind::Deleted,
        }],
        base_files: [(path.into(), old.into())].into(),
        ..Default::default()
    };
    let brief = review_brief(store, None, &req)?;
    assert_eq!(brief, review_brief(mem, None, &req)?);
    let diff = ImpactBetweenRequest {
        changes: req.changes,
        base_files: req.base_files,
        ..Default::default()
    };
    let report = impact_between(None, store, &diff)?;
    assert_eq!(report, impact_between(None, mem, &diff)?);
    for r in [
        report,
        impact_between(Some(ContextView::Resident(&base)), store, &diff)?,
    ] {
        assert_eq!(
            r.unresolved_obligations
                .iter()
                .filter(|o| o.priority == "critical"
                    && o.target_path == "client.ts"
                    && o.kind == t3_rustgraph::ObligationKind::ContractConsumerUpdate
                    && o.contract_key.as_deref() == Some(key))
                .count(),
            usize::from(affected),
            "{r:?}"
        );
        if affected {
            assert_eq!(r.risk_level, "high");
        }
    }
    assert_eq!(
        brief
            .unmodified_callers
            .iter()
            .any(|c| c.rel_path == "client.ts"),
        affected,
        "{brief:?}"
    );
    assert_eq!(
        brief
            .unresolved_obligations
            .iter()
            .any(|o| o.target_path == "client.ts"
                && o.priority == "critical"
                && o.contract_key.as_deref() == Some(key)),
        affected
    );
    if affected {
        assert_eq!(brief.risk_level, "high");
    }
    Ok(())
}
const ORDERS: &str = "CREATE TABLE orders(id INT, amount INT);";
const BOOT: &str = r#"pub const INIT: &str = "CREATE TABLE IF NOT EXISTS orders(id INT);";"#;
const RPC: &str = r#"pub fn route_a(){register("orders:list");}"#;
#[test]
fn r2_remove_authority() -> Result {
    deletion_case(
        "schema.sql",
        ORDERS,
        "bootstrap.rs",
        BOOT,
        "sql:orders",
        true,
    )
}
#[test]
fn r2_remove_duplicate_rpc() -> Result {
    deletion_case(
        "svc_a.rs",
        RPC,
        "svc_b.rs",
        &RPC.replace("route_a", "route_b"),
        "rpc:orders:list",
        true,
    )
}
#[test]
fn r2_remove_shadowed() -> Result {
    deletion_case(
        "bootstrap.rs",
        BOOT,
        "schema.sql",
        ORDERS,
        "sql:orders",
        false,
    )?;
    deletion_case(
        "tests/mock.rs",
        RPC,
        "svc_b.rs",
        &RPC.replace("route_a", "route_b"),
        "rpc:orders:list",
        false,
    )
}

#[test]
fn r2_remove_duplicate_sql() -> Result {
    deletion_case(
        "svc_a.rs",
        BOOT,
        "svc_b.rs",
        &BOOT.replace("INIT", "OTHER"),
        "sql:orders",
        true,
    )
}
