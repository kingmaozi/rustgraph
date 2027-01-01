use super::*;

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

pub(super) fn verified_ref(
    a: &dyn ContextAdapter,
    path: &str,
    start: u32,
    end: u32,
) -> T3Result<Option<EvidenceRef>> {
    Ok(a.file_sha(path)?.map(|sha| {
        let end = end.min(start.saturating_add(34));
        let mut r = EvidenceRef::from_line_range(path, start, end);
        r.stamp = format!("{sha}:{start}-{end}");
        r.file_sha = sha;
        r
    }))
}

pub(super) const MAX_SNIPPETS: usize = 3;

pub(super) fn read(
    view: ContextView<'_>,
    refs: &[EvidenceRef],
    left: usize,
) -> T3Result<Vec<EvidenceSnippet>> {
    let root = match view {
        ContextView::Store(g) => &g.project_root,
        ContextView::Resident(g) => &g.project_root,
    };
    let n = refs.len().min(MAX_SNIPPETS).min(left / 384);
    if n == 0 {
        return Ok(vec![]);
    }
    let mut left = left.saturating_sub(r#","inlineSnippets":[]"#.len() + 2);
    let mut ranges = refs[..n].to_vec();
    for r in &mut ranges {
        if r.line_end > r.line_start.saturating_add(34) {
            r.line_end = r.line_start + 34;
            r.stamp = format!("{}:{}-{}", r.file_sha, r.line_start, r.line_end);
        }
    }
    let report = read_evidence_fair(root, &ranges, &BTreeMap::new(), left, 1024.min(left / n))?;
    let mut out = Vec::new();
    for (i, mut snippet) in report.snippets.into_iter().enumerate() {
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
        let quota = left / (n - i);
        // Replace null with a quoted JSON string and charge one array separator.
        let overhead = json_len(&snippet)? - "null".len() + 1;
        let room = quota.saturating_sub(overhead);
        if room <= 2 {
            continue;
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
        out.push(snippet);
    }
    Ok(out)
}

pub(super) fn append<'a>(
    out: &mut String,
    max: usize,
    snippets: &[EvidenceSnippet],
    mut refs: impl Iterator<Item = (&'a str, u32, u32)>,
) {
    let mut shown = Vec::new();
    let mut first = true;
    for (i, s) in snippets.iter().enumerate() {
        let Some(content) = &s.content else { continue };
        let heading = if first {
            "\n## Evidence Snippets\n"
        } else {
            ""
        };
        let prefix = format!(
            "{heading}\n### {}:L{}-L{}\n```\n",
            s.rel_path, s.line_start, s.line_end
        );
        let suffix = "\n```\n";
        let left = max.saturating_sub(out.len());
        let quota = left / (snippets.len() - i);
        let framing = prefix.len() + suffix.len();
        let room = if quota > framing { quota } else { left }.saturating_sub(framing);
        let cut = truncate_utf8(content, room);
        if cut.is_empty() {
            continue;
        }
        first = false;
        out.push_str(&prefix);
        out.push_str(cut);
        out.push_str(suffix);
        if cut.len() == content.len() {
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
