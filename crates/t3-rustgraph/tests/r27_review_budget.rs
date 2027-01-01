use std::{fs, path::PathBuf};
use t3_rustgraph::{context::*, *};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
struct Repo(PathBuf);
impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn fixture(label: &str, files: &[(&str, &str)]) -> Result<(Repo, RustGraph)> {
    let r = Repo(std::env::temp_dir().join(format!("rg27-{label}-{}", std::process::id())));
    let root = r.0.join("repo");
    fs::create_dir_all(&root)?;
    for (name, src) in files {
        let p = root.join(name);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(p, src)?;
    }
    let id = t3_core::VerifiedProjectIdentity::bind(&root)?;
    let hub = r.0.join("hub");
    RustGraph::open_or_sync(&hub, &id)?;
    Ok((r, RustGraph::open_readonly_offline(&hub, &id)?.ok_or("db")?))
}
fn lines(src: &str) -> u32 {
    u32::try_from(src.lines().count()).unwrap_or(1)
}
fn brief_for(
    g: &RustGraph,
    files: &[(&str, &str)],
    base: Option<(&str, &str)>,
    added_file: bool,
) -> Result<ReviewBrief> {
    let mut req = ReviewBriefRequest {
        budget_bytes: 8192,
        ..Default::default()
    };
    for (name, src) in files {
        req.changes.push(ChangedRange {
            rel_path: (*name).into(),
            kind: if added_file {
                DiffChangeKind::Added
            } else {
                DiffChangeKind::Modified
            },
            new_line_start: 1,
            new_line_end: lines(src),
            old_line_start: 1,
            old_line_end: lines(src),
        });
    }
    if let Some((name, src)) = base {
        req.base_files.insert(name.into(), src.into());
    }
    Ok(review_brief(ContextView::Store(g), None, &req)?)
}
fn schema_hints(b: &ReviewBrief) -> Vec<&str> {
    b.audit_hints
        .iter()
        .map(String::as_str)
        .filter(|h| h.contains("Schema compatibility"))
        .collect()
}
const BEFORE: &str = "#[derive(serde::Deserialize)]\nstruct Config {\n old: bool,\n}\n";
const AFTER_NEW: &str = "#[derive(serde::Deserialize)]\nstruct Config {\n old: bool,\n required: u32,\n optional: Option<u32>,\n #[serde(default)]\n safe: bool,\n}\n";

#[test]
fn schema_new_field_only_against_baseline() -> Result {
    let (_r, g) = fixture("newfield", &[("lib.rs", AFTER_NEW)])?;
    let b = brief_for(
        &g,
        &[("lib.rs", AFTER_NEW)],
        Some(("lib.rs", BEFORE)),
        false,
    )?;
    let hints = schema_hints(&b);
    assert_eq!(hints.len(), 1, "{hints:?}");
    assert!(
        hints[0].contains("lib.rs:4") && hints[0].contains("`required`"),
        "{}",
        hints[0]
    );
    // Pre-existing required field, untouched vs baseline: no warning.
    let b = brief_for(
        &g,
        &[("lib.rs", AFTER_NEW)],
        Some(("lib.rs", AFTER_NEW)),
        false,
    )?;
    assert!(schema_hints(&b).is_empty(), "{:?}", schema_hints(&b));
    // Missing baseline and brand-new file: skip.
    let b = brief_for(&g, &[("lib.rs", AFTER_NEW)], None, false)?;
    assert!(schema_hints(&b).is_empty(), "{:?}", schema_hints(&b));
    let b = brief_for(&g, &[("lib.rs", AFTER_NEW)], None, true)?;
    assert!(schema_hints(&b).is_empty(), "{:?}", schema_hints(&b));
    Ok(())
}

