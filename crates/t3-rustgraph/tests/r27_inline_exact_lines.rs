use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
use t3_rustgraph::{
    context::*,
    resident::{GraphSnapshot, MemoryBudget},
    *,
};
type R<T = ()> = Result<T, Box<dyn std::error::Error>>;
struct Repo(RustGraph, Arc<GraphSnapshot>, PathBuf);
impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.2);
    }
}
impl Repo {
    fn new(files: &[(&str, &str)]) -> R<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "rg27-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let root = dir.join("repo");
        for (p, s) in files {
            let file = root.join(p);
            fs::create_dir_all(file.parent().ok_or("parent")?)?;
            fs::write(file, s)?;
        }
        let id = t3_core::VerifiedProjectIdentity::bind(&root)?;
        let (g, _) = RustGraph::open_or_sync(&dir.join("hub"), &id)?;
        let snap = g
            .build_resident_snapshot(&MemoryBudget::default())?
            .ok_or("snapshot")?;
        Ok(Self(g, snap, dir))
    }
}
fn snippet(start: u32, end: u32, content: String) -> EvidenceSnippet {
    EvidenceSnippet {
        id: format!("s{start}"),
        rel_path: "src/big.rs".into(),
        line_start: start,
        line_end: end,
        stamp: "sha:1-2".into(),
        status: "ok".into(),
        content: Some(content),
        current_file_sha: None,
    }
}

#[test]
fn exact_line_prefixes_over_200_lines() -> R {
    // Read a real 349-line source file: the L150..L349 slice is 200 lines,
    // and its JSON content must be the complete, unprefixed original slice.
    let mut file_lines = Vec::new();
    for n in 1..=349u32 {
        file_lines.push(match n {
            200 => String::new(),
            349 => "last_marker".into(),
            _ => format!("line_{n}"),
        });
    }
    let expected = file_lines[149..].join("\n");
    let r = Repo::new(&[("src/big.rs", &file_lines.join("\n"))])?;
    let report = read_evidence(
        &r.2.join("repo"),
        &[EvidenceRef::from_line_range("src/big.rs", 150, 349)],
        &BTreeMap::new(),
        1 << 20,
    )?;
    let content = report
        .snippets
        .first()
        .and_then(|s| s.content.as_deref())
        .ok_or("real file snippet")?;
    assert_eq!(content, expected, "JSON slice is the complete original");
    let json = serde_json::to_string(&report)?;
    assert!(
        json.contains(&serde_json::to_string(&expected)?),
        "JSON must carry the complete original slice: {json}"
    );
    assert!(
        !json.contains("150| line_150"),
        "JSON must not prefix: {json}"
    );
    let md = format_read_evidence_markdown(&report, 0);
    assert!(md.contains("\n150| line_150\n"), "{md}");
    assert!(md.contains("\n200|\n201| line_201\n"), "{md}");
    assert!(md.contains("\n349| last_marker\n"), "{md}");
    assert!(
        !md.contains("200| \n"),
        "empty line keeps bare prefix: {md}"
    );
    // Budget still enforced with prefixes, fences stay balanced.
    for n in [64usize, 300, 1000, 5000] {
        let cut = format_read_evidence_markdown(&report, n);
        assert!(cut.len() <= n, "budget {n}: {}", cut.len());
        assert_eq!(cut.matches("```").count() % 2, 0, "fences balanced at {n}");
    }
    Ok(())
}

#[test]
fn truncated_reason_and_trailing_empty_lines() -> R {
    // A leading [L..] summary is a header outside the fence, never numbered.
    let content = "[L10..L200] pub fn huge(x: u32) -> u32\nbody_start\n\n```evil\nbody_end\n";
    let report = ReadEvidenceReport {
        snippets: vec![snippet(10, 14, content.into())],
        total_bytes: 0,
        truncated: true,
    };
    let md = format_read_evidence_markdown(&report, 0);
    let reason = md.find("[L10..L200] pub fn huge").ok_or("reason")?;
    let fence = md.find("````\n").ok_or("long fence")?;
    assert!(reason < fence, "reason outside fence: {md}");
    assert!(!md.contains("10| [L10"), "{md}");
    assert!(md.contains("10| body_start\n"), "{md}");
    assert!(md.contains("11|\n12| ```evil\n"), "{md}");
    // Trailing empty line (content ends with newline) keeps its number.
    assert!(md.contains("14|\n````"), "trailing empty line: {md}");
    Ok(())
}

