use super::*;
use std::cmp::Reverse;

pub(super) fn metadata_budget(total: usize, enabled: bool, percent: usize) -> usize {
    if enabled && total >= 3000 {
        total
            - (total / 100 * percent + total % 100 * percent / 100)
                .max(1200)
                .min(total - 1400)
    } else {
        total
    }
}

pub(super) const MAX_SNIPPETS: usize = 3;

fn covering(items: &[SymbolHit], line: u32) -> Option<&SymbolHit> {
    items
        .iter()
        .filter(|s| s.line_start <= line && line <= s.line_end)
        .min_by_key(|s| {
            (
                s.line_end - s.line_start,
                Reverse(s.line_start),
                &s.qualified_name,
            )
        })
}

/// Only expand implicit point references. Explicit ranges and stamped reads
/// retain their original boundaries and cache identity.
pub fn expand_points(
    view: ContextView<'_>,
    refs: &mut [EvidenceRef],
    points: &[usize],
) -> T3Result<()> {
    with_adapter(view, |a| {
        let mut files = HashMap::new();
        for &i in points {
            let Some(r) = refs.get_mut(i) else { continue };
            if !r.file_sha.is_empty() || !r.stamp.is_empty() || r.line_start != r.line_end {
                continue;
            }
            let Ok(path) = checked_rel_path(&r.rel_path) else {
                continue;
            };
            if !files.contains_key(&path) {
                files.insert(path.clone(), a.symbols_in_file(&path)?);
            }
            let line = r.line_start;
            if let Some(s) = covering(&files[&path], line) {
                (r.line_start, r.line_end) = if s.line_end - s.line_start < 100 {
                    (s.line_start, s.line_end)
                } else {
                    (line.saturating_sub(30).max(1), line.saturating_add(30))
                };
            }
        }
        Ok(())
    })
}

pub(super) fn body(
    a: &dyn ContextAdapter,
    s: &SymbolHit,
    hit: u32,
    cap: u32,
) -> T3Result<Option<EvidenceRef>> {
    let Some(sha) = a.file_sha(&s.rel_path)? else {
        return Ok(None);
    };
    let (start, end) = (s.line_start, s.line_end);
    let mut r = EvidenceRef::from_line_range(&s.rel_path, start, end);
    if s.kind == "line" {
        r.line_start = hit.saturating_sub(5).max(1);
        r.line_end = hit.saturating_add(5);
    } else if end.saturating_sub(start) >= cap {
        let focus = hit.clamp(start, end);
        r.line_start = focus.saturating_sub(7).max(start);
        r.line_end = focus.saturating_add(14).min(end);
        r.reason = format!("[L{start}..L{end}] {}", s.signature);
    }
    r.stamp = format!("{sha}:{}-{}", r.line_start, r.line_end);
    r.file_sha = sha;
    Ok(Some(r))
}

pub(super) fn slots<'a>(
    mut candidates: Vec<(&'a SymbolHit, Option<u32>)>,
    query: &str,
    explicit: bool,
    limit: usize,
) -> Vec<(&'a SymbolHit, Option<u32>)> {
    if !explicit
        && candidates
            .iter()
            .any(|(s, _)| !review_brief::is_test_symbol(s))
    {
        candidates.retain(|(s, _)| !review_brief::is_test_symbol(s));
    }
    candidates.sort_by_key(|(s, line)| {
        (
            !recall::definition(s, query.trim()),
            line.is_none(),
            !matches!(s.kind.as_str(), "function" | "method"),
        )
    });
    let mut counts = HashMap::new();
    let mut ranked = Vec::new();
    for (s, line) in candidates {
        let count = counts.entry(&s.rel_path).or_insert(0);
        ranked.push((*count, (s, line)));
        *count += 1;
    }
    ranked.sort_by_key(|r| r.0);
    ranked
        .into_iter()
        .filter(|r| counts.len() < 2 || r.0 < 2)
        .take(limit)
        .map(|r| r.1)
        .collect()
}

