use t3_rustgraph::{context::*, *};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
#[test]
fn defaults() -> Result {
    let req: ReviewBriefRequest = serde_json::from_str(r#"{"changes":[]}"#)?;
    assert_eq!(req, t3_rustgraph::ReviewBriefRequest::default());
    assert_eq!(
        (req.budget_bytes, req.max_depth, req.max_tests),
        (4096, 2, 8)
    );
    Ok(())
}
use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Instant, SystemTime},
};
use t3_core::{VerifiedProjectIdentity, sha256_hex};
use t3_rustgraph::resident::{GraphSnapshot, MemoryBudget};
struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
struct Repo {
    graph: RustGraph,
    snap: Arc<GraphSnapshot>,
    _temp: Temp,
}
impl Repo {
    fn new(head: bool, large: bool) -> Result<Self> {
        Self::fixture(head, large, false)
    }
    fn fixture(head: bool, large: bool, shapes: bool) -> Result<Self> {
        static ID: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "r2-{}-{}",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir)?;
        let temp = Temp(dir);
        let root = temp.0.join("repo");
        let write = |p: &str, s: &str| -> Result {
            let file = root.join(p);
            fs::create_dir_all(file.parent().ok_or("parent")?)?;
            fs::write(file, s)?;
            Ok(())
        };
        let n = if head { 2 } else { 1 };
        write(
            "logic.rs",
            &format!(
                "fn evaluate_group_all(){{check({n});}}\nfn cleanup_active_state(){{clear({n});}}\nfn evaluate_group_changed(){{check({n});}}\nfn evaluate_group_any(){{}}\nfn cleanup_legacy_state(){{}}\nfn unrelated(){{}}\nfn entry(){{evaluate_group_all();}}\nfn old_debt(x:i32,y:i32,z:i32){{\nfoo();\nbar();\nbaz();\n}}"
            ),
        )?;
        write("scripts/drift.sh", "#!/bin/sh\nexit 0")?;
        write("tests/contract.rs", "fn contract_test(){}")?;
        write("caller.rs", "fn upstream(){cleanup_active_state();}")?;
        write("src/a/mod.rs", "use crate::b::bee;\npub fn aye(){bee();}")?;
        write(
            "src/b/mod.rs",
            if head {
                "use crate::a::aye;\npub fn bee(){aye();}"
            } else {
                "pub fn bee(){}"
            },
        )?;
        write("src/x/mod.rs", "use crate::y::why;\npub fn ex(){why();}")?;
        write("src/y/mod.rs", "use crate::x::ex;\npub fn why(){ex();}")?;
        write(
            "debt.rs",
            &format!("fn debt(a:i32,b:i32,c:i32){{\n{}}}", "foo();\n".repeat(45)),
        )?;
        write(
            "api.rs",
            if head {
                "pub fn dispatch(x:&str,y:i32){\nmatch x {\n\"svc:run\"=>run2(),\n_=>()\n}\n}"
            } else {
                r#"pub fn dispatch(x:&str){match x {"svc:run"=>run(),_=>()}}"#
            },
        )?;
        write("client.ts", r#"function client(){hubRpc("svc:run",{});}"#)?;
        write(
            "pairs/first.rs",
            "fn stage_active() { persist(); }\nfn persist() {}\nfn sibling_caller(){stage_active();}",
        )?;
        write(
            "pairs/second.rs",
            "fn stage_legacy() {}\nfn flush() { persist(); }",
        )?;
        if shapes {
            write(
                "src/square.ts",
                &format!(
                    "export interface Shape {{ draw(): number; area(): number; }}\nexport class Square implements Shape {{\ndraw(): number {{ return {n}; }}\narea(): number {{ return 4; }}\nhelper(): number {{ return 5; }}\n}}"
                ),
            )?;
            write(
                "src/circle.ts",
                "import { Shape } from './square';\nexport class Circle implements Shape {\ndraw(): number { return 3; }\narea(): number { return 6; }\n}",
            )?;
        } else {
            write(
                "family.ts",
                "interface Shape { draw(): number; }\nclass Square implements Shape { draw(): number { return 1; } }\nclass Circle implements Shape { draw(): number { return 2; } }",
            )?;
        }
        if large {
            for i in 0..49 {
                write(
                    &format!("load/{i}.rs"),
                    &format!(
                        "fn delta{i}(){{}}\nfn 调用{i}(){{evaluate_group_all();}}\nfn second{i}(){{evaluate_group_all();}}\nfn third{i}(){{evaluate_group_all();}}"
                    ),
                )?;
            }
        }
        let id = VerifiedProjectIdentity::bind(&root)?;
        let hub = temp.0.join("hub");
        let (g, _) = RustGraph::open_or_sync(&hub, &id)?;
        let db = rusqlite::Connection::open(g.db_path())?;
        db.execute_batch("INSERT OR REPLACE INTO cg_meta(key,value) VALUES ('cochange_complete','1'),('cochange_version','1');
 INSERT INTO cg_cochange VALUES ('','logic.rs','tests/contract.rs',5,0.65,1),('','logic.rs','scripts/drift.sh',4,0.55,1),('','logic.rs','notes.md',9,0.95,1),('','logic.rs','once.md',1,0.99,1),('','logic.rs','weak.md',6,0.1,1),('','logic.rs','old.md',7,0.99,1),('','api.rs','logic.rs',5,0.8,1);")?;
        drop(db);
        drop(g);
        let graph = RustGraph::open_readonly_offline(&hub, &id)?.ok_or("offline")?;
        let snap = graph
            .build_resident_snapshot(&MemoryBudget::default())?
            .ok_or("snapshot")?;
        Ok(Self {
            graph,
            snap,
            _temp: temp,
        })
    }
    fn view(&self, res: bool) -> ContextView<'_> {
        if res {
            ContextView::Resident(&self.snap)
        } else {
            ContextView::Store(&self.graph)
        }
    }
    fn stamp(&self) -> Result<(u64, SystemTime, String)> {
        db_stamp(self.graph.db_path())
    }
}
fn db_stamp(db: &std::path::Path) -> Result<(u64, SystemTime, String)> {
    for suffix in ["-wal", "-shm", "-journal"] {
        assert!(!PathBuf::from(format!("{}{suffix}", db.display())).exists());
    }
    let m = fs::metadata(db)?;
    Ok((m.len(), m.modified()?, sha256_hex(&fs::read(db)?)))
}
fn change(p: &str, end: u32) -> ChangedRange {
    ChangedRange {
        rel_path: p.into(),
        old_line_start: 1,
        old_line_end: end,
        new_line_start: 1,
        new_line_end: end,
        kind: DiffChangeKind::Modified,
    }
}
fn request() -> ReviewBriefRequest {
    ReviewBriefRequest {
        changes: vec![
            change("logic.rs", 3),
            change("api.rs", 6),
            change("src/b/mod.rs", 2),
            ChangedRange {
                kind: DiffChangeKind::Renamed {
                    from: "old.md".into(),
                },
                ..change("new.md", 1)
            },
        ],
        memory_anchors: vec![AnchorProbe {
            rel_path: "api.rs".into(),
            symbol: Some("dispatch".into()),
            prev_sig_fp: Some("old".into()),
            prev_file_sha: None,
            prev_body_fp: None,
        }],
        arch_rules: Some(ArchRuleSet {
            max_cycles: Some(0),
            max_params: Some(1),
            max_fn_lines: Some(3),
            max_file_lines: Some(5),
            forbidden_deps: vec![ForbiddenDepRule {
                from_module: "src/b".into(),
                to_module: "src/a".into(),
                reason: "layer".into(),
            }],
            ..Default::default()
        }),
        ..Default::default()
    }
}
fn assert_recall(b: &ReviewBrief) {
    for name in ["entry", "upstream"] {
        assert!(
            b.unmodified_callers
                .iter()
                .any(|h| h.symbol.ends_with(name)),
            "{b:?}"
        );
    }
    for name in ["evaluate_group_any", "cleanup_legacy_state"] {
        assert!(
            b.blast_siblings.iter().any(|h| h.symbol.ends_with(name)),
            "{b:?}"
        );
    }
    assert!(!b.blast_siblings.iter().any(|h| {
        ["unrelated", "evaluate_group_changed", "old_debt"]
            .iter()
            .any(|n| h.symbol.ends_with(n))
    }));
    assert_eq!(
        b.missed_cochange_peers
            .iter()
            .map(|p| p.peer_path.as_str())
            .collect::<Vec<_>>(),
        ["tests/contract.rs", "scripts/drift.sh", "notes.md"]
    );
    for kind in [
        ObligationKind::ContractConsumerUpdate,
        ObligationKind::MemoryAnchorReview,
    ] {
        assert!(
            b.unresolved_obligations.iter().any(|o| o.kind == kind),
            "{b:?}"
        );
    }
    for rule in [
        "public_api_guard",
        "cycles",
        "forbidden_dep",
        "max_params",
        "max_file_lines",
        "max_fn_lines",
    ] {
        assert!(
            b.incremental_arch_alerts.iter().any(|v| v.rule == rule),
            "{b:?}"
        );
    }
    assert_eq!(
        b.incremental_arch_alerts
            .iter()
            .filter(|v| noise(v))
            .count(),
        0
    );
}
fn noise(v: &ArchViolation) -> bool {
    v.rel_path.as_deref() == Some("debt.rs")
        || v.symbol.as_ref().is_some_and(|s| s.ends_with("old_debt"))
        || matches!(v.module.as_deref(), Some("src/x" | "src/y"))
}
#[test]
fn blind_review() -> Result {
    let h = Repo::new(true, false)?;
    let b = Repo::new(false, false)?;
    let stamps = (h.stamp()?, b.stamp()?);
    let r = request();
    let full = review_brief(
        h.view(false),
        Some(b.view(false)),
        &ReviewBriefRequest {
            budget_bytes: 8192,
            ..r.clone()
        },
    )?;
    assert_recall(&full);
    assert!(!full.truncated);
    for budget_bytes in [512, 768, 1024, 1540, 2160, 2800, 3500] {
        let reduced = review_brief(
            h.view(true),
            Some(b.view(true)),
            &ReviewBriefRequest {
                budget_bytes,
                ..r.clone()
            },
        )?;
        assert_eq!(reduced.risk_level, full.risk_level);
        assert_eq!(serde_json::to_vec(&reduced)?.len(), reduced.estimated_bytes);
        assert!(reduced.estimated_bytes <= budget_bytes);
        macro_rules! check {
            ($field:ident) => {
                assert_eq!(
                    reduced.$field.len() + reduced.omitted_counts.$field,
                    full.$field.len()
                );
                assert!(full.$field.starts_with(&reduced.$field));
            };
        }
        check!(changed_symbols);
        check!(unmodified_callers);
        check!(blast_siblings);
        check!(missed_cochange_peers);
        check!(unresolved_obligations);
        check!(incremental_arch_alerts);
        check!(suggested_tests);
    }
    let brief = review_brief(h.view(false), Some(b.view(false)), &r)?;
    assert_recall(&brief);
    assert_eq!(brief, review_brief(h.view(true), Some(b.view(true)), &r)?);
    let auto = ReviewBriefRequest {
        arch_rules: None,
        ..r.clone()
    };
    let both = review_brief(h.view(true), Some(b.view(true)), &auto)?;
    for rule in ["cycles", "public_api_guard"] {
        assert!(both.incremental_arch_alerts.iter().any(|v| v.rule == rule));
    }
    let degraded = review_brief(h.view(false), None, &auto)?;
    assert!(degraded.baseline_degraded && degraded.incremental_arch_alerts.is_empty());
    let local = review_brief(h.view(false), None, &r)?;
    assert!(
        local
            .incremental_arch_alerts
            .iter()
            .any(|v| v.rule == "cycles")
    );
    assert!(!local.incremental_arch_alerts.iter().any(noise));
    let mut strict = r.clone();
    strict
        .arch_rules
        .as_mut()
        .ok_or("rules")?
        .check_new_cycles_only = true;
    assert!(
        !review_brief(h.view(true), None, &strict)?
            .incremental_arch_alerts
            .iter()
            .any(|v| v.rule == "cycles")
    );
    measure(&h, &b, &r, &brief)?;
    assert_eq!(stamps, (h.stamp()?, b.stamp()?));
    Ok(())
}
fn measure(h: &Repo, b: &Repo, r: &ReviewBriefRequest, brief: &ReviewBrief) -> Result {
    let head = h.view(false);
    let base = Some(b.view(false));
    let diff = impact_diff(
        head,
        &DiffImpactRequest {
            changes: r.changes.clone(),
            ..Default::default()
        },
    )?;
    let report = impact_between(
        base,
        head,
        &ImpactBetweenRequest {
            changes: r.changes.clone(),
            memory_anchors: r.memory_anchors.clone(),
            max_tests: r.max_tests,
            ..Default::default()
        },
    )?;
    let arch = check_arch_rules(head, base, r.arch_rules.as_ref().ok_or("rules")?)?;
    let peers = cochange_peers(
        head,
        &[
            "logic.rs".into(),
            "api.rs".into(),
            "src/b/mod.rs".into(),
            "new.md".into(),
            "old.md".into(),
        ],
        64,
    )?;
    let before = serde_json::to_vec(&(&diff, &report, &arch, &peers))?.len();
    let after = serde_json::to_vec(brief)?.len();
    let md = brief.render_markdown(4096).len();
    let noisy = arch.violations.iter().filter(|v| noise(v)).count()
        + peers
            .iter()
            .filter(|p| p.co_commits < 2 || p.weight < 0.25)
            .count();
    let count = arch.violations.len() + peers.len();
    let total = count
        + diff.changed_symbols.len()
        + diff.affected_symbols.len()
        + diff.siblings.len()
        + report.changed_symbols.len()
        + report.obligations.len();
    let remaining = brief.incremental_arch_alerts.len()
        + brief.missed_cochange_peers.len()
        + brief.changed_symbols.len()
        + brief.unmodified_callers.len()
        + brief.blast_siblings.len()
        + brief.unresolved_obligations.len();
    eprintln!(
        "Seeded noise across evidence rows {noisy}/{total} ({:.1}%) -> 0/{remaining} (0%)",
        100.0 * noisy as f64 / total as f64
    );
    assert!(noisy > 0 && after <= 4096 && after == brief.estimated_bytes);
    let reduction = |n: usize| 100.0 * (1.0 - n as f64 / before as f64);
    eprintln!(
        "JSON {before} -> {after} B (-{:.1}%), Markdown {md} B (estimated token reduction {:.1}% at 4B/token), recall 3/3=100%, arch+peer noise {noisy}/{count} ({:.1}%) -> 0/{} (0%)",
        reduction(after),
        reduction(md),
        100.0 * noisy as f64 / count as f64,
        brief.incremental_arch_alerts.len() + brief.missed_cochange_peers.len()
    );
    for res in [false, true] {
        let mut times = vec![];
        for _ in 0..20 {
            let start = Instant::now();
            let output = review_brief(h.view(res), Some(b.view(res)), r)?;
            times.push(start.elapsed());
            assert_eq!(&output, brief);
        }
        times.sort();
        eprintln!(
            "{} P50 {:?} P95 {:?}",
            if res { "Resident" } else { "Store" },
            times[9],
            times[18]
        );
    }
    let mut times = vec![];
    for _ in 0..20 {
        let start = Instant::now();
        let hook = hook_recall_readonly(head, Some("evaluate_group_all"), 4, 4, 3)?;
        times.push(start.elapsed());
        assert!(!hook.hits.is_empty());
    }
    times.sort();
    eprintln!(
        "hook_recall_readonly P50 {:?} P95 {:?}",
        times[9], times[18]
    );
    assert!(times[18].as_micros() < 5000);
    Ok(())
}
#[test]
fn large_diff() -> Result {
    let h = Repo::new(true, true)?;
    let stamp = h.stamp()?;
    let mut req = ReviewBriefRequest {
        changes: vec![change("logic.rs", 3)],
        ..Default::default()
    };
    req.changes
        .extend((0..49).map(|i| change(&format!("load/{i}.rs"), 1)));
    let v = h.view(true);
    let raw = impact_between(
        None,
        v,
        &ImpactBetweenRequest {
            changes: req.changes.clone(),
            max_obligations: 1024,
            ..Default::default()
        },
    )?;
    let callers = raw
        .unresolved_obligations
        .iter()
        .filter(|o| o.kind == ObligationKind::CallerUpdate)
        .count();
    assert!(callers >= 100);
    let mut reference = None;
    for budget in [4096, 4096, 0, 512, 513, 999, 8192, usize::MAX] {
        req.budget_bytes = budget;
        let out = review_brief(v, None, &req)?;
        let json = serde_json::to_vec(&out)?;
        assert_eq!(out.estimated_bytes, json.len());
        assert!(out.truncated && json.len() <= budget.clamp(512, 8192));
        let o = &out.omitted_counts;
        assert_eq!(o.blast_siblings + out.blast_siblings.len(), 2);
        assert_eq!(o.missed_cochange_peers + out.missed_cochange_peers.len(), 5);
        assert_eq!(o.suggested_tests + out.suggested_tests.len(), 1);
        assert_eq!(
            o.incremental_arch_alerts + out.incremental_arch_alerts.len(),
            0
        );
        assert!(o.unresolved_obligations > 0);
        assert_eq!(
            o.changed_symbols + out.changed_symbols.len(),
            raw.changed_symbols.len()
        );
        assert_eq!(o.unmodified_callers + out.unmodified_callers.len(), callers);
        assert_eq!(
            o.unresolved_obligations + out.unresolved_obligations.len(),
            raw.unresolved_obligations.len()
        );
        let md = out.render_markdown(4096);
        assert!(md.len() <= 4096);
        if budget == 4096 {
            let pair = (json, md);
            if let Some(prev) = &reference {
                assert_eq!(prev, &pair);
            }
            reference = Some(pair);
        }
        let mut unicode = out;
        unicode.risk_level = "中文审查".repeat(400);
        for n in [0, 1, 17, 63, 255, 512, 4096] {
            let s = format_review_brief(&unicode, n);
            assert!(s.len() <= n);
            assert_eq!(s, unicode.render_markdown(n));
        }
    }
    req.budget_bytes = 4096;
    let store = review_brief(h.view(false), None, &req)?;
    assert_eq!(store, review_brief(v, None, &req)?);
    assert_eq!(stamp, h.stamp()?);
    eprintln!(
        "50 files, {callers} callers, default budget 100% (2 Resident + 1 Store), {} B",
        store.estimated_bytes
    );
    Ok(())
}

