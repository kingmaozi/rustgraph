use std::{fs, path::PathBuf};
use t3_rustgraph::{context::*, *};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
const VERIFY: &str = "_Verify upstream guards & branch reachability via ONE batched read_evidence call before reporting any defect; do NOT re-read already-shown ranges or report unverified hypotheses._";

struct Repo(PathBuf);
impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn fixture(label: &str, files: &[(&str, &str)]) -> Result<(Repo, RustGraph)> {
    let r = Repo(std::env::temp_dir().join(format!(
        "rg28-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .subsec_nanos()
    )));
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
fn cr(path: &str, old: (u32, u32), new: (u32, u32)) -> ChangedRange {
    ChangedRange {
        rel_path: path.into(),
        kind: DiffChangeKind::Modified,
        old_line_start: old.0,
        old_line_end: old.1,
        new_line_start: new.0,
        new_line_end: new.1,
    }
}
fn section<'a>(md: &'a str, title: &str) -> &'a str {
    let Some(start) = md.find(title) else {
        return "";
    };
    let rest = &md[start..];
    let end = rest[1..].find("\n## ").map_or(rest.len(), |i| i + 1);
    &rest[..end]
}
fn padded() -> (String, String) {
    let pad: String = "// pad\n".repeat(432);
    let cur = format!(
        "{pad}pub struct Cfg {{\n    pub keep: bool,\n    pub added: u32,\n}}\npub fn api(v: String) {{\n    step();\n}}\n"
    );
    let base = format!(
        "{pad}pub struct Cfg {{\n    pub keep: bool,\n}}\npub fn api(v: u32) {{\n    old_step();\n}}\n"
    );
    (cur, base)
}

#[test]
fn diff_hunks_format_context_and_position() -> Result {
    let (cur, base) = padded();
    let files = [
        ("lib.rs", cur.as_str()),
        (
            "caller.rs",
            "use crate::api;\npub fn prod_caller() { api(1.into()); }\n",
        ),
    ];
    let (_r, g) = fixture("fmt", &files)?;
    let mut req = ReviewBriefRequest {
        budget_bytes: 12288,
        inline_snippets: true,
        ..Default::default()
    };
    req.changes.push(cr("lib.rs", (433, 438), (433, 439)));
    req.base_files.insert("lib.rs".into(), base);
    let b = review_brief(ContextView::Store(&g), None, &req)?;
    let md = format_review_brief(&b, 12288);
    let diff = section(&md, "## Diff hunks");
    assert!(!diff.is_empty() && diff.len() <= 3500, "{}", diff.len());
    let wc = md.find("## What changed?").ok_or("what changed")?;
    let dh = md.find("## Diff hunks").ok_or("diff hunks")?;
    assert!(wc < dh, "{md}");
    if let Some(pos) = md.find("## Which callers need updates?") {
        assert!(dh < pos, "{md}");
    }
    // context +-2, exact marker formats from the spec examples
    assert!(md.contains("433|  pub struct Cfg {"), "{md}");
    assert!(md.contains("434|      pub keep: bool,"), "{md}");
    assert!(md.contains("\n   |- pub fn api(v: u32) {"), "{md}");
    assert!(md.contains("437|+ pub fn api(v: String) {"), "{md}");
    assert!(md.contains("435|+     pub added: u32,"), "{md}");
    assert!(md.contains("439|  }"), "{md}");
    assert!(md.len() < 12288, "{}", md.len());
    // JSON compatibility: no new wire keys, byte accounting unchanged
    assert_eq!(b.estimated_bytes, serde_json::to_vec(&b)?.len());
    let json = serde_json::to_string(&b)?;
    assert!(
        !json.contains("diffHunks") && !json.contains("extraSnippets"),
        "{json}"
    );
    Ok(())
}