pub fn match_bodies(
    view: ContextView<'_>,
    hits: &[SearchMatch],
    query: &str,
) -> T3Result<Vec<EvidenceSnippet>> {
    search_refs(
        view,
        hits.iter().map(|m| (&m.symbol, m.match_line)).collect(),
        query,
    )
}

pub fn search_bodies(view: ContextView<'_>, hits: &[SymbolHit]) -> T3Result<Vec<EvidenceSnippet>> {
    search_refs(view, hits.iter().map(|s| (s, None)).collect(), "")
}

fn search_refs(
    view: ContextView<'_>,
    mut hits: Vec<(&SymbolHit, Option<u32>)>,
    query: &str,
) -> T3Result<Vec<EvidenceSnippet>> {
    let tests = crate::query::priority::wants_tests(query);
    if !tests && hits.iter().any(|(s, _)| !review_brief::is_test_symbol(s)) {
        hits.retain(|(s, _)| !review_brief::is_test_symbol(s));
    }
    // Exact definitions outrank literal/comment scans across score scales
    // (indexed definitions score <= 149, scans score 150); scores only
    // order hits within the same definition layer, ties stay stable.
    let q = query.trim();
    hits.sort_by(|(a, _), (b, _)| {
        recall::definition(b, q)
            .cmp(&recall::definition(a, q))
            .then_with(|| {
                b.score
                    .unwrap_or_default()
                    .total_cmp(&a.score.unwrap_or_default())
            })
    });
    let mut seen = HashSet::new();
    with_adapter(view, |a| {
        let mut refs = Vec::new();
        for (s, line) in hits {
            if seen.insert((&s.rel_path, &s.name, s.line_start))
                && let Some(r) = body(a, s, line.unwrap_or(s.line_start), 70)?
            {
                refs.push(r);
                if refs.len() == 2 {
                    break;
                }
            }
        }
        read_shared(view, &refs, 6144)
    })
}

pub(super) fn review_refs(
    a: &dyn ContextAdapter,
    files: &BTreeMap<String, Vec<SymbolHit>>,
    modified: &HashSet<&str>,
    changes: &[ChangedRange],
) -> T3Result<Vec<(EvidenceRef, u32)>> {
    let mut candidates = Vec::new();
    for (path, symbols) in files {
        let mut changed = symbols
            .iter()
            .filter(|s| modified.contains(s.id.as_str()) && !review_brief::is_test_symbol(s))
            .collect::<Vec<_>>();
        changed.sort_by_key(|s| !matches!(s.kind.as_str(), "function" | "method"));
        for (slot, s) in changed.into_iter().take(2).enumerate() {
            let line = changes
                .iter()
                .filter(|c| {
                    c.rel_path == *path
                        && c.new_line_start <= s.line_end
                        && c.new_line_end >= s.line_start
                })
                .map(|c| c.new_line_start.max(s.line_start))
                .min()
                .unwrap_or(s.line_start);
            candidates.push((
                !matches!(s.kind.as_str(), "function" | "method"),
                slot,
                s,
                line,
            ));
        }
    }
    candidates.sort_by_key(|&(other, slot, _, _)| (other, slot));
    let mut out = Vec::new();
    for (_, _, s, line) in candidates {
        if let Some(r) = body(a, s, line, 100)? {
            out.push((r, line));
        }
        if out.len() == 4 {
            break;
        }
    }
    Ok(out)
}

pub(super) fn read(
    view: ContextView<'_>,
    refs: &[EvidenceRef],
    left: usize,
) -> T3Result<Vec<EvidenceSnippet>> {
    read_inner(view, refs, left, false)
}

pub(super) fn read_shared(
    view: ContextView<'_>,
    refs: &[EvidenceRef],
    left: usize,
) -> T3Result<Vec<EvidenceSnippet>> {
    read_inner(view, refs, left, true)
}