#[test]
fn schema_new_struct_and_defaults_skip() -> Result {
    let after = "#[derive(serde::Deserialize)]\nstruct Config {\n old: bool,\n}\n#[derive(serde::Deserialize)]\nstruct Brand {\n fresh: u32,\n}\n#[derive(serde::Deserialize)]\n#[serde(default)]\nstruct Defaulted {\n a: bool,\n}\n";
    let before = "#[derive(serde::Deserialize)]\nstruct Config {\n old: bool,\n}\n#[derive(serde::Deserialize)]\n#[serde(default)]\nstruct Defaulted {\n a: bool,\n}\n";
    let (_r, g) = fixture("newstruct", &[("lib.rs", after)])?;
    let b = brief_for(&g, &[("lib.rs", after)], Some(("lib.rs", before)), false)?;
    assert!(schema_hints(&b).is_empty(), "{:?}", schema_hints(&b));
    // Defaulted-struct new field also silent (struct above gains one).
    let after2 = after.replace(
        "struct Defaulted {\n a: bool,",
        "struct Defaulted {\n a: bool,\n extra: u32,",
    );
    let (_r2, g2) = fixture("newstruct2", &[("lib.rs", &after2)])?;
    let b = brief_for(&g2, &[("lib.rs", &after2)], Some(("lib.rs", before)), false)?;
    assert!(schema_hints(&b).is_empty(), "{:?}", schema_hints(&b));
    Ok(())
}

#[test]
fn schema_deny_unknown_fields_removal() -> Result {
    let before = "#[derive(serde::Deserialize)]\n#[serde(deny_unknown_fields)]\nstruct Cfg {\n old: bool,\n keep: bool,\n}\n";
    let after = "#[derive(serde::Deserialize)]\n#[serde(deny_unknown_fields)]\nstruct Cfg {\n keep: bool,\n}\n";
    let (_r, g) = fixture("deny", &[("lib.rs", after)])?;
    let b = brief_for(&g, &[("lib.rs", after)], Some(("lib.rs", before)), false)?;
    let hints = schema_hints(&b);
    assert_eq!(hints.len(), 1, "{hints:?}");
    assert!(
        hints[0].contains(
            "removed/renamed field `old` with deny_unknown_fields breaks older persisted records."
        ),
        "{}",
        hints[0]
    );
    let before2 = "#[derive(serde::Deserialize)]\nstruct Cfg {\n old: bool,\n keep: bool,\n}\n";
    let b = brief_for(&g, &[("lib.rs", after)], Some(("lib.rs", before2)), false)?;
    assert_eq!(schema_hints(&b).len(), 1, "{:?}", schema_hints(&b));
    let after3 = "#[derive(serde::Deserialize)]\nstruct Cfg {\n keep: bool,\n}\n";
    let (_r3, g3) = fixture("nodeny", &[("lib.rs", after3)])?;
    let b = brief_for(&g3, &[("lib.rs", after3)], Some(("lib.rs", before2)), false)?;
    assert!(schema_hints(&b).is_empty(), "{:?}", schema_hints(&b));
    Ok(())
}

#[test]
fn schema_caps_and_skip_reference() -> Result {
    let before = "#[derive(serde::Deserialize)]\nstruct S {\n a: bool,\n}\n";
    let after = "#[derive(serde::Deserialize)]\nstruct S {\n a: bool,\n n1: u32,\n n2: u32,\n n3: u32,\n}\n";
    let (_r, g) = fixture("cap", &[("lib.rs", after)])?;
    let b = brief_for(&g, &[("lib.rs", after)], Some(("lib.rs", before)), false)?;
    assert_eq!(schema_hints(&b).len(), 2, "{:?}", schema_hints(&b));
    let before = "#[derive(serde::Deserialize)]\nstruct Inner {\n a: bool,\n}\nstruct Outer {\n #[serde(skip)]\n inner: Inner,\n b: bool,\n}\nstruct Holder {\n inner: Inner,\n}\n";
    let after = "#[derive(serde::Deserialize)]\nstruct Inner {\n a: bool,\n fresh: u32,\n}\nstruct Outer {\n #[serde(skip)]\n inner: Inner,\n b: bool,\n}\nstruct Holder {\n inner: Inner,\n}\n";
    let (_r2, g2) = fixture("skipref", &[("lib.rs", after)])?;
    let b = brief_for(&g2, &[("lib.rs", after)], Some(("lib.rs", before)), false)?;
    assert_eq!(schema_hints(&b).len(), 1, "{:?}", schema_hints(&b));
    assert!(
        schema_hints(&b)[0].contains("`fresh`"),
        "{}",
        schema_hints(&b)[0]
    );
    // Inner referenced only by the skip field: silent.
    let after_only = "#[derive(serde::Deserialize)]\nstruct Inner {\n a: bool,\n fresh: u32,\n}\nstruct Outer {\n #[serde(skip)]\n inner: Inner,\n b: bool,\n}\n";
    let (_r4, g4) = fixture("skiponly", &[("lib.rs", after_only)])?;
    let before_only = "#[derive(serde::Deserialize)]\nstruct Inner {\n a: bool,\n}\nstruct Outer {\n #[serde(skip)]\n inner: Inner,\n b: bool,\n}\n";
    let b = brief_for(
        &g4,
        &[("lib.rs", after_only)],
        Some(("lib.rs", before_only)),
        false,
    )?;
    assert!(schema_hints(&b).is_empty(), "{:?}", schema_hints(&b));
    let before = "#[derive(serde::Deserialize)]\nstruct S1 {\n a: bool,\n}\n#[derive(serde::Deserialize)]\n#[serde(deny_unknown_fields)]\nstruct S2 {\n gone: bool,\n keep: bool,\n}\n#[derive(serde::Deserialize)]\nstruct S3 {\n c: bool,\n}\n";
    let after = "#[derive(serde::Deserialize)]\nstruct S1 {\n a: bool,\n x1: u32,\n x2: u32,\n}\n#[derive(serde::Deserialize)]\n#[serde(deny_unknown_fields)]\nstruct S2 {\n keep: bool,\n}\n#[derive(serde::Deserialize)]\nstruct S3 {\n c: bool,\n y1: u32,\n y2: u32,\n}\n";
    let (_r3, g3) = fixture("totalcap", &[("lib.rs", after)])?;
    let b = brief_for(&g3, &[("lib.rs", after)], Some(("lib.rs", before)), false)?;
    let hints = schema_hints(&b);
    assert!(hints.len() <= 5, "{hints:?}");
    assert!(
        hints
            .iter()
            .any(|h| h.contains("removed/renamed field `gone`")),
        "{hints:?}"
    );
    Ok(())
}

