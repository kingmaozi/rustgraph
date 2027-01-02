//! Compact tool responses rendered directly from graph DTOs.
use crate::{
    BloatReport, CoChangeHit, EdgeHit, ImpactReport, ModuleCycle, ObligationTestPlan,
    ProjectSkeleton, RustGraphStatus, SymbolHit,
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

pub fn format_skeleton_markdown(s: &ProjectSkeleton, max_bytes: usize) -> String {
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
    bounded(lines.join("\n"), max_bytes)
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
        "{}:L{}-L{} {} {}",
        s.rel_path, s.line_start, s.line_end, s.kind, s.qualified_name
    );
    if s.line_start == s.line_end {
        line = format!("{}:{}-{} {line}", s.rel_path, s.line_start, s.line_end);
    }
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
pub(crate) fn preview(line: &str) -> String {
    let mut out = String::new();
    for word in line.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        let room = 100 - out.len();
        out.push_str(&word[..word.floor_char_boundary(room.min(word.len()))]);
        if word.len() >= room {
            break;
        }
    }
    out
}

pub fn format_matches_markdown(items: &[crate::context::SearchMatch], max_bytes: usize) -> String {
    match_index(items, max_bytes, false, &[])
}

pub fn format_matches_markdown_with_windows(
    items: &[crate::context::SearchMatch],
    max_bytes: usize,
    windows: &[Option<String>],
) -> String {
    match_index(items, max_bytes, false, windows)
}

pub fn format_body_index_markdown(
    items: &[crate::context::SearchMatch],
    max_bytes: usize,
) -> String {
    match_index(items, max_bytes, true, &[])
}

pub fn format_body_index_markdown_with_windows(
    items: &[crate::context::SearchMatch],
    max_bytes: usize,
    windows: &[Option<String>],
) -> String {
    match_index(items, max_bytes, true, windows)
}

pub fn truncate_markdown(text: String, max_bytes: usize) -> String {
    bounded(text, max_bytes)
}

fn match_index(
    items: &[crate::context::SearchMatch],
    max_bytes: usize,
    bodies: bool,
    windows: &[Option<String>],
) -> String {
    if items.is_empty() {
        return bounded("No symbols found.".into(), max_bytes);
    }
    let rendered = items
        .iter()
        .enumerate()
        .map(|(idx, m)| {
            let s = &m.symbol;
            let mut row = String::new();
            if s.line_start == s.line_end && m.match_line.is_none() {
                row.push_str(&format!("{}:{}-{} ", s.rel_path, s.line_start, s.line_end));
            }
            row.push_str(&format!("{}:L{}-L{}", s.rel_path, s.line_start, s.line_end));
            let use_signature = m.preview.is_empty()
                || (bodies && crate::query::priority::is_test_symbol(s) && !s.signature.is_empty());
            let code = if use_signature {
                preview(&s.signature)
            } else {
                m.preview.clone()
            };
            if s.kind != "line" && !code.contains(&s.name) {
                row.push_str(&format!(" {}", s.qualified_name));
            }
            if let Some(line) = m.match_line {
                if line != s.line_start || (bodies && !m.match_lines.is_empty()) {
                    row.push_str(&format!(" · match {}:L{line}", s.rel_path));
                }
                if bodies {
                    for other in m.match_lines.iter().skip(1) {
                        row.push_str(&format!(",L{other}"));
                    }
                }
            }
            row.push_str(" — ");
            // Target 2.5 KB at the default limit, retaining the location
            // and at least a short preview even for unusually long paths.
            let room = (2500 / items.len()).saturating_sub(row.len() + 3).max(32);
            row.push_str(&code[..code.floor_char_boundary(room.min(code.len()))]);
            let mut entry = format!("- {row}");
            if let Some(Some(w)) = windows.get(idx)
                && !w.is_empty()
            {
                entry.push('\n');
                entry.push_str(w);
            }
            entry
        })
        .collect::<Vec<_>>()
        .join("\n");
    bounded(rendered, max_bytes)
}
pub fn format_search_markdown(items: &[SymbolHit], max_bytes: usize) -> String {
    bounded(rows(items, "No symbols found.", symbol), max_bytes)
}

