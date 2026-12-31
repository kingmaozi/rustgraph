use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
use t3_rustgraph::{
    context::*,
    resident::{GraphSnapshot, MemoryBudget},
    *,
};
type R<T = ()> = Result<T, Box<dyn std::error::Error>>;
struct Repo(RustGraph, Arc<GraphSnapshot>, PathBuf);
impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.2);
    }
}
impl Repo {
    fn new(files: &[(&str, &str)]) -> R<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "rg20-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let root = dir.join("repo");
        for (p, s) in files {
            let file = root.join(p);
            fs::create_dir_all(file.parent().ok_or("parent")?)?;
            fs::write(file, s)?;
        }
        let id = t3_core::VerifiedProjectIdentity::bind(&root)?;
        let (g, _) = RustGraph::open_or_sync(&dir.join("hub"), &id)?;
        let snap = g
            .build_resident_snapshot(&MemoryBudget::default())?
            .ok_or("snapshot")?;
        Ok(Self(g, snap, dir))
    }
    fn callers(&self, n: &str) -> R<Vec<EdgeHit>> {
        let a = self.0.callers(n, 1, 50)?;
        assert_eq!(a, self.1.callers(n, 1, 50));
        Ok(a)
    }
    fn out(&self, n: &str) -> R<Vec<EdgeHit>> {
        let a = self.0.callees(n, 1, 50)?;
        assert_eq!(a, self.1.callees(n, 1, 50));
        Ok(a)
    }
}
#[test]
fn fields() -> R {
    let r = Repo::new(&[
        (
            "a.rs",
            "pub struct DispatchCtx { pub remark_write_rejected: bool } pub enum Status { Ready, Pending(u32) }",
        ),
        (
            "a.tsx",
            "export interface RenderConfig { generationMode: string } type Options = { retryCount: number }; class Page { titleText: string; action = () => 1; }",
        ),
        (
            "a.go",
            "package a\ntype Options struct { Base; RetryBudget int }",
        ),
        (
            "a.py",
            "@dataclass\nclass Settings:\n max_retries: int = 3\nclass Row(TypedDict):\n label_text: str\nclass Other:\n active_flag: bool",
        ),
    ])?;
    for (q, sig) in [
        (
            "DispatchCtx::remark_write_rejected",
            "pub remark_write_rejected: bool",
        ),
        ("Status::Ready", "Ready"),
        ("Status::Pending", "Pending(u32)"),
        ("RenderConfig.generationMode", "generationMode: string"),
        ("Options.retryCount", "retryCount: number"),
        ("Page.titleText", "titleText: string"),
        ("Options.RetryBudget", "RetryBudget int"),
        ("Settings.max_retries", "max_retries: int = 3"),
        ("Row.label_text", "label_text: str"),
        ("Other.active_flag", "active_flag: bool"),
    ] {
        let n = q.rsplit(['.', ':']).next().ok_or("name")?;
        let a = r.0.search(n, None, None, 50)?;
        assert_eq!(a, r.1.search(n, None, None, 50));
        assert!(
            a.iter().any(|x| x.kind == "field"
                && x.qualified_name == q
                && x.signature == sig
                && (!sig.starts_with("pub ") || x.visibility == "pub")),
            "{q}: {a:?}"
        );
    }
    assert!(
        r.0.search("action", None, None, 50)?
            .iter()
            .any(|x| x.kind == "function")
    );
    assert!(
        r.out("Options")?
            .iter()
            .any(|e| e.edge_kind == "extends" && e.dst_name == "Base")
    );
    Ok(())
}
#[test]
fn guard() -> R {
    let r = Repo::new(&[
        ("Cargo.toml", "[workspace]\nmembers=['a','b']"),
        ("a/Cargo.toml", "[package]\nname='a'\nversion='0.1.0'"),
        (
            "b/Cargo.toml",
            "[package]\nname='b'\nversion='0.1.0'\n[dependencies]\na={path='../a'}",
        ),
        (
            "a/src/lib.rs",
            "pub struct DispatchCtx {\n pub remark_write_rejected: bool,\n pub id:u64,pub name:String,pub data:Vec<u8> }",
        ),
        (
            "b/src/lib.rs",
            "use a::DispatchCtx;\nfn guard(ctx:&DispatchCtx){\n if !ctx.remark_write_rejected {}\n let _=(ctx.id,ctx.name,ctx.data,ctx.type,ctx.value,ctx.len,ctx.err,ctx.ok,ctx.ctx,ctx.req,ctx.res); ctx.method_name(); }",
        ),
    ])?;
    for n in [
        "remark_write_rejected",
        "DispatchCtx::remark_write_rejected",
    ] {
        assert!(
            r.callers(n)?.iter().any(|e| e.edge_kind == "references"
                && e.src_rel_path == "b/src/lib.rs"
                && e.line == 3
                && e.dst_symbol_id.is_some()),
            "{n}"
        );
    }
    assert_eq!(
        r.out("guard")?
            .iter()
            .filter(|e| e.edge_kind == "references")
            .count(),
        1
    );
    let changes = vec![ChangedRange {
        rel_path: "a/src/lib.rs".into(),
        old_line_start: 2,
        old_line_end: 2,
        new_line_start: 2,
        new_line_end: 2,
        kind: DiffChangeKind::Modified,
    }];
    let req = ReviewBriefRequest {
        changes: changes.clone(),
        ..Default::default()
    };
    let store = ContextView::Store(&r.0);
    let resident = ContextView::Resident(&r.1);
    let symbol = "DispatchCtx::remark_write_rejected";
    let ctx = ContextRequestV2 {
        symbols: vec![symbol.into()],
        ..Default::default()
    };
    assert_eq!(context_pack(store, &ctx)?, context_pack(resident, &ctx)?);
    let blast = BlastRequest {
        targets: vec![symbol.into()],
        ..Default::default()
    };
    assert_eq!(
        blast_radius_and_siblings(store, &blast)?,
        blast_radius_and_siblings(resident, &blast)?
    );
    assert_eq!(r.0.impact(symbol, 2)?, r.1.impact(symbol, 2));
    let b = review_brief(store, None, &req)?;
    assert_eq!(b, review_brief(resident, None, &req)?);
    assert!(
        b.unmodified_callers
            .iter()
            .any(|c| c.symbol == "guard" && c.edge_kind == "references"),
        "{b:?}"
    );
    let mut baseline = req;
    baseline.base_files.insert("a/src/lib.rs".into(),"pub struct DispatchCtx {\n pub remark_write_rejected: Option<bool>,\n pub id:u64,pub name:String,pub data:Vec<u8> }".into());
    let compared = review_brief(store, None, &baseline)?;
    assert_eq!(compared, review_brief(resident, None, &baseline)?);
    assert!(
        compared
            .unmodified_callers
            .iter()
            .any(|c| c.symbol == "guard" && c.edge_kind == "references"),
        "{compared:?}"
    );
    let i: ImpactBetweenRequest = serde_json::from_value(serde_json::json!({"changes":changes}))?;
    let a = impact_between(None, store, &i)?;
    assert_eq!(a, impact_between(None, resident, &i)?);
    assert!(
        a.obligations
            .iter()
            .any(|o| o.kind == ObligationKind::CallerUpdate && o.target_path == "b/src/lib.rs")
    );
    Ok(())
}
#[test]
fn rust_values() -> R {
    let r = Repo::new(&[
        (
            "src/lib.rs",
            "mod util; mod mod_a; fn helper(){}\nfn use_it(){ items.map(helper);\n items.and_then(crate::util::parse_row);\n let f = mod_a::handler;\n let a = &[mod_a::handler, helper];\n let b=Hooks { on_done: helper }; }\nfn hidden(helper:i32){let x=helper;} fn local(){let helper=1; items.map(helper);} fn closure(){items.map(|helper|{let x=helper;});}\nstatic FNS: &[fn()]= &[mod_a::handler,helper];",
        ),
        ("src/util.rs", "pub fn parse_row(){}"),
        ("src/mod_a.rs", "pub fn handler(){}"),
    ])?;
    for (n, count) in [("helper", 4), ("parse_row", 1), ("handler", 3)] {
        let a = r.callers(n)?;
        assert_eq!(
            a.iter()
                .filter(|e| e.edge_kind == "references" && e.dst_symbol_id.is_some())
                .count(),
            count,
            "{n} {a:?}"
        );
        assert!(
            a.iter()
                .all(|e| matches!(e.src_name.as_str(), "use_it" | "FNS"))
        );
    }
    Ok(())
}
#[test]
fn js_values() -> R {
    let r = Repo::new(&[
        (
            "main.js",
            r#"function realFn(){} function defaultCb(){} function fnA(){} function fnB(){} function fallbackExec(){} function fallbackNullish(){} function transformItem(){}
export const aliasFn = realFn;
export { realFn as reExported };
async function run(cb = defaultCb){let x=ok ? fnA : fnB; let y=deps.exec || fallbackExec; let z=deps.exec ?? fallbackNullish; items.map(transformItem); await import('./lazy.js');}
function hidden(defaultCb){return ok ? defaultCb : null;}
function local(){const realFn=1;let y=realFn; items.map(transformItem=>items.map(transformItem)); let s="realFn"; let t=`realFn`; // realFn
}"#,
        ),
        ("lazy.js", "export function lazy(){}"),
    ])?;
    for n in [
        "realFn",
        "defaultCb",
        "fnA",
        "fnB",
        "fallbackExec",
        "fallbackNullish",
        "transformItem",
    ] {
        let a = r.callers(n)?;
        assert_eq!(
            a.iter()
                .filter(|e| e.edge_kind == "references" && e.dst_symbol_id.is_some())
                .count(),
            if n == "realFn" { 2 } else { 1 },
            "{n} {a:?}"
        );
        assert!(a.iter().all(|e| e.line < 5));
    }
    let a = r.out("run")?;
    assert!(
        a.iter()
            .any(|e| e.edge_kind == "imports" && e.dst_rel_path.as_deref() == Some("lazy.js")),
        "{a:?}"
    );
    Ok(())
}
#[test]
fn lines() -> R {
    let r = Repo::new(&[(
        "a.rs",
        "fn target_step(){}\nfn orchestrate(){\n target_step();\n target_step();\n}",
    )])?;
    let a = r.callers("target_step")?;
    let b = r.out("orchestrate")?;
    for edges in [&a, &b] {
        assert_eq!(edges.iter().map(|e| e.line).collect::<Vec<_>>(), [3, 4]);
    }
    for (f, edges) in [
        (
            format_callers_markdown as fn(&[EdgeHit], usize) -> String,
            a,
        ),
        (format_callees_markdown, b),
    ] {
        assert!(f(&edges, 0).contains("a.rs:3,4"));
        assert!(f(&edges[..1], 0).contains("a.rs:3"));
    }
    Ok(())
}