#[test]
fn schema_deny_removal_skip_only_boundary() -> Result {
    for (label, attr) in [
        ("skiponlydeny", "skip"),
        ("skipdeseronlydeny", "skip_deserializing"),
    ] {
        let before = format!(
            "#[derive(serde::Deserialize)]\n#[serde(deny_unknown_fields)]\nstruct Inner {{\n old: bool,\n keep: bool,\n}}\nstruct Outer {{\n #[serde({attr})]\n inner: Inner,\n b: bool,\n}}\n"
        );
        let after = format!(
            "#[derive(serde::Deserialize)]\n#[serde(deny_unknown_fields)]\nstruct Inner {{\n keep: bool,\n}}\nstruct Outer {{\n #[serde({attr})]\n inner: Inner,\n b: bool,\n}}\n"
        );
        let (_r, g) = fixture(label, &[("lib.rs", &after)])?;
        let b = brief_for(&g, &[("lib.rs", &after)], Some(("lib.rs", &before)), false)?;
        assert!(
            schema_hints(&b).is_empty(),
            "{label}: {:?}",
            schema_hints(&b)
        );
    }
    let before = "#[derive(serde::Deserialize)]\n#[serde(deny_unknown_fields)]\nstruct Inner {\n old: bool,\n keep: bool,\n}\nstruct Outer {\n #[serde(skip)]\n inner: Inner,\n b: bool,\n}\nstruct Holder {\n inner: Inner,\n}\n";
    let after = "#[derive(serde::Deserialize)]\n#[serde(deny_unknown_fields)]\nstruct Inner {\n keep: bool,\n}\nstruct Outer {\n #[serde(skip)]\n inner: Inner,\n b: bool,\n}\nstruct Holder {\n inner: Inner,\n}\n";
    let (_r, g) = fixture("mixeddeny", &[("lib.rs", after)])?;
    let b = brief_for(&g, &[("lib.rs", after)], Some(("lib.rs", before)), false)?;
    let hints = schema_hints(&b);
    assert_eq!(hints.len(), 1, "{hints:?}");
    assert!(
        hints[0].contains("removed/renamed field `old`"),
        "{}",
        hints[0]
    );
    Ok(())
}

