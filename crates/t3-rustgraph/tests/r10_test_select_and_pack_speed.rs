use std::{fs, path::PathBuf};
use t3_core::VerifiedProjectIdentity;
use t3_rustgraph::{context::*, resident::MemoryBudget, *};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
const FIX: &[(&str, &str)] = &[
    ("src/leaf.rs", "pub fn prod_leaf(){}"),
    ("src/api.rs", "pub fn api_wrap(){prod_leaf();}"),
    (
        "tests/flow.rs",
        "struct Fixture; impl Fixture {fn sync(){api_wrap();}} fn test_end_to_end(){Fixture::sync();}",
    ),
    (
        "tests/case.rs",
        "fn helper(){prod_leaf();} fn real_integration_case(){helper();}",
    ),
    ("src/inner.ts", "export function inner(){}"),
    (
        "src/service.ts",
        "import { inner } from './inner'; export function serve(){inner();}",
    ),
    (
        "tests/service.test.ts",
        "import { serve } from '../src/service'; function testFlow(){serve();}",
    ),
    ("src/pricing/calc.ts", "export function calc(){}"),
    (
        "e2e/checkout_flow.spec.ts",
        "import { calc } from '../src/pricing/calc'; describe('checkout',()=>{it('works',()=>{calc();})})",
    ),
    ("py/core.py", "def pycore():\n    pass"),
    (
        "py/service.py",
        "from py.core import pycore\ndef service():\n    pycore()",
    ),
    (
        "py/test_service.py",
        "from py.service import service\ndef test_flow():\n    service()",
    ),
    ("go/core.go", "package foo\nfunc Core(){}"),
    ("go/api.go", "package foo\nfunc Api(){Core()}"),
    ("go/api_test.go", "package foo\nfunc TestApi(){Api()}"),
];
struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl Temp {
    fn new(files: &[(&str, &str)]) -> Result<Self> {
        static ID: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "r10-{}-{}",
            std::process::id(),
            ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir(&dir)?;
        let t = Self(dir);
        for (p, s) in files {
            let f = t.0.join("repo").join(p);
            fs::create_dir_all(f.parent().ok_or("parent")?)?;
            fs::write(f, s)?;
        }
        Ok(t)
    }
    fn graph(&self, root: &str) -> Result<RustGraph> {
        Ok(RustGraph::open_or_sync(
            &self.0.join("hub"),
            &VerifiedProjectIdentity::bind(self.0.join(root))?,
        )?
        .0)
    }
}
fn plan(
    g: &RustGraph,
    file: &str,
    profile: Option<&TestCostProfile>,
) -> Result<ObligationTestPlan> {
    let snap = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("snapshot")?;
    let f = |v| select_minimal_tests(v, &[], &[file.into()], profile, 10);
    let o = f(ContextView::Store(g))?;
    assert_eq!(
        serde_json::to_vec(&o)?,
        serde_json::to_vec(&f(ContextView::Resident(&snap))?)?
    );
    Ok(o)
}
#[test]
fn multilingual() -> Result {
    let t = Temp::new(FIX)?;
    let g = t.graph("repo")?;
    for (file, name) in [
        ("src/leaf.rs", "test_end_to_end"),
        ("src/api.rs", "test_end_to_end"),
        ("src/inner.ts", "testFlow"),
        ("py/core.py", "test_flow"),
        ("go/core.go", "TestApi"),
    ] {
        let o = plan(&g, file, None)?;
        assert!(
            o.selected_tests
                .iter()
                .any(|s| s.test_symbol.as_deref() == Some(name)
                    && s.evidence_reason == "transitive_call"),
            "{file} {o:?}"
        );
    }
    let o = plan(&g, "src/pricing/calc.ts", None)?;
    assert_eq!(o.selected_tests[0].evidence_reason, "test_import");
    Ok(())
}

#[test]
fn helper_chains_and_orphans() -> Result {
    for (body, name, reason) in [
        (
            "fn helper(){leaf();} fn session(){helper();}",
            "session",
            "transitive_call",
        ),
        (
            "struct Fixture; impl Fixture{fn sync(){leaf();}} fn helper(){Fixture::sync();} fn test_behavior(){helper();}",
            "test_behavior",
            "transitive_call",
        ),
        ("fn helper(){leaf();}", "helper", "direct_call"),
        (
            "fn helper(){leaf();} fn real_integration_case(){helper();}",
            "real_integration_case",
            "transitive_call",
        ),
    ] {
        let t = Temp::new(&[
            ("lib.rs", "pub fn leaf(){} fn business(){leaf();}"),
            ("tests/check.rs", body),
        ])?;
        let o = plan(&t.graph("repo")?, "lib.rs", None)?;
        assert_eq!(
            o.selected_tests[0].test_symbol.as_deref(),
            Some(name),
            "{o:?}"
        );
        assert_eq!(o.selected_tests[0].evidence_reason, reason);
    }
    Ok(())
}

