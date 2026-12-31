use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};
use t3_core::VerifiedProjectIdentity;
use t3_rustgraph::{context::*, resident::MemoryBudget, *};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
struct Repo(PathBuf);
impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
const CORE: &str = "crates/core-crate/src/lib.rs";
const APP: &str = "packages/app/src/lib.rs";
fn long(name: &str) -> String {
    format!(
        "pub fn {name}({}: usize) -> Option<usize>",
        "argument".repeat(25)
    )
}
fn fixture(n: u32) -> Result<(Repo, RustGraph)> {
    static ID: AtomicUsize = AtomicUsize::new(0);
    let dir = Repo(std::env::temp_dir().join(format!(
        "rg15-{}-{}",
        std::process::id(),
        ID.fetch_add(1, Ordering::Relaxed)
    )));
    fs::create_dir(&dir.0)?;
    let root = dir.0.join("repo");
    let write = |p: &str, s: &str| -> Result {
        let f = root.join(p);
        fs::create_dir_all(f.parent().ok_or("parent")?)?;
        fs::write(f, s)?;
        Ok(())
    };
    write(
        "Cargo.toml",
        r#"[workspace]
members=["crates/core-crate","packages/app","rust/crates/client"]"#,
    )?;
    for (path, name) in [
        ("crates/core-crate", "core-crate"),
        ("packages/app", "app"),
        ("rust/crates/client", "client"),
    ] {
        write(
            &format!("{path}/Cargo.toml"),
            &format!("[package]\nname=\"{name}\"\nversion=\"0.1.0\""),
        )?;
    }
    write(
        CORE,
        &format!(
            r#"pub fn generic<T>(v:T){{inspect({n});}}
pub struct Container<T>(T);
pub trait Interface<T>{{}}
pub fn constant<const N: usize>(){{}}
#[inline]
/// documentation
pub fn fast(){{}}
#[inline ( always )] pub fn faster(){{}}
mod nested {{ #[macro_export] macro_rules! make_id {{ () => {{ 1 }} }} }}
pub fn ordinary(){{}}
#[inline(never)] pub fn slow(){{}}
pub fn borrow<'a>(s:&'a str)->&'a str{{s}}
pub fn wrap(v:Vec<String>)->Option<usize>{{None}}
pub fn internal<T>(){{}}
fn first(){{internal();}}
fn second(){{internal();}}
{} {{None}}
mod macros;
mod amplifiers;
"#,
            long("wide")
        ),
    )?;
    write(
        "crates/core-crate/src/macros.rs",
        "#[macro_export] macro_rules! from_file { () => {42} }",
    )?;
    write(
        "packages/app/src/more.rs",
        "fn extra(){core_crate::from_file!();}",
    )?;
    for (p, invocation) in [
        (APP, "core_crate::make_id!()"),
        ("rust/crates/client/src/lib.rs", "make_id!()"),
    ] {
        let import = if p == APP {
            ""
        } else {
            "use core_crate::make_id;"
        };
        write(
            p,
            &format!(
                r#"use core_crate::{{generic,Container,Interface,constant,fast,faster,ordinary,slow,borrow,wrap}};
{import}
fn run<T:Interface<u8>>(v:Container<u8>){{generic(v);constant();fast();faster();ordinary();slow();borrow("s");wrap(v);{invocation};}}
"#
            ),
        )?;
    }
    write(
        "crates/core-crate/build.rs",
        "// cargo:rerun-if-changed=build.rs\n/* cargo::rerun-if-changed=foo */\nfn main(){}",
    )?;
    write("build.rs", "fn main(){}")?;
    write(
        "packages/app/build.rs",
        r#"fn main(){println!("cargo:rerun-if-changed=build.rs");}"#,
    )?;
    write(
        "apps/b/build.rs",
        r#"fn main(){println!("cargo::rerun-if-changed=src");}"#,
    )?;
    write(
        "apps/c/build.rs",
        r##"fn main(){println!(r#"cargo::rerun-if-changed=src"#);}"##,
    )?;
    write(
        "packages/app/src/use_wide.rs",
        &format!(
            "{} {{local();core_crate::wide({n})}}\nfn local(){{}}\nfn home(){{local();inspect({n});}}\nfn also(){{core_crate::wide({n});}}",
            long("entrypoint")
        ),
    )?;
    write(
        "rust/crates/client/src/legacy.rs",
        "#[macro_use] extern crate core_crate; fn legacy(){make_id!();}",
    )?;
    write(
        "crates/core-crate/src/amplifiers.rs",
        r#"#[inline(always)] pub fn combined<'a: 'b, 'b, T>(v:T) {}
pub fn lifetime<'a: 'b, 'b>(v: &'a str)-> &'b str {v}
pub type Alias<T> = Option<T>;
pub enum Choice<T> { Value(T) }
macro_rules! hidden { () => {42} }
"#,
    )?;
    write(
        "packages/app/src/types.rs",
        r#"struct Uses { value: Choice<i32> } fn consume(x: Alias<i32>){combined(x);lifetime("s");} use core_crate::amplifiers::{combined,lifetime,Choice,Alias};"#,
    )?;
    let mut bulk = format!("fn driver(){{ core_crate::wide({n}); }}\n");
    for i in 0..26 {
        bulk.push_str(&format!("fn edit{i}(){{let value={n};}}\n"));
    }
    write("packages/app/src/bulk.rs", &bulk)?;
    let (g, _) =
        RustGraph::open_or_sync(&dir.0.join("hub"), &VerifiedProjectIdentity::bind(&root)?)?;
    Ok((dir, g))
}
#[test]
fn audit() -> Result {
    let (_dir, g) = fixture(1)?;
    let snap = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("snap")?;
    let rules: ArchRuleSet =
        serde_json::from_str(r#"{"maxCrossCrateFanout":1,"checkBuildRsRerun":true}"#)?;
    let report = check_arch_rules(ContextView::Store(&g), None, &rules)?;
    assert_eq!(
        serde_json::to_value(&report)?,
        serde_json::to_value(check_arch_rules(
            ContextView::Resident(&snap),
            None,
            &rules
        )?)?
    );
    assert_eq!(report.violations.len(), 9, "{:?}", report.violations);
    for (name, kind) in [
        ("generic", "generic"),
        ("Container", "generic"),
        ("Interface", "generic"),
        ("constant", "generic"),
        ("fast", "inline"),
        ("faster", "inline"),
        ("make_id", "macro_export"),
    ] {
        let v = report
            .violations
            .iter()
            .find(|v| v.symbol.as_deref() == Some(name))
            .ok_or(name)?;
        assert_eq!(v.rule, "cross_crate_fanout");
        assert_eq!(v.module.as_deref(), Some("crates/core-crate"));
        assert_eq!(v.rel_path.as_deref(), Some(CORE));
        assert_eq!(
            v.message,
            format!("{kind} fanout 2 > limit 1: packages/app, rust/crates/client")
        );
    }
    for (v, path) in report
        .violations
        .iter()
        .zip(["build.rs", "crates/core-crate/build.rs"])
    {
        assert_eq!(v.rule, "build_rs_missing_rerun");
        assert_eq!(v.rel_path.as_deref(), Some(path));
        assert!(v.symbol.is_none() && v.message.contains("cargo::rerun-if-changed="));
    }
    let callers = g.callers("make_id", 1, 100)?;
    for path in [
        APP,
        "rust/crates/client/src/lib.rs",
        "rust/crates/client/src/legacy.rs",
    ] {
        assert!(
            callers.iter().any(|e| e.edge_kind == "calls"
                && e.src_rel_path == path
                && e.dst_rel_path.as_deref() == Some(CORE)),
            "{callers:?}"
        );
    }
    assert!(
        g.callers("from_file", 1, 100)?
            .iter()
            .any(|e| e.src_rel_path == "packages/app/src/more.rs"
                && e.dst_rel_path.as_deref() == Some("crates/core-crate/src/macros.rs"))
    );
    let one = check_arch_rules(
        ContextView::Store(&g),
        None,
        &ArchRuleSet {
            max_cross_crate_fanout: Some(0),
            ..Default::default()
        },
    )?;
    for (name, kind) in [
        ("combined", "generic+inline"),
        ("Choice", "generic"),
        ("Alias", "generic"),
    ] {
        assert!(
            one.violations
                .iter()
                .any(|v| v.symbol.as_deref() == Some(name)
                    && v.message == format!("{kind} fanout 1 > limit 0: packages/app")),
            "{one:?}"
        );
    }
    assert!(!one.violations.iter().any(|v| matches!(
        v.symbol.as_deref(),
        Some("lifetime" | "borrow" | "slow" | "ordinary" | "wrap" | "internal" | "hidden")
    )));
    let excluded = ArchRuleSet {
        exclude_path_prefixes: vec!["crates/".into(), "build.rs".into()],
        ..rules
    };
    assert!(
        check_arch_rules(ContextView::Store(&g), None, &excluded)?
            .violations
            .is_empty()
    );
    Ok(())
}
#[test]
fn buckets() {
    for (p, expected) in [
        ("./rust//crates/a/src/lib.rs", "rust/crates/a"),
        ("crates/a", "crates/a"),
        ("packages/b/src/lib.rs", "packages/b"),
        ("apps/ui/build.rs", "apps/ui"),
        ("core-lib/src/lib.rs", "core-lib"),
        ("app/tests/a.rs", "app"),
        ("src/x.rs", "root"),
        ("tests/src/a.rs", "root"),
        ("api/handler.rs", "root"),
        ("db/store.rs", "root"),
        ("build.rs", "root"),
        ("api.rs", "root"),
    ] {
        assert_eq!(census::crate_bucket_for_path(p), expected);
    }
}
fn request(path: &str, start: u32, end: u32) -> ReviewBriefRequest {
    ReviewBriefRequest {
        changes: vec![ChangedRange {
            rel_path: path.into(),
            old_line_start: start,
            old_line_end: end,
            new_line_start: start,
            new_line_end: end,
            kind: DiffChangeKind::Modified,
        }],
        ..Default::default()
    }
}
const WIDE: &str = "packages/app/src/use_wide.rs";
#[test]
fn incremental_and_isolated() -> Result {
    let (_d, g) = fixture(2)?;
    let (_b, base) = fixture(1)?;
    let snap = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("snapshot")?;
    let old = base
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("base")?;
    let store = ContextView::Store(&g);
    let resident = ContextView::Resident(&snap);
    let compare = |r: &ReviewBriefRequest| -> Result<ReviewBrief> {
        let brief = review_brief(store, Some(ContextView::Store(&base)), r)?;
        let mirror = review_brief(resident, Some(ContextView::Resident(&old)), r)?;
        assert_eq!(serde_json::to_vec(&brief)?, serde_json::to_vec(&mirror)?);
        assert_eq!(brief.estimated_bytes, serde_json::to_vec(&brief)?.len());
        assert!(
            brief.estimated_bytes <= r.budget_bytes
                && brief.render_markdown(r.budget_bytes).len() <= r.budget_bytes
        );
        Ok(brief)
    };
    let mut req = request(CORE, 1, 17);
    req.arch_rules = Some(ArchRuleSet {
        max_cross_crate_fanout: Some(1),
        check_build_rs_rerun: true,
        ..Default::default()
    });
    let b = compare(&req)?;
    assert_eq!(b.incremental_arch_alerts.len(), 1, "{b:?}");
    assert_eq!(
        b.incremental_arch_alerts[0].symbol.as_deref(),
        Some("generic")
    );
    let build = "crates/core-crate/build.rs";
    let req = request(build, 1, 3);
    let b = compare(&req)?;
    assert_eq!(b.incremental_arch_alerts.len(), 1);
    assert_eq!(
        b.incremental_arch_alerts[0].rel_path.as_deref(),
        Some(build)
    );
    assert_eq!(b.incremental_arch_alerts[0].rule, "build_rs_missing_rerun");
    for view in [store, resident] {
        let impact: ImpactBetweenRequest =
            serde_json::from_value(serde_json::json!({"changes":req.changes}))?;
        let pack = context_pack_v3(
            view,
            &ContextRequestV3 {
                files: vec![build.into()],
                ..Default::default()
            },
        )?;
        let bfs = multi_source_bfs(
            view,
            &MultiSeedRequest {
                targets: vec!["main".into()],
                incoming: true,
                max_depth: 2,
                max_nodes: 100,
                include_contract_peers: true,
            },
        )?;
        for output in [
            serde_json::to_string(&contract_peers(view, "main")?)?,
            serde_json::to_string(&pack)?,
            serde_json::to_string(&impact_between(None, view, &impact)?)?,
            serde_json::to_string(&b.unresolved_obligations)?,
            serde_json::to_string(&bfs)?,
        ] {
            assert!(
                !output.contains("build_audit")
                    && !output.contains("build_rs:missing_rerun_if_changed")
            );
        }
    }
    let mut bulk = request("packages/app/src/bulk.rs", 1, 27);
    let tight = compare(&bulk)?;
    assert!(tight.truncated && tight.omitted_counts.changed_symbols > 0);
    assert_eq!(tight.cross_crate_callees.len(), 1);
    assert_eq!(tight.cross_crate_callees[0].signature, long("wide"));
    bulk.budget_bytes = 8192;
    let expanded = compare(&bulk)?;
    assert!(expanded.estimated_bytes > 4096 && !expanded.truncated);
    assert_eq!(expanded.cross_crate_callees, tight.cross_crate_callees);
    let local = compare(&request(WIDE, 3, 3))?;
    assert!(local.incremental_arch_alerts.is_empty() && local.cross_crate_callees.is_empty());
    assert!(!serde_json::to_string(&local)?.contains("crossCrateCallees"));
    assert!(
        !local
            .render_markdown(4096)
            .contains("Cross-Crate Signatures")
    );
    let mut req = request(WIDE, 1, 4);
    let b = compare(&req)?;
    assert_eq!(b.cross_crate_callees.len(), 1, "{b:?}");
    let row = &b.cross_crate_callees[0];
    assert_eq!(row.signature, long("wide"));
    assert_eq!(row.called_by, "also");
    assert_eq!(
        serde_json::to_value(&b)?["crossCrateCallees"][0]["signature"],
        long("wide")
    );
    let md = b.render_markdown(4096);
    assert!(md.contains("## Cross-Crate Signatures") && md.contains(&long("wide")));
    for limit in [512, 750, b.estimated_bytes - 1, b.estimated_bytes] {
        req.budget_bytes = limit;
        let brief = compare(&req)?;
        assert_eq!(
            brief.cross_crate_callees.len() + brief.omitted_counts.cross_crate_callees,
            1
        );
    }
    Ok(())
}
#[test]
fn tight_pack() -> Result {
    let (_d, g) = fixture(2)?;
    let snap = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("snapshot")?;
    let view = ContextView::Store(&g);
    let mut req = ContextRequestV3 {
        symbols: vec!["entrypoint".into()],
        budget_bytes: 32000,
        ..Default::default()
    };
    let full = context_pack_v3(view, &req)?;
    assert_eq!(full.tiered_items[0].signature, long("entrypoint"));
    req.budget_bytes = full.estimated_bytes - 100;
    let tight = context_pack_v3(view, &req)?;
    assert_eq!(
        serde_json::to_vec(&tight)?,
        serde_json::to_vec(&context_pack_v3(ContextView::Resident(&snap), &req)?)?
    );
    assert!(
        tight.truncated && tight.tiered_items[0].signature.len() <= 96,
        "{tight:?}"
    );
    let wide = tight
        .tiered_items
        .iter()
        .find(|s| s.qualified_name == "wide")
        .ok_or("wide")?;
    assert!(wide.cross_crate);
    assert_eq!(wide.signature, long("wide"));
    req.symbols.push("first".into());
    req.budget_bytes = 32000;
    let mixed = context_pack_v3(view, &req)?;
    assert_eq!(mixed.anchors.len(), 2);
    for pack in [tight, mixed] {
        let md = format_context_pack_v3(&pack, 32000);
        assert!(md.contains(&format!("wide — {}", long("wide"))), "{md}");
        assert!(
            md.lines()
                .any(|l| l.contains("callee") && l.ends_with(" local")),
            "{md}"
        );
        assert!(!md.contains("internal —"));
    }
    Ok(())
}

#[test]
fn qualified_standard_macros_are_filtered() -> Result {
    let file = extract::extract_file(
        "",
        APP,
        Language::Rust,
        r#"fn log(){std::format!("ok"); core_crate::format!("ok");core::matches!(1,1);core_crate::make_id!();}"#,
    )?;
    let calls: Vec<_> = file
        .edges
        .iter()
        .filter(|e| e.edge_kind == EdgeKind::Calls)
        .map(|e| e.dst_name.as_str())
        .collect();
    assert_eq!(calls, ["core_crate::make_id"]);
    Ok(())
}

impl Repo {
    fn workspace(members: &[(&str, &str)]) -> Result<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let repo = Self(std::env::temp_dir().join(format!(
            "macro15-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )));
        fs::create_dir(&repo.0)?;
        let names: Vec<_> = members.iter().map(|m| m.0).collect();
        repo.put("Cargo.toml", &format!("[workspace]\nmembers = {names:?}"))?;
        for (path, name) in members {
            repo.put(
                &format!("{path}/Cargo.toml"),
                &format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\""),
            )?;
            repo.put(&format!("{path}/src/lib.rs"), "pub fn marker(){}")?;
        }
        Ok(repo)
    }
    fn put(&self, path: &str, code: &str) -> Result {
        let f = self.0.join("repo").join(path);
        fs::create_dir_all(f.parent().ok_or("parent")?)?;
        fs::write(f, code)?;
        Ok(())
    }
    fn graph(&self, hub: &str) -> Result<RustGraph> {
        Ok(RustGraph::open_or_sync(
            &self.0.join(hub),
            &VerifiedProjectIdentity::bind(self.0.join("repo"))?,
        )?
        .0)
    }
    fn macros() -> Result<Self> {
        let repo =
            Self::workspace(&[("crates/core-crate", "core-crate"), ("packages/app", "app")])?;
        repo.put(CORE, "mod foo; mod bar; mod macros; mod use_later;")?;
        repo.put("crates/core-crate/src/foo.rs", "pub fn ordinary(){}")?;
        Ok(repo)
    }
}
const MACROS: &str = "crates/core-crate/src/macros.rs";
fn macro_calls(g: &RustGraph, name: &str) -> Result<Vec<(String, String)>> {
    let mut calls: Vec<_> = g
        .callers(name, 1, 100)?
        .into_iter()
        .filter(|e| e.edge_kind == "calls")
        .filter_map(|e| Some((e.src_name, e.dst_rel_path?)))
        .collect();
    calls.sort();
    Ok(calls)
}
fn macro_audit(g: &RustGraph) -> Result<ArchAuditReport> {
    let rules = ArchRuleSet {
        max_cross_crate_fanout: Some(0),
        ..Default::default()
    };
    let report = check_arch_rules(ContextView::Store(g), None, &rules)?;
    let snap = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("snapshot")?;
    assert_eq!(
        report,
        check_arch_rules(ContextView::Resident(&snap), None, &rules)?
    );
    Ok(report)
}
#[test]
fn macro_module_collision() -> Result {
    let r = Repo::macros()?;
    r.put(MACROS, "#[macro_export] macro_rules! foo {()=>{}}")?;
    let bar = "crates/core-crate/src/bar.rs";
    r.put(bar, "#[macro_export] macro_rules! bar {()=>{}}")?;
    r.put(APP,"use core_crate::{foo,foo as m}; use core_crate as cc; fn direct(){core_crate::foo!();core_crate::bar!();} fn bare(){foo!();} fn renamed(){m!();} fn qualified(){cc::foo!();}")?;
    r.put(
        "crates/core-crate/src/use_later.rs",
        "fn sibling(){crate::foo!();}",
    )?;
    let g = r.graph("hub")?;
    assert_eq!(
        macro_calls(&g, "foo")?,
        ["bare", "direct", "qualified", "renamed", "sibling"].map(|s| (s.into(), MACROS.into()))
    );
    assert_eq!(macro_calls(&g, "bar")?, [("direct".into(), bar.into())]);
    assert_eq!(macro_audit(&g)?.violations.len(), 2);
    Ok(())
}
#[test]
fn macro_incremental_rebind() -> Result {
    let r = Repo::macros()?;
    let dup = "#[macro_export] macro_rules! dup {()=>{}}";
    let other = "crates/core-crate/src/other.rs";
    r.put(other, dup)?;
    r.put(MACROS, dup)?;
    r.put(
        "packages/app/src/more.rs",
        "fn run_later(){core_crate::later!();} fn unique_dup(){core_crate::dup!();}",
    )?;
    r.put(
        "packages/app/src/renamed.rs",
        "use core_crate::foo as alias_m; fn renamed(){alias_m!();}",
    )?;
    r.put(APP, "use core_crate as cc; fn alias(){cc::later!();}")?;
    r.put(
        "crates/core-crate/src/use_later.rs",
        "fn local_later(){crate::later!();} fn bare_later(){later!();}",
    )?;
    let g = r.graph("warm")?;
    for name in ["later", "foo", "dup"] {
        assert!(macro_calls(&g, name)?.is_empty());
    }
    drop(g);
    r.put(
        MACROS,
        "#[macro_export] macro_rules! later {()=>{}}\n#[macro_export] macro_rules! foo {()=>{}}",
    )?;
    let warm = r.graph("warm")?;
    let cold = r.graph("cold")?;
    for (name, n, path) in [("later", 4, MACROS), ("foo", 1, MACROS), ("dup", 1, other)] {
        let calls = macro_calls(&cold, name)?;
        assert_eq!(macro_calls(&warm, name)?, calls, "{name}");
        assert_eq!(calls.len(), n, "{name}");
        assert!(calls.iter().all(|(_, p)| p == path));
    }
    let audit = macro_audit(&warm)?;
    assert_eq!(audit, macro_audit(&cold)?);
    assert_eq!(audit.violations.len(), 3);
    drop(warm);
    r.put(MACROS, "pub fn placeholder(){}")?;
    let removed = r.graph("warm")?;
    assert!(macro_calls(&removed, "later")?.is_empty());
    drop(removed);
    r.put(
        MACROS,
        "pub fn placeholder(){}\n#[macro_export] macro_rules! later {()=>{}}",
    )?;
    assert_eq!(
        macro_calls(&r.graph("warm")?, "later")?,
        macro_calls(&cold, "later")?
    );
    Ok(())
}
#[test]
fn macro_crate_boundaries() -> Result {
    let r = Repo::workspace(&[
        ("services/a", "a"),
        ("services/b", "b"),
        ("crates/group/x", "x"),
        ("crates/group/y", "y"),
    ])?;
    for p in ["services/a/src/lib.rs", "crates/group/x/src/lib.rs"] {
        r.put(p, "#[macro_export] macro_rules! check {()=>{}}")?;
    }
    for p in [
        "services/b/src/lib.rs",
        "crates/group/y/src/lib.rs",
        "services/a/build.rs",
        "services/a/tests/it.rs",
    ] {
        r.put(p, "fn unrelated(){check!();}")?;
    }
    let g = r.graph("hub")?;
    assert!(g.callers("check", 1, 100)?.is_empty());
    Ok(())
}