fn changed_sym(
    path: &str,
    name: &str,
    line: u32,
    kind: SymbolChangeKind,
    exported: bool,
) -> ReviewChangedSymbol {
    ReviewChangedSymbol {
        rel_path: path.into(),
        qualified_name: name.into(),
        kind: "function".into(),
        change_type: kind,
        line,
        is_exported: exported,
    }
}
fn obligation(priority: &str, path: &str, symbol: &str) -> ReviewObligationHit {
    ReviewObligationHit {
        priority: priority.into(),
        kind: ObligationKind::CallerUpdate,
        target_path: path.into(),
        target_symbol: Some(symbol.into()),
        line: 7,
        source_symbol: "src/lib.rs::api".into(),
        contract_key: None,
        reason: "update caller for new signature".into(),
    }
}
fn plain_brief(changed: Vec<ReviewChangedSymbol>, obs: Vec<ReviewObligationHit>) -> ReviewBrief {
    ReviewBrief {
        cross_crate_callees: vec![],
        risk_level: "high".into(),
        baseline_degraded: false,
        changed_symbols: changed,
        unmodified_callers: vec![],
        blast_siblings: vec![],
        missed_cochange_peers: vec![],
        unresolved_obligations: obs,
        incremental_arch_alerts: vec![],
        suggested_tests: vec![],
        estimated_bytes: 0,
        truncated: false,
        omitted_counts: ReviewBriefOmitted::default(),
    }
}
fn section_rows<'a>(md: &'a str, title: &str) -> &'a str {
    let start = md.find(title).unwrap_or(md.len());
    let rest = &md[start..];
    let end = rest[1..].find("\n## ").map_or(rest.len(), |i| i + 1);
    &rest[..end]
}

#[test]
fn render_what_changed_position_sort_cap() -> Result {
    let mut changed = vec![changed_sym(
        "z.rs",
        "api_gone",
        9,
        SymbolChangeKind::Deleted,
        true,
    )];
    changed.push(changed_sym(
        "tests/t.rs",
        "t_test",
        1,
        SymbolChangeKind::BodyChanged,
        false,
    ));
    changed.push(changed_sym(
        "b.rs",
        "b_late",
        30,
        SymbolChangeKind::BodyChanged,
        false,
    ));
    changed.push(changed_sym(
        "b.rs",
        "b_early",
        10,
        SymbolChangeKind::BodyChanged,
        false,
    ));
    for i in 0..22u32 {
        changed.push(changed_sym(
            "m.rs",
            &format!("m_{i:02}"),
            100 + i,
            SymbolChangeKind::BodyChanged,
            false,
        ));
    }
    let mut b = plain_brief(
        changed,
        vec![obligation("critical", "src/prod.rs", "prod_caller")],
    );
    b.audit_hints = vec!["Schema compatibility — m.rs:1 required field `x` may prevent older data from deserializing.".into()];
    let md = b.render_markdown(8192);
    let breaking = md.find("## Breaking exports").ok_or("breaking")?;
    let wc = md.find("## What changed?").ok_or("what changed")?;
    let between = &md[breaking..wc];
    assert!(
        !between.contains("## Which") && !between.contains("## What"),
        "{between}"
    );
    let rows = section_rows(&md, "## What changed?");
    let row_lines: Vec<&str> = rows.lines().filter(|l| l.starts_with("- ")).collect();
    assert_eq!(row_lines.len(), 21, "{rows}");
    assert!(rows.contains("+5 more"), "{rows}");
    assert!(
        rows.find("b_early").unwrap() < rows.find("b_late").unwrap(),
        "{rows}"
    );
    assert!(
        rows.find("b_early").unwrap() < rows.find("t_test").unwrap_or(usize::MAX)
            || !rows.contains("t_test"),
        "{rows}"
    );
    // Tight budget: What changed and the production obligation both visible.
    let tight = b.render_markdown(2048);
    assert!(tight.len() <= 2048, "{}", tight.len());
    assert!(tight.contains("## What changed?"), "{tight}");
    assert!(tight.contains("prod_caller"), "{tight}");
    Ok(())
}