#[test]
fn diff_missing_base_and_sha_mismatch_skip() -> Result {
    let (cur, _base) = padded();
    let files = [("lib.rs", cur.as_str())];
    let (r, g) = fixture("nobase", &files)?;
    let mut req = ReviewBriefRequest {
        budget_bytes: 12288,
        inline_snippets: true,
        ..Default::default()
    };
    req.changes.push(cr("lib.rs", (433, 438), (433, 439)));
    let b = review_brief(ContextView::Store(&g), None, &req)?;
    let md = format_review_brief(&b, 12288);
    assert!(
        !md.contains("## Diff hunks"),
        "missing base must skip\n{md}"
    );
    // base supplied under an unrelated key is still missing for this path
    req.base_files
        .insert("other.rs".into(), "pub fn api(v: u32) {}\n".into());
    let b = review_brief(ContextView::Store(&g), None, &req)?;
    assert!(!format_review_brief(&b, 12288).contains("## Diff hunks"));
    // tamper the working tree after indexing: SHA mismatch must skip
    let (cur2, base2) = padded();
    req.base_files.clear();
    req.base_files.insert("lib.rs".into(), base2);
    fs::write(r.0.join("repo/lib.rs"), cur2.replace("added", "tamper"))?;
    let b = review_brief(ContextView::Store(&g), None, &req)?;
    let md = format_review_brief(&b, 12288);
    assert!(
        !md.contains("## Diff hunks"),
        "sha mismatch must skip\n{md}"
    );
    Ok(())
}

#[test]
fn diff_renamed_from_key_and_zero_length_ranges() -> Result {
    // Renamed: base_files keyed by `from` (diff.rs convention)
    let cur = "pub fn api(v: String) {\n    step();\n}\n";
    let base = "pub fn api(v: u32) {\n    old_step();\n}\n";
    let (_r, g) = fixture("rename", &[("new.rs", cur)])?;
    let mut req = ReviewBriefRequest {
        budget_bytes: 12288,
        inline_snippets: true,
        ..Default::default()
    };
    req.changes.push(ChangedRange {
        rel_path: "new.rs".into(),
        kind: DiffChangeKind::Renamed {
            from: "old.rs".into(),
        },
        old_line_start: 1,
        old_line_end: 3,
        new_line_start: 1,
        new_line_end: 3,
    });
    req.base_files.insert("old.rs".into(), base.into());
    let b = review_brief(ContextView::Store(&g), None, &req)?;
    let md = format_review_brief(&b, 12288);
    let diff = section(&md, "## Diff hunks");
    assert!(diff.contains("|+ pub fn api(v: String) {"), "{md}");
    assert!(diff.contains("|- pub fn api(v: u32) {"), "{md}");

    // Pure insertion: zero-length old range (end = start - 1)
    let cur2 = "pub fn api(v: u32) {\n    new_step();\n    step();\n}\n";
    let base2 = "pub fn api(v: u32) {\n    step();\n}\n";
    let (_r2, g2) = fixture("insert", &[("lib.rs", cur2)])?;
    let mut req2 = ReviewBriefRequest {
        budget_bytes: 12288,
        inline_snippets: true,
        ..Default::default()
    };
    req2.changes.push(cr("lib.rs", (2, 1), (2, 2)));
    req2.base_files.insert("lib.rs".into(), base2.into());
    let b2 = review_brief(ContextView::Store(&g2), None, &req2)?;
    let md2 = format_review_brief(&b2, 12288);
    assert!(md2.contains("2|+     new_step();"), "{md2}");
    assert!(md2.contains("1|  pub fn api(v: u32) {"), "{md2}");
    assert!(!section(&md2, "## Diff hunks").contains("|-"), "{md2}");

    // Pure deletion: zero-length new range
    let cur3 = "pub fn api(v: u32) {\n    step();\n}\n";
    let base3 = "pub fn api(v: u32) {\n    old_step();\n    step();\n}\n";
    let (_r3, g3) = fixture("delete", &[("lib.rs", cur3)])?;
    let mut req3 = ReviewBriefRequest {
        budget_bytes: 12288,
        inline_snippets: true,
        ..Default::default()
    };
    req3.changes.push(cr("lib.rs", (2, 2), (2, 1)));
    req3.base_files.insert("lib.rs".into(), base3.into());
    let b3 = review_brief(ContextView::Store(&g3), None, &req3)?;
    let md3 = format_review_brief(&b3, 12288);
    assert!(md3.contains("|-     old_step();"), "{md3}");
    assert!(md3.contains("3|  }"), "{md3}");
    Ok(())
}