#[test]
fn signal_order_and_cost() -> Result {
    let t = Temp::new(&[
        ("src/price.ts", "export function price(){}"),
        (
            "src/api.ts",
            "import {price} from './price'; export function api(){price();}",
        ),
        (
            "tests/direct.spec.ts",
            "import {price} from '../src/price'; function testDirect(){price();}",
        ),
        (
            "tests/flow.spec.ts",
            "import {api} from '../src/api'; function testFlow(){api();}",
        ),
        ("tests/price.spec.ts", "const x=1;"),
    ])?;
    let g = t.graph("repo")?;
    let mut profile = TestCostProfile::default();
    for (path, name, reason) in [
        ("tests/direct.spec.ts", Some("testDirect"), "direct_call"),
        ("tests/flow.spec.ts", Some("testFlow"), "transitive_call"),
        ("tests/profile.ts", None, "profile_coverage"),
        ("tests/direct.spec.ts", None, "test_import"),
        ("tests/flow.spec.ts", None, "test_import"),
        ("tests/price.spec.ts", None, "module_or_stem"),
    ] {
        profile.entries.push(TestCostEntry {
            rel_path: path.into(),
            test_symbol: name.map(str::to_owned),
            avg_duration_ms: 100,
            covered_paths: if reason == "profile_coverage" {
                vec!["src/price.ts".into()]
            } else {
                vec![]
            },
            ..Default::default()
        });
    }
    for i in 0..profile.entries.len() {
        let o = plan(&g, "src/price.ts", Some(&profile))?;
        let s = &o.selected_tests[0];
        let entry = &mut profile.entries[i];
        assert_eq!(
            (&s.rel_path, &s.test_symbol),
            (&entry.rel_path, &entry.test_symbol)
        );
        assert_eq!(
            s.evidence_reason,
            [
                "direct_call",
                "transitive_call",
                "profile_coverage",
                "test_import",
                "test_import",
                "module_or_stem"
            ][i]
        );
        entry.avg_duration_ms = 2000;
    }
    Ok(())
}

fn link_fixture(t: &Temp) -> Result {
    for args in [
        &["init", "-q"][..],
        &["add", "."],
        &[
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "user.name=fixture",
            "commit",
            "-qm",
            "base",
        ],
        &["worktree", "add", "-q", "--detach", "../linked"],
    ] {
        let mut cmd = std::process::Command::new("git");
        for (key, _) in std::env::vars_os() {
            if key.as_encoded_bytes().starts_with(b"GIT_") {
                cmd.env_remove(key);
            }
        }
        assert!(
            cmd.current_dir(t.0.join("repo"))
                .args(args)
                .status()?
                .success()
        );
    }
    Ok(())
}

#[test]
fn offline_import_after_base_evolution() -> Result {
    let t = Temp::new(&[("src/api.js", "export function api(){}")])?;
    link_fixture(&t)?;
    fs::create_dir_all(t.0.join("linked/e2e"))?;
    fs::write(
        t.0.join("linked/e2e/shop.spec.js"),
        "import { api } from '../src/api'; it('ok', () => api());",
    )?;
    t.graph("repo")?;
    let db = t.graph("linked")?.db_path().to_owned();
    let id = VerifiedProjectIdentity::bind(t.0.join("linked"))?;
    let state = || -> Result<_> {
        for suffix in ["-wal", "-shm", "-journal"] {
            assert!(!db.with_file_name(format!("graph.sqlite{suffix}")).exists());
        }
        let meta = fs::metadata(&db)?;
        Ok((
            meta.modified()?,
            meta.len(),
            t3_core::sha256_hex(&fs::read(&db)?),
        ))
    };
    let check = |live: bool| -> Result {
        let before = state()?;
        let g = RustGraph::open_readonly_offline(&t.0.join("hub"), &id)?.ok_or("offline")?;
        let o = plan(&g, "src/api.js", None)?;
        drop(g);
        assert_eq!(before, state()?);
        assert_eq!(o.selected_tests.len(), usize::from(live), "{o:?}");
        if live {
            assert_eq!(o.selected_tests[0].rel_path, "e2e/shop.spec.js");
            assert_eq!(o.selected_tests[0].evidence_reason, "test_import");
        }
        Ok(())
    };
    check(true)?;
    fs::write(
        t.0.join("repo/src/api.js"),
        "// moved
export function api(){}",
    )?;
    t.graph("repo")?;
    check(true)?;
    fs::remove_file(t.0.join("repo/src/api.js"))?;
    t.graph("repo")?;
    check(false)?;
    fs::write(t.0.join("repo/src/api.js"), "export function api(){}")?;
    t.graph("repo")?;
    fs::remove_file(t.0.join("linked/src/api.js"))?;
    t.graph("linked")?;
    check(false)
}