#[test]
fn structural_peers_and_api_scope() -> Result {
    let h = Repo::new(true, false)?;
    let req = ReviewBriefRequest {
        changes: vec![
            change("pairs/first.rs", 1),
            ChangedRange {
                new_line_start: 2,
                old_line_start: 2,
                ..change("family.ts", 2)
            },
        ],
        arch_rules: Some(ArchRuleSet {
            public_api_baseline: Some(PublicApiBaseline {
                exported_symbols: ["pairs/first.rs", "family.ts", "debt.rs"]
                    .map(|p| ExportedApiEntry {
                        rel_path: p.into(),
                        qualified_name: "removed".into(),
                        kind: "function".into(),
                        sig_fp: None,
                    })
                    .into(),
                ..Default::default()
            }),
            exclude_path_prefixes: vec!["family".into()],
            ..Default::default()
        }),
        ..Default::default()
    };
    let brief = review_brief(h.view(false), None, &req)?;
    assert_eq!(brief, review_brief(h.view(true), None, &req)?);
    for (symbol, reason) in [
        ("stage_legacy", "paired name"),
        ("flush", "shared callee"),
        ("Circle", "shared parent"),
    ] {
        assert!(
            brief
                .blast_siblings
                .iter()
                .any(|s| s.symbol.ends_with(symbol) && s.reason == reason),
            "{:?}",
            brief.blast_siblings
        );
    }
    assert_eq!(brief.incremental_arch_alerts.len(), 1);
    assert_eq!(
        brief.incremental_arch_alerts[0].rel_path.as_deref(),
        Some("pairs/first.rs")
    );
    Ok(())
}