#[test]
fn diff_tiny_budget_and_no_snippets_yield() -> Result {
    let cur = "pub fn api(v: String) {\n    step();\n}\n";
    let base = "pub fn api(v: u32) {\n    old_step();\n}\n";
    let (_r, g) = fixture("tiny", &[("lib.rs", cur)])?;
    let mut req = ReviewBriefRequest {
        budget_bytes: 12288,
        inline_snippets: true,
        ..Default::default()
    };
    req.changes.push(cr("lib.rs", (1, 3), (1, 3)));
    req.base_files.insert("lib.rs".into(), base.into());
    let b = review_brief(ContextView::Store(&g), None, &req)?;
    for budget in [512usize, 2048, 4095] {
        let md = format_review_brief(&b, budget);
        assert!(md.len() < budget, "{budget}: {} bytes", md.len());
        assert!(!md.contains("## Diff hunks"), "{budget} must yield\n{md}");
    }
    let md = format_review_brief(&b, 12288);
    assert!(md.contains("## Diff hunks"), "{md}");
    // no-snippets mode: no diff section even with base files present
    let mut req2 = req.clone();
    req2.inline_snippets = false;
    let b2 = review_brief(ContextView::Store(&g), None, &req2)?;
    let md2 = format_review_brief(&b2, 8192);
    assert!(
        !md2.contains("## Diff hunks"),
        "no-snippets must yield\n{md2}"
    );
    Ok(())
}

#[test]
fn diff_cross_file_round_robin_priority_and_test_skip() -> Result {
    let mut a_cur = String::from("pub struct Cfg {\n    pub key_a: u32,\n");
    for i in 0..160 {
        a_cur.push_str(&format!("    pub f{i}: u32,\n"));
    }
    a_cur.push_str("}\n");
    let mut a_base = String::from("pub struct Cfg {\n");
    for i in 0..160 {
        a_base.push_str(&format!("    pub f{i}: u32,\n"));
    }
    a_base.push_str("}\n");
    let b_cur = "pub fn work(v: String) {\n    key_b();\n}\n";
    let b_base = "pub fn work(v: u32) {\n    old_b();\n}\n";
    let t_cur = "pub fn t() {\n    test_only_added();\n}\n";
    let t_base = "pub fn t() {\n    test_old();\n}\n";
    let files = [
        ("a.rs", a_cur.as_str()),
        ("b.rs", b_cur),
        ("tests/t.rs", t_cur),
    ];
    let (_r, g) = fixture("xfile", &files)?;
    let mut req = ReviewBriefRequest {
        budget_bytes: 12288,
        inline_snippets: true,
        ..Default::default()
    };
    // b listed first in the request; struct priority + round-robin must still
    // surface both files with the struct change first
    req.changes.push(cr("b.rs", (1, 3), (1, 3)));
    req.changes
        .push(cr("a.rs", (1, lines(&a_base)), (1, lines(&a_cur))));
    req.changes.push(cr("tests/t.rs", (1, 3), (1, 3)));
    req.base_files.insert("a.rs".into(), a_base);
    req.base_files.insert("b.rs".into(), b_base.into());
    req.base_files.insert("tests/t.rs".into(), t_base.into());
    let b = review_brief(ContextView::Store(&g), None, &req)?;
    let md = format_review_brief(&b, 12288);
    let diff = section(&md, "## Diff hunks");
    assert!(diff.len() <= 3500, "{} bytes", diff.len());
    let pa = diff.find("|+     pub key_a: u32,").ok_or("key_a")?;
    let pb = diff.find("|+ pub fn work(v: String) {").ok_or("key_b")?;
    assert!(
        pa < pb,
        "struct change should precede function change\n{diff}"
    );
    assert!(diff.contains("### b.rs"), "{diff}");
    assert!(!diff.contains("test_only_added"), "tests skipped\n{diff}");
    assert!(!diff.contains("tests/t.rs"), "{diff}");
    Ok(())
}

