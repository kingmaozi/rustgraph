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
        let (reason, body) = crate::format::split_reason_header(content);
        let Some(body) = body else { continue };
        let numbered = crate::format::number_lines(body, s.line_start);
        let longest = numbered
            .split(|c| c != '`')
            .map(str::len)
            .max()
            .unwrap_or_default();
        let fence = "`".repeat((longest + 1).max(3));
        let heading = if first {
            "\n## Evidence Snippets\n"
        } else {
            ""
        };
        let label = changes
            .and_then(|lines| lines.get(&s.id))
            .map(|line| format!(" · changed L{line}"))
            .unwrap_or_default();
        let reason_line = reason.map_or_else(String::new, |h| format!("{h}\n"));
        let prefix = format!(
            "{heading}\n### {}:L{}-L{}{label}\n{reason_line}{fence}\n",
            s.rel_path, s.line_start, s.line_end
        );
        let suffix = format!("\n{fence}\n");
        let left = max.saturating_sub(out.len());

        let framing = prefix.len() + suffix.len();
        let room = left.saturating_sub(framing);
        let cut = truncate_prefixed_lines(&numbered, room);
        if cut.is_empty() {
            continue;
        }
        first = false;
        out.push_str(&prefix);
        out.push_str(cut);
        out.push_str(&suffix);
        if cut.len() == numbered.len() && s.status == "ok" {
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

fn truncate_prefixed_lines(numbered: &str, room: usize) -> &str {
    if numbered.len() <= room {
        return numbered;
    }
    if room == 0 {
        return "";
    }
    if numbered.as_bytes().get(room) == Some(&b'\n') {
        return &numbered[..room];
    }
    let bound = numbered.floor_char_boundary(room);
    if let Some(nl) = numbered[..bound].rfind('\n') {
        return &numbered[..nl];
    }
    let Some(bar) = numbered.find('|') else {
        return "";
    };
    let prefix_end = if numbered.as_bytes().get(bar + 1) == Some(&b' ') {
        bar + 2
    } else {
        bar + 1
    };
    if room < prefix_end {
        return "";
    }
    truncate_utf8(numbered, room)
}

const MAX_WINDOW_SOURCE_BYTES: u64 = 512 * 1024;
const MAX_WINDOW_BODY_BYTES: usize = 599;

struct WindowLine<'a> {
    ln: u32,
    is_hit: bool,
    prefix: String,
    orig: &'a str,
    slice: &'a str,
    anchor: (usize, usize),
}

impl WindowLine<'_> {
    fn rendered_len(&self) -> usize {
        if self.slice.is_empty() {
            self.prefix.len()
        } else {
            self.prefix.len() + 1 + self.slice.len()
        }
    }

    fn render(&self) -> String {
        if self.slice.is_empty() {
            self.prefix.clone()
        } else {
            format!("{} {}", self.prefix, self.slice)
        }
    }

    fn shrink_to(&mut self, max_bytes: usize) {
        self.slice = if self.is_hit {
            centered_slice(self.orig, self.anchor.0, self.anchor.1, max_bytes)
        } else {
            &self.orig[..self
                .orig
                .floor_char_boundary(max_bytes.min(self.orig.len()))]
        };
    }

    fn can_shrink(&self, hit_min: usize) -> bool {
        !self.slice.is_empty() && (!self.is_hit || self.rendered_len() > hit_min)
    }

    fn shrink_key(&self, center: u32) -> (usize, bool, u32) {
        (self.rendered_len(), !self.is_hit, self.ln.abs_diff(center))
    }
}

fn find_anchor(code: &str, query: &str, symbol_name: &str) -> (usize, usize) {
    let q = query.trim();
    if !q.is_empty()
        && let Some(pos) = code.find(q)
    {
        return (pos, pos + q.len());
    }
    if !symbol_name.is_empty()
        && let Some(pos) = code.find(symbol_name)
    {
        return (pos, pos + symbol_name.len());
    }
    let mid = code.floor_char_boundary(code.len() / 2);
    (mid, mid)
}

fn centered_slice(code: &str, anchor_start: usize, anchor_end: usize, max_bytes: usize) -> &str {
    if code.len() <= max_bytes {
        return code;
    }
    if max_bytes == 0 {
        return "";
    }
    let anchor_len = anchor_end.saturating_sub(anchor_start);
    if max_bytes <= anchor_len {
        let end = code.floor_char_boundary((anchor_start + max_bytes).min(code.len()));
        return &code[anchor_start..end];
    }
    let extra = max_bytes - anchor_len;
    let ideal_left = if anchor_end + (extra - extra / 2) > code.len() {
        code.len().saturating_sub(max_bytes)
    } else {
        anchor_start.saturating_sub(extra / 2)
    };
    let left = code.ceil_char_boundary(ideal_left).min(anchor_start);
    let right = code.floor_char_boundary((left + max_bytes).min(code.len()));
    &code[left..right]
}