#[test]
fn real_bracket_first_lines_keep_exact_numbers() -> R {
    // Real source first lines that merely start with "[L" and contain "]"
    // are body lines, not [L..L..] reason headers: no line may be stripped,
    // or every following number shifts by one.
    for first in [
        "[List] first",
        "[LIMIT] first",
        "[LIMIT 10] first",
        "[L10] first",
        "[Level 2] first",
        "[L10..] first",
        "[L10..L] first",
        "[L10..200] first",
        "[L..L20] first",
    ] {
        let content = format!("{first}\nbody_line\nlast_line");
        let report = ReadEvidenceReport {
            snippets: vec![snippet(40, 42, content)],
            total_bytes: 0,
            truncated: false,
        };
        let md = format_read_evidence_markdown(&report, 0);
        assert!(
            md.contains(&format!("40| {first}\n41| body_line\n42| last_line\n")),
            "first line {first:?} must stay numbered: {md}"
        );
    }
    // A truncated real summary (signature or bracket cut short, no body
    // left) is still a header, never a numbered source line.
    for content in ["[L10..L200] pub fn huge(x: u32) -> u", "[L10..L200"] {
        let report = ReadEvidenceReport {
            snippets: vec![snippet(10, 200, content.into())],
            total_bytes: 0,
            truncated: true,
        };
        let md = format_read_evidence_markdown(&report, 0);
        assert!(md.contains(content), "truncated header shown: {md}");
        assert!(
            !md.contains("10| [L10"),
            "truncated header not numbered: {md}"
        );
    }
    Ok(())
}

#[test]
fn field_anchor_promotes_production_readers() -> R {
    let r = Repo::new(&[
        (
            "src/lib.rs",
            "pub struct RetryConfig {\n pub retry_budget: u32,\n pub other_flag: bool\n}",
        ),
        (
            "src/apply.rs",
            "pub fn effective_value(c: &crate::RetryConfig) -> u32 {\n c.retry_budget\n}\npub fn unrelated_helper(x: u32) -> u32 { x + 1 }",
        ),
        (
            "src/reset.rs",
            "pub fn zero_it(c: &mut crate::RetryConfig) {\n c.retry_budget = 0;\n}",
        ),
        (
            "tests/check.rs",
            "fn reads_budget_in_test(c: &crate::RetryConfig) -> u32 { c.retry_budget }",
        ),
    ])?;
    // Symbols-only request: the readers/writers below are not seeds, so they
    // can only reach inline bodies through the field anchor's incoming edges.
    let req = ContextRequestV3 {
        symbols: vec!["RetryConfig::retry_budget".into()],
        inline_snippets: true,
        budget_bytes: 12_000,
        ..Default::default()
    };
    let store = context_pack_v3(ContextView::Store(&r.0), &req)?;
    let resident = context_pack_v3(ContextView::Resident(&r.1), &req)?;
    assert_eq!(store, resident);
    let bodies: Vec<String> = store
        .inline_snippets
        .iter()
        .filter_map(|s| s.content.clone())
        .collect();
    let joined = bodies.join("\n---\n");
    // Production cross-file reader/writer promoted into inline bodies.
    assert!(joined.contains("effective_value"), "{joined}");
    assert!(joined.contains("zero_it"), "{joined}");
    assert!(
        store
            .inline_snippets
            .iter()
            .any(|s| s.rel_path == "src/apply.rs"
                && s.content
                    .as_deref()
                    .is_some_and(|c| c.contains("effective_value"))),
        "{joined}"
    );
    // Test readers and unrelated functions never steal a slot.
    assert!(!joined.contains("reads_budget_in_test"), "{joined}");
    assert!(!joined.contains("unrelated_helper"), "{joined}");
    // Deduped, at most two inline bodies per file, inside the total budget.
    let mut seen = HashSet::new();
    let mut per_file: HashMap<&str, usize> = HashMap::new();
    for s in &store.inline_snippets {
        assert!(
            seen.insert((&s.rel_path, s.line_start)),
            "duplicate inline ref"
        );
        *per_file.entry(&s.rel_path).or_default() += 1;
    }
    assert!(per_file.values().all(|&n| n <= 2), "{per_file:?}");
    assert!(store.estimated_bytes <= 12_000, "{}", store.estimated_bytes);
    // JSON inline content carries no line prefixes; markdown does.
    let json = serde_json::to_string(&store)?;
    assert!(!json.contains("| pub fn effective_value"), "{json}");
    let md = format_context_pack_v3(&store, 12_000);
    assert!(md.len() <= 12_000);
    let apply = store
        .inline_snippets
        .iter()
        .find(|s| {
            s.content
                .as_deref()
                .is_some_and(|c| c.contains("effective_value"))
        })
        .ok_or("apply snippet")?;
    assert!(
        md.contains(&format!("{}| pub fn effective_value", apply.line_start)),
        "{md}"
    );
    Ok(())
}