fn parse_range(heading: &str) -> Option<(String, u32, u32)> {
    // heading like `src/bridge.rs:L1-L8 (caller of ...)`
    let h = heading.trim_start_matches("### ").trim();
    let (path, rest) = h.split_once(":L")?;
    let (a, b) = rest.split_once("-L")?;
    let end: String = b.chars().take_while(|c| c.is_ascii_digit()).collect();
    Some((path.to_owned(), a.parse().ok()?, end.parse().ok()?))
}

#[test]
fn evidence_extras_caller_guard_dedup_and_verify_tail() -> Result {
    let mut code = String::from(
        "pub struct Options { pub guard_flag:bool, pub synthetic_enabled:bool, pub common_enabled:bool, pub user_id:bool, pub longText:bool, pub config_path:bool, pub policy_reasons:bool }\npub fn apply_policy(o:&mut Options) { o.common_enabled=true; o.user_id=true; o.longText=true; o.config_path=true; o.policy_reasons=true; }\n#[test]\nfn synthetic_case(o:&mut Options){o.synthetic_enabled=true;}\n",
    );
    for i in 0..40 {
        code.push_str(&format!("pub fn changed_{i}(){{}}\n"));
    }
    let files = [
        ("src/lib.rs", code.as_str()),
        (
            "src/bridge.rs",
            "use crate::{Options,apply_policy};\npub fn bridge(o:&mut Options){apply_policy(o); o.guard_flag=true;}\n#[test]\nfn other_case(o:&mut Options){apply_policy(o);o.synthetic_enabled=true;}",
        ),
        (
            "src/read.rs",
            "use crate::Options;\npub fn reader(o:&Options)->bool{o.guard_flag}\npub fn noisy(o:&Options)->bool{o.user_id || o.longText || o.config_path || o.policy_reasons || o.synthetic_enabled}\n#[test]\nfn ignored(o:&Options)->bool{o.guard_flag}",
        ),
    ];
    let (_r, g) = fixture("extras", &files)?;
    let mut req = ReviewBriefRequest {
        budget_bytes: 12288,
        inline_snippets: true,
        ..Default::default()
    };
    req.changes.push(cr("src/lib.rs", (2, 44), (2, 44)));
    let b = review_brief(ContextView::Store(&g), None, &req)?;
    let md = format_review_brief(&b, 12288);
    assert!(md.len() < 12288, "{}", md.len());
    assert!(md.contains("## Evidence Snippets"), "{md}");
    assert!(
        b.inline_snippets.iter().any(|s| s
            .content
            .as_deref()
            .is_some_and(|c| c.contains("apply_policy"))),
        "original production snippet retained: {:?}",
        b.inline_snippets
            .iter()
            .map(|s| s.id.as_str())
            .collect::<Vec<_>>()
    );
    // tail: exact verify line, no legacy _Next note, nothing listed after it
    assert!(md.contains(VERIFY), "{md}");
    assert!(!md.contains("_Next: batch multiple refs"), "{md}");
    assert!(md.trim_end().ends_with(VERIFY), "{md}");
    // extra caller/guard headings: at most 3, well-formed, deduped, <=2800B
    let extras: Vec<&str> = md
        .lines()
        .filter(|l| {
            l.starts_with("### ") && (l.contains("(caller of ") || l.contains("(guard of "))
        })
        .collect();
    assert!(
        !extras.is_empty(),
        "expected at least one caller/guard extra\n{md}"
    );
    assert!(extras.len() <= 3, "{extras:?}");
    let mut ranges = Vec::new();
    for h in &extras {
        let (path, lo, hi) = parse_range(h).ok_or("heading range")?;
        assert!(!path.starts_with("tests/"), "{h}");
        assert!(hi >= lo && lo >= 1, "{h}");
        for s in &b.inline_snippets {
            if s.rel_path == path {
                assert!(
                    hi < s.line_start || lo > s.line_end,
                    "overlap {h} vs snippet {}:{}",
                    s.line_start,
                    s.line_end
                );
            }
        }
        for (p2, lo2, hi2) in &ranges {
            if *p2 == path {
                assert!(hi < *lo2 || lo > *hi2, "extras overlap: {h}");
            }
        }
        ranges.push((path, lo, hi));
    }
    // byte size of the extra blocks (heading..next heading/tail) <= 2800
    let first = md.find(extras[0]).ok_or("extra pos")?;
    let tail_pos = md.find(VERIFY).unwrap_or(md.len());
    assert!(
        tail_pos - first <= 2800 + 64,
        "extras too large: {}",
        tail_pos - first
    );
    assert!(
        extras
            .iter()
            .any(|h| h.contains("(caller of ") && h.contains("apply_policy")),
        "caller heading\n{md}"
    );
    let has_guard = b
        .unresolved_obligations
        .iter()
        .any(|o| o.reason.starts_with("guard field ") && !o.target_path.starts_with("tests/"));
    if has_guard {
        assert!(
            extras.iter().any(|h| h.contains("(guard of ")),
            "guard heading expected\n{md}"
        );
    }
    // numbered real lines inside extras use `{n}| {line}`
    assert!(md.contains("| pub fn bridge"), "{md}");
    // below 8192: no extras (same brief rendered small)
    let small = format_review_brief(&b, 4096);
    assert!(small.len() < 4096, "{}", small.len());
    assert!(
        !small.contains("(caller of ") && !small.contains("(guard of "),
        "small\n{small}"
    );
    Ok(())
}

