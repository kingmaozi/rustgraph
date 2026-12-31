use std::{collections::BTreeMap, fs};
use t3_rustgraph::*;
type Result = std::result::Result<(), Box<dyn std::error::Error>>;

#[test]
fn compact_tools() {
    assert_eq!(DEFAULT_TOOL_MARKDOWN_BUDGET_BYTES, 12288);
    assert!(format_status_markdown(&RustGraphStatus::default()).contains("schemaVersion"));
    let impact = ImpactReport {
        target: "调用".into(),
        max_depth: 2,
        risk_level: "high".into(),
        matched_symbols: vec![],
        affected_symbols: vec![],
        affected_files: vec!["文件".into(); 50],
        affected_modules: vec![],
    };
    let blast = context::BlastReport {
        targets: vec!["调用".into()],
        risk_level: "high".into(),
        matched_symbols: vec![],
        affected_symbols: vec![],
        affected_files: vec![],
        affected_modules: vec![],
        siblings: vec![],
        test_plan: context::TestPlan::Targeted { tests: vec![] },
        unknowns: vec![],
        total_affected_files: None,
        total_affected_symbols: None,
    };
    let cycles = vec![
        ModuleCycle {
            size: 2,
            modules: vec!["甲".into(), "乙".into()]
        };
        40
    ];
    for n in 0..150 {
        for s in [
            format_skeleton_markdown(&ProjectSkeleton::default(), n),
            format_search_markdown(&[], n),
            format_callers_markdown(&[], n),
            format_callees_markdown(&[], n),
            format_impact_markdown(&impact, n),
            format_blast_markdown(&blast, n),
            format_cochange_peers_markdown(&[], n),
            format_obligations_markdown(&ObligationTestPlan::default(), n),
            format_bloat_markdown(&BloatReport::default(), n),
            format_cycles_markdown(&cycles, n),
        ] {
            assert!(if n == 0 { !s.is_empty() } else { s.len() <= n });
        }
    }
    assert!(format_cycles_markdown(&cycles, 120).contains("more omitted"));
}
#[test]
fn live_ranges() -> Result {
    let dir = std::env::temp_dir().join(format!("rg19-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let root = dir.canonicalize()?;
    fs::write(root.join("a.rs"), format!("one\n{}", "例子\n".repeat(100)))?;
    #[cfg(unix)]
    std::os::unix::fs::symlink("a.rs", root.join("link"))?;
    for s in ["a.rs:2", "a.rs:L2", "./a.rs:L2-2", "a.rs:L2-L2", "a.rs:2-2"] {
        assert_eq!(
            parse_evidence_shorthand(s)?,
            EvidenceRef::from_line_range("a.rs", 2, 2)
        );
    }
    assert_eq!(
        parse_evidence_shorthand(r".\src\a.rs:42")?.rel_path,
        "src/a.rs"
    );
    for s in ["a.rs", ":1", "a:0", "a:1-", "a:3-2", "a:L", "a:4294967296"] {
        assert!(parse_evidence_shorthand(s).is_err());
    }
    let live = parse_evidence_shorthand("a.rs:2-100")?;
    let mut stale = live.clone();
    stale.file_sha = "old".into();
    let refs = [
        live,
        stale,
        parse_evidence_shorthand("../a.rs:1")?,
        parse_evidence_shorthand("link:1")?,
        EvidenceRef::from_line_range("a.rs", 0, 1),
        EvidenceRef::from_line_range(root.join("a.rs").display().to_string(), 1, 1),
    ];
    for fair in [false, true] {
        let read = |prev: &BTreeMap<String, String>| {
            if fair {
                read_evidence_fair(&root, &refs, prev, 4096, 0)
            } else {
                read_evidence(&root, &refs, prev, 4096)
            }
        };
        let r = read(&BTreeMap::new())?;
        let a = &r.snippets[0];
        assert_eq!(a.status, "ok");
        assert!(a.content.as_deref().is_some_and(|s| s.starts_with("例子")));
        assert_eq!(
            a.stamp,
            format!("{}:2-100", a.current_file_sha.as_ref().ok_or("sha")?)
        );
        assert_eq!(
            read(&BTreeMap::from([(a.id.clone(), a.stamp.clone())]))?.snippets[0].status,
            "unchanged"
        );
        assert_eq!(r.snippets[1].status, "stale");
        assert_eq!(r.snippets[1].current_file_sha, a.current_file_sha);
        assert!(r.snippets[1].content.is_none());
        assert!(
            r.snippets[2..]
                .iter()
                .all(|s| s.status == "missing" && s.content.is_none())
        );
        assert!(format_read_evidence_markdown(&r, 0).len() > 500);
        for n in 1..200 {
            let md = format_read_evidence_markdown(&r, n);
            assert!(md.len() <= n);
            assert_eq!(md.matches("```").count() % 2, 0);
        }
    }
    fs::remove_dir_all(dir)?;
    Ok(())
}
#[test]
fn review_priority() {
    let noise = ReviewChangedSymbol {
        rel_path: "a".into(),
        qualified_name: "noise".into(),
        kind: "function".into(),
        change_type: SymbolChangeKind::BodyChanged,
        line: 1,
        is_exported: true,
    };
    let mut changed = vec![noise.clone(); 300];
    for change_type in [
        SymbolChangeKind::Deleted,
        SymbolChangeKind::Renamed,
        SymbolChangeKind::SignatureChanged,
    ] {
        changed.push(ReviewChangedSymbol {
            change_type,
            qualified_name: format!("api_{change_type:?}"),
            ..noise.clone()
        });
    }
    let mut callers = vec![
        ReviewCallerHit {
            rel_path: "far".into(),
            symbol: "far".into(),
            line: 1,
            target_symbol: "api".into(),
            depth: 2,
            edge_kind: "calls".into()
        };
        200
    ];
    callers.push(ReviewCallerHit {
        depth: 1,
        symbol: "direct".into(),
        ..callers[0].clone()
    });
    let mut obligations = vec![
        ReviewObligationHit {
            priority: "low".into(),
            kind: ObligationKind::MemoryAnchorReview,
            target_path: "minor".into(),
            target_symbol: None,
            line: 1,
            source_symbol: "api".into(),
            contract_key: None,
            reason: "次".repeat(200)
        };
        200
    ];
    obligations.push(ReviewObligationHit {
        priority: "critical".into(),
        kind: ObligationKind::ContractConsumerUpdate,
        target_path: "consumer.ts".into(),
        reason: "update".repeat(1200),
        ..obligations[0].clone()
    });
    for i in 0..13 {
        obligations.push(ReviewObligationHit {
            priority: "critical".into(),
            kind: ObligationKind::ContractConsumerUpdate,
            target_path: "companion-client.ts".into(),
            target_symbol: Some("deserialize".into()),
            contract_key: Some(format!("field_{i}")),
            line: 408,
            reason: "check field".into(),
            ..obligations[0].clone()
        });
    }
    let b = ReviewBrief {
        risk_level: "high".into(),
        baseline_degraded: false,
        changed_symbols: changed,
        unmodified_callers: callers,
        unresolved_obligations: obligations,
        incremental_arch_alerts: vec![ArchViolation {
            rule: "public_api_guard".into(),
            severity: "error".into(),
            rel_path: None,
            symbol: None,
            module: None,
            message: "removed".into(),
        }],
        suggested_tests: vec!["noise".into(); 300],
        cross_crate_callees: vec![ReviewCrossCrateCallee {
            rel_path: "x".into(),
            qualified_name: "noise".into(),
            line: 1,
            called_by: "foo".into(),
            signature: "宽".repeat(4000),
        }],
        blast_siblings: vec![],
        missed_cochange_peers: vec![],
        estimated_bytes: 0,
        truncated: false,
        omitted_counts: ReviewBriefOmitted::default(),
    };
    for n in [2048, 4096] {
        let md = b.render_markdown(n);
        assert!(md.len() <= n);
        assert_eq!(md.matches("companion-client.ts:408").count(), 1);
        assert!(md.contains("×13 refs"));
        for i in 0..13 {
            assert!(md.contains(&format!("field_{i}")));
        }
        for key in [
            "public_api_guard",
            "api_Deleted",
            "api_Renamed",
            "api_SignatureChanged",
            "consumer.ts",
            "direct",
            "more omitted",
        ] {
            assert!(md.contains(key), "{key}: {md}");
        }
    }
}

#[test]
fn json_fit_keeps_breaking_export_and_caller() -> Result {
    let dir = std::env::temp_dir().join(format!("rg19-fit-{}", std::process::id()));
    let root = dir.join("repo");
    fs::create_dir_all(&root)?;
    let source = |version: u32| {
        let mut s = format!("pub fn api(value:u{version}) {{}}\n");
        for i in 0..150 {
            s.push_str(&format!("fn noise_{i}(){{probe({version});}}\n"));
        }
        s
    };
    fs::write(root.join("lib.rs"), source(32))?;
    fs::write(root.join("caller.rs"), "fn direct(){api(1);}")?;
    let id = t3_core::VerifiedProjectIdentity::bind(&root)?;
    let (graph, _) = RustGraph::open_or_sync(&dir.join("data"), &id)?;
    for budget_bytes in [2048, 4096] {
        let brief = review_brief(
            context::ContextView::Store(&graph),
            None,
            &ReviewBriefRequest {
                changes: vec![context::ChangedRange {
                    rel_path: "lib.rs".into(),
                    old_line_start: 1,
                    old_line_end: 151,
                    new_line_start: 1,
                    new_line_end: 151,
                    kind: context::DiffChangeKind::Modified,
                }],
                base_files: BTreeMap::from([("lib.rs".into(), source(64))]),
                budget_bytes,
                ..Default::default()
            },
        )?;
        assert!(brief.truncated && brief.omitted_counts.changed_symbols > 100);
        assert_eq!(brief.estimated_bytes, serde_json::to_vec(&brief)?.len());
        assert!(brief.estimated_bytes <= budget_bytes);
        assert!(
            brief
                .changed_symbols
                .iter()
                .any(|s| s.is_exported && s.change_type == SymbolChangeKind::SignatureChanged),
            "{brief:?}"
        );
        assert!(
            brief
                .incremental_arch_alerts
                .iter()
                .any(|v| v.rule == "public_api_guard"),
            "{brief:?}"
        );
        assert!(
            brief
                .unmodified_callers
                .iter()
                .any(|c| c.depth == 1 && c.symbol == "direct"),
            "{brief:?}"
        );
    }
    drop(graph);
    fs::remove_dir_all(dir)?;
    Ok(())
}