#[test]
fn render_obligations_and_hints_priority() -> Result {
    let mut b = plain_brief(
        vec![changed_sym(
            "src/lib.rs",
            "api",
            1,
            SymbolChangeKind::SignatureChanged,
            true,
        )],
        vec![
            obligation("critical", "src/prod.rs", "prod_caller"),
            obligation("medium", "tests/a.rs", "test_a"),
            obligation("critical", "tests/b.rs", "test_b"),
            obligation("critical", "tests/c.rs", "test_c"),
            obligation("high", "tests/d.rs", "test_d"),
        ],
    );
    b.audit_hints = vec![
        "Write-path validation coverage — src/lib.rs:1 api has no direct validate() call.".into(),
    ];
    b.inline_snippets = vec![EvidenceSnippet {
        id: "src/lib.rs:api:1".into(),
        rel_path: "src/lib.rs".into(),
        line_start: 1,
        line_end: 40,
        stamp: "x:1-40".into(),
        status: "ok".into(),
        content: Some(format!(
            "pub fn api() {{\n{}    finish();\n}}\n",
            "    step();\n".repeat(200)
        )),
        current_file_sha: None,
    }];
    let md = b.render_markdown(8192);
    assert!(md.contains("prod_caller"), "{md}");
    let test_rows = md
        .lines()
        .filter(|l| l.contains("tests/") && l.starts_with("- "))
        .count();
    assert!(test_rows <= 2, "{test_rows}: {md}");
    assert!(md.contains("+2 more test obligations"), "{md}");
    let hint = md.find("Write-path validation coverage").ok_or("hint")?;
    let evidence = md.find("## Evidence Snippets").ok_or("evidence")?;
    assert!(hint < evidence, "{md}");
    for budget in [4096usize, 2048] {
        let md = b.render_markdown(budget);
        assert!(md.len() <= budget, "{budget}: {}", md.len());
        assert!(
            md.contains("Write-path validation coverage"),
            "{budget}: {md}"
        );
        if let Some(pos) = md.find("## Evidence Snippets") {
            assert!(
                md.find("Write-path validation coverage").unwrap() < pos,
                "{budget}: {md}"
            );
        }
    }
    Ok(())
}

#[test]
fn inline_prefers_struct_and_multiline_across_files() -> Result {
    let a_after = "pub struct CoreCfg {\n pub x: u32,\n pub y: String,\n}\n";
    let a_before = "pub struct CoreCfg {\n pub x: u32,\n}\n";
    let big_body = "    step();\n".repeat(12);
    let b_after = format!(
        "pub fn big_work(v: String) {{\n{big_body}    finish_big();\n}}\npub fn tiny_helper() {{}}\n"
    );
    let b_before = "pub fn big_work(v: u32) {}\npub fn tiny_helper() { old(); }\n";
    let c_after = format!("pub fn other_work(v: String) {{\n{big_body}    finish_other();\n}}\n");
    let c_before = "pub fn other_work(v: u32) {}\n";
    let files = [
        ("a.rs", a_after),
        ("b.rs", b_after.as_str()),
        ("c.rs", c_after.as_str()),
    ];
    let (_r, g) = fixture("inline", &files)?;
    let mut req = ReviewBriefRequest {
        budget_bytes: 16384,
        inline_snippets: true,
        ..Default::default()
    };
    for (name, src) in files {
        req.changes.push(ChangedRange {
            rel_path: name.into(),
            kind: DiffChangeKind::Modified,
            new_line_start: 1,
            new_line_end: lines(src),
            old_line_start: 1,
            old_line_end: lines(src),
        });
    }
    req.base_files = [
        ("a.rs".into(), a_before.into()),
        ("b.rs".into(), b_before.into()),
        ("c.rs".into(), c_before.into()),
    ]
    .into();
    let b = review_brief(ContextView::Store(&g), None, &req)?;
    let snippets = &b.inline_snippets;
    assert!(!snippets.is_empty() && snippets.len() <= 4, "{snippets:?}");
    let paths: std::collections::BTreeSet<&str> =
        snippets.iter().map(|s| s.rel_path.as_str()).collect();
    assert!(paths.len() >= 3, "cross-file Top4: {paths:?}");
    assert!(
        snippets.iter().any(|s| s.rel_path == "a.rs"),
        "{snippets:?}"
    );
    assert!(
        !snippets.iter().any(|s| s
            .content
            .as_deref()
            .is_some_and(|c| c.contains("tiny_helper"))),
        "{snippets:?}"
    );
    // Contained field range must not appear alongside its outer struct.
    assert!(
        !snippets
            .iter()
            .any(|s| s.rel_path == "a.rs" && s.line_start == 2 && s.line_end == 2),
        "{snippets:?}"
    );
    Ok(())
}