#[test]
fn diff_budget_reserve_keeps_callers_obligations_and_extras_cap() -> Result {
    let mut lib_cur = String::from("pub fn break_api(v: String) {\n");
    for i in 0..80 {
        lib_cur.push_str(&format!("    let step_new_{i} = {i}u32;\n"));
    }
    lib_cur.push_str("}\n");
    for i in 0..18 {
        lib_cur.push_str(&format!(
            "pub fn body_fn_{i}() {{ let x = {i}; let _ = x; }}\n"
        ));
    }
    let mut lib_base = String::from("pub fn break_api(v: u32) {\n");
    for i in 0..80 {
        lib_base.push_str(&format!("    let step_old_{i} = {i}u32;\n"));
    }
    lib_base.push_str("}\n");
    for i in 0..18 {
        lib_base.push_str(&format!(
            "pub fn body_fn_{i}() {{ let old = {i}; let _ = old; }}\n"
        ));
    }
    let mut big_caller = String::from("use crate::break_api;\n");
    for i in 0..40 {
        big_caller.push_str(&format!(
            "// long caller comment padding line {i:03} for 2800B cap verification\n"
        ));
    }
    big_caller.push_str("pub fn heavy_caller() {\n    break_api(String::new());\n}\n");
    for i in 0..40 {
        big_caller.push_str(&format!(
            "// trailing caller comment padding line {i:03} for 2800B cap\n"
        ));
    }
    let files = [
        ("src/lib.rs", lib_cur.as_str()),
        ("src/caller_a.rs", big_caller.as_str()),
        (
            "src/caller_b.rs",
            "use crate::break_api;\npub fn second_caller() { break_api(String::new()); }\n",
        ),
    ];
    let (_r, g) = fixture("resv", &files)?;
    let mut req = ReviewBriefRequest {
        budget_bytes: 12288,
        inline_snippets: true,
        ..Default::default()
    };
    req.changes.push(cr(
        "src/lib.rs",
        (1, lines(&lib_base)),
        (1, lines(&lib_cur)),
    ));
    req.base_files.insert("src/lib.rs".into(), lib_base);
    let b = review_brief(ContextView::Store(&g), None, &req)?;

    // At 4096 budget, What-changed + Diff hunks reserve space so callers & obligations still fit.
    let md4k = format_review_brief(&b, 4096);
    assert!(md4k.len() < 4096, "{}", md4k.len());
    assert!(md4k.contains("## What changed?"), "{md4k}");
    assert!(md4k.contains("## Diff hunks"), "{md4k}");
    assert!(md4k.contains("## Which callers need updates?"), "{md4k}");
    assert!(md4k.contains("heavy_caller"), "{md4k}");
    assert!(
        !section(&md4k, "## Diff hunks").contains("more omitted"),
        "{md4k}"
    );

    // At 12288 budget, extras are present, balanced, and <= 2800B.
    let md12k = format_review_brief(&b, 12288);
    assert!(md12k.len() < 12288, "{}", md12k.len());
    assert_eq!(md12k.matches("```").count() % 2, 0, "{md12k}");
    assert!(md12k.contains("(caller of break_api)"), "{md12k}");
    assert!(md12k.trim_end().ends_with(VERIFY), "{md12k}");
    Ok(())
}