#[test]
fn scoped_values_and_members() -> R {
    let r = Repo::new(&[
        (
            "lib.ts",
            "export interface First { checkedFlag: boolean } export interface Second { checkedFlag: boolean } export function transform(){}",
        ),
        (
            "app.ts",
            r#"import {First,transform as handler} from './lib';
function useTyped(c: First, cb = handler) { if(c.checkedFlag) {} items.map(handler);
 items.map(handler); }
function missing(c) { if(c.checkedFlag) {} items.map(ghost); }
function shadows() { try {} catch(handler) { items.map(handler); } for (const handler of items) { items.map(handler); } }
function nested() { if (ok) { var handler = 1; } items.map(handler); }
function hidden({handler}){items.map(handler);}
function other(){items.map(testOnly);}
"#,
        ),
        ("other.ts", "export function ghost(){}"),
        ("tests/app.ts", "export function testOnly(){}"),
        (
            "src/lib.rs",
            "fn helper(){} fn arm(x:Option<i32>){match x {Some(helper)=>arr.map(helper),_=>()}} fn looped(){for helper in xs {arr.map(helper);}}",
        ),
    ])?;
    for q in ["helper", "ghost", "testOnly", "Second.checkedFlag"] {
        assert!(r.callers(q)?.is_empty(), "{q} {:?}", r.callers(q)?);
    }
    let hits = r.callers("First.checkedFlag")?;
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].src_name, "useTyped");
    let hits = r.callers("transform")?;
    assert_eq!(hits.len(), 2, "{hits:?}");
    assert!(
        hits.iter()
            .all(|e| e.src_name == "useTyped" && e.dst_symbol_id.is_some())
    );
    Ok(())
}