#[test]
fn r2_block1_hunk_context_and_deleted_kind() -> Result {
    let h = Repo::new(true, false)?;
    let b = Repo::new(false, false)?;
    let deleted = ChangedRange {
        kind: DiffChangeKind::Deleted,
        new_line_start: 0,
        new_line_end: 0,
        old_line_start: 12,
        ..change("logic.rs", 12)
    };
    for changes in [
        vec![change("logic.rs", 11)],
        vec![change("logic.rs", 3), deleted.clone()],
        vec![change("logic.rs", 11), deleted],
    ] {
        let req = ReviewBriefRequest {
            changes,
            arch_rules: Some(ArchRuleSet {
                max_fn_lines: Some(3),
                max_params: Some(1),
                ..Default::default()
            }),
            ..Default::default()
        };
        let brief = review_brief(h.view(false), Some(b.view(false)), &req)?;
        assert_eq!(brief, review_brief(h.view(true), Some(b.view(true)), &req)?);
        for name in ["evaluate_group_any", "cleanup_legacy_state"] {
            assert!(
                brief
                    .blast_siblings
                    .iter()
                    .any(|s| s.symbol.ends_with(name)),
                "missing {name}, alerts {:?}",
                brief.incremental_arch_alerts
            );
        }
        assert!(!brief.incremental_arch_alerts.iter().any(noise));
        assert!(
            !brief
                .blast_siblings
                .iter()
                .any(|s| s.symbol.ends_with("evaluate_group_changed"))
        );
    }
    Ok(())
}
#[test]
fn r2_block2_shared_parent_excludes_same_owner_and_unrelated_methods() -> Result {
    let h = Repo::fixture(true, false, true)?;
    let b = Repo::fixture(false, false, true)?;
    let req = ReviewBriefRequest {
        changes: vec![ChangedRange {
            old_line_start: 3,
            new_line_start: 3,
            ..change("src/square.ts", 3)
        }],
        ..Default::default()
    };
    let brief = review_brief(h.view(false), Some(b.view(false)), &req)?;
    assert_eq!(brief, review_brief(h.view(true), Some(b.view(true)), &req)?);
    let hits = &brief.blast_siblings;
    assert!(
        hits.iter().any(|s| s.rel_path == "src/circle.ts"
            && s.symbol.ends_with("draw")
            && s.reason == "shared parent"),
        "{hits:?}"
    );
    assert!(
        !hits
            .iter()
            .any(|s| s.symbol.ends_with("area") || s.symbol.ends_with("helper")),
        "{hits:?}"
    );
    assert!(hits.first().is_some_and(|s| s.symbol.ends_with("draw")));
    Ok(())
}
#[test]
fn r2_block3_legacy_v1_missing_cg_files_degrades_cleanly() -> Result {
    let dir = std::env::temp_dir().join(format!("r2-legacy-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let temp = Temp(dir);
    let root = temp.0.join("repo");
    fs::create_dir(&root)?;
    let id = VerifiedProjectIdentity::bind(&root)?;
    let hub = temp.0.join("hub");
    let db_dir = rustgraph_dir_for(&hub, &id);
    fs::create_dir_all(&db_dir)?;
    let db = db_dir.join("graph.sqlite");
    rusqlite::Connection::open(&db)?.execute_batch("CREATE TABLE cg_meta(key TEXT PRIMARY KEY,value TEXT NOT NULL) STRICT; INSERT INTO cg_meta VALUES ('schema_version','1');")?;
    let before = db_stamp(&db)?;
    let ro = RustGraph::open_readonly_offline(&hub, &id)?.ok_or("offline")?;
    let req = ReviewBriefRequest {
        changes: vec![change("logic.rs", 3)],
        arch_rules: Some(ArchRuleSet {
            max_file_lines: Some(5),
            ..Default::default()
        }),
        ..Default::default()
    };
    let brief = review_brief(ContextView::Store(&ro), None, &req)?;
    assert!(brief.baseline_degraded && brief.incremental_arch_alerts.is_empty());
    assert_eq!(before, db_stamp(&db)?);
    Ok(())
}