#[test]
fn schema_edge_cases_and_three_line_helper_and_prerender_budget() -> Result {
    // 1. Old-only deny_unknown_fields + field attrs (flatten, default=, skip_deserializing) + bad base_files key + removals beat 6 earlier additions.
    let before = concat!(
        "#[derive(serde::Deserialize)]\nstruct A { k: bool }\n",
        "#[derive(serde::Deserialize)]\nstruct B { k: bool }\n",
        "#[derive(serde::Deserialize)]\nstruct C { k: bool }\n",
        "#[derive(serde::Deserialize)]\n#[serde(deny_unknown_fields)]\nstruct D { old_only: bool, keep: bool }\n",
    );
    let after = concat!(
        "#[derive(serde::Deserialize)]\nstruct A { k: bool, a1: u32, a2: u32, #[serde(flatten)] flat: Extra, #[serde(default = \"d\")] dflt: u32, #[serde(skip_deserializing)] sk: u32 }\n",
        "#[derive(serde::Deserialize)]\nstruct B { k: bool, b1: u32, b2: u32 }\n",
        "#[derive(serde::Deserialize)]\nstruct C { k: bool, c1: u32, c2: u32 }\n",
        "#[derive(serde::Deserialize)]\nstruct D { keep: bool, d1: u32, d2: u32 }\n",
        "#[derive(serde::Deserialize)]\nstruct Extra { e: u32 }\n",
    );
    let (_r, g) = fixture("edges", &[("lib.rs", after)])?;
    let mut req = ReviewBriefRequest {
        budget_bytes: 8192,
        changes: vec![ChangedRange {
            rel_path: "lib.rs".into(),
            kind: DiffChangeKind::Modified,
            new_line_start: 1,
            new_line_end: lines(after),
            old_line_start: 1,
            old_line_end: lines(before),
        }],
        base_files: [("./sub/../lib.rs".into(), before.into())].into(),
        ..Default::default()
    };
    let b = review_brief(ContextView::Store(&g), None, &req)?;
    let hints = schema_hints(&b);
    assert_eq!(hints.len(), 5, "{hints:?}");
    assert!(
        hints[0].contains("removed/renamed field `old_only` with deny_unknown_fields"),
        "{hints:?}"
    );
    assert!(
        !hints.iter().any(|h| h.contains("`flat`")
            || h.contains("`dflt`")
            || h.contains("`sk`")
            || h.contains("`d2`")),
        "{hints:?}"
    );

    // 2. End-to-end pre-render tight budget (fit() before render_markdown) + 3-line helper skipped.
    let mut lib_after = String::from(
        "#[derive(serde::Deserialize)]\npub struct Policy {\n pub keep: bool,\n pub added_req: u32,\n}\npub fn api(v: String) {\n    step();\n    step();\n    step();\n    finish();\n}\npub fn helper_three() {\n    work();\n}\n",
    );
    for i in 0..18 {
        lib_after.push_str(&format!(
            "pub fn body_change_{i}() {{\n    step();\n    step();\n    step();\n}}\n"
        ));
    }
    let lib_before = "#[derive(serde::Deserialize)]\npub struct Policy {\n pub keep: bool,\n}\npub fn api(v: u32) {\n    step();\n}\npub fn helper_three() {\n    old_work();\n}\n";
    let files = [
        ("src/lib.rs", lib_after.as_str()),
        (
            "src/prod.rs",
            "use crate::api;\npub fn prod_caller() { api(1.into()); }\n",
        ),
        ("tests/t1.rs", "fn t1() { crate::api(1.into()); }\n"),
        ("tests/t2.rs", "fn t2() { crate::api(1.into()); }\n"),
        ("tests/t3.rs", "fn t3() { crate::api(1.into()); }\n"),
    ];
    let (_r2, g2) = fixture("prerender", &files)?;
    req = ReviewBriefRequest {
        budget_bytes: 2048,
        inline_snippets: true,
        changes: vec![ChangedRange {
            rel_path: "src/lib.rs".into(),
            kind: DiffChangeKind::Modified,
            new_line_start: 1,
            new_line_end: lines(&lib_after),
            old_line_start: 1,
            old_line_end: lines(lib_before),
        }],
        base_files: [("src/lib.rs".into(), lib_before.into())].into(),
        ..Default::default()
    };
    let tight_brief = review_brief(ContextView::Store(&g2), None, &req)?;
    assert!(
        !tight_brief.inline_snippets.iter().any(|s| s
            .content
            .as_deref()
            .is_some_and(|c| c.contains("helper_three"))),
        "{:?}",
        tight_brief.inline_snippets
    );
    let md = tight_brief.render_markdown(2048);
    assert!(md.len() <= 2048, "{}", md.len());
    assert!(md.contains("## Breaking exports"), "{md}");
    assert!(md.contains("## What changed?"), "{md}");
    assert!(md.contains("prod_caller"), "{md}");
    assert!(md.contains("Schema compatibility"), "{md}");
    if let Some(ev) = md.find("## Evidence Snippets") {
        assert!(md.find("Schema compatibility").unwrap() < ev, "{md}");
    }
    Ok(())
}

