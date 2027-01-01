use super::*;

// Fit the graph first. Reserve JSON framing and counter growth, then share
// the remaining wire budget across a small batch of verified slices.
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
    let report = read_evidence_fair(root, &refs[..n], &BTreeMap::new(), left, 1024.min(left / n))?;
    let mut out = Vec::new();
    for (i, mut snippet) in report.snippets.into_iter().enumerate() {
        let Some(mut raw) = snippet.content.take() else {
            continue;
        };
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
    for s in snippets {
        let Some(content) = &s.content else { continue };
        let block = format!(
            "\n### {}:L{}-L{}\n```\n{content}\n```\n",
            s.rel_path, s.line_start, s.line_end
        );
        if out.len() + block.len() <= max {
            out.push_str(&block);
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
