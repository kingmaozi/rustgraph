//! Compact tool responses rendered directly from graph DTOs.
use t3_rustgraph::{
    CoChangeHit, EdgeHit, ImpactReport, ObligationTestPlan, ProjectSkeleton, SymbolHit,
    context::{BlastReport, TestPlan},
};

fn rows<T>(items: &[T], empty: &str, row: impl Fn(&T) -> String) -> String {
    if items.is_empty() {
        return empty.into();
    }
    items
        .iter()
        .map(|item| format!("- {}", row(item)))
        .collect::<Vec<_>>()
        .join("\n")
}

fn section(lines: &mut Vec<String>, title: &str, body: String) {
    if !body.is_empty() {
        lines.push(format!("## {title}"));
        lines.push(body);
    }
}

pub fn skeleton(s: &ProjectSkeleton) -> String {
    let mut lines = vec![format!(
        "# Skeleton · {}f · {}s · {}e · {} cycles",
        s.total_files, s.total_symbols, s.total_edges, s.cycle_count
    )];
    section(
        &mut lines,
        "Modules",
        rows(&s.top_modules, "", |m| {
            format!(
                "{} ({}f, {}s, in:{}, out:{})",
                m.module, m.file_count, m.symbol_count, m.incoming_deps, m.outgoing_deps
            )
        }),
    );
    section(&mut lines, "Hubs", rows(&s.hub_symbols, "", String::clone));
    lines.join("\n")
}

fn signature(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(120)
        .collect()
}
fn symbol(s: &SymbolHit) -> String {
    let mut line = format!(
        "{}:{}-{} {} {}",
        s.rel_path, s.line_start, s.line_end, s.kind, s.qualified_name
    );
    if s.is_exported {
        line.push_str(" [pub]");
    }
    if s.caller_count != 0 || s.callee_count != 0 {
        line.push_str(&format!(" (↑{} ↓{})", s.caller_count, s.callee_count));
    }
    if let Some(score) = s.score {
        line.push_str(&format!(" score:{score:.2}"));
    }
    let sig = signature(&s.signature);
    if !sig.is_empty() {
        line.push_str(" — ");
        line.push_str(&sig);
    }
    line
}
pub fn search(items: &[SymbolHit]) -> String {
    rows(items, "No symbols found.", symbol)
}