#[test]
fn reextract_and_refresh_sites() -> R {
    let r = Repo::new(&[(
        "a.rs",
        "struct A { enabled_flag: bool }\nfn leaf(){}\nfn run(){leaf();\nleaf();}",
    )])?;
    let id = t3_core::VerifiedProjectIdentity::bind(r.2.join("repo"))?;
    let hub = r.2.join("hub");
    let db = rusqlite::Connection::open(r.0.db_path())?;
    db.execute_batch(
        "DELETE FROM cg_meta WHERE key='extractor_rev'; DELETE FROM cg_symbols WHERE kind='field';",
    )?;
    let (g, _) = RustGraph::open_or_sync(&hub, &id)?;
    assert_eq!(g.search("enabled_flag", None, Some("field"), 50)?.len(), 1);
    assert_eq!(
        db.query_row(
            "SELECT value FROM cg_meta WHERE key='extractor_rev'",
            [],
            |row| row.get::<_, String>(0)
        )?,
        "1"
    );
    fs::write(
        r.2.join("repo/a.rs"),
        "struct A { enabled_flag: bool }\nfn leaf(){}\nfn run(){leaf();\n\nleaf();\nleaf();}",
    )?;
    let (g, _) = RustGraph::open_or_sync(&hub, &id)?;
    let snap = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("snapshot")?;
    let a = g.callers("leaf", 1, 50)?;
    assert_eq!(a, snap.callers("leaf", 1, 50));
    assert_eq!(a.iter().map(|e| e.line).collect::<Vec<_>>(), [3, 5, 6]);
    assert_eq!(g.impact("leaf", 1)?, snap.impact("leaf", 1));
    Ok(())
}