#[test]
fn diff_wide_range_two_changes_keep_middle_as_context() -> Result {
    let cur =
        "pub fn f() {\n    a_new();\n    keep1();\n    keep2();\n    keep3();\n    b_new();\n}\n";
    let base =
        "pub fn f() {\n    a_old();\n    keep1();\n    keep2();\n    keep3();\n    b_old();\n}\n";
    let (_r, g) = fixture("wide2", &[("lib.rs", cur)])?;
    let mut req = ReviewBriefRequest {
        budget_bytes: 12288,
        inline_snippets: true,
        ..Default::default()
    };
    req.changes.push(cr("lib.rs", (1, 7), (1, 7)));
    req.base_files.insert("lib.rs".into(), base.into());
    let b = review_brief(ContextView::Store(&g), None, &req)?;
    let md = format_review_brief(&b, 12288);
    let diff = section(&md, "## Diff hunks");
    assert!(diff.contains("|+     a_new();"), "{diff}");
    assert!(diff.contains("|+     b_new();"), "{diff}");
    assert!(diff.contains("|-     a_old();"), "{diff}");
    assert!(diff.contains("|-     b_old();"), "{diff}");
    for keep in ["keep1();", "keep2();", "keep3();"] {
        assert!(
            !diff.contains(&format!("|-     {keep}")),
            "unchanged {keep} as deletion\n{diff}"
        );
        assert!(
            !diff.contains(&format!("|+     {keep}")),
            "unchanged {keep} as addition\n{diff}"
        );
    }
    // lines adjacent to a change stay context; the middle line may be dropped
    assert!(diff.contains("3|      keep1();"), "{diff}");
    assert!(diff.contains("5|      keep3();"), "{diff}");
    Ok(())
}

#[test]
fn diff_zero_context_ranges_do_not_label_each_other_changes_as_context() -> Result {
    let cur = "pub fn f() {\n    keep_a();\n    a_new();\n    keep_b();\n    b_new();\n    keep_c();\n}\n";
    let base = "pub fn f() {\n    keep_a();\n    a_old();\n    keep_b();\n    b_old();\n    keep_c();\n}\n";
    let (_r, g) = fixture("u0", &[("lib.rs", cur)])?;
    let mut req = ReviewBriefRequest {
        budget_bytes: 12288,
        inline_snippets: true,
        ..Default::default()
    };
    req.changes.push(cr("lib.rs", (3, 3), (3, 3)));
    req.changes.push(cr("lib.rs", (5, 5), (5, 5)));
    req.base_files.insert("lib.rs".into(), base.into());
    let b = review_brief(ContextView::Store(&g), None, &req)?;
    let md = format_review_brief(&b, 12288);
    let diff = section(&md, "## Diff hunks");
    assert!(diff.contains("3|+     a_new();"), "{diff}");
    assert!(diff.contains("5|+     b_new();"), "{diff}");
    assert!(
        !diff.contains("3|      a_new();"),
        "a_new mislabeled context\n{diff}"
    );
    assert!(
        !diff.contains("5|      b_new();"),
        "b_new mislabeled context\n{diff}"
    );
    assert_eq!(diff.matches("|-     a_old();").count(), 1, "{diff}");
    assert_eq!(diff.matches("|-     b_old();").count(), 1, "{diff}");
    Ok(())
}

#[test]
fn diff_extreme_range_bounds_do_not_overflow() -> Result {
    let cur = "pub fn f() {\n    step();\n}\n";
    let base = "pub fn f() {\n    old_step();\n}\n";
    let (_r, g) = fixture("extreme", &[("lib.rs", cur)])?;
    for (old, new) in [((0u32, 3u32), (0u32, 3u32)), ((5, u32::MAX), (5, u32::MAX))] {
        let mut req = ReviewBriefRequest {
            budget_bytes: 12288,
            inline_snippets: true,
            ..Default::default()
        };
        req.changes.push(cr("lib.rs", old, new));
        req.base_files.insert("lib.rs".into(), base.into());
        let b = review_brief(ContextView::Store(&g), None, &req)?;
        let md = format_review_brief(&b, 12288);
        assert!(md.len() < 12288, "{}", md.len());
    }
    Ok(())
}