fn edge(e: &EdgeHit) -> String {
    format!(
        "d{} {} -> {} @ {}:{} [{}]",
        e.depth, e.src_name, e.dst_name, e.src_rel_path, e.line, e.edge_kind
    )
}
pub fn callers(items: &[EdgeHit]) -> String {
    rows(items, "No callers found.", edge)
}
pub fn callees(items: &[EdgeHit]) -> String {
    rows(items, "No callees found.", |e| {
        let mut line = edge(e);
        if let Some(path) = &e.dst_rel_path
            && path != &e.src_rel_path
        {
            line.push_str(" -> ");
            line.push_str(path);
        }
        line
    })
}
fn counted(label: &str, len: usize, total: Option<usize>) -> String {
    match total {
        Some(n) if n > len => format!("{label} ({len}/{n})"),
        _ => format!("{label} ({len})"),
    }
}
fn affected(
    lines: &mut Vec<String>,
    matched: &[SymbolHit],
    files: &[String],
    modules: &[String],
    symbols: &[EdgeHit],
    total_files: Option<usize>,
    total_symbols: Option<usize>,
) {
    section(
        lines,
        &counted("Matched", matched.len(), None),
        rows(matched, "", symbol),
    );
    section(
        lines,
        &counted("Affected Files", files.len(), total_files),
        rows(files, "", String::clone),
    );
    section(lines, "Affected Modules", modules.join(", "));
    section(
        lines,
        &counted("Affected Symbols", symbols.len(), total_symbols),
        rows(symbols, "", edge),
    );
}
pub fn impact(r: &ImpactReport) -> String {
    let mut lines = vec![format!(
        "# Impact · {} · risk:{} · depth:{}",
        r.target, r.risk_level, r.max_depth
    )];
    affected(
        &mut lines,
        &r.matched_symbols,
        &r.affected_files,
        &r.affected_modules,
        &r.affected_symbols,
        None,
        None,
    );
    lines.join("\n")
}
fn target(path: &str, name: Option<&str>) -> String {
    name.map_or_else(|| path.to_owned(), |s| format!("{path}::{s}"))
}
fn plan(p: &TestPlan) -> String {
    match p {
        TestPlan::Targeted { tests } => rows(tests, "", |t| {
            format!(
                "{} ({})",
                target(&t.rel_path, t.qualified_name.as_deref()),
                t.reason
            )
        }),
        TestPlan::Module { modules, reason } => {
            format!("Modules: {} ({reason})", modules.join(", "))
        }
        TestPlan::FullRegression { reason } => format!("Full regression: {reason}"),
    }
}
pub fn blast(r: &BlastReport) -> String {
    let mut lines = vec![format!(
        "# Blast · risk:{} · targets: {}",
        r.risk_level,
        r.targets.join(", ")
    )];
    affected(
        &mut lines,
        &r.matched_symbols,
        &r.affected_files,
        &r.affected_modules,
        &r.affected_symbols,
        r.total_affected_files,
        r.total_affected_symbols,
    );
    section(
        &mut lines,
        "Siblings",
        rows(&r.siblings, "", |s| {
            format!(
                "{} {} ({:.2}: {})",
                s.rel_path,
                s.qualified_name,
                s.score,
                s.reasons.join(", ")
            )
        }),
    );
    section(&mut lines, "Tests", plan(&r.test_plan));
    section(&mut lines, "Unknowns", rows(&r.unknowns, "", String::clone));
    lines.join("\n")
}
pub fn peers(items: &[CoChangeHit]) -> String {
    rows(items, "No co-change peers found.", |p| {
        format!(
            "{} <-> {} ({}c, w={:.2})",
            p.rel_path, p.peer_path, p.co_commits, p.weight
        )
    })
}
pub fn tests(p: &ObligationTestPlan) -> String {
    let mut lines = vec![format!("# Test Plan · mode:{}", p.mode)];
    if let Some(reason) = &p.escalation_reason
        && !reason.is_empty()
    {
        lines.push(format!("Escalation: {reason}"));
    }
    if !p.modules.is_empty() {
        lines.push(format!("Modules: {}", p.modules.join(", ")));
    }
    section(
        &mut lines,
        &counted("Selected Tests", p.selected_tests.len(), None),
        rows(&p.selected_tests, "", |t| {
            format!(
                "{} ({}ms, {})",
                target(&t.rel_path, t.test_symbol.as_deref()),
                t.estimated_ms,
                t.evidence_reason
            )
        }),
    );
    section(
        &mut lines,
        "Covered Obligations",
        p.covered_obligation_ids.join(", "),
    );
    section(
        &mut lines,
        "Uncovered Obligations",
        p.uncovered_obligation_ids.join(", "),
    );
    lines.join("\n")
}

pub fn evidence(r: &t3_rustgraph::ReadEvidenceReport) -> String {
    if r.snippets.is_empty() {
        return "No evidence snippets.".into();
    }
    let mut lines = Vec::with_capacity(r.snippets.len());
    for s in &r.snippets {
        let mut block = format!(
            "### {}:L{}-L{} [{}]",
            s.rel_path, s.line_start, s.line_end, s.status
        );
        if s.status == "ok"
            && let Some(content) = &s.content
        {
            let longest = content
                .split(|c| c != '`')
                .map(str::len)
                .max()
                .unwrap_or_default();
            let fence = "`".repeat((longest + 1).max(3));
            block.push_str(&format!("\n{fence}\n{content}\n{fence}"));
        }
        lines.push(block);
    }
    if r.truncated {
        lines.push("[truncated]".into());
    }
    lines.join("\n")
}

#[cfg(test)]
mod checks {
    use super::*;
    #[test]
    fn compact_rows_and_empty_sections() {
        assert_eq!(
            signature(&format!(" fn  \n {}", "例".repeat(140))),
            format!("fn {}", "例".repeat(117))
        );
        assert_eq!(
            skeleton(&ProjectSkeleton::default()),
            "# Skeleton · 0f · 0s · 0e · 0 cycles"
        );
        assert_eq!(search(&[]), "No symbols found.");
        assert_eq!(callers(&[]), "No callers found.");
        assert_eq!(callees(&[]), "No callees found.");
        assert_eq!(
            counted("Affected Files", 2, Some(8)),
            "Affected Files (2/8)"
        );
        assert_eq!(
            peers(&[CoChangeHit {
                rel_path: "a".into(),
                peer_path: "b".into(),
                co_commits: 3,
                weight: 0.5
            }]),
            "- a <-> b (3c, w=0.50)"
        );
    }
}
