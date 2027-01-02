use std::{fs, path::PathBuf};
use t3_rustgraph::{context::*, *};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

const VERIFY_CHECKLIST: &str = "_Verify before BLOCK: (1) confirm defect is introduced by +/- diff (not pre-existing in base); (2) trace 1-hop caller filters/early-returns to prove reachability; (3) read full enclosing branch via read-evidence before asserting absence._";
const VERIFY_TAIL: &str = "_Verify upstream guards & branch reachability via ONE batched read_evidence call before reporting any defect; do NOT re-read already-shown ranges or report unverified hypotheses._";
const DIFF_LEGEND: &str = "_Diff legend: context lines without +/- are pre-existing in base; only + lines were added and - lines removed._";

struct Repo(PathBuf);
impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn fixture(label: &str, files: &[(&str, &str)]) -> Result<(Repo, RustGraph)> {
    let r = Repo(std::env::temp_dir().join(format!(
        "rg-v011-rb-{label}-{}-{}",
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

#[test]
fn caller_early_return_and_match_guards_visible_in_review_brief() -> Result {
    let api_base = "pub fn validate_item(v: i32) -> bool {\n    v > 0\n}\n";
    let api_cur = "pub fn validate_item(v: i32) -> bool {\n    v >= 0\n}\n";
    let route_a = "use crate::validate_item;\npub fn route_a(enabled: bool, v: i32) -> Option<bool> {\n    if !enabled { return None; }\n    Some(validate_item(v))\n}\n";
    let route_b = "use crate::validate_item;\npub fn route_b(mode: u8, v: i32) -> Result<bool, &'static str> {\n    match mode {\n        0 => return Err(\"skip\"),\n        _ => Ok(validate_item(v)),\n    }\n}\n";
    let (_r, g) = fixture(
        "guards",
        &[
            ("src/lib.rs", api_cur),
            ("src/route_a.rs", route_a),
            ("src/route_b.rs", route_b),
        ],
    )?;
    let mut req = ReviewBriefRequest {
        budget_bytes: 12288,
        inline_snippets: true,
        ..Default::default()
    };
    req.changes.push(cr("src/lib.rs", (1, 3), (1, 3)));
    req.base_files.insert("src/lib.rs".into(), api_base.into());
    let b = review_brief(ContextView::Store(&g), None, &req)?;

    let md12k = format_review_brief(&b, 12288);
    assert!(
        md12k.contains("if !enabled { return None; }"),
        "caller early-return guard must be visible:\n{md12k}"
    );
    assert!(
        md12k.contains("match mode {") && md12k.contains("return Err(\"skip\")"),
        "caller match guard must be visible:\n{md12k}"
    );

    let md4k = format_review_brief(&b, 4096);
    assert!(
        !md4k.contains("(caller of "),
        "must not emit (caller of ...) below 8192:\n{md4k}"
    );
    Ok(())
}

#[test]
fn diff_hunks_include_base_legend_deletions_additions_and_outer_guard_header() -> Result {
    let base = "pub fn compute(flag: bool, val: i32) -> i32 {\n    if flag {\n        let s1 = 1;\n        let s2 = 2;\n        let s3 = 3;\n        let s4 = 4;\n        let old_res = val + s1 + s2 + s3 + s4;\n        return old_res;\n    }\n    0\n}\n";
    let cur = "pub fn compute(flag: bool, val: i32) -> i32 {\n    if flag {\n        let s1 = 1;\n        let s2 = 2;\n        let s3 = 3;\n        let s4 = 4;\n        let new_res = val * s1 + s2 + s3 + s4;\n        return new_res;\n    }\n    0\n}\n";
    let (_r, g) = fixture("legend", &[("src/calc.rs", cur)])?;
    let mut req = ReviewBriefRequest {
        budget_bytes: 12288,
        inline_snippets: true,
        ..Default::default()
    };
    req.changes.push(cr("src/calc.rs", (7, 8), (7, 8)));
    req.base_files.insert("src/calc.rs".into(), base.into());
    let b = review_brief(ContextView::Store(&g), None, &req)?;
    let md = format_review_brief(&b, 12288);
    let diff = section(&md, "## Diff hunks");
    assert!(
        diff.contains(DIFF_LEGEND),
        "diff hunks must include legend:\n{diff}"
    );
    assert!(
        diff.contains("|- ") && diff.contains("|+ "),
        "must keep both deletion and addition lines:\n{diff}"
    );
    assert!(
        diff.contains("2|      if flag {"),
        "must retain outer enclosing guard header outside ±2 context:\n{diff}"
    );
    let legend_line = diff
        .lines()
        .find(|l| l.contains("Diff legend:"))
        .ok_or("legend line")?;
    assert!(
        !legend_line.contains("|-"),
        "legend must never contain |-:\n{legend_line}"
    );
    Ok(())
}

#[test]
fn tail_contains_checklist_before_verify_tail() -> Result {
    let (_r, g) = fixture(
        "tail",
        &[
            ("src/lib.rs", "pub fn ping(x: i32) -> i32 { x + 1 }\n"),
            (
                "src/user.rs",
                "use crate::ping;\npub fn run(x: i32) -> i32 { ping(x) }\n",
            ),
        ],
    )?;
    let mut req = ReviewBriefRequest {
        budget_bytes: 12288,
        inline_snippets: true,
        ..Default::default()
    };
    req.changes.push(cr("src/lib.rs", (1, 1), (1, 1)));
    let b = review_brief(ContextView::Store(&g), None, &req)?;
    let md = format_review_brief(&b, 12288);
    let check_pos = md
        .find(VERIFY_CHECKLIST)
        .ok_or("missing VERIFY_CHECKLIST")?;
    let tail_pos = md.find(VERIFY_TAIL).ok_or("missing VERIFY_TAIL")?;
    assert!(
        check_pos < tail_pos,
        "checklist must precede VERIFY_TAIL:\n{md}"
    );
    assert!(
        md.trim_end().ends_with(VERIFY_TAIL),
        "must still end with original VERIFY_TAIL:\n{md}"
    );
    Ok(())
}

#[test]
fn large_diff_review_brief_stays_compact_under_8kb() -> Result {
    let mut api_base = String::from("pub struct Config {\n");
    let mut api_cur = String::from("pub struct Config {\n");
    for i in 0..35 {
        api_base.push_str(&format!("    pub field_{i}: u32,\n"));
        api_cur.push_str(&format!("    pub field_{i}: u64,\n"));
    }
    api_base.push_str("}\n");
    api_cur.push_str("}\n");
    for i in 0..12 {
        api_base.push_str(&format!(
            "pub fn apply_{i}(cfg: &Config) -> u32 {{ cfg.field_{i} }}\n"
        ));
        api_cur.push_str(&format!(
            "pub fn apply_{i}(cfg: &Config) -> u64 {{ cfg.field_{i} + 1 }}\n"
        ));
    }

    let mut caller_src = String::from("use crate::{Config");
    for i in 0..12 {
        caller_src.push_str(&format!(", apply_{i}"));
    }
    caller_src.push_str("};\n");
    for i in 0..12 {
        caller_src.push_str(&format!(
            "pub fn consumer_{i}(cfg: &Config, ok: bool) -> Option<u64> {{\n    if !ok {{ return None; }}\n    Some(apply_{i}(cfg))\n}}\n"
        ));
    }

    let (_r, g) = fixture(
        "compact",
        &[("src/lib.rs", &api_cur), ("src/caller.rs", &caller_src)],
    )?;
    let mut req = ReviewBriefRequest {
        budget_bytes: 12288,
        inline_snippets: true,
        ..Default::default()
    };
    req.changes.push(cr(
        "src/lib.rs",
        (1, lines(&api_base)),
        (1, lines(&api_cur)),
    ));
    req.base_files.insert("src/lib.rs".into(), api_base);
    let b = review_brief(ContextView::Store(&g), None, &req)?;
    let md = format_review_brief(&b, 12288);
    let diff = section(&md, "## Diff hunks");
    let obs = section(&md, "## Which obligations remain?");
    assert!(
        diff.len() <= 2200,
        "Diff hunks exceeded 2200B: {}",
        diff.len()
    );
    assert!(
        obs.len() <= 2000,
        "Which obligations remain? exceeded 2000B: {}",
        obs.len()
    );
    assert!(
        md.len() <= 8192,
        "large diff review-brief should converge <= 8192B, got {}B:\n{md}",
        md.len()
    );
    Ok(())
}