#[test]
fn t3_1_rust_helper_suppression_in_file_and_cross_crate_tests() -> R {
    let r = Repo::new(&[
        (
            "crates/core/src/mcp.rs",
            "pub fn handle_mcp() {}\n#[cfg(test)]\nmod tests {\n    use super::*;\n    fn call_tool_req() { handle_mcp(); }\n    #[test]\n    fn handles_bad_req() { call_tool_req(); }\n    #[tokio::test(flavor = \"multi_thread\")]\n    async fn rejects_empty_name() { call_tool_req(); }\n}\n",
        ),
        (
            "crates/app/tests/mcp_integration.rs",
            "fn call_tool_req() { handle_mcp(); }\n#[test]\nfn end_to_end_mcp() { call_tool_req(); }\n",
        ),
    ])?;
    let changed = ["crates/core/src/mcp.rs".to_string()];
    let store = select_minimal_tests(ContextView::Store(&r.0), &[], &changed, None, 10)?;
    let resident = select_minimal_tests(ContextView::Resident(&r.1), &[], &changed, None, 10)?;
    assert_eq!(store, resident, "{store:?} vs {resident:?}");
    let names: Vec<&str> = store
        .selected_tests
        .iter()
        .filter_map(|s| s.test_symbol.as_deref())
        .collect();
    assert_eq!(names.len(), 3, "{names:?}");
    for want in [
        "tests::handles_bad_req",
        "tests::rejects_empty_name",
        "end_to_end_mcp",
    ] {
        assert!(names.contains(&want), "missing {want} in {store:?}");
    }
    assert!(
        !names.iter().any(|n| n.ends_with("call_tool_req")),
        "helper call_tool_req must not be selected as a test: {store:?}"
    );
    Ok(())
}

#[test]
fn t3_2_multi_file_js_test_recall_and_contract_script() -> R {
    let imp = |name: &str| {
        format!("import {{ gen }} from '../src/gen'; export function {name}() {{ gen(); }}")
    };
    let r = Repo::new(&[
        ("src/gen.ts", "export function gen() { return 1; }"),
        ("src/other.ts", "export function other() { return 2; }"),
        ("tests/a.test.ts", &imp("testA")),
        ("tests/b.spec.mjs", &imp("testB")),
        ("test/c.mjs", &imp("testC")),
        ("tests/d.test.mts", &imp("testD")),
        ("scripts/test-gen-contract.mjs", &imp("testContract")),
        (
            "tests/unrelated.test.ts",
            "import { other } from '../src/other'; export function testU() { other(); }",
        ),
    ])?;
    let changed = ["src/gen.ts".to_string()];
    let store = select_minimal_tests(ContextView::Store(&r.0), &[], &changed, None, 10)?;
    let resident = select_minimal_tests(ContextView::Resident(&r.1), &[], &changed, None, 10)?;
    assert_eq!(store, resident, "{store:?} vs {resident:?}");
    let paths: Vec<&str> = store
        .selected_tests
        .iter()
        .map(|s| s.rel_path.as_str())
        .collect();
    for want in [
        "tests/a.test.ts",
        "tests/b.spec.mjs",
        "test/c.mjs",
        "tests/d.test.mts",
        "scripts/test-gen-contract.mjs",
    ] {
        assert!(paths.contains(&want), "missing {want} in {store:?}");
    }
    assert!(
        !paths.contains(&"tests/unrelated.test.ts"),
        "unrelated test must not be pulled: {store:?}"
    );
    Ok(())
}