fn edge_rows(items: &[EdgeHit], empty: &str, outgoing: bool) -> String {
    let mut indices = std::collections::HashMap::new();
    let mut groups: Vec<(&EdgeHit, std::collections::BTreeSet<u32>)> = Vec::new();
    for e in items {
        let key = (
            e.depth,
            &e.src_name,
            &e.dst_name,
            &e.src_rel_path,
            &e.edge_kind,
            &e.dst_rel_path,
        );
        let i = *indices.entry(key).or_insert_with(|| {
            groups.push((e, Default::default()));
            groups.len() - 1
        });
        groups[i].1.insert(e.line);
    }
    rows(&groups, empty, |(e, lines)| {
        let sites = lines
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let mut row = format!(
            "d{} {} -> {} @ {}:{} [{}]",
            e.depth, e.src_name, e.dst_name, e.src_rel_path, sites, e.edge_kind
        );
        if outgoing
            && let Some(path) = &e.dst_rel_path
            && path != &e.src_rel_path
        {
            row.push_str(" -> ");
            row.push_str(path);
        }
        row
    })
}
pub fn format_callers_markdown(items: &[EdgeHit], max_bytes: usize) -> String {
    bounded(edge_rows(items, "No callers found.", false), max_bytes)
}
pub fn format_callees_markdown(items: &[EdgeHit], max_bytes: usize) -> String {
    bounded(edge_rows(items, "No callees found.", true), max_bytes)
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
        edge_rows(symbols, "", false),
    );
}
pub fn format_impact_markdown(r: &ImpactReport, max_bytes: usize) -> String {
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
    bounded(lines.join("\n"), max_bytes)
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
pub fn format_blast_markdown(r: &BlastReport, max_bytes: usize) -> String {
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
    bounded(lines.join("\n"), max_bytes)
}
pub fn format_cochange_peers_markdown(items: &[CoChangeHit], max_bytes: usize) -> String {
    bounded(
        rows(items, "No co-change peers found.", |p| {
            format!(
                "{} <-> {} ({}c, w={:.2})",
                p.rel_path, p.peer_path, p.co_commits, p.weight
            )
        }),
        max_bytes,
    )
}
pub fn format_obligations_markdown(p: &ObligationTestPlan, max_bytes: usize) -> String {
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
    bounded(lines.join("\n"), max_bytes)
}

pub(crate) fn split_reason_header(content: &str) -> (Option<&str>, Option<&str>) {
    let (first, rest) = match content.split_once('\n') {
        Some((head, tail)) => (head, Some(tail)),
        None => (content, None),
    };
    if is_reason_header(first, rest.is_none()) {
        (Some(first), rest)
    } else {
        (None, Some(content))
    }
}

/// Only a real `[L<digits>..L<digits>]` summary counts as a header; real
/// source lines such as `[List]` or `[LIMIT 10]` stay body lines so their
/// numbers never shift. A summary truncated mid-bracket leaves no body
/// after it (`whole`), while a complete bracket may precede body lines.
fn is_reason_header(first: &str, whole: bool) -> bool {
    let bytes = first.as_bytes();
    if !bytes.starts_with(b"[L") {
        return false;
    }
    let mut pos = 2;
    while pos < bytes.len() && bytes[pos].is_ascii_digit() {
        pos += 1;
    }
    if pos == 2 {
        return false;
    }
    let rest = &bytes[pos..];
    if whole && rest == b".." {
        return true;
    }
    let Some(after) = rest.strip_prefix(b"..L") else {
        return false;
    };
    let mut end = 0;
    while end < after.len() && after[end].is_ascii_digit() {
        end += 1;
    }
    if end == after.len() {
        return whole;
    }
    end > 0
        && after[end] == b']'
        && (end + 1 == after.len() || after[end + 1].is_ascii_whitespace())
}

pub(crate) fn number_lines(body: &str, line_start: u32) -> String {
    let start = line_start.max(1);
    let mut out = String::with_capacity(body.len() + body.matches('\n').count() * 6 + 6);
    for (idx, line) in body.split('\n').enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let line_no = start.saturating_add(u32::try_from(idx).unwrap_or(u32::MAX));
        let _ = std::fmt::Write::write_fmt(&mut out, format_args!("{line_no}|"));
        if !line.is_empty() {
            out.push(' ');
            out.push_str(line);
        }
    }
    out
}

pub fn format_read_evidence_markdown(r: &crate::ReadEvidenceReport, max_bytes: usize) -> String {
    if r.snippets.is_empty() {
        return bounded("No evidence snippets.".into(), max_bytes);
    }
    let mut lines = Vec::with_capacity(r.snippets.len());
    for s in &r.snippets {
        let mut block = format!(
            "### {}:L{}-L{} [{}]",
            s.rel_path, s.line_start, s.line_end, s.status
        );
        if matches!(s.status.as_str(), "ok" | "truncated")
            && let Some(content) = &s.content
        {
            let (reason, body) = split_reason_header(content);
            if let Some(header) = reason {
                block.push('\n');
                block.push_str(header);
            }
            if let Some(body) = body {
                let numbered = number_lines(body, s.line_start);
                let longest = numbered
                    .split(|c| c != '`')
                    .map(str::len)
                    .max()
                    .unwrap_or_default();
                let fence = "`".repeat((longest + 1).max(3));
                block.push_str(&format!("\n{fence}\n{numbered}\n{fence}"));
            }
        }
        lines.push(block);
    }
    if r.truncated {
        lines.push("[truncated]".into());
    }
    bounded(lines.join("\n"), max_bytes)
}

pub const DEFAULT_TOOL_MARKDOWN_BUDGET_BYTES: usize = 12_288;
pub const PREVIEW_ONLY_HINT: &str = "_Preview-only (enclosing guards/branches omitted): verify with read-evidence or --context N before claiming a bug or absence._";