#[test]
fn wrapper_import_overlay() -> Result {
    let t = Temp::new(&[
        ("src/core.js", "export function core(){}"),
        (
            "src/api.js",
            "import {core} from './core'; export function api(){core();}",
        ),
        (
            "e2e/shop.spec.js",
            "import {api} from '../src/api';it('ok',()=>api());",
        ),
        ("e2e/barrel.spec.js", "export {api} from '../src/api';"),
    ])?;
    link_fixture(&t)?;
    let base = t.graph("repo")?;
    for g in [&base, &t.graph("linked")?] {
        for path in ["src/api.js", "src/core.js"] {
            let o = plan(g, path, None)?;
            assert_eq!(o.selected_tests[0].rel_path, "e2e/shop.spec.js");
            assert_eq!(o.selected_tests[0].evidence_reason, "test_import");
        }
    }
    fs::write(
        t.0.join("linked/src/api.js"),
        "export function replaced(){}",
    )?;
    let linked = t.graph("linked")?;
    let o = plan(&linked, "src/api.js", None)?;
    // An unresolved import retains file-level evidence after an export rename.
    assert_eq!(o.selected_tests[0].evidence_reason, "test_import");
    let db = rusqlite::Connection::open(linked.db_path())?;
    // Reproduce an inherited edge whose old symbol is hidden by the overlay.
    db.execute(
        "DELETE FROM cg_edges WHERE worktree_id<>'' AND src_rel_path='e2e/shop.spec.js'",
        [],
    )?;
    drop(db);
    assert_eq!(
        plan(&linked, "src/api.js", None)?.selected_tests,
        o.selected_tests
    );
    drop(linked);
    fs::remove_file(t.0.join("linked/src/api.js"))?;
    assert!(
        plan(&t.graph("linked")?, "src/api.js", None)?
            .selected_tests
            .is_empty()
    );
    fs::remove_file(t.0.join("linked/e2e/shop.spec.js"))?;
    fs::write(
        t.0.join("linked/src/api.js"),
        "import {core} from './core'; export function api(){core();}",
    )?;
    assert!(
        plan(&t.graph("linked")?, "src/core.js", None)?
            .selected_tests
            .is_empty()
    );
    assert_eq!(plan(&base, "src/core.js", None)?.selected_tests.len(), 1);
    Ok(())
}

fn change() -> ChangedRange {
    ChangedRange {
        rel_path: "api.rs".into(),
        old_line_start: 0,
        old_line_end: 0,
        new_line_start: 0,
        new_line_end: 0,
        kind: DiffChangeKind::Modified,
    }
}

#[test]
fn pack_base_files() -> Result {
    use SymbolChangeKind::*;
    for (old, new, kind) in [
        (
            "pub fn calc(x:i32){}",
            "pub fn calc(x:i32,y:i32){}",
            Some(SignatureChanged),
        ),
        ("pub fn legacy(){}", "", Some(Deleted)),
        (
            "pub fn old_work(){work();}",
            "pub fn new_work(){work();}",
            Some(Renamed),
        ),
        (
            "pub fn calc(x:i32){}",
            "// note\npub fn calc(x:i32){}",
            None,
        ),
    ] {
        let t = Temp::new(&[
            ("api.rs", new),
            ("caller.rs", "fn caller(){calc(1);legacy();old_work();}"),
        ])?;
        let g = t.graph("repo")?;
        let snap = g
            .build_resident_snapshot(&MemoryBudget::default())?
            .ok_or("snapshot")?;
        let req = ContextRequestV3 {
            changes: vec![change()],
            base_files: [("api.rs".into(), old.into())].into(),
            ..Default::default()
        };
        let s = ContextView::Store(&g);
        let p = context_pack_v3(s, &req)?;
        assert_eq!(
            serde_json::to_vec(&p)?,
            serde_json::to_vec(&context_pack_v3(ContextView::Resident(&snap), &req)?)?
        );
        let report = impact_between(
            None,
            s,
            &ImpactBetweenRequest {
                changes: req.changes,
                base_files: req.base_files,
                ..Default::default()
            },
        )?;
        assert_eq!(report.changed_symbols.first().map(|f| f.change_type), kind);
        assert_eq!(p.unresolved_obligations, report.unresolved_obligations);
        assert_eq!(
            p.unresolved_obligations.len(),
            usize::from(kind.is_some()),
            "{p:?}"
        );
        if let Some(o) = p.unresolved_obligations.first() {
            assert_eq!(o.target_path, "caller.rs");
            assert_eq!(o.kind, ObligationKind::CallerUpdate);
        }
    }
    Ok(())
}