fn read_inner(
    view: ContextView<'_>,
    refs: &[EvidenceRef],
    left: usize,
    share: bool,
) -> T3Result<Vec<EvidenceSnippet>> {
    let root = match view {
        ContextView::Store(g) => &g.project_root,
        ContextView::Resident(g) => &g.project_root,
    };
    let n = refs.len().min(left / 256);
    if n == 0 {
        return Ok(vec![]);
    }
    let mut left = left.saturating_sub(r#","inlineSnippets":[]"#.len() + 2);
    let ranges = &refs[..n];
    let report = read_evidence_fair(root, ranges, &BTreeMap::new(), left * n, left)?;
    let mut pending: Vec<_> = report.snippets.into_iter().enumerate().collect();
    if share {
        // Charge small bodies first and redistribute unused space to larger bodies.
        pending.sort_by_key(|(_, s)| s.content.as_ref().map_or(0, String::len));
    }
    let mut out = Vec::new();
    for (pos, (i, mut snippet)) in pending.into_iter().enumerate() {
        let Some(mut raw) = snippet.content.take() else {
            continue;
        };
        // A short source may end before the requested window.
        let end = snippet
            .line_start
            .saturating_add(u32::try_from(raw.split('\n').count() - 1).unwrap_or(u32::MAX));
        if end < snippet.line_end {
            snippet.line_end = end;
            snippet.stamp = format!("{}:{}-{end}", ranges[i].file_sha, snippet.line_start);
        }
        if ranges[i].reason.starts_with("[L") {
            let reason = &ranges[i].reason;
            if share {
                raw = format!("{}\n{raw}", crate::format::preview(reason));
            } else {
                raw = format!("{reason}\n{raw}");
            }
        }
        let quota = if share { left / (n - pos) } else { left };
        // Replace null with a quoted JSON string and charge one array separator.
        let overhead = json_len(&snippet)? - "null".len() + 1;
        let mut room = quota.saturating_sub(overhead);
        if room <= 2 {
            continue;
        }
        if json_len(&raw)? > room {
            if !share && !out.is_empty() {
                continue;
            }
            snippet.status = "truncated".into();
            room = quota.saturating_sub(json_len(&snippet)? - "null".len() + 1);
            if room <= 2 {
                continue;
            }
        }
        raw.truncate(raw.floor_char_boundary(room - 2));
        while json_len(&raw)? > room {
            raw.truncate(raw.floor_char_boundary(raw.len() * 3 / 4));
        }
        if raw.is_empty() {
            continue;
        }
        snippet.content = Some(raw);
        left -= json_len(&snippet)? + 1;
        out.push((i, snippet));
    }
    out.sort_by_key(|(i, _)| *i);
    Ok(out.into_iter().map(|(_, s)| s).collect())
}

pub(super) fn append<'a>(
    out: &mut String,
    max: usize,
    snippets: &[EvidenceSnippet],
    changes: Option<&BTreeMap<String, u32>>,
    mut refs: impl Iterator<Item = (&'a str, u32, u32)>,
) {
    let mut shown = Vec::new();
    let mut first = true;
    for s in snippets {
        let Some(content) = &s.content else { continue };
        let heading = if first {
            "\n## Evidence Snippets\n"
        } else {
            ""
        };
        let label = changes
            .and_then(|lines| lines.get(&s.id))
            .map(|line| format!(" · changed L{line}"))
            .unwrap_or_default();
        let prefix = format!(
            "{heading}\n### {}:L{}-L{}{label}\n```\n",
            s.rel_path, s.line_start, s.line_end
        );
        let suffix = "\n```\n";
        let left = max.saturating_sub(out.len());

        let framing = prefix.len() + suffix.len();
        let room = left.saturating_sub(framing);
        let cut = truncate_utf8(content, room);
        if cut.is_empty() {
            continue;
        }
        first = false;
        out.push_str(&prefix);
        out.push_str(cut);
        out.push_str(suffix);
        if cut.len() == content.len() && s.status == "ok" {
            shown.push(s);
        }
    }
    const NEXT: &str = "_Next: batch multiple refs in ONE read_evidence call (path:L10-L40 path2:L50-L90); do NOT re-fetch json._\n";
    if out.len() + NEXT.len() <= max
        && refs.any(|(p, l, end)| {
            !shown
                .iter()
                .any(|s| s.rel_path == p && s.line_start <= l && s.line_end >= end)
        })
    {
        out.push_str(NEXT);
    }
}