#[test]
fn three_line_struct_skips_top4_and_prod_obligations_precede_critical_tests() -> Result {
    // 1. Same file has a 3-line small struct + multiline functions, plus multiline functions in other files:
    //    3-line struct falls to tier4 and does NOT enter Top4 inline snippets; multiline functions DO enter.
    let body = "    step();\n".repeat(10);
    let f1 = format!(
        "pub struct SmallThree {{\n    pub flag: bool,\n}}\npub fn multi_f1_a() {{\n{body}    done_f1_a();\n}}\npub fn multi_f1_b() {{\n{body}    done_f1_b();\n}}\n"
    );
    let f2 = format!(
        "pub struct SmallTwo {{\n    pub count: u32,\n}}\npub fn multi_f2() {{\n{body}    done_f2();\n}}\n"
    );
    let f3 = format!("pub fn multi_f3() {{\n{body}    done_f3();\n}}\n");
    let files = [
        ("f1.rs", f1.as_str()),
        ("f2.rs", f2.as_str()),
        ("f3.rs", f3.as_str()),
    ];
    let (_r, g) = fixture("smallstruct", &files)?;
    let mut req = ReviewBriefRequest {
        budget_bytes: 16384,
        inline_snippets: true,
        ..Default::default()
    };
    for (name, src) in files {
        req.changes.push(ChangedRange {
            rel_path: name.into(),
            kind: DiffChangeKind::Added,
            new_line_start: 1,
            new_line_end: lines(src),
            old_line_start: 0,
            old_line_end: 0,
        });
    }
    let b = review_brief(ContextView::Store(&g), None, &req)?;
    assert_eq!(b.inline_snippets.len(), 4, "{:?}", b.inline_snippets);
    for small in ["SmallThree", "SmallTwo"] {
        assert!(
            !b.inline_snippets
                .iter()
                .any(|s| s.content.as_deref().is_some_and(|c| c.contains(small))),
            "{small} stole slot: {:?}",
            b.inline_snippets
        );
    }
    for multi in ["multi_f1_a", "multi_f1_b", "multi_f2", "multi_f3"] {
        assert!(
            b.inline_snippets
                .iter()
                .any(|s| s.content.as_deref().is_some_and(|c| c.contains(multi))),
            "missing {multi}: {:?}",
            b.inline_snippets
        );
    }

    // 2. Production obligations (even medium/low) strictly precede test-path obligations (even critical) in budget order.
    let src_files = [
        (
            "Cargo.toml",
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
        ),
        (
            "src/lib.rs",
            "pub fn api(v: String) { register(\"demo:save\"); }\n",
        ),
        (
            "src/direct.rs",
            "use crate::api;\npub fn prod_direct() { api(String::new()); }\n",
        ),
        (
            "src/client.ts",
            "export function prod_rpc() { invoke(\"demo:save\"); }\n",
        ),
        (
            "tests/crit_a.rs",
            "use demo::api;\nfn test_crit_a() { api(String::new()); }\n",
        ),
        (
            "tests/crit_b.rs",
            "use demo::api;\nfn test_crit_b() { api(String::new()); }\n",
        ),
    ];
    let (_r2, g2) = fixture("prodorder", &src_files)?;
    let mut req2 = ReviewBriefRequest {
        budget_bytes: 8192,
        changes: vec![ChangedRange {
            rel_path: "src/lib.rs".into(),
            kind: DiffChangeKind::Modified,
            new_line_start: 1,
            new_line_end: 1,
            old_line_start: 1,
            old_line_end: 1,
        }],
        base_files: [(
            "src/lib.rs".into(),
            "pub fn api(v: u32) { register(\"demo:save\"); }\n".into(),
        )]
        .into(),
        ..Default::default()
    };
    let full = review_brief(ContextView::Store(&g2), None, &req2)?;
    let first_test = full
        .unresolved_obligations
        .iter()
        .position(|o| o.target_path.starts_with("tests/"))
        .ok_or("missing test obligation")?;
    let last_prod = full
        .unresolved_obligations
        .iter()
        .rposition(|o| !o.target_path.starts_with("tests/"))
        .ok_or("missing prod obligation")?;
    assert!(
        last_prod < first_test,
        "expected all prod before test: {:?}",
        full.unresolved_obligations
    );
    assert!(
        full.unresolved_obligations[..first_test]
            .iter()
            .any(|o| o.priority == "medium"),
        "{:?}",
        full.unresolved_obligations
    );
    assert!(
        full.unresolved_obligations[first_test..]
            .iter()
            .any(|o| o.priority == "critical"),
        "{:?}",
        full.unresolved_obligations
    );
    // Under tight JSON budget that only fits the production prefix, all prod obligations
    // (including medium) survive while test critical obligations are trimmed first.
    let mut prod_only = full.clone();
    prod_only.truncated = true;
    prod_only.omitted_counts.unresolved_obligations +=
        prod_only.unresolved_obligations.len() - first_test;
    prod_only.unresolved_obligations.truncate(first_test);
    prod_only
        .unmodified_callers
        .retain(|c| c.depth == 1 && c.edge_kind != "rpc_dispatch");
    prod_only.suggested_tests.clear();
    prod_only.estimated_bytes = 1000;
    req2.budget_bytes = serde_json::to_vec(&prod_only)?.len() + 24;
    let tight = review_brief(ContextView::Store(&g2), None, &req2)?;
    assert_eq!(
        tight.unresolved_obligations.as_slice(),
        &full.unresolved_obligations[..first_test]
    );
    Ok(())
}