fn window_block_len(entries: &[WindowLine<'_>]) -> usize {
    let lines: usize = entries.iter().map(WindowLine::rendered_len).sum();
    lines + entries.len().saturating_sub(1)
}

fn window_block(
    lines: &[String],
    center: u32,
    radius: u32,
    query: &str,
    symbol_name: &str,
    body_cap: usize,
) -> Option<String> {
    let total = u32::try_from(lines.len()).ok()?;
    if body_cap == 0 || total == 0 || center == 0 || center > total {
        return None;
    }
    let start = center.saturating_sub(radius).max(1);
    let end = center.saturating_add(radius).min(total);
    if start > end {
        return None;
    }
    let mut entries = Vec::with_capacity((end - start + 1) as usize);
    let mut hit_min = 0usize;
    for ln in start..=end {
        let orig = lines.get((ln - 1) as usize).map_or("", String::as_str);
        let is_hit = ln == center;
        let prefix = if is_hit {
            format!("{ln}|>")
        } else {
            format!("{ln}|")
        };
        let anchor = if is_hit {
            find_anchor(orig, query, symbol_name)
        } else {
            (0, 0)
        };
        if is_hit {
            let anchor_len = anchor.1.saturating_sub(anchor.0);
            hit_min = if anchor_len == 0 {
                prefix.len()
            } else {
                prefix.len() + 1 + anchor_len
            };
        }
        let initial_cap = body_cap.saturating_sub(prefix.len() + 1);
        let mut entry = WindowLine {
            ln,
            is_hit,
            prefix,
            orig,
            slice: orig,
            anchor,
        };
        entry.shrink_to(initial_cap);
        entries.push(entry);
    }
    while window_block_len(&entries) > body_cap {
        let candidate = entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.can_shrink(hit_min))
            .max_by_key(|(_, e)| e.shrink_key(center))
            .map(|(idx, _)| idx);
        if let Some(idx) = candidate {
            let next_cap = entries[idx].slice.len() - 1;
            entries[idx].shrink_to(next_cap);
        } else if entries.len() > 1 {
            if let Some(idx) = entries
                .iter()
                .enumerate()
                .filter(|(_, e)| !e.is_hit)
                .max_by_key(|(_, e)| e.ln.abs_diff(center))
                .map(|(idx, _)| idx)
            {
                entries.remove(idx);
            } else {
                break;
            }
        } else if let Some(only) = entries.first_mut()
            && !only.slice.is_empty()
        {
            let cap = body_cap.saturating_sub(only.prefix.len() + 1);
            let next = if cap < only.slice.len() {
                cap
            } else {
                only.slice.len() - 1
            };
            only.shrink_to(next);
        } else {
            break;
        }
    }
    if window_block_len(&entries) > body_cap {
        return None;
    }
    Some(
        entries
            .iter()
            .map(WindowLine::render)
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

pub fn match_windows(
    view: ContextView<'_>,
    hits: &[SearchMatch],
    centers: &[Option<u32>],
    radius: u32,
    query: &str,
    body_cap: usize,
    charge_budget: usize,
) -> T3Result<Vec<Option<String>>> {
    let body_cap = body_cap.min(MAX_WINDOW_BODY_BYTES);
    if hits.is_empty()
        || body_cap == 0
        || charge_budget <= 1
        || !centers.iter().any(Option::is_some)
    {
        return Ok(vec![None; hits.len()]);
    }
    let root = match view {
        ContextView::Store(g) => &g.project_root,
        ContextView::Resident(g) => &g.project_root,
    };
    let Ok(guard) = t3_core::SafePathGuard::open_existing_dir_no_follow(root) else {
        return Ok(vec![None; hits.len()]);
    };
    with_adapter(view, |a| {
        let mut cache: HashMap<String, Option<Vec<String>>> = HashMap::new();
        let mut out = Vec::with_capacity(hits.len());
        let mut remaining = charge_budget;
        for (i, hit) in hits.iter().enumerate() {
            let Some(center) = centers.get(i).copied().flatten() else {
                out.push(None);
                continue;
            };
            if remaining <= 1 {
                out.push(None);
                continue;
            }
            let Ok(rel) = checked_rel_path(&hit.symbol.rel_path) else {
                out.push(None);
                continue;
            };
            let lines = cache
                .entry(rel)
                .or_insert_with_key(|path| {
                    a.file_sha(path).ok().flatten().and_then(|expected| {
                        let bytes = guard
                            .read_regular_limited(Path::new(path), MAX_WINDOW_SOURCE_BYTES)
                            .ok()?;
                        if bytes.contains(&0) || sha256_hex(&bytes) != expected {
                            return None;
                        }
                        let text = String::from_utf8(bytes).ok()?;
                        Some(text.lines().map(str::to_owned).collect::<Vec<_>>())
                    })
                })
                .as_ref();
            let Some(lines) = lines else {
                out.push(None);
                continue;
            };
            let cap = body_cap.min(remaining - 1);
            let name = &hit.symbol.name;
            let Some(block) = window_block(lines, center, radius, query, name, cap) else {
                out.push(None);
                continue;
            };
            let charge = block.len() + 1;
            if charge > remaining {
                out.push(None);
            } else {
                remaining -= charge;
                out.push(Some(block));
            }
        }
        Ok(out)
    })
}