#[test]
fn diff_large_fragment_still_shows_additions() -> Result {
    let mut base = String::from("pub fn f() {\n");
    for i in 0..60 {
        base.push_str(&format!("    old_{i}();\n"));
    }
    base.push_str("}\n");
    let cur = "pub fn f() {\n    new_only();\n}\n";
    let (_r, g) = fixture("bigfrag", &[("lib.rs", cur)])?;
    let mut req = ReviewBriefRequest {
        budget_bytes: 12288,
        inline_snippets: true,
        ..Default::default()
    };
    req.changes.push(cr("lib.rs", (1, lines(&base)), (1, 3)));
    req.base_files.insert("lib.rs".into(), base);
    let b = review_brief(ContextView::Store(&g), None, &req)?;
    let md = format_review_brief(&b, 12288);
    let diff = section(&md, "## Diff hunks");
    assert!(
        diff.contains("|+     new_only();"),
        "addition must survive truncation\n{diff}"
    );
    assert!(diff.contains("|-     old_0();"), "{diff}");
    assert!(diff.len() <= 3500, "{}", diff.len());
    Ok(())
}

#[test]
fn evidence_extras_prefer_cross_file_dispersion() -> Result {
    let mut a_src =
        String::from("use crate::{target_a, target_b, target_c};\npub fn a1() { target_a(); }\n");
    a_src.push_str(&"// filler\n".repeat(12));
    a_src.push_str("pub fn a2() { target_b(); }\n");
    a_src.push_str(&"// filler\n".repeat(12));
    a_src.push_str("pub fn a3() { target_c(); }\n");
    let lib_src = "pub fn target_a() {\n    step();\n}\npub fn target_b() {\n    step();\n}\npub fn target_c() {\n    step();\n}\n";
    let files = [
        ("lib.rs", lib_src),
        ("a.rs", a_src.as_str()),
        (
            "b.rs",
            "use crate::target_a;\npub fn b1() { target_a(); }\n",
        ),
    ];
    let (_r, g) = fixture("disperse", &files)?;
    let mut req = ReviewBriefRequest {
        budget_bytes: 12288,
        inline_snippets: true,
        ..Default::default()
    };
    req.changes.push(cr("lib.rs", (1, 3), (1, 3)));
    req.changes.push(cr("lib.rs", (4, 6), (4, 6)));
    req.changes.push(cr("lib.rs", (7, 9), (7, 9)));
    let b = review_brief(ContextView::Store(&g), None, &req)?;
    let md = format_review_brief(&b, 12288);
    let caller_heads: Vec<&str> = md
        .lines()
        .filter(|l| l.starts_with("### ") && l.contains("(caller of "))
        .collect();
    assert!(
        caller_heads.iter().any(|h| h.starts_with("### b.rs:")),
        "cross-file caller b.rs must be dispersed into extras\n{md}\nheads={caller_heads:?}"
    );
    Ok(())
}

#[test]
fn verify_tail_replaces_next_without_snippets() -> Result {
    let cur = "pub fn api(v: String) {\n    step();\n}\n";
    let files = [
        ("lib.rs", cur),
        (
            "caller.rs",
            "use crate::api;\npub fn prod_caller() { api(1.into()); }\n",
        ),
    ];
    let (_r, g) = fixture("tailplain", &files)?;
    let mut req = ReviewBriefRequest {
        budget_bytes: 4096,
        inline_snippets: false,
        ..Default::default()
    };
    req.changes.push(cr("lib.rs", (1, 3), (1, 3)));
    let b = review_brief(ContextView::Store(&g), None, &req)?;
    let md = format_review_brief(&b, 4096);
    assert!(
        md.contains(VERIFY),
        "tail must be replaced even without snippets\n{md}"
    );
    assert!(!md.contains("_Next: batch multiple refs"), "{md}");
    assert!(md.len() < 4096, "{}", md.len());
    Ok(())
}