#[test]
fn added_hunk_with_base_files_emits_schema_hint_and_guard_test_shares_cap() -> Result {
    // A) Existing struct gains required field via a DiffChangeKind::Added hunk while base_files is provided.
    let (_r, g) = fixture("addedhunk", &[("lib.rs", AFTER_NEW)])?;
    let req = ReviewBriefRequest {
        budget_bytes: 8192,
        changes: vec![ChangedRange {
            rel_path: "lib.rs".into(),
            kind: DiffChangeKind::Added,
            new_line_start: 4,
            new_line_end: 7,
            old_line_start: 3,
            old_line_end: 0,
        }],
        base_files: [("lib.rs".into(), BEFORE.into())].into(),
        ..Default::default()
    };
    let b = review_brief(ContextView::Store(&g), None, &req)?;
    let hints = schema_hints(&b);
    assert_eq!(hints.len(), 1, "{hints:?}");
    assert!(
        hints[0].contains("lib.rs:4") && hints[0].contains("`required`"),
        "{}",
        hints[0]
    );

    // B) Guard field read on a tests/ path shares the global <=2 test-obligation cap across remaining->guards->other.
    let guard_test = ReviewObligationHit {
        priority: "high".into(),
        kind: ObligationKind::CallerUpdate,
        target_path: "tests/guard_t.rs".into(),
        target_symbol: Some("test_guard_reader".into()),
        line: 5,
        source_symbol: "src/lib.rs::api".into(),
        contract_key: None,
        reason: "guard field retry_allowed cross-file read".into(),
    };
    for obs in [
        vec![
            obligation("critical", "src/prod.rs", "prod_caller"),
            obligation("critical", "tests/t1.rs", "test_1"),
            guard_test.clone(),
            obligation("medium", "tests/t2.rs", "test_2"),
            obligation("low", "tests/t3.rs", "test_3"),
        ],
        vec![
            obligation("critical", "src/prod.rs", "prod_caller"),
            obligation("critical", "tests/t1.rs", "test_1"),
            obligation("high", "tests/t2.rs", "test_2"),
            guard_test,
            obligation("medium", "tests/t3.rs", "test_3"),
        ],
    ] {
        let brief = plain_brief(
            vec![changed_sym(
                "src/lib.rs",
                "api",
                1,
                SymbolChangeKind::SignatureChanged,
                true,
            )],
            obs,
        );
        let md = brief.render_markdown(8192);
        assert!(md.contains("prod_caller"), "{md}");
        let test_rows = md
            .lines()
            .filter(|l| l.starts_with("- ") && l.contains("tests/"))
            .count();
        assert!(test_rows <= 2, "{test_rows}: {md}");
        assert_eq!(
            md.matches("more test obligations omitted").count(),
            1,
            "{md}"
        );
        assert!(md.contains("+2 more test obligations omitted"), "{md}");
    }
    Ok(())
}