// Independent, allocation-heavy reference. Re-encode each binary-search probe
// until the estimatedBytes field describes the serialized document.
macro_rules! exact {
    ($doc:ident) => {{
        $doc.estimated_bytes = 0;
        loop {
            let n = serde_json::to_vec(&$doc)?.len();
            if n == $doc.estimated_bytes {
                break n;
            }
            $doc.estimated_bytes = n;
        }
    }};
}
fn pack_oracle(mut p: ContextPackV3, budget: usize) -> Result<ContextPackV3> {
    if exact!(p) <= budget {
        return Ok(p);
    }
    p.truncated = true;
    if p.coverage == "full" {
        p.coverage = "partial".into();
    }
    macro_rules! trim {
        ($field:expr,$floor:expr) => {{
            let floor = $floor;
            if $field.len() > floor {
                let tail = $field.split_off(floor);
                if exact!(p) <= budget {
                    let (mut lo, mut hi) = (0, tail.len());
                    while lo < hi {
                        let mid = (lo + hi).div_ceil(2);
                        $field.truncate(floor);
                        $field.extend_from_slice(&tail[..mid]);
                        if exact!(p) <= budget {
                            lo = mid;
                        } else {
                            hi = mid - 1;
                        }
                    }
                    $field.truncate(floor);
                    $field.extend_from_slice(&tail[..lo]);
                    exact!(p);
                    return Ok(p);
                }
            }
        }};
    }
    // This fixture has only anchors in one file, no contracts or obligations.
    assert_eq!(p.affected_files, ["api.rs"]);
    assert!(
        p.tiered_items
            .iter()
            .all(|s| s.tier == 0 && s.signature.len() <= 96)
    );
    trim!(p.cochange_related, 2);
    trim!(p.evidence_refs, 4);
    trim!(p.cochange_related, 0);
    trim!(p.affected_files, 0);
    trim!(p.evidence_refs, 2);
    trim!(p.evidence_refs, 0);
    trim!(p.test_plan.modules, 0);
    trim!(p.tiered_items, 0);
    trim!(p.anchors, 0);
    Err("pack too small".into())
}
fn review_oracle(mut b: ReviewBrief, budget: usize) -> Result<ReviewBrief> {
    if exact!(b) <= budget {
        return Ok(b);
    }
    b.truncated = true;
    macro_rules! trim {
        ($field:ident,$floor:expr) => {{
            let floor = $floor;
            if b.$field.len() > floor {
                let total = b.$field.len() + b.omitted_counts.$field;
                let tail = b.$field.split_off(floor);
                b.omitted_counts.$field = total - floor;
                if exact!(b) <= budget {
                    let (mut lo, mut hi) = (0, tail.len());
                    while lo + 1 < hi {
                        let mid = (lo + hi) / 2;
                        b.$field.truncate(floor);
                        b.$field.extend_from_slice(&tail[..mid]);
                        b.omitted_counts.$field = total - floor - mid;
                        if exact!(b) <= budget {
                            lo = mid;
                        } else {
                            hi = mid;
                        }
                    }
                    b.$field.truncate(floor + lo);
                    b.omitted_counts.$field = total - floor - lo;
                    exact!(b);
                    return Ok(b);
                }
            }
        }};
    }
    trim!(suggested_tests, 0);
    trim!(changed_symbols, 0);
    trim!(
        unresolved_obligations,
        b.unresolved_obligations
            .partition_point(|o| matches!(o.priority.as_str(), "critical" | "high"))
    );
    for cap in [8, 4, 2, 1, 0] {
        trim!(unmodified_callers, cap);
        trim!(blast_siblings, cap);
        trim!(missed_cochange_peers, cap);
    }
    trim!(
        unresolved_obligations,
        b.unresolved_obligations
            .partition_point(|o| o.priority == "critical")
    );
    trim!(unresolved_obligations, 0);
    trim!(incremental_arch_alerts, 0);
    Err("brief too small".into())
}

