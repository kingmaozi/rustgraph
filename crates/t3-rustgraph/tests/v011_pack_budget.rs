use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};
use t3_core::VerifiedProjectIdentity;
use t3_rustgraph::{context::*, resident::MemoryBudget, *};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .current_dir(dir)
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
    if !out.status.success() {
        return Err(format!(
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        )
        .into());
    }
    Ok(String::from_utf8(out.stdout)?.trim().to_owned())
}

impl Temp {
    fn new(files: &[(&str, String)]) -> Result<Self> {
        static ID: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "v011-budget-{}-{}",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir)?;
        let t = Self(dir.canonicalize()?);
        for (p, s) in files {
            let f = t.root().join(p);
            fs::create_dir_all(f.parent().ok_or("parent")?)?;
            fs::write(f, s)?;
        }
        Ok(t)
    }

    fn seed_cochange(&self, paths: &[&str], commits: usize) -> Result {
        let root = self.root();
        git(&root, &["init"])?;
        for round in 0..commits {
            for rel in paths {
                let f = root.join(rel);
                let mut content = fs::read_to_string(&f)?;
                content.push_str(&format!("// cochange round {round}\n"));
                fs::write(f, content)?;
            }
            git(&root, &["add", "-A"])?;
            git(&root, &["commit", "-m", &format!("cochange-{round}")])?;
        }
        Ok(())
    }

    fn graph(&self) -> Result<RustGraph> {
        Ok(RustGraph::open_or_sync(
            &self.0.join("hub"),
            &VerifiedProjectIdentity::bind(self.root())?,
        )?
        .0)
    }

    fn root(&self) -> PathBuf {
        self.0.join("repo")
    }
}

fn compact_budget_fixture() -> Vec<(&'static str, String)> {
    let mut anchors_src = String::new();
    for i in 0..12 {
        anchors_src.push_str(&format!(
            "pub fn target_budget_anchor_{i:02}(value: usize, extra: usize) -> usize {{\n\
             \tlet _ = match \"ns:op_{i:02}\" {{ \"ns:op_{i:02}\" => 1, _ => 0 }};\n\
             \tcallee_helper_{i:02}a(value) + callee_helper_{i:02}b(extra)\n\
             }}\n"
        ));
        for _ in 0..8 {
            anchors_src.push_str("// padding line to keep evidence ranges separate\n");
        }
    }

    let mut callees_src = String::from("use crate::anchors::*;\n");
    for i in 0..12 {
        callees_src.push_str(&format!(
            "pub fn callee_helper_{i:02}a(value: usize) -> usize {{ value + {i} }}\n"
        ));
        callees_src.push_str(&format!(
            "pub fn callee_helper_{i:02}b(extra: usize) -> usize {{ extra + {i} }}\n"
        ));
        callees_src.push_str(&format!(
            "pub fn direct_caller_{i:02}(v: usize) -> usize {{ target_budget_anchor_{i:02}(v, 1) }}\n"
        ));
    }

    let mut callers_src = String::from("use crate::anchors::*;\n");
    for i in 0..12 {
        callers_src.push_str(&format!(
            "pub fn secondary_caller_{i:02}(v: usize) -> usize {{ target_budget_anchor_{i:02}(v, 2) }}\n"
        ));
    }

    let mut client_ts = String::new();
    for i in 0..6 {
        client_ts.push_str(&format!(
            "export function clientCall{i:02}() {{ return hubRpc(\"ns:op_{i:02}\"); }}\n"
        ));
    }

    vec![
        ("src/anchors.rs", anchors_src),
        ("src/helpers.rs", callees_src),
        ("src/callers.rs", callers_src),
        ("web/client.ts", client_ts),
    ]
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
        "Store and Resident packs must be byte-identical for budget {}",
        req.budget_bytes
    );
    Ok(vec![s, r])
}