#[test]
fn field_anchor_readers_outrank_distractor_seeds_within_slots() -> R {
    let r = Repo::new(&[
        (
            "src/lib.rs",
            "pub struct RetryConfig {\n pub retry_budget: u32,\n pub other_flag: bool\n}",
        ),
        (
            "src/apply.rs",
            "pub fn effective_value(c: &crate::RetryConfig) -> u32 {\n c.retry_budget\n}",
        ),
        (
            "src/seeded.rs",
            "pub fn seeded_reader(c: &crate::RetryConfig) -> u32 { c.retry_budget }",
        ),
        (
            "src/d1.rs",
            "pub fn distractor_one(x: u32) -> u32 { x + 1 }",
        ),
        (
            "src/d2.rs",
            "pub fn distractor_two(x: u32) -> u32 { x + 2 }",
        ),
        (
            "src/d3.rs",
            "pub fn distractor_three(x: u32) -> u32 { x + 3 }",
        ),
        (
            "tests/check.rs",
            "fn reads_budget_in_test(c: &crate::RetryConfig) -> u32 { c.retry_budget }",
        ),
    ])?;
    // The field anchor is the first seed; three unrelated function seeds and
    // one reader that is itself a seed follow it. Slots (limit 3, symbols
    // mode) can only take three bodies, so promotion must displace unrelated
    // seeds inside that limit instead of appending past it, and the seeded
    // reader must be promotable even though slots left it out.
    let req = ContextRequestV3 {
        symbols: vec![
            "RetryConfig::retry_budget".into(),
            "distractor_one".into(),
            "distractor_two".into(),
            "distractor_three".into(),
            "seeded_reader".into(),
        ],
        inline_snippets: true,
        budget_bytes: 4_000,
        ..Default::default()
    };
    let store = context_pack_v3(ContextView::Store(&r.0), &req)?;
    let resident = context_pack_v3(ContextView::Resident(&r.1), &req)?;
    assert_eq!(store, resident);
    let bodies: Vec<String> = store
        .inline_snippets
        .iter()
        .filter_map(|s| s.content.clone())
        .collect();
    let joined = bodies.join("\n---\n");
    let at = |needle: &str| joined.find(needle);
    // Both production field readers are inline, ahead of any distractor
    // seed that survived, and the total never exceeds the slots limit.
    assert!(joined.contains("effective_value"), "{joined}");
    assert!(
        joined.contains("seeded_reader"),
        "unselected seed reader promoted: {joined}"
    );
    // The top slotted seed may survive as the one preserved core anchor,
    // but the remaining unrelated distractor seeds are displaced behind
    // the promoted readers (here: gone entirely within the slots limit).
    for d in ["distractor_two", "distractor_three"] {
        assert!(!joined.contains(d), "{d} displaced by readers: {joined}");
        if let Some(pos) = at(d) {
            assert!(
                pos > at("effective_value").ok_or("effective pos")?,
                "reader before {d}: {joined}"
            );
            assert!(
                pos > at("seeded_reader").ok_or("seeded pos")?,
                "reader before {d}: {joined}"
            );
        }
    }
    assert!(
        store.inline_snippets.len() <= 3,
        "slots limit holds: {} snippets: {joined}",
        store.inline_snippets.len()
    );
    // Not every core anchor is sacrificed for the promoted readers.
    assert!(
        joined.contains("pub struct RetryConfig") || joined.contains("distractor_one"),
        "at least one core anchor body survives: {joined}"
    );
    // Promotion never admits test functions; cross-file bodies stay capped.
    assert!(!joined.contains("reads_budget_in_test"), "{joined}");
    let mut per_file: HashMap<&str, usize> = HashMap::new();
    for s in &store.inline_snippets {
        *per_file.entry(&s.rel_path).or_default() += 1;
    }
    assert!(per_file.values().all(|&n| n <= 2), "{per_file:?}");
    assert!(store.estimated_bytes <= 4_000, "{}", store.estimated_bytes);
    Ok(())
}
