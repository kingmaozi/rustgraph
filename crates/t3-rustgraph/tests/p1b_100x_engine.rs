use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
use t3_core::VerifiedProjectIdentity;
use t3_rustgraph::resident::{GraphSnapshot, MemoryBudget};
use t3_rustgraph::{context::*, *};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
struct Repo {
    root: PathBuf,
    g: CodeGraph,
    s: Arc<GraphSnapshot>,
}
impl Repo {
    fn new(files: &[(&str, &str)]) -> Result<Self> {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "p1b-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir)?;
        let root = dir.join("repo");
        fs::create_dir(&root)?;
        for (p, x) in files {
            let f = root.join(p);
            fs::create_dir_all(f.parent().ok_or("path")?)?;
            fs::write(f, x)?;
        }
        let (g, _) =
            CodeGraph::open_or_sync(&dir.join("hub"), &VerifiedProjectIdentity::bind(&root)?)?;
        let s = g
            .build_resident_snapshot(&MemoryBudget::default())?
            .ok_or("fallback")?;
        Ok(Self { g, s, root })
    }
    fn v(&self, res: bool) -> ContextView<'_> {
        if res {
            ContextView::Resident(&self.s)
        } else {
            ContextView::Store(&self.g)
        }
    }
}
impl Drop for Repo {
    fn drop(&mut self) {
        if let Some(d) = self.root.parent() {
            let _ = fs::remove_dir_all(d);
        }
    }
}
fn change(p: &str) -> ChangedRange {
    ChangedRange {
        rel_path: p.into(),
        old_line_start: 1,
        old_line_end: 99,
        new_line_start: 1,
        new_line_end: 99,
        kind: DiffChangeKind::Modified,
    }
}
#[test]
fn replay() -> Result {
    let common = [
        ("caller.rs", "fn entry(){gone();before();edit(1);}"),
        ("client.ts", r#"function client(){hubRpc("svc:run",{});}"#),
    ];
    let base = Repo::new(&[
        common[0],
        common[1],
        (
            "api.rs",
            r#"pub fn gone(){foo();}
pub fn before(){bar();}
pub fn edit(x:i32){work(x);}
pub fn dispatch(x:&str){match x {"svc:run"=>run(),_=>()}}"#,
        ),
    ])?;
    let head = Repo::new(&[
        common[0],
        common[1],
        (
            "api.rs",
            r#"pub fn after(){bar();}
pub fn edit(x:i64){work(x);}
pub fn dispatch(x:&str){match x {"svc:run"=>run2(),_=>()}}"#,
        ),
    ])?;
    let mut req = ImpactBetweenRequest {
        changes: vec![change("api.rs")],
        memory_anchors: vec![AnchorProbe {
            rel_path: "api.rs".into(),
            symbol: Some("edit".into()),
            prev_file_sha: None,
            prev_sig_fp: Some("old".into()),
            prev_body_fp: None,
        }],
        ..Default::default()
    };
    for updated in [false, true] {
        if updated {
            req.changes.push(change("caller.rs"));
        }
        let run = |r| impact_between(Some(base.v(r)), head.v(r), &req);
        let a = run(false)?;
        assert_eq!(a, run(true)?);
        for k in [
            SymbolChangeKind::Deleted,
            SymbolChangeKind::Renamed,
            SymbolChangeKind::SignatureChanged,
            SymbolChangeKind::BodyChanged,
        ] {
            assert!(
                a.changed_symbols.iter().any(|s| s.change_type == k),
                "{a:?}"
            );
        }
        for n in ["gone", "before", "edit"] {
            assert!(
                a.obligations.iter().any(|o| o.target_path == "caller.rs"
                    && o.source_symbol == n
                    && o.satisfied == updated),
                "{a:?}"
            );
        }
        assert!(
            a.unresolved_obligations
                .iter()
                .any(|o| o.target_path == "client.ts" && o.priority == "critical")
        );
        assert!(
            a.unresolved_obligations
                .iter()
                .any(|o| o.kind == ObligationKind::MemoryAnchorReview)
        );
        eprintln!(
            "updated={updated} obligations={} unresolved={}",
            a.obligations.len(),
            a.unresolved_obligations.len()
        );
    }
    let d = impact_between(None, head.v(false), &req)?;
    assert_eq!(d, impact_between(None, head.v(true), &req)?);
    assert!(d.baseline_degraded && d.degraded_reasons.contains(&"missing_base_view".into()));
    Ok(())
}
fn obligation() -> ChangeObligation {
    ChangeObligation {
        id: "a".into(),
        kind: ObligationKind::CallerUpdate,
        priority: "critical".into(),
        source_path: "calc.rs".into(),
        source_symbol: "compute".into(),
        target_path: "ui.rs".into(),
        target_symbol: None,
        line: 1,
        reason: String::new(),
        satisfied: false,
        contract_key: None,
    }
}
#[test]
fn selection() -> Result {
    let f = Repo::new(&[
        (
            "calc.rs",
            "pub fn compute(){}\nfn test_inline(){compute();}",
        ),
        ("tests/aaa_calc.rs", "fn weak(){}"),
        ("tests/z.rs", "fn direct(){compute();}"),
    ])?;
    let run = |obs: &[ChangeObligation],
               paths: &[String],
               profile: Option<&TestCostProfile>,
               cap|
     -> Result<ObligationTestPlan> {
        let q = |r| select_minimal_tests(f.v(r), obs, paths, profile, cap);
        let p = q(false)?;
        assert_eq!(p, q(true)?);
        Ok(p)
    };
    let p = run(&[obligation()], &[], None, 1)?;
    assert_eq!(
        p.selected_tests[0].test_symbol.as_deref(),
        Some("test_inline")
    );
    let mut o = obligation();
    o.source_symbol = "none".into();
    o.source_path = "unknown.rs".into();
    assert_eq!(run(&[o], &[], None, 1)?.mode, "full_regression");
    assert_eq!(
        run(&[], &["src/auth.rs".into()], None, 1)?.mode,
        "full_regression"
    );
    let profile: TestCostProfile = serde_json::from_str(
        r#"{"entries":[{"relPath":"slow","avgDurationMs":500,"coveredPaths":["calc.rs"]},{"relPath":"fast","avgDurationMs":1,"recentFailures":2,"coveredPaths":["calc.rs"]}]}"#,
    )?;
    let obs: Vec<_> = (0..130)
        .map(|i| ChangeObligation {
            id: i.to_string(),
            ..obligation()
        })
        .collect();
    let p = run(&obs, &[], Some(&profile), 1)?;
    assert_eq!(p.selected_tests[0].rel_path, "fast");
    assert_eq!(p.covered_obligation_ids.len(), 130);
    Ok(())
}
#[test]
fn evidence() -> Result {
    let f = Repo::new(&[
        (
            "a.rs",
            "pub fn compute(){let x=\"中\";}\npub fn next(){compute();}",
        ),
        ("other.rs", "fn third(){next();}"),
    ])?;
    let mut q = ContextRequestV3 {
        files: vec!["a.rs".into()],
        changes: vec![change("a.rs")],
        ..Default::default()
    };
    for b in [600, 999, 1800, 32000] {
        q.budget_bytes = b;
        let p = context_pack_v3(f.v(false), &q)?;
        assert_eq!(p, context_pack_v3(f.v(true), &q)?);
        assert_eq!(p.estimated_bytes, serde_json::to_string(&p)?.len());
        assert!(p.estimated_bytes <= b);
        eprintln!("budget={b} actual={}", p.estimated_bytes);
    }
    let p = context_pack_v3(f.v(false), &q)?;
    let mut refs: Vec<_> = p
        .evidence_refs
        .into_iter()
        .filter(|r| r.rel_path == "a.rs")
        .collect();
    assert_eq!(refs.len(), 1);
    assert_eq!(refs[0].line_end, 2);
    let a = read_evidence(&f.root, &refs, &BTreeMap::new(), 999)?;
    assert_eq!(a.snippets[0].status, "ok");
    let prev = BTreeMap::from([(refs[0].id.clone(), refs[0].stamp.clone())]);
    let b = read_evidence(&f.root, &refs, &prev, 999)?;
    assert_eq!(b.snippets[0].status, "unchanged");
    assert_eq!(b.total_bytes, 0);
    eprintln!("first={} repeat={}", a.total_bytes, b.total_bytes);
    fs::write(f.root.join("a.rs"), "changed")?;
    let c = read_evidence(&f.root, &refs, &prev, 999)?;
    assert_eq!(c.snippets[0].status, "stale");
    assert!(c.snippets[0].current_file_sha.is_some());
    std::os::unix::fs::symlink("a.rs", f.root.join("link"))?;
    for path in ["link", "../repo/a.rs"] {
        refs[0].rel_path = path.into();
        assert_eq!(
            read_evidence(&f.root, &refs, &prev, 999)?.snippets[0].status,
            "missing"
        );
    }
    Ok(())
}
#[test]
fn architecture() -> Result {
    let a = ("src/a/mod.rs", "use crate::b::bee;\npub fn aye(){bee();}");
    let c = ("src/c/mod.rs", "use crate::b::bee;\npub fn see(){bee();}");
    let old = Repo::new(&[
        a,
        c,
        ("src/b/mod.rs", "use crate::a::aye;\npub fn bee(){aye();}"),
        ("api.rs", "pub fn spaced(x:i32){}\npub fn edit(x:i32){}"),
    ])?;
    let many = (0..31)
        .map(|i| format!("fn long{i}(x:i32,y:i32){{}}\n"))
        .collect::<String>();
    let new = Repo::new(&[
        a,
        c,
        (
            "src/b/mod.rs",
            "use crate::a::aye;\nuse crate::c::see;\npub fn bee(){aye();see();}",
        ),
        (
            "api.rs",
            "pub fn spaced( x : i32 ) {}\npub fn edit(x:i64){}",
        ),
        ("many.rs", &many),
    ])?;
    for advisory_mode in [true, false] {
        let rules = ArchRuleSet {
            forbidden_deps: vec![ForbiddenDepRule {
                from_module: "src/b".into(),
                to_module: "src/c".into(),
                reason: "layer".into(),
            }],
            max_cycles: Some(0),
            check_new_cycles_only: true,
            max_params: Some(1),
            advisory_mode,
            ..Default::default()
        };
        let run = |r| check_arch_rules(new.v(r), Some(old.v(r)), &rules);
        let p = run(false)?;
        assert_eq!(p, run(true)?);
        assert_eq!(p.passed, advisory_mode);
        assert_eq!(p.new_forbidden_deps, 1);
        assert_eq!(p.new_cycle_members, ["src/c"]);
        assert_eq!(p.public_api_breaks, 1);
        assert_eq!(p.bloat_violations, 31);
    }
    Ok(())
}

#[test]
fn tiers_and_direct_test() -> Result {
    let f = Repo::new(&[
        ("calc.rs", "pub fn compute(){leaf_value();}"),
        ("lib.rs", "fn leaf_value(){}"),
        ("tests/aaa_calc.rs", "fn weak(){}"),
        ("tests/z.rs", "fn direct(){compute();}"),
        (
            "caller.rs",
            "pub fn middle(){compute();}\npub fn outer(){middle();}",
        ),
    ])?;
    let query = ContextRequestV3 {
        symbols: vec!["compute".into()],
        budget_bytes: 32000,
        ..Default::default()
    };
    let p = context_pack_v3(f.v(false), &query)?;
    assert_eq!(p, context_pack_v3(f.v(true), &query)?);
    assert!(
        !p.test_plan
            .selected_tests
            .iter()
            .any(|s| s.rel_path == "tests/aaa_calc.rs")
    );
    for (name, tier) in [
        ("compute", 0),
        ("middle", 1),
        ("outer", 2),
        ("leaf_value", 1),
    ] {
        assert!(
            p.tiered_items
                .iter()
                .any(|s| s.qualified_name == name && s.tier == tier),
            "{name}: {:?}",
            p.tiered_items
        );
    }
    let run = |r| select_minimal_tests(f.v(r), &[obligation()], &[], None, 1);
    let plan = run(false)?;
    assert_eq!(plan, run(true)?);
    assert_eq!(plan.selected_tests[0].rel_path, "tests/z.rs");
    assert_eq!(plan.selected_tests[0].evidence_reason, "direct_call");
    Ok(())
}
#[test]
fn merged_components() -> Result {
    let a = ("src/a/mod.rs", "use crate::b::bee;\npub fn aye(){bee();}");
    let c = ("src/c/mod.rs", "use crate::d::dee;\npub fn see(){dee();}");
    let old = Repo::new(&[
        a,
        c,
        ("src/b/mod.rs", "use crate::a::aye;\npub fn bee(){aye();}"),
        ("src/d/mod.rs", "use crate::c::see;\npub fn dee(){see();}"),
    ])?;
    let new = Repo::new(&[
        a,
        c,
        (
            "src/b/mod.rs",
            "use crate::a::aye;\nuse crate::c::see;\npub fn bee(){aye();see();}",
        ),
        (
            "src/d/mod.rs",
            "use crate::c::see;\nuse crate::a::aye;\npub fn dee(){see();aye();}",
        ),
    ])?;
    let rules = ArchRuleSet {
        max_cycles: Some(0),
        check_new_cycles_only: true,
        advisory_mode: false,
        ..Default::default()
    };
    let run = |r| check_arch_rules(new.v(r), Some(old.v(r)), &rules);
    let p = run(false)?;
    assert_eq!(p, run(true)?);
    assert!(!p.passed);
    assert_eq!(p.new_cycle_members, ["src/a", "src/b", "src/c", "src/d"]);
    Ok(())
}

#[test]
fn hundred_task_replay() -> Result {
    let mut api = String::new();
    let mut callers = String::new();
    for i in 0..100 {
        api.push_str(&format!("pub fn compute_{i}(){{}}\n"));
        callers.push_str(&format!("pub fn use_{i}(){{compute_{i}();}}\n"));
    }
    let repo = Repo::new(&[("api.rs", &api), ("caller.rs", &callers)])?;
    let mut times = [vec![], vec![]];
    let mut total = 0;
    for i in 0..100 {
        let q = ContextRequestV3 {
            symbols: vec![format!("compute_{i}")],
            budget_bytes: 1800,
            ..Default::default()
        };
        let mut run = |r: bool| -> Result<ContextPackV3> {
            let t = std::time::Instant::now();
            let p = context_pack_v3(repo.v(r), &q)?;
            times[usize::from(r)].push(t.elapsed().as_micros());
            Ok(p)
        };
        let p = run(false)?;
        assert_eq!(p, run(true)?);
        assert!(p.estimated_bytes <= 1800);
        assert!(
            p.tiered_items
                .iter()
                .any(|s| s.tier == 1 && s.qualified_name == format!("use_{i}"))
        );
        total += p.estimated_bytes;
    }
    for (label, t) in ["Store", "CSR"].into_iter().zip(&mut times) {
        t.sort_unstable();
        eprintln!(
            "{label} n=100 p50={}us p95={}us bytes={total}",
            t[49], t[94]
        );
    }
    Ok(())
}

#[test]
fn files_and_ranges() -> Result {
    let base = Repo::new(&[
        ("before.rs", "pub fn old_name(){run_a();}"),
        ("deleted.rs", "pub fn removed(){run_b();}"),
        ("caller.rs", "fn refer(){old_name();removed();}"),
    ])?;
    let head = Repo::new(&[
        ("after.rs", "pub fn new_name(){run_a();}"),
        ("added.rs", "pub fn added(){run_c();}"),
        ("caller.rs", "fn refer(){old_name();removed();}"),
    ])?;
    let req = ImpactBetweenRequest {
        changes: vec![
            ChangedRange {
                kind: DiffChangeKind::Renamed {
                    from: "before.rs".into(),
                },
                ..change("after.rs")
            },
            ChangedRange {
                kind: DiffChangeKind::Deleted,
                ..change("deleted.rs")
            },
            ChangedRange {
                kind: DiffChangeKind::Added,
                ..change("added.rs")
            },
        ],
        ..Default::default()
    };
    let run = |r| impact_between(Some(base.v(r)), head.v(r), &req);
    let report = run(false)?;
    assert_eq!(report, run(true)?);
    assert_eq!(report.changed_symbols.len(), 3);
    assert!(
        report
            .changed_symbols
            .iter()
            .any(|s| s.change_type == SymbolChangeKind::Renamed
                && s.old_rel_path.as_deref() == Some("before.rs")
                && s.rel_path == "after.rs")
    );
    assert!(
        report
            .changed_symbols
            .iter()
            .any(|s| s.change_type == SymbolChangeKind::Added && s.rel_path == "added.rs")
    );
    assert!(
        report
            .changed_symbols
            .iter()
            .any(|s| s.change_type == SymbolChangeKind::Deleted && s.rel_path == "deleted.rs")
    );
    assert_eq!(report.unresolved_obligations.len(), 2);
    let r = ArchRuleSet {
        max_file_lines: Some(0),
        max_fn_lines: Some(0),
        exclude_path_prefixes: vec!["caller".into()],
        ..Default::default()
    };
    let audit = |v| check_arch_rules(head.v(v), None, &r);
    let a = audit(false)?;
    assert_eq!(a, audit(true)?);
    assert_eq!(a.bloat_violations, 4);
    Ok(())
}
#[test]
fn unicode_budget_and_defaults() -> Result {
    let f = Repo::new(&[("x.rs", "pub fn hello(){let s=\"中文\";}")])?;
    let q: ContextRequestV3 = serde_json::from_str(r#"{"symbols":["hello"]}"#)?;
    assert!(q.include_contract_peers);
    let p = context_pack_v3(f.v(false), &q)?;
    assert_eq!(p, context_pack_v3(f.v(true), &q)?);
    let r = &p.evidence_refs[0];
    let limit = "pub fn hello(){let s=\"".len() + 1;
    let b = read_evidence(&f.root, &[r.clone(), r.clone()], &BTreeMap::new(), limit)?;
    assert!(b.truncated);
    assert_eq!(b.total_bytes, limit - 1);
    assert_eq!(b.snippets[1].status, "truncated");
    Ok(())
}

#[test]
fn r2_route_any() -> Result {
    let client = (
        "http.js",
        r#"function consume(){axios.post("/v1/a/:slug",{});}"#,
    );
    let old = Repo::new(&[
        client,
        (
            "serve.rs",
            r#"pub fn handler(){router.route("/v1/a/<name>", service);}"#,
        ),
    ])?;
    let new = Repo::new(&[
        client,
        (
            "serve.rs",
            r#"pub fn handler(){router.route("/v1/a/<name>", replacement);}"#,
        ),
    ])?;
    let changes = vec![change("serve.rs")];
    let run = |r| {
        impact_between(
            Some(old.v(r)),
            new.v(r),
            &ImpactBetweenRequest {
                changes: changes.clone(),
                ..Default::default()
            },
        )
    };
    let a = run(false)?;
    assert_eq!(a, run(true)?);
    let q = ContextRequestV3 {
        changes,
        ..Default::default()
    };
    let p = context_pack_v3(new.v(false), &q)?;
    assert_eq!(p, context_pack_v3(new.v(true), &q)?);
    for (obs, plan) in [
        (a.unresolved_obligations, a.test_plan),
        (p.unresolved_obligations, p.test_plan),
    ] {
        assert!(obs.iter().any(|o| o.target_path == "http.js"
            && o.kind == ObligationKind::ContractConsumerUpdate
            && o.priority == "critical"
            && o.contract_key.as_deref() == Some("route:POST:/v1/a/*")));
        assert_eq!(plan.mode, "full_regression");
    }
    Ok(())
}
#[test]
fn r2_rename() -> Result {
    let code = "pub struct Unit;\npub trait Named {}\npub fn left(){same();}\npub fn right(){same();}\npub fn moved(){first();}\npub fn args(x:i32){}";
    let old = Repo::new(&[("before.rs", code)])?;
    let new = Repo::new(&[(
        "after.rs",
        &code.replace("first", "second").replace("i32", "i64"),
    )])?;
    let req = ImpactBetweenRequest {
        changes: vec![ChangedRange {
            kind: DiffChangeKind::Renamed {
                from: "before.rs".into(),
            },
            ..change("after.rs")
        }],
        ..Default::default()
    };
    let run = |r| impact_between(Some(old.v(r)), new.v(r), &req);
    let a = run(false)?;
    assert_eq!(a, run(true)?);
    assert_eq!(a.changed_symbols.len(), 6);
    for s in a.changed_symbols {
        assert_eq!(s.old_rel_path.as_deref(), Some("before.rs"));
        assert_eq!(
            s.change_type,
            match s.qualified_name.as_str() {
                "moved" => SymbolChangeKind::BodyChanged,
                "args" => SymbolChangeKind::SignatureChanged,
                _ => SymbolChangeKind::Renamed,
            }
        );
    }
    Ok(())
}
#[test]
fn r2_coordinates() -> Result {
    let caller = "\nfn call_gone(){\n gone();\n}";
    let old = Repo::new(&[("gone.rs", "pub fn gone(){}"), ("caller.rs", caller)])?;
    let new = Repo::new(&[("caller.rs", &format!("// unrelated\n\n\n\n\n{caller}"))])?;
    for (path, start, end, new_end, satisfied) in [
        ("caller.rs", 1, 0, 5, false),
        ("caller.rs", 1, 1, 5, false),
        ("./caller.rs", 0, 0, 0, true),
        ("./caller.rs", 3, 3, 1, true),
        ("caller.rs", 1, 1, 9, true),
    ] {
        let req = ImpactBetweenRequest {
            changes: vec![
                ChangedRange {
                    kind: DiffChangeKind::Deleted,
                    ..change("gone.rs")
                },
                ChangedRange {
                    old_line_start: start,
                    old_line_end: end,
                    new_line_start: start,
                    new_line_end: new_end,
                    ..change(path)
                },
            ],
            ..Default::default()
        };
        let run = |r| impact_between(Some(old.v(r)), new.v(r), &req);
        let a = run(false)?;
        assert_eq!(a, run(true)?);
        assert!(
            a.obligations
                .iter()
                .any(|o| o.source_symbol == "gone" && o.satisfied == satisfied)
        );
        assert_eq!(
            a.unresolved_obligations
                .iter()
                .any(|o| o.source_symbol == "gone"),
            !satisfied
        );
    }
    Ok(())
}
#[test]
fn r2_test_bucket() -> Result {
    let f = Repo::new(&[
        ("calc.rs", "pub fn compute(){}"),
        ("tests/z.rs", "fn direct(){compute();}"),
        ("tests/aaa_other.rs", "fn unrelated(){}"),
    ])?;
    let profile = TestCostProfile {
        entries: vec![TestCostEntry {
            rel_path: "tests/aaa_other.rs".into(),
            avg_duration_ms: 5,
            ..Default::default()
        }],
    };
    let q = ContextRequestV3 {
        symbols: vec!["compute".into()],
        test_profile: Some(profile),
        ..Default::default()
    };
    let p = context_pack_v3(f.v(false), &q)?;
    assert_eq!(p, context_pack_v3(f.v(true), &q)?);
    let o = ChangeObligation {
        target_path: "tests/z.rs".into(),
        ..obligation()
    };
    let run = |r| {
        select_minimal_tests(
            f.v(r),
            std::slice::from_ref(&o),
            &[],
            q.test_profile.as_ref(),
            1,
        )
    };
    let a = run(false)?;
    assert_eq!(a, run(true)?);
    for plan in [p.test_plan, a] {
        assert_eq!(plan.selected_tests.len(), 1);
        assert_eq!(plan.selected_tests[0].rel_path, "tests/z.rs");
    }
    Ok(())
}
#[test]
fn r2_module_boundary() -> Result {
    let f = Repo::new(&[
        (
            "src/b/sub/mod.rs",
            "use crate::dst::run;\npub fn one(){run();}",
        ),
        (
            "src/billing/mod.rs",
            "use crate::dst::run;\npub fn two(){run();}",
        ),
        ("src/dst/mod.rs", "pub fn run(){}"),
        ("crates/t3-core/lib.rs", "pub fn core_fn(){}"),
        ("crates/t3-core-macros/lib.rs", "pub fn mac_fn(){}"),
    ])?;
    for (from, count) in [("src/b", 1), ("src/b/*", 1), ("src/b*", 2), ("*", 2)] {
        let rules = ArchRuleSet {
            forbidden_deps: vec![ForbiddenDepRule {
                from_module: from.into(),
                to_module: "src/dst".into(),
                reason: "layer".into(),
            }],
            ..Default::default()
        };
        let run = |r| check_arch_rules(f.v(r), None, &rules);
        let p = run(false)?;
        assert_eq!(p, run(true)?);
        assert_eq!(p.new_forbidden_deps, count);
        if count == 1 {
            assert_eq!(p.violations[0].module.as_deref(), Some("src/b"));
        }
    }
    Ok(())
}