fn assert_refs_readable(t: &Temp, p: &ContextPackV3, min_refs: usize) -> Result<()> {
    assert!(
        p.evidence_refs.len() >= min_refs,
        "expected >= {min_refs} evidence refs, got {} (anchors={}, tiered={}, truncated={}, bytes={})",
        p.evidence_refs.len(),
        p.anchors.len(),
        p.tiered_items.len(),
        p.truncated,
        p.estimated_bytes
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
fn compact_budgets_preserve_anchors_tiered_and_evidence() -> Result<()> {
    let files = compact_budget_fixture();
    let t = Temp::new(&files)?;
    t.seed_cochange(
        &[
            "src/anchors.rs",
            "src/helpers.rs",
            "src/callers.rs",
            "web/client.ts",
        ],
        3,
    )?;
    let g = t.graph()?;
    let symbols: Vec<String> = (0..12)
        .map(|i| format!("target_budget_anchor_{i:02}"))
        .collect();

    for budget in [4000usize, 6000, 8000, 10000] {
        let req = ContextRequestV3 {
            symbols: symbols.clone(),
            budget_bytes: budget,
            include_contract_peers: true,
            ..Default::default()
        };
        for p in &pack_both(&g, &req)? {
            assert!(
                p.estimated_bytes <= budget,
                "budget {budget} exceeded: {}",
                p.estimated_bytes
            );
            match budget {
                4000 | 6000 => {
                    assert!(
                        p.anchors.len() >= 6,
                        "budget {budget}: expected >= 6 anchors, got {} (tiered={}, refs={}, bytes={})",
                        p.anchors.len(),
                        p.tiered_items.len(),
                        p.evidence_refs.len(),
                        p.estimated_bytes
                    );
                    assert!(
                        !p.tiered_items.is_empty(),
                        "budget {budget}: expected non-empty tiered_items, got 0 (anchors={}, refs={}, bytes={})",
                        p.anchors.len(),
                        p.evidence_refs.len(),
                        p.estimated_bytes
                    );
                    assert_refs_readable(&t, p, 2)?;
                }
                8000 => {
                    assert!(
                        p.anchors.len() >= 6,
                        "budget 8000: expected >= 6 anchors, got {} (tiered={}, refs={}, bytes={})",
                        p.anchors.len(),
                        p.tiered_items.len(),
                        p.evidence_refs.len(),
                        p.estimated_bytes
                    );
                    assert_refs_readable(&t, p, 4)?;
                }
                10000 => {
                    assert!(
                        p.anchors.len() >= 10,
                        "budget 10000: expected >= 10 anchors, got {}",
                        p.anchors.len()
                    );
                    assert!(
                        !p.tiered_items.is_empty(),
                        "budget 10000: expected non-empty tiered_items"
                    );
                    assert_refs_readable(&t, p, 4)?;
                }
                _ => {}
            }
        }
    }
    Ok(())
}

fn nested_budget_fixture() -> Vec<(&'static str, String)> {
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
    vec![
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
    ]
}

#[test]
fn compact_budgets_with_inline_snippets_preserve_core_and_parity() -> Result<()> {
    let files = compact_budget_fixture();
    let t = Temp::new(&files)?;
    t.seed_cochange(&["src/anchors.rs", "src/helpers.rs", "src/callers.rs"], 3)?;
    let g = t.graph()?;
    let symbols: Vec<String> = (0..12)
        .map(|i| format!("target_budget_anchor_{i:02}"))
        .collect();

    for budget in [4000usize, 6000, 8000, 10000] {
        let req = ContextRequestV3 {
            symbols: symbols.clone(),
            budget_bytes: budget,
            inline_snippets: true,
            include_contract_peers: true,
            ..Default::default()
        };
        for p in &pack_both(&g, &req)? {
            assert!(
                p.estimated_bytes <= budget,
                "inline budget {budget} exceeded: {}",
                p.estimated_bytes
            );
            assert!(
                p.anchors.len() >= 6,
                "inline budget {budget}: expected >= 6 anchors, got {} (tiered={}, refs={}, inline={}, bytes={})",
                p.anchors.len(),
                p.tiered_items.len(),
                p.evidence_refs.len(),
                p.inline_snippets.len(),
                p.estimated_bytes
            );
            assert!(
                !p.tiered_items.is_empty(),
                "inline budget {budget}: expected non-empty tiered_items, got 0 (anchors={}, refs={}, inline={}, bytes={})",
                p.anchors.len(),
                p.evidence_refs.len(),
                p.inline_snippets.len(),
                p.estimated_bytes
            );
            let min_refs = if budget >= 8000 { 4 } else { 2 };
            assert_refs_readable(&t, p, min_refs)?;
        }
    }
    Ok(())
}

#[test]
fn nested_paths_compact_budgets_avoid_premature_collapse() -> Result<()> {
    let files = nested_budget_fixture();
    let t = Temp::new(&files)?;
    let g = t.graph()?;
    let symbols: Vec<String> = (0..12)
        .map(|i| format!("target_alpha_entry_point_for_fixture_purpose_{i:02}"))
        .collect();

    for budget in [4000usize, 6000, 8000, 10000] {
        let req = ContextRequestV3 {
            symbols: symbols.clone(),
            budget_bytes: budget,
            ..Default::default()
        };
        for p in &pack_both(&g, &req)? {
            assert!(
                p.estimated_bytes <= budget,
                "nested budget {budget} exceeded: {}",
                p.estimated_bytes
            );
            if budget == 6000 {
                assert!(
                    p.anchors.len() >= 6,
                    "nested budget 6000: expected >= 6 anchors, got {} (tiered={}, refs={}, bytes={})",
                    p.anchors.len(),
                    p.tiered_items.len(),
                    p.evidence_refs.len(),
                    p.estimated_bytes
                );
                assert!(
                    !p.tiered_items.is_empty(),
                    "nested budget 6000: expected non-empty tiered_items, got 0 (anchors={}, refs={}, bytes={})",
                    p.anchors.len(),
                    p.evidence_refs.len(),
                    p.estimated_bytes
                );
                assert_refs_readable(&t, p, 2)?;
            } else if budget == 8000 {
                assert!(
                    p.anchors.len() >= 6,
                    "nested budget 8000: expected >= 6 anchors, got {} (tiered={}, refs={}, bytes={})",
                    p.anchors.len(),
                    p.tiered_items.len(),
                    p.evidence_refs.len(),
                    p.estimated_bytes
                );
                assert_refs_readable(&t, p, 4)?;
            } else if budget == 4000 {
                assert!(
                    p.anchors.len() >= 6,
                    "nested budget 4000: expected >= 6 anchors, got {} (tiered={}, refs={}, bytes={})",
                    p.anchors.len(),
                    p.tiered_items.len(),
                    p.evidence_refs.len(),
                    p.estimated_bytes
                );
                assert!(
                    !p.tiered_items.is_empty(),
                    "nested budget 4000: expected non-empty tiered_items, got 0 (anchors={}, refs={}, bytes={})",
                    p.anchors.len(),
                    p.evidence_refs.len(),
                    p.estimated_bytes
                );
                assert_refs_readable(&t, p, 2)?;
            } else {
                assert!(
                    p.anchors.len() >= 6,
                    "nested budget 10000: expected >= 6 anchors, got {} (tiered={}, refs={}, bytes={})",
                    p.anchors.len(),
                    p.tiered_items.len(),
                    p.evidence_refs.len(),
                    p.estimated_bytes
                );
                assert!(
                    !p.tiered_items.is_empty(),
                    "nested budget 10000: expected non-empty tiered_items"
                );
                assert_refs_readable(&t, p, 4)?;
            }
        }
    }
    Ok(())
}