/// Cross-language heuristic for control-flow guard, filter, or early-return lines.
pub fn is_guard_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty()
        || trimmed.starts_with("//")
        || trimmed.starts_with('#')
        || trimmed.starts_with("/*")
        || trimmed.starts_with('*')
    {
        return false;
    }
    if trimmed.contains('?') {
        return true;
    }
    const TOKENS: &[&str] = &[
        "if", "match", "switch", "return", "None", "Err", "continue", "break", "filter", "guard",
    ];
    trimmed
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .any(|tok| TOKENS.contains(&tok))
}

pub fn format_status_markdown(s: &RustGraphStatus) -> String {
    let languages = s
        .languages
        .iter()
        .map(|(k, v)| format!("{k}:{v}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "# Status · ok:{} available:{} stale:{} schemaVersion:{}\n- files:{} symbols:{} edges:{} modules:{} cycles:{}\n- canonicalSlug:{} worktreeId:{} indexedHead:{}\n- dbPath:{}\n- languages:{}",
        s.ok,
        s.available,
        s.stale,
        s.schema_version,
        s.file_count,
        s.symbol_count,
        s.edge_count,
        s.module_count,
        s.cycle_count,
        s.canonical_slug,
        s.worktree_id,
        s.indexed_head,
        s.db_path,
        languages
    )
}
pub fn format_cycles_markdown(cycles: &[ModuleCycle], max_bytes: usize) -> String {
    bounded(
        rows(cycles, "No module cycles found.", |c| {
            format!("{} modules: {}", c.size, c.modules.join(", "))
        }),
        max_bytes,
    )
}
pub fn format_bloat_markdown(r: &BloatReport, max_bytes: usize) -> String {
    let mut lines = vec!["# Bloat".into()];
    section(
        &mut lines,
        "Oversized Files",
        rows(&r.oversized_files, "", |f| {
            format!(
                "{} ({} lines, {} bytes)",
                f.rel_path, f.line_count, f.size_bytes
            )
        }),
    );
    for (title, items) in [
        ("Oversized Functions", &r.oversized_functions),
        ("High Parameter Count", &r.high_param_functions),
    ] {
        section(
            &mut lines,
            title,
            rows(items, "", |f| {
                format!(
                    "{}:{} {} ({} lines, {} params)",
                    f.rel_path, f.line_start, f.qualified_name, f.line_span, f.param_count
                )
            }),
        );
    }
    section(
        &mut lines,
        "Duplicate Wheels",
        rows(&r.duplicate_wheels, "", |g| {
            format!("{} lines: {}", g.line_span, g.locations.join(", "))
        }),
    );
    if !r.module_cycles.is_empty() {
        section(
            &mut lines,
            "Module Cycles",
            format_cycles_markdown(&r.module_cycles, 0),
        );
    }
    bounded(lines.join("\n"), max_bytes)
}

// Keep the last whole-line prefix whose closing fence and omission notice fit.
fn bounded(mut text: String, limit: usize) -> String {
    if limit == 0 || text.len() <= limit {
        return text;
    }
    let total = text.split('\n').count();
    let mut best = None;
    let mut fence = "";
    let mut end = 0;
    for (i, line) in text.split('\n').enumerate() {
        end += line.len();
        if end > limit {
            break;
        }
        if line.len() >= 3 && line.bytes().all(|b| b == b'`') {
            if fence.is_empty() {
                fence = line;
            } else if line == fence {
                fence = "";
            }
        }
        let suffix = format!(
            "{}{}\n... (+{} more omitted)",
            if fence.is_empty() { "" } else { "\n" },
            fence,
            total - i - 1
        );
        if end + suffix.len() <= limit {
            best = Some((end, suffix));
        }
        end += 1;
    }
    if let Some((n, suffix)) = best {
        text.truncate(n);
        text.push_str(&suffix);
    } else {
        let suffix = format!("\n... (+{total} more omitted)");
        let room = if limit >= suffix.len() {
            limit - suffix.len()
        } else {
            limit
        };
        let first = text.find('\n').unwrap_or(text.len());
        text.truncate(text.floor_char_boundary(room.min(first)));
        if limit >= suffix.len() {
            text.push_str(&suffix);
        }
    }
    text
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
            format_skeleton_markdown(&ProjectSkeleton::default(), 0),
            "# Skeleton · 0f · 0s · 0e · 0 cycles"
        );
        assert_eq!(format_search_markdown(&[], 0), "No symbols found.");
        assert_eq!(format_callers_markdown(&[], 0), "No callers found.");
        assert_eq!(format_callees_markdown(&[], 0), "No callees found.");
        assert_eq!(
            counted("Affected Files", 2, Some(8)),
            "Affected Files (2/8)"
        );
        assert_eq!(
            format_cochange_peers_markdown(
                &[CoChangeHit {
                    rel_path: "a".into(),
                    peer_path: "b".into(),
                    co_commits: 3,
                    weight: 0.5
                }],
                0
            ),
            "- a <-> b (3c, w=0.50)"
        );
    }
}
