use std::{collections::BTreeMap, fs, path::PathBuf};
use t3_core::VerifiedProjectIdentity;
use t3_rustgraph::{context::*, resident::MemoryBudget, *};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl Temp {
    fn new(files: &[(&str, String)]) -> Result<Self> {
        static ID: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "v081-{}-{}",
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
    fn graph(&self) -> Result<RustGraph> {
        Ok(RustGraph::open_or_sync(
            &self.0.join("hub"),
            &VerifiedProjectIdentity::bind(self.0.join("repo"))?,
        )?
        .0)
    }
    fn root(&self) -> PathBuf {
        self.0.join("repo")
    }
}

const TARGETS: &[&str] = &[
    "execute_hook_bytes",
    "context_pack_v3",
    "SafePathGuard",
    "run_pre_invocation_with_codegraph",
];
const QUERY: &str =
    "execute_hook_bytes context_pack_v3 SafePathGuard run_pre_invocation_with_codegraph";

fn multi_symbol_fixture() -> Vec<(&'static str, String)> {
    // One exact definition per file: four exact anchors must yield four
    // separate evidence ranges.
    let mut files: Vec<(&'static str, String)> = vec![
        (
            "src/execute.rs",
            "pub fn ex_helper_a(){}\npub fn ex_helper_b(){}\npub fn execute_hook_bytes(bytes:&[u8],budget:usize,flags:u32)->usize{ex_helper_a();ex_helper_b();bytes.len()+budget+flags as usize}\n".into(),
        ),
        (
            "src/context.rs",
            "pub fn ctx_helper_a(){}\npub fn ctx_helper_c(){}\npub fn context_pack_v3(view:u32,anchors:usize,evidence:usize)->usize{ctx_helper_a();ctx_helper_c();(view as usize)+anchors+evidence}\n".into(),
        ),
        (
            "src/guard.rs",
            "pub struct SafePathGuard{pub root:std::path::PathBuf,pub depth:u32}\n".into(),
        ),
        (
            "src/invoke.rs",
            "pub fn in_helper_b(){}\npub fn in_helper_c(){}\npub fn run_pre_invocation_with_codegraph(hook:&str,guard:&SafePathGuard)->bool{in_helper_b();in_helper_c();!hook.is_empty()&&guard.depth>0}\n".into(),
        ),
    ];
    // Broad token-sharing noise: a hybrid recall for QUERY matches these by
    // partial tokens (execute/hook/bytes/context/pack/guard/...) long before
    // it reaches the exact definitions.
    let noise_words = [
        "execute",
        "hook",
        "bytes",
        "context",
        "pack",
        "guard",
        "invocation",
        "codegraph",
        "pre",
        "v3",
        "run",
        "safe",
    ];
    for (f, file) in ["src/noise1.rs", "src/noise2.rs", "src/noise3.rs"]
        .iter()
        .enumerate()
    {
        let mut src = String::new();
        for i in 0..12 {
            let w = noise_words[(f * 12 + i) % noise_words.len()];
            let w2 = noise_words[(f * 12 + i + 5) % noise_words.len()];
            src.push_str(&format!(
                "pub fn {w}_{w2}_noise_{f}_{i}(value:usize,extra:usize)->usize{{value+extra+{i}}}\n"
            ));
        }
        files.push((file, src));
    }
    // Many callers/callees so the tiered layer is large relative to 8000B.
    let mut callers = String::new();
    for i in 0..16 {
        callers.push_str(&format!(
            "pub fn caller_{i}()->usize{{execute_hook_bytes(&[],8000,1)+context_pack_v3(1,12,16)}}\n"
        ));
        callers.push_str(&format!(
            "pub fn caller_b_{i}()->bool{{run_pre_invocation_with_codegraph(\"x\",&SafePathGuard{{root:std::path::PathBuf::new(),depth:1}})}}\n"
        ));
    }
    files.push(("src/callers.rs", callers));
    files
}

fn pack_both(g: &RustGraph, req: &ContextRequestV3) -> Result<Vec<ContextPackV3>> {
    let snap = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("snapshot")?;
    let s = context_pack_v3(ContextView::Store(g), req)?;
    let r = context_pack_v3(ContextView::Resident(&snap), req)?;
    assert_eq!(
        serde_json::to_vec(&s)?,
        serde_json::to_vec(&r)?,
        "Store and Resident packs must be byte-identical"
    );
    Ok(vec![s, r])
}

fn assert_refs_readable(t: &Temp, p: &ContextPackV3) -> Result<()> {
    assert!(
        p.evidence_refs.len() >= 4,
        "expected >=4 evidence refs, got {} (anchors={}, truncated={})",
        p.evidence_refs.len(),
        p.anchors.len(),
        p.truncated
    );
    let report = read_evidence(&t.root(), &p.evidence_refs, &BTreeMap::new(), 1 << 20)?;
    assert_eq!(report.snippets.len(), p.evidence_refs.len());
    assert!(
        report.snippets.iter().all(|s| s.status == "ok"),
        "all refs must read ok: {:?}",
        report
            .snippets
            .iter()
            .map(|s| (s.rel_path.clone(), s.status.clone()))
            .collect::<Vec<_>>()
    );
    Ok(())
}

#[test]
fn multi_exact_identifiers_get_complete_coverage() -> Result<()> {
    let files = multi_symbol_fixture();
    let t = Temp::new(&files)?;
    let g = t.graph()?;
    let req = ContextRequestV3 {
        query: Some(QUERY.into()),
        budget_bytes: 8000,
        ..Default::default()
    };
    let req_inline = ContextRequestV3 {
        inline_snippets: true,
        ..req.clone()
    };
    for req in [&req, &req_inline] {
        for p in &pack_both(&g, req)? {
            assert!(
                p.estimated_bytes <= 8000,
                "over budget: {}",
                p.estimated_bytes
            );
            // Every identifier resolves exactly, so partial-token noise must not
            // fill the remaining anchor slots (baseline: only the true hits).
            assert_eq!(
                p.anchors.len(),
                TARGETS.len(),
                "all-exact query must keep only true anchors, got {:?}",
                p.anchors
                    .iter()
                    .map(|a| a.qualified_name.clone())
                    .collect::<Vec<_>>()
            );
            for name in TARGETS {
                assert!(
                    p.anchors.iter().any(|a| a.qualified_name == *name
                        || a.qualified_name.ends_with(&format!("::{name}"))),
                    "exact anchor {name} missing from {:?}",
                    p.anchors
                        .iter()
                        .map(|a| a.qualified_name.clone())
                        .collect::<Vec<_>>()
                );
            }
            // Complete coverage first: the first four anchors are the exact hits,
            // not broad partial-token noise.
            let first4: Vec<&str> = p
                .anchors
                .iter()
                .take(4)
                .map(|a| a.qualified_name.as_str())
                .collect();
            for name in TARGETS {
                assert!(
                    first4
                        .iter()
                        .any(|a| *a == *name || a.ends_with(&format!("::{name}"))),
                    "exact anchor {name} not in first four {first4:?}"
                );
            }
            assert_refs_readable(&t, p)?;
        }
    }
    Ok(())
}

#[test]
fn first_term_partial_cannot_squeeze_later_exact() -> Result<()> {
    let files = multi_symbol_fixture();
    let t = Temp::new(&files)?;
    let g = t.graph()?;
    // First term has no exact definition (only partial/search matches); the
    // second term resolves exactly. With a single anchor slot, the true
    // definition must win.
    let p = context_pack_v3(
        ContextView::Store(&g),
        &ContextRequestV3 {
            query: Some("execute_hook context_pack_v3".into()),
            budget_bytes: 8000,
            max_anchors: 1,
            ..Default::default()
        },
    )?;
    assert_eq!(p.anchors.len(), 1, "anchors: {:?}", p.anchors);
    assert!(
        p.anchors[0].qualified_name == "context_pack_v3"
            || p.anchors[0].qualified_name.ends_with("::context_pack_v3"),
        "exact second term must own the only slot, got {:?}",
        p.anchors[0].qualified_name
    );
    Ok(())
}

#[test]
fn exact_in_test_beats_partial_in_prod_for_single_slot() -> Result<()> {
    // The exact hit lives only in a test path; the other term matches
    // only partially in production. Strict exactness must outrank the
    // production preference, so the test-path exact hit owns the slot.
    let t = Temp::new(&[
        ("src/prod.rs", "pub fn widget_prod_case_helper(){}\n".into()),
        (
            "tests/widget_cases.rs",
            "pub fn widget_only_case(){}\n".into(),
        ),
    ])?;
    let g = t.graph()?;
    let p = context_pack_v3(
        ContextView::Store(&g),
        &ContextRequestV3 {
            query: Some("widget_only_case widget_prod_case".into()),
            budget_bytes: 8000,
            max_anchors: 1,
            ..Default::default()
        },
    )?;
    assert_eq!(p.anchors.len(), 1, "anchors: {:?}", p.anchors);
    assert!(
        p.anchors[0].qualified_name == "widget_only_case"
            || p.anchors[0].qualified_name.ends_with("::widget_only_case"),
        "exact hit in test path must own the only slot, got {:?}",
        p.anchors[0].qualified_name
    );
    Ok(())
}

#[test]
fn files_pack_fit_keeps_at_least_four_readable_refs() -> Result<()> {
    // 12 anchors whose ranges stay separate (>4 lines apart), with caller and
    // callee layers, at 8000B: fit must trim tail anchors / neighbor layers
    // before it drops evidence_refs below four.
    let mut a = String::new();
    for i in 0..12 {
        a.push_str(&format!(
            "pub fn target_alpha_entry_point_for_fixture_purpose_{i:02}(value:usize,extra:usize,flags:u32,mode:u32,depth:u32,count:usize,context:usize)->usize{{\n helper_with_long_name_for_alpha_{i:02}a(value,extra,flags,mode,depth,count,context)+helper_with_long_name_for_alpha_{i:02}b(extra,value,flags,mode,depth,count,context)+(flags+mode) as usize\n}}\n"
        ));
        for _ in 0..8 {
            a.push_str("// padding line to keep evidence ranges separate\n");
        }
    }
    let mut b = String::from("use crate::alpha::*;\n");
    for i in 0..12 {
        b.push_str(&format!(
            "pub fn helper_with_long_name_for_alpha_{i:02}a(value:usize,extra:usize,flags:u32,mode:u32,depth:u32,count:usize,context:usize)->usize{{value+extra+flags as usize+{i}}}\n"
        ));
        b.push_str(&format!(
            "pub fn helper_with_long_name_for_alpha_{i:02}b(value:usize,extra:usize,flags:u32,mode:u32,depth:u32,count:usize,context:usize)->usize{{value+extra+flags as usize+{i}}}\n"
        ));
        b.push_str(&format!(
            "pub fn drive_target_alpha_entry_point_for_fixture_purpose_{i:02}()->usize{{target_alpha_entry_point_for_fixture_purpose_{i:02}(1,2,3,4,5,6,7)}}\n"
        ));
    }
    let mut c = String::from("use crate::alpha::*;\n");
    for i in 0..12 {
        c.push_str(&format!(
            "pub fn external_caller_for_target_alpha_{i:02}()->usize{{target_alpha_entry_point_for_fixture_purpose_{i:02}(1,2,3,4,5,6,7)}}\n"
        ));
    }
    let mut it = String::from("use crate::alpha::*;\n");
    for i in 0..12 {
        it.push_str(&format!(
            "#[test] fn integration_target_{i:02}(){{assert!(target_alpha_entry_point_for_fixture_purpose_{i:02}(1,2,3,4,5,6,7)>0);}}\n"
        ));
    }
    let t = Temp::new(&[
        (
            "src/deeply/nested/module/subsystem/alpha/beta/gamma/delta/epsilon/alpha_fixture.rs",
            a,
        ),
        (
            "src/deeply/nested/module/subsystem/alpha/beta/gamma/delta/epsilon/beta_fixture.rs",
            b,
        ),
        (
            "src/deeply/nested/module/subsystem/alpha/beta/gamma/delta/epsilon/gamma_fixture.rs",
            c,
        ),
        ("tests/integration_flow.rs", it),
    ])?;
    let g = t.graph()?;
    // Symbols request (not files-only): the refs-preserving fit gradient is
    // scoped to query/symbols requests, so this also guards that boundary.
    let req = ContextRequestV3 {
        symbols: (0..12)
            .map(|i| format!("target_alpha_entry_point_for_fixture_purpose_{i:02}"))
            .collect(),
        budget_bytes: 8000,
        ..Default::default()
    };
    for p in &pack_both(&g, &req)? {
        assert!(
            p.anchors.len() >= 4,
            "fit must keep at least the protected anchor prefix, got {}",
            p.anchors.len()
        );
        assert!(
            p.estimated_bytes <= 8000,
            "over budget: {}",
            p.estimated_bytes
        );
        assert_refs_readable(&t, p)?;
    }
    Ok(())
}

#[test]
fn natural_language_recall_and_unknowns_still_work() -> Result<()> {
    let files = multi_symbol_fixture();
    let t = Temp::new(&files)?;
    let g = t.graph()?;
    // Plain-word query: not a pure identifier list, so hybrid recall applies.
    let p = context_pack_v3(
        ContextView::Store(&g),
        &ContextRequestV3 {
            query: Some("execute hook bytes".into()),
            budget_bytes: 8000,
            ..Default::default()
        },
    )?;
    assert!(
        p.anchors
            .iter()
            .any(|a| a.qualified_name == "execute_hook_bytes"),
        "natural-language recall lost the target: {:?}",
        p.anchors
            .iter()
            .map(|a| a.qualified_name.clone())
            .collect::<Vec<_>>()
    );
    // Unmatched exact term is reported, and a tiny budget stays bounded.
    let req = ContextRequestV3 {
        query: Some("execute_hook_bytes totally_unmatched_symbol_xyz".into()),
        budget_bytes: 8000,
        ..Default::default()
    };
    let p = context_pack_v3(ContextView::Store(&g), &req)?;
    assert!(
        p.unknowns
            .iter()
            .any(|u| u == "unmatched_term:totally_unmatched_symbol_xyz"),
        "unknown term not reported: {:?}",
        p.unknowns
    );
    let tiny = ContextRequestV3 {
        budget_bytes: 600,
        ..req
    };
    let p = context_pack_v3(ContextView::Store(&g), &tiny)?;
    assert!(
        p.estimated_bytes <= 600,
        "tiny budget exceeded: {}",
        p.estimated_bytes
    );
    Ok(())
}