#[test]
fn exact_prefixes() -> Result {
    let source = (0..14)
        .map(|i| format!("pub fn operation_{i}(){{}}\n"))
        .collect::<String>();
    let t = Temp::new(&[
        ("api.rs", &source),
        ("one.rs", "fn one(){}"),
        ("two.rs", "fn two(){}"),
        ("three.rs", "fn three(){}"),
    ])?;
    let g = t.graph("repo")?;
    let db = rusqlite::Connection::open(g.db_path())?;
    db.execute_batch("INSERT OR REPLACE INTO cg_meta(key,value) VALUES ('cochange_complete','1'),('cochange_version','1');
INSERT INTO cg_cochange VALUES ('','api.rs','one.rs',5,0.8,1),('','api.rs','two.rs',4,0.7,1),('','api.rs','three.rs',3,0.6,1);")?;
    drop(db);
    drop(g);
    let g = RustGraph::open_readonly_offline(
        &t.0.join("hub"),
        &VerifiedProjectIdentity::bind(t.0.join("repo"))?,
    )?
    .ok_or("ro")?;
    let snap = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("snapshot")?;
    let s = ContextView::Store(&g);
    let r = ContextView::Resident(&snap);
    let pack = |v, budget_bytes| {
        context_pack_v3(
            v,
            &ContextRequestV3 {
                files: vec!["api.rs".into()],
                budget_bytes,
                max_anchors: 20,
                ..Default::default()
            },
        )
    };
    let brief = |v, budget_bytes| {
        review_brief(
            v,
            None,
            &ReviewBriefRequest {
                changes: vec![change()],
                budget_bytes,
                ..Default::default()
            },
        )
    };
    let full = pack(s, 32000)?;
    let review = brief(s, 8192)?;
    assert_eq!(full.cochange_related.len(), 3);
    assert!(!full.truncated && !review.truncated);
    assert!(review.changed_symbols.len() > 10);
    let mut one = full.clone();
    one.cochange_related.truncate(1);
    one.coverage = "partial".into();
    one.truncated = true;
    let boundary = exact!(one);
    for budget in [
        512,
        600,
        999,
        1000,
        1024,
        1500,
        2048,
        4096,
        8000,
        8192,
        32000,
        boundary - 1,
        boundary,
    ] {
        if budget >= 600 {
            let p = pack(s, budget)?;
            let bytes = serde_json::to_vec(&p)?;
            assert_eq!(bytes.len(), p.estimated_bytes);
            assert!(bytes.len() <= budget);
            assert_eq!(bytes, serde_json::to_vec(&pack(r, budget)?)?);
            assert_eq!(p, pack_oracle(full.clone(), budget)?, "budget {budget}");
            if budget == boundary || budget == boundary - 1 {
                assert_eq!(p.cochange_related.len(), usize::from(budget == boundary));
            }
        }
        let b = brief(s, budget)?;
        let bytes = serde_json::to_vec(&b)?;
        assert_eq!(bytes.len(), b.estimated_bytes);
        assert!(bytes.len() <= budget);
        assert_eq!(bytes, serde_json::to_vec(&brief(r, budget)?)?);
        assert_eq!(
            b,
            review_oracle(review.clone(), budget.min(8192))?,
            "budget {budget}"
        );
    }
    Ok(())
}

#[test]
fn signature_evidence_in_production_file() -> Result {
    let t = Temp::new(&[(
        "api.rs",
        "pub fn leaf(){} fn business(){leaf();} fn behavior(){leaf();}",
    )])?;
    let g = t.graph("repo")?;
    assert!(plan(&g, "api.rs", None)?.selected_tests.is_empty());
    // Some extractors store attributes in signatures. Exercise the indexed DTO
    // directly so the test is independent of the Rust grammar's attribute nodes.
    let db = rusqlite::Connection::open(g.db_path())?;
    for attr in ["#[test]", "#[tokio::test]", "#[rstest]", "@Test"] {
        assert_eq!(
            db.execute(
                "UPDATE cg_symbols SET signature=?1 WHERE name='behavior'",
                [format!("{attr} fn behavior()")]
            )?,
            1
        );
        let o = plan(&g, "api.rs", None)?;
        assert_eq!(o.selected_tests[0].test_symbol.as_deref(), Some("behavior"));
        assert_eq!(o.selected_tests[0].evidence_reason, "direct_call");
    }
    Ok(())
}