fn r20t4_git(p: &std::path::Path, args: &[&str]) -> R<String> {
    let out = std::process::Command::new("git")
        .current_dir(p)
        .args([
            "-c",
            "user.name=fixture",
            "-c",
            "user.email=test@example.org",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()?;
    assert!(
        out.status.success(),
        "{args:?} {:?}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(String::from_utf8(out.stdout)?.trim().into())
}

fn r20t4_history(root: &std::path::Path, files: &[String], n: usize) -> R {
    if !root.join(".git").exists() {
        r20t4_git(root, &["init"])?;
    }
    for _ in 0..n {
        for name in files {
            let f = root.join(name);
            fs::create_dir_all(f.parent().ok_or("parent")?)?;
            let mut s = fs::read_to_string(&f).unwrap_or_else(|_| {
                if name.ends_with("mcp.rs") {
                    "pub fn handle_mcp() {}".to_string()
                } else {
                    "fixture".to_string()
                }
            });
            s.push('\n');
            fs::write(f, s)?;
        }
        r20t4_git(root, &["add", "-A"])?;
        let tree = r20t4_git(root, &["write-tree"])?;
        let parent = r20t4_git(root, &["rev-list", "--all", "-1"])?;
        let mut args = vec!["commit-tree", &tree, "-m", "fixture"];
        if !parent.is_empty() {
            args.extend(["-p", &parent]);
        }
        let id = r20t4_git(root, &args)?;
        r20t4_git(root, &["update-ref", "HEAD", &id])?;
    }
    Ok(())
}

#[test]
fn t4_1_cochange_large_commit_decay_and_hf_floor() -> R {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "rg20t4-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let root = dir.join("repo");
    fs::create_dir_all(&root)?;
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(dir.clone());
    // 4x 45-file feature commits: mcp.rs + test-contract.mjs + 43 fillers.
    let mut big45 = vec![
        "crates/core/src/mcp.rs".to_string(),
        "scripts/test-contract.mjs".to_string(),
    ];
    big45.extend((0..43).map(|i| format!("fill45/f{i:02}.md")));
    r20t4_history(&root, &big45, 4)?;
    // 4x 3-file small commits: mcp.rs + router.rs + 1 filler.
    r20t4_history(
        &root,
        &[
            "crates/core/src/mcp.rs".to_string(),
            "crates/core/src/router.rs".to_string(),
            "fill3.md".to_string(),
        ],
        4,
    )?;
    // 4x 160-file reformat commits: mcp.rs + reformat.md + 158 fillers.
    let mut huge160 = vec![
        "crates/core/src/mcp.rs".to_string(),
        "docs/reformat.md".to_string(),
    ];
    huge160.extend((0..158).map(|i| format!("fill160/f{i:03}.md")));
    r20t4_history(&root, &huge160, 4)?;
    let id = t3_core::VerifiedProjectIdentity::bind(&root)?;
    let (g, _) = RustGraph::open_or_sync(&dir.join("hub"), &id)?;
    let snap = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("snapshot")?;
    let seeds = ["crates/core/src/mcp.rs".to_string()];
    let store = cochange_peers(ContextView::Store(&g), &seeds, 100)?;
    let resident = cochange_peers(ContextView::Resident(&snap), &seeds, 100)?;
    assert_eq!(store, resident, "{store:?} vs {resident:?}");
    let find = |p: &str| store.iter().find(|h| h.peer_path == p);
    let router = find("crates/core/src/router.rs").expect("router.rs peer");
    let contract = find("scripts/test-contract.mjs").expect("test-contract peer");
    assert_eq!(router.co_commits, 4, "{router:?}");
    assert_eq!(contract.co_commits, 4, "{contract:?}");
    assert!(
        router.weight > contract.weight,
        "small-commit peer must outweigh 45-file peer: {router:?} vs {contract:?}"
    );
    assert!(
        contract.weight >= 0.25,
        "45-file high-frequency peer must stay >= 0.25: {contract:?}"
    );
    assert!(
        find("docs/reformat.md").is_none(),
        ">150-file reformat commit must be filtered: {store:?}"
    );
    Ok(())
}

#[test]
fn restore_prelude_calls() -> R {
    let caller = "use crate::shadow::*; fn run(){Option::custom();}";
    let shadow = "pub struct Option; impl Option { pub fn custom() {} }";
    let r = Repo::new(&[
        ("src/lib.rs", "mod caller; mod shadow;"),
        ("src/caller.rs", caller),
    ])?;
    let root = r.2.join("repo");
    fs::write(root.join("src/shadow.rs"), shadow)?;
    let (g, _) = RustGraph::open_or_sync(
        &r.2.join("hub"),
        &t3_core::VerifiedProjectIdentity::bind(root)?,
    )?;
    let cold = Repo::new(&[
        ("src/lib.rs", "mod caller; mod shadow;"),
        ("src/caller.rs", caller),
        ("src/shadow.rs", shadow),
    ])?;
    let hits = cold.callers("Option::custom")?;
    assert!(
        hits.iter()
            .any(|e| e.dst_symbol_id.is_some() && e.src_name == "run"),
        "{hits:?}"
    );
    assert_eq!(g.callers("Option::custom", 1, 50)?, hits);
    Ok(())
}

#[test]
fn distinct_scoped_sites() -> R {
    let r = Repo::new(&[(
        "a.rs",
        "struct A; struct B; impl A{fn search(&self){}} impl B{fn search(&self){}} fn alpha()->A{A} fn beta()->B{B}\nfn run(){alpha().search();beta().search();\nbeta().search();}",
    )])?;
    for (target, lines) in [("A::search", vec![2]), ("B::search", vec![2, 3])] {
        let hits = r.callers(target)?;
        assert_eq!(
            hits.iter().map(|e| e.line).collect::<Vec<_>>(),
            lines,
            "{hits:?}"
        );
    }
    Ok(())
}

#[test]
fn sites_do_not_starve_calls() -> R {
    let r = Repo::new(&[(
        "a.rs",
        &format!(
            "fn target(){{}} fn middle(){{target();}} fn refs(){{\n{} }} fn real(){{middle();}}",
            "items.map(middle);\n".repeat(105)
        ),
    )])?;
    let a = r.0.impact("target", 2)?;
    assert_eq!(a, r.1.impact("target", 2));
    assert!(
        a.affected_symbols
            .iter()
            .any(|e| e.depth == 2 && e.src_name == "real")
    );
    Ok(())
}

#[test]
fn field_fingerprints() -> R {
    let make = |note: &str, ty: &str| {
        Repo::new(&[(
            "a.rs",
            &format!(
                "// {note}\npub struct DispatchCtx {{\n pub remark_write_rejected: {ty},\n}}\nfn guard(c: DispatchCtx){{if c.remark_write_rejected {{}}}}"
            ),
        )])
    };
    let h = make("new", "bool")?;
    let b = make("old", "bool")?;
    let old = make("old", "Option<bool>")?;
    let symbol = "DispatchCtx::remark_write_rejected";
    let changes = vec![ChangedRange {
        rel_path: "a.rs".into(),
        old_line_start: 1,
        old_line_end: 4,
        new_line_start: 1,
        new_line_end: 4,
        kind: DiffChangeKind::Modified,
    }];
    for (head, base, prev) in [
        (
            ContextView::Store(&h.0),
            ContextView::Store(&b.0),
            ContextView::Store(&old.0),
        ),
        (
            ContextView::Resident(&h.1),
            ContextView::Resident(&b.1),
            ContextView::Resident(&old.1),
        ),
    ] {
        let req: ImpactBetweenRequest =
            serde_json::from_value(serde_json::json!({"changes":changes}))?;
        let a = impact_between(Some(base), head, &req)?;
        assert!(
            !a.changed_symbols.iter().any(|s| s.kind == "field")
                && !a.obligations.iter().any(|o| o.source_symbol == symbol),
            "{a:?}"
        );
        let audit = check_arch_rules(head, Some(prev), &ArchRuleSet::default())?;
        assert!(
            audit
                .violations
                .iter()
                .any(|v| v.rule == "public_api_guard" && v.symbol.as_deref() == Some(symbol)),
            "{audit:?}"
        );
        let brief = review_brief(
            head,
            Some(prev),
            &ReviewBriefRequest {
                changes: changes.clone(),
                ..Default::default()
            },
        )?;
        assert!(
            brief
                .incremental_arch_alerts
                .iter()
                .any(|v| v.rule == "public_api_guard" && v.symbol.as_deref() == Some(symbol)),
            "{brief:?}"
        );
        let checks = verify_anchors(
            head,
            &[AnchorProbe {
                rel_path: "a.rs".into(),
                symbol: Some(symbol.into()),
                prev_file_sha: None,
                prev_sig_fp: None,
                prev_body_fp: None,
            }],
        )?;
        assert!(checks[0].current_sig_fp.is_some(), "{checks:?}");
    }
    Ok(())
}
