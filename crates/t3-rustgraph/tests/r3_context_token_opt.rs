use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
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
fn git(p: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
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
impl Repo {
    fn new() -> Result<Self> {
        static N: AtomicUsize = AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!(
            "r3-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&d)?;
        let r = Self(d.canonicalize()?);
        fs::create_dir(r.root())?;
        Ok(r)
    }
    fn root(&self) -> PathBuf {
        self.0.join("repo")
    }
    fn hub(&self) -> PathBuf {
        self.0.join("hub")
    }
    fn open(&self, p: &Path) -> Result<RustGraph> {
        Ok(RustGraph::open_or_sync(&self.hub(), &VerifiedProjectIdentity::bind(p)?)?.0)
    }
    fn history(&self, files: &[&str], n: usize) -> Result {
        let p = self.root();
        if !p.join(".git").exists() {
            git(&p, &["init"])?;
        }
        for _ in 0..n {
            for name in files {
                let f = p.join(name);
                fs::create_dir_all(f.parent().ok_or("parent")?)?;
                let mut s = fs::read_to_string(&f).unwrap_or_default();
                if s.is_empty() && name.ends_with("a.rs") {
                    s.push_str("pub fn alpha() {}");
                }
                s.push('\n');
                fs::write(f, s)?;
            }
            git(&p, &["add", "-A"])?;
            let tree = git(&p, &["write-tree"])?;
            let parent = git(&p, &["rev-list", "--all", "-1"])?;
            let mut args = vec!["commit-tree", &tree, "-m", "fixture"];
            if !parent.is_empty() {
                args.extend(["-p", &parent]);
            }
            let id = git(&p, &args)?;
            git(&p, &["update-ref", "HEAD", &id])?;
        }
        Ok(())
    }
}
use std::{
    collections::BTreeMap,
    time::{Instant, SystemTime},
};
fn fixture() -> Result<Repo> {
    let r = Repo::new()?;
    let root = r.root();
    fs::write(
        root.join("a.rs"),
        format!(
            "pub fn alpha() {{ helper();\n{}}}",
            "    // 中文 very long evidence line for a giant anchor\n".repeat(198)
        ),
    )?;
    r.history(&["a.rs", "spec.json", "read.md", "config.json"], 3)?;
    fs::write(root.join("helper.rs"), "fn helper(){}")?;
    for i in 0..8 {
        fs::write(
            root.join(format!("c{i}.rs")),
            format!("fn caller{i}() {{ alpha(); }}"),
        )?;
        fs::write(
            root.join(format!("long_secondary_caller_{i}.rs")),
            format!("fn outer{i}() {{ caller{i}(); }}"),
        )?;
    }
    for (p, s) in [
        (
            "tests/check.rs",
            "fn aaa(){compute_rs();}\nfn test_inline(){compute_rs();}",
        ),
        ("compute.rs", "pub fn compute_rs(){}"),
        ("compute.ts", "export function computeTs(){}"),
        (
            "check.test.ts",
            "import {computeTs} from './compute';\nfunction aaa(){computeTs()}\nfunction testCompute(){computeTs()}",
        ),
        ("logic.js", "export function computeJs(){}"),
        (
            "check.spec.js",
            "import {computeJs} from './logic';\nfunction aaa(){computeJs()}\nfunction testLogic(){computeJs()}",
        ),
        ("compute.py", "def compute_py():\n    pass"),
        (
            "test_check.py",
            "from compute import compute_py\ndef aaa():\n    compute_py()\ndef test_compute():\n    compute_py()",
        ),
        ("compute.go", "package calc\nfunc Compute() {}"),
        (
            "check_test.go",
            "package calc\nfunc Aaa(){Compute()}\nfunc TestCompute(){Compute()}",
        ),
        ("qa/InvoiceTest.java", "class InvoiceTest {}"),
        ("qa/PriceTest.kt", "class PriceTest {}"),
        ("qa/CartTests.swift", "class CartTests {}"),
        ("qa/Contest.java", "class Contest {}"),
        ("qa/Latest.java", "class Latest {}"),
        ("qa/contest.kt", "class contest {}"),
        ("qa/latest.swift", "class latest {}"),
    ] {
        let file = root.join(p);
        fs::create_dir_all(file.parent().ok_or("path")?)?;
        fs::write(file, s)?;
    }
    drop(r.open(&root)?);
    Ok(r)
}
fn snapshot(path: &Path) -> Result<BTreeMap<PathBuf, (u64, SystemTime)>> {
    let mut files = BTreeMap::new();
    for e in fs::read_dir(path)? {
        let e = e?;
        let m = e.metadata()?;
        files.insert(e.path(), (m.len(), m.modified()?));
        if m.is_dir() {
            files.extend(snapshot(&e.path())?);
        }
    }
    Ok(files)
}
fn latency(mut run: impl FnMut() -> Result) -> Result<(u128, u128)> {
    let mut times = vec![];
    for _ in 0..101 {
        let start = Instant::now();
        run()?;
        times.push(start.elapsed().as_nanos());
    }
    times.sort();
    Ok((times[50], times[95]))
}
fn request() -> ContextRequestV3 {
    ContextRequestV3 {
        max_evidence: 32,
        files: vec!["a.rs".into()],
        budget_bytes: 32000,
        ..Default::default()
    }
}
fn changed() -> ContextRequestV3 {
    ContextRequestV3 {
        changes: vec![ChangedRange {
            rel_path: "a.rs".into(),
            old_line_start: 1,
            old_line_end: 200,
            new_line_start: 1,
            new_line_end: 200,
            kind: DiffChangeKind::Modified,
        }],
        ..request()
    }
}
fn coverage(r: &ReadEvidenceReport) -> (usize, usize, usize) {
    (
        r.snippets.iter().filter(|s| s.status == "ok").count(),
        r.snippets.len(),
        r.total_bytes,
    )
}
#[test]
fn measure() -> Result {
    let r = fixture()?;
    let before = snapshot(&r.hub())?;
    let g = RustGraph::open_readonly_offline(&r.hub(), &VerifiedProjectIdentity::bind(r.root())?)?
        .ok_or("graph")?;
    let s = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("budget")?;
    let v = ContextView::Store(&g);
    let mem = ContextView::Resident(&s);
    let mut ordered = true;
    for mut req in [request(), changed()] {
        for limit in [32000, 4000, 2500, 1500, 600] {
            req.budget_bytes = limit;
            let p = context_pack_v3(v, &req)?;
            assert_eq!(p, context_pack_v3(mem, &req)?);
            let bytes = serde_json::to_vec(&p)?.len();
            assert_eq!(p.estimated_bytes, bytes);
            assert!(bytes <= limit);
            if limit == 32000 {
                println!("prompt={}B", p.render_prompt(32000).len());
            }
            if req.changes.is_empty() && limit >= 1500 {
                assert_eq!(p.evidence_refs.len(), 1);
                assert!(
                    p.tiered_items
                        .iter()
                        .filter(|x| x.tier == 1 && x.relation == "caller")
                        .count()
                        >= if limit == 1500 { 3 } else { 8 }
                );
                if limit >= 2500 {
                    assert_eq!(p.cochange_related.len(), 3);
                }
            } else if !req.changes.is_empty() {
                if matches!(limit, 2500 | 4000) {
                    assert!(
                        !p.evidence_refs.is_empty()
                            && !p.unresolved_obligations.is_empty()
                            && p.tiered_items
                                .iter()
                                .any(|x| x.tier == 1 && x.relation == "caller"),
                        "missing signals at {limit}"
                    );
                }
                if limit == 1500 {
                    assert!(p.unresolved_obligations.len() >= 2);
                }
            }
            ordered &= p.tiered_items.windows(2).all(|w| {
                let key = |item: &TieredSummaryItem| {
                    (
                        item.tier,
                        item.rel_path.contains("tests/"),
                        item.relation == "callee",
                    )
                };
                key(&w[0]) <= key(&w[1])
            });
            println!(
                "changes={} {limit} {bytes}B refs/obs/t1call/peer={:?}",
                req.changes.len(),
                (
                    p.evidence_refs.len(),
                    p.unresolved_obligations.len(),
                    p.tiered_items
                        .iter()
                        .filter(|x| x.tier == 1 && x.relation == "caller")
                        .count(),
                    p.cochange_related.len()
                )
            );
        }
        req.budget_bytes = 8000;
        for (mode, view) in [("store", v), ("csr", mem)] {
            println!(
                "{mode} changes={} ns {:?}",
                req.changes.len(),
                latency(|| {
                    context_pack_v3(view, &req)?;
                    Ok(())
                })?
            );
        }
    }
    let mut refs = context_pack_v3(v, &changed())?.evidence_refs;
    refs.sort_by_key(|x| x.reason != "anchor");
    refs.truncate(9);
    println!(
        "span={} greedy={:?}",
        refs[0].line_end - refs[0].line_start + 1,
        coverage(&read_evidence(&r.root(), &refs, &BTreeMap::new(), 1600)?)
    );
    assert_eq!(refs.len(), 9);
    assert_eq!(refs[0].line_end - refs[0].line_start + 1, 48);
    assert_eq!(
        coverage(&read_evidence(&r.root(), &refs, &BTreeMap::new(), 1600)?),
        (1, 9, 1600)
    );
    let fair = read_evidence_fair(&r.root(), &refs, &BTreeMap::new(), 1600, 0)?;
    println!("fair={:?}", coverage(&fair));
    assert_eq!(coverage(&fair).0, 9);
    assert!(fair.truncated && fair.total_bytes <= 1600);
    let mut direct = 0;
    let mut stem = 0;
    for (file, want) in [
        ("compute.rs", "test_inline"),
        ("compute.ts", "testCompute"),
        ("logic.js", "testLogic"),
        ("compute.py", "test_compute"),
        ("compute.go", "TestCompute"),
        ("Invoice.java", "qa/InvoiceTest.java"),
        ("Price.kt", "qa/PriceTest.kt"),
        ("Cart.swift", "qa/CartTests.swift"),
        ("Contest.java", ""),
        ("contest.kt", ""),
        ("Latest.java", ""),
        ("latest.swift", ""),
    ] {
        let select = |view| select_minimal_tests(view, &[], &[file.into()], None, 1);
        let plan = select(v)?;
        assert_eq!(plan, select(mem)?);
        println!("{file} {:?}", plan.selected_tests);
        if want.is_empty() {
            assert!(plan.selected_tests.is_empty());
        } else if let Some(t) = plan.selected_tests.first() {
            if want.starts_with("qa/") {
                stem += usize::from(t.rel_path == want);
            } else {
                direct += usize::from(
                    t.evidence_reason == "direct_call"
                        && t.test_symbol.as_ref().is_some_and(|s| s.ends_with(want)),
                );
            }
        }
    }
    let hook = latency(|| {
        hook_recall_readonly(v, Some("alpha"), 5, 5, 5)?;
        Ok(())
    })?;
    println!("hook ns {hook:?} ordered={ordered} direct={direct} stem={stem}");
    assert_eq!(before, snapshot(&r.hub())?);
    assert!(hook.1 < 5_000_000);
    assert_eq!((ordered, direct, stem), (true, 5, 3));
    Ok(())
}

#[test]
fn windows_and_fairness() -> Result {
    let r = fixture()?;
    let root = r.root();
    let g = r.open(&root)?;
    let v = ContextView::Store(&g);
    for (file, cap, end) in [("a.rs", 7, 7), ("a.rs", u32::MAX, 200), ("helper.rs", 0, 1)] {
        let p = context_pack_v3(
            v,
            &ContextRequestV3 {
                files: vec![file.into()],
                max_evidence_span_lines: cap,
                ..request()
            },
        )?;
        assert_eq!(
            (p.evidence_refs[0].line_start, p.evidence_refs[0].line_end),
            (1, end)
        );
    }
    let mut a = context_pack_v3(v, &request())?.evidence_refs.remove(0);
    let mut b = context_pack_v3(
        v,
        &ContextRequestV3 {
            files: vec!["helper.rs".into()],
            ..request()
        },
    )?
    .evidence_refs
    .remove(0);
    let prev = BTreeMap::from([(a.id.clone(), a.stamp.clone())]);
    let mut stale = b.clone();
    stale.file_sha = "wrong-hash".into();
    let mut missing = b.clone();
    missing.rel_path = "../helper.rs".into();
    let mut link = b.clone();
    link.rel_path = "link.rs".into();
    #[cfg(unix)]
    std::os::unix::fs::symlink(root.join("helper.rs"), root.join("link.rs"))?;
    let report = read_evidence_fair(
        &root,
        &[a.clone(), stale, missing, link, b.clone()],
        &prev,
        10,
        0,
    )?;
    assert_eq!(
        report
            .snippets
            .iter()
            .map(|s| s.status.as_str())
            .collect::<Vec<_>>(),
        ["unchanged", "stale", "missing", "missing", "ok"]
    );
    assert_eq!(
        report.snippets[1].current_file_sha.as_ref(),
        Some(&b.file_sha)
    );
    assert_eq!(report.total_bytes, 10);
    let roll = read_evidence_fair(&root, &[b.clone(), a.clone()], &BTreeMap::new(), 40, 0)?;
    assert_eq!(roll.total_bytes, 40);
    assert!(
        roll.snippets[1]
            .content
            .as_ref()
            .is_some_and(|s| s.len() > 20)
    );
    fs::write(root.join("unicode.rs"), "猫猫猫")?;
    a.rel_path = "unicode.rs".into();
    a.file_sha = t3_core::sha256_hex("猫猫猫".as_bytes());
    for cap in [0, 2] {
        let fair = read_evidence_fair(&root, &[a.clone(), b.clone()], &BTreeMap::new(), 2, cap)?;
        assert!(fair.truncated);
        assert_eq!(fair.snippets[0].status, "truncated");
        assert!(fair.snippets[0].content.is_none());
        assert_eq!(fair.snippets[1].content.as_deref(), Some("fn"));
    }
    b.line_start = 0;
    let fair = read_evidence_fair(&root, &[a, b], &BTreeMap::new(), 50, 5)?;
    assert_eq!(fair.snippets[0].content.as_deref(), Some("猫"));
    assert_eq!(fair.snippets[1].status, "missing");
    Ok(())
}
#[test]
fn prompt() -> Result {
    let r = fixture()?;
    let g = r.open(&r.root())?;
    let mut p = context_pack_v3(ContextView::Store(&g), &changed())?;
    p.anchors[0].qualified_name = "中文入口".into();
    p.tiered_items[0].qualified_name = "中文入口".into();
    p.test_plan.selected_tests.push(SelectedTest {
        rel_path: "tests/check.rs".into(),
        test_symbol: Some("test_inline".into()),
        covered_obligation_ids: vec![],
        evidence_reason: "direct_call".into(),
        estimated_ms: 100,
    });
    for limit in [0, 1, 10, 256, 512, 2000, 4000, 8000] {
        let out = t3_rustgraph::format_context_pack_v3(&p, limit);
        assert_eq!(out, p.render_prompt(limit));
        assert!(out.len() <= limit);
        for unwanted in [
            "fileSha",
            "stamp",
            "qualifiedName",
            &p.anchors[0].id,
            &p.evidence_refs[0].file_sha,
        ] {
            assert!(!out.contains(unwanted));
        }
        if limit >= 256 {
            assert_eq!(out.matches("中文入口").count(), 1);
            assert!(out.contains("a.rs:L1-L200"));
            assert!(out.contains("Obligations & Contracts"));
        }
        if limit >= 512 {
            for header in [
                "Anchors",
                "Obligations & Contracts",
                "Direct Callers/Callees",
                "Read Slices",
                "Co-change Peers",
                "Suggested Tests",
            ] {
                assert!(out.contains(&format!("## {header}\n- ")));
            }
        }
    }
    Ok(())
}

#[test]
fn scarce_budget() -> Result {
    let r = fixture()?;
    let g = r.open(&r.root())?;
    let a = context_pack_v3(ContextView::Store(&g), &request())?
        .evidence_refs
        .remove(0);
    let fair = read_evidence_fair(
        &r.root(),
        &[a.clone(), a.clone(), a],
        &BTreeMap::new(),
        1,
        0,
    )?;
    assert_eq!(fair.snippets[0].content.as_deref(), Some("p"));
    assert_eq!(fair.snippets[1].status, "truncated");
    assert_eq!(fair.total_bytes, 1);
    Ok(())
}
#[test]
fn prompt_prefix() -> Result {
    let r = fixture()?;
    let g = r.open(&r.root())?;
    let mut p = context_pack_v3(ContextView::Store(&g), &changed())?;
    let original = p.render_prompt(32000);
    p.tiered_items.reverse();
    assert_eq!(p.render_prompt(32000), original);
    p.unresolved_obligations[0].source_symbol = "长".repeat(300);
    p.unresolved_obligations[1].source_symbol = "LOW_PRIORITY".into();
    assert!(!p.render_prompt(512).contains("LOW_PRIORITY"));
    p.anchors[0].rel_path = "目录".repeat(200);
    let text = p.render_prompt(32);
    assert!(text.starts_with("## Anchors\n- 目录") && text.ends_with('\n') && text.len() <= 32);
    Ok(())
}
#[test]
fn language_variants() -> Result {
    let r = Repo::new()?;
    let files = [
        (
            "ui.test.tsx",
            "function ui(){}\nfunction aaa(){ui()}\nfunction testUi(){ui()}",
            "testUi",
        ),
        (
            "one.test.cjs",
            "function one(){}\nfunction aaa(){one()}\nfunction testOne(){one()}",
            "testOne",
        ),
        (
            "two.test.mjs",
            "function two(){}\nfunction aaa(){two()}\nfunction testTwo(){two()}",
            "testTwo",
        ),
        (
            "__tests__/index.js",
            "function three(){}\nfunction aaa(){three()}\nfunction testThree(){three()}",
            "testThree",
        ),
        (
            "bench_test.go",
            "package bench\nfunc Work(){}\nfunc Aaa(){Work()}\nfunc BenchmarkWork(){Work()}",
            "BenchmarkWork",
        ),
        (
            "work_test.py",
            "def worker():\n    pass\ndef aaa():\n    worker()\ndef test_worker():\n    worker()",
            "test_worker",
        ),
        (
            "InvoiceTest.java",
            "class InvoiceTest { void runInvoice(){} void aaaSetup(){runInvoice();} void testInvoice(){runInvoice();} }",
            "testInvoice",
        ),
        (
            "JobTests.kt",
            "fun runJob() {}\nfun aaaSetup(){runJob()}\nfun testJob(){runJob()}",
            "testJob",
        ),
        (
            "CartTests.swift",
            "func runCart() {}\nfunc aaaSetup(){runCart()}\nfunc testCart(){runCart()}",
            "testCart",
        ),
        (
            "src/validator.ts",
            "function validate(){}\nfunction test(){validate()}\nfunction testConnection(){validate()}",
            "",
        ),
        (
            "src/network.py",
            "def connect():\n    pass\ndef test_connection():\n    connect()",
            "",
        ),
        ("OpenApiSpec.java", "class OpenApiSpec {}", ""),
        ("JobSpec.kt", "class JobSpec {}", ""),
        ("Spec.java", "class Spec {}", ""),
    ];
    for (file, source, _) in files {
        let path = r.root().join(file);
        fs::create_dir_all(path.parent().ok_or("path")?)?;
        fs::write(path, source)?;
    }
    let g = r.open(&r.root())?;
    let s = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("budget")?;
    let mut wrong = vec![];
    for (file, _, want) in files {
        let plan = |v| select_minimal_tests(v, &[], &[file.into()], None, 1);
        let a = plan(ContextView::Store(&g))?;
        assert_eq!(a, plan(ContextView::Resident(&s))?);
        if if want.is_empty() {
            !a.selected_tests.is_empty()
        } else {
            !a.selected_tests.first().is_some_and(|t| {
                t.evidence_reason == "direct_call"
                    && t.test_symbol.as_ref().is_some_and(|n| n.ends_with(want))
            })
        } {
            wrong.push((file, a.selected_tests));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
    Ok(())
}

fn path_fixture(files: &[(&str, &str)]) -> Result<Repo> {
    let r = Repo::new()?;
    for (path, source) in files {
        let file = r.root().join(path);
        fs::create_dir_all(file.parent().ok_or("parent")?)?;
        fs::write(file, source)?;
    }
    Ok(r)
}

#[test]
fn path_swiftpm_direct() -> Result {
    let file = "Tests/CartTests/CartFlow.swift";
    let r = path_fixture(&[
        ("Sources/Cart/Cart.swift", "func runCart() {}"),
        (file, "func testCart() { runCart() }"),
    ])?;
    let g = r.open(&r.root())?;
    let s = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("budget")?;
    let select = |v| select_minimal_tests(v, &[], &["Sources/Cart/Cart.swift".into()], None, 1);
    let plan = select(ContextView::Store(&g))?;
    assert_eq!(plan, select(ContextView::Resident(&s))?);
    assert!(
        plan.selected_tests
            .first()
            .is_some_and(|t| t.rel_path == file
                && t.evidence_reason == "direct_call"
                && t.test_symbol
                    .as_deref()
                    .is_some_and(|n| n.ends_with("testCart"))),
        "{plan:?}"
    );
    Ok(())
}

#[test]
fn path_existing_conventions() -> Result {
    for (file, source) in [
        ("qa/invoice_test.java", "class Invoice {}"),
        ("qa/price_test.kt", "class Price {}"),
        ("qa/cart_test.swift", "func cart() {}"),
        ("Test/Order.java", "class Order {}"),
    ] {
        let r = path_fixture(&[(file, source)])?;
        let g = r.open(&r.root())?;
        let plan = select_minimal_tests(ContextView::Store(&g), &[], &[file.into()], None, 1)?;
        assert!(
            plan.selected_tests.iter().any(|t| t.rel_path == file),
            "{file}: {plan:?}"
        );
    }
    Ok(())
}

#[test]
fn path_production_prefix() -> Result {
    let files = [
        ("src/obligations.rs", "pub fn rank() {}"),
        ("src/test_select.rs", "pub fn gain() { rank(); }"),
        ("src/test_runner.ts", "export function runner() {}"),
        ("src/test_utils.js", "export function utils() {}"),
    ];
    let r = path_fixture(&files)?;
    let g = r.open(&r.root())?;
    let s = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("budget")?;
    let obligation = ChangeObligation {
        id: "critical-call".into(),
        kind: ObligationKind::CallerUpdate,
        priority: "critical".into(),
        source_path: files[0].0.into(),
        source_symbol: "rank".into(),
        target_path: files[1].0.into(),
        target_symbol: Some("gain".into()),
        line: 1,
        reason: "update caller".into(),
        satisfied: false,
        contract_key: None,
    };
    let select = |obs: &[ChangeObligation], file: &str| -> Result<ObligationTestPlan> {
        let run = |v| select_minimal_tests(v, obs, &[file.into()], None, 10);
        let plan = run(ContextView::Store(&g))?;
        assert_eq!(plan, run(ContextView::Resident(&s))?);
        Ok(plan)
    };
    let plan = select(&[obligation], files[0].0)?;
    assert_eq!(plan.mode, "full_regression", "{plan:?}");
    assert!(plan.selected_tests.is_empty());
    assert_eq!(plan.uncovered_obligation_ids, ["critical-call"]);
    for (file, _) in &files[1..] {
        let plan = select(&[], file)?;
        assert!(plan.selected_tests.is_empty(), "{file}: {plan:?}");
    }
    Ok(())
}
