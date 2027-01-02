use super::*;
use crate::census::crate_bucket_for_path;
use crate::{ContractSiteHit, MultiSeedRequest};
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextRequestV3 {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub inline_snippets: bool,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub symbols: Vec<String>,
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default)]
    pub changes: Vec<ChangedRange>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub base_files: BTreeMap<String, String>,
    #[serde(default = "default_v3_budget")]
    pub budget_bytes: usize,
    #[serde(default = "default_v3_anchors")]
    pub max_anchors: usize,
    #[serde(default = "default_v3_evidence")]
    pub max_evidence: usize,
    /// Per-anchor window before merging nearby ranges. Zero selects 48 lines.
    #[serde(default)]
    pub max_evidence_span_lines: u32,
    #[serde(default = "default_v3_tests")]
    pub max_tests: usize,
    #[serde(default = "default_true")]
    pub include_contract_peers: bool,
    #[serde(default)]
    pub test_profile: Option<TestCostProfile>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvidenceRef {
    pub id: String,
    pub rel_path: String,
    pub file_sha: String,
    pub line_start: u32,
    pub line_end: u32,
    pub reason: String,
    pub obligation_ids: Vec<String>,
    pub stamp: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TieredSummaryItem {
    pub tier: u8,
    pub rel_path: String,
    pub qualified_name: String,
    pub kind: String,
    pub line_start: u32,
    pub line_end: u32,
    pub signature: String,
    pub relation: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cross_crate: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextPackV3 {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inline_snippets: Vec<EvidenceSnippet>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cochange_related: Vec<crate::CoChangeHit>,
    pub freshness: String,
    pub coverage: String,
    pub anchors: Vec<AnchorFact>,
    pub tiered_items: Vec<TieredSummaryItem>,
    pub evidence_refs: Vec<EvidenceRef>,
    pub unresolved_obligations: Vec<ChangeObligation>,
    pub contract_peers: Vec<ContractSiteHit>,
    pub test_plan: ObligationTestPlan,
    pub affected_files: Vec<String>,
    pub estimated_bytes: usize,
    pub truncated: bool,
    pub unknowns: Vec<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvidenceSnippet {
    pub id: String,
    pub rel_path: String,
    pub line_start: u32,
    pub line_end: u32,
    pub stamp: String,
    pub status: String,
    pub content: Option<String>,
    pub current_file_sha: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ReadEvidenceReport {
    pub snippets: Vec<EvidenceSnippet>,
    pub total_bytes: usize,
    pub truncated: bool,
}

fn default_v3_budget() -> usize {
    8000
}
fn default_v3_anchors() -> usize {
    12
}
fn default_v3_evidence() -> usize {
    16
}
fn default_v3_tests() -> usize {
    10
}
impl Default for ContextRequestV3 {
    fn default() -> Self {
        Self {
            inline_snippets: false,
            query: None,
            symbols: vec![],
            files: vec![],
            lang: None,
            changes: vec![],
            base_files: BTreeMap::new(),
            budget_bytes: default_v3_budget(),
            max_anchors: default_v3_anchors(),
            max_evidence: default_v3_evidence(),
            max_evidence_span_lines: 0,
            max_tests: default_v3_tests(),
            include_contract_peers: true,
            test_profile: None,
        }
    }
}

fn item(s: &SymbolHit, tier: u8, relation: &str) -> TieredSummaryItem {
    TieredSummaryItem {
        tier,
        rel_path: s.rel_path.clone(),
        qualified_name: s.qualified_name.clone(),
        kind: s.kind.clone(),
        line_start: s.line_start,
        line_end: s.line_end,
        signature: s.signature.clone(),
        relation: relation.into(),
        cross_crate: false,
    }
}
fn file_symbols<'a>(
    a: &dyn ContextAdapter,
    cache: &'a mut HashMap<String, Vec<SymbolHit>>,
    path: &str,
) -> T3Result<&'a [SymbolHit]> {
    if !cache.contains_key(path) {
        cache.insert(path.to_owned(), a.symbols_in_file(path)?);
    }
    Ok(&cache[path])
}
fn test_intent(r: &ContextRequestV3) -> bool {
    r.query
        .iter()
        .chain(&r.symbols)
        .chain(&r.files)
        .any(|q| crate::query::priority::wants_tests(q))
}
fn is_exact_ident_token(tok: &str) -> bool {
    let has_marker =
        tok.contains('_') || tok.contains("::") || tok.bytes().any(|b| b.is_ascii_uppercase());
    has_marker
        && tok.bytes().any(|b| b.is_ascii_alphabetic())
        && tok.split("::").all(|seg| {
            !seg.is_empty()
                && seg.split('.').all(|part| {
                    !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                })
        })
}
/// Bound for splitting a query into per-identifier buckets, matching the
/// MAX_TOKENS cap of `extract_prompt_code_tokens`. Longer queries keep the
/// historical whole-query recall path instead of unbounded per-term work.
const MAX_PURE_EXACT_TOKENS: usize = 8;
/// A candidate is a true exact hit for `term` only when the term is its
/// name, qualified name, or id. Partial/search matches never qualify, so
/// they cannot be marked exact downstream.
fn is_true_exact(s: &SymbolHit, term: &str) -> bool {
    s.name == term || s.qualified_name == term || s.id == term
}
/// Candidates for one term in source order, each flagged true-exact or not:
/// `resolve` first, and `search` only when resolution finds nothing (the
/// rule both seed paths shared). Language filtering happens here once;
/// an unmatched term is reported exactly as before (pre-filter emptiness).
fn term_candidates(
    a: &dyn ContextAdapter,
    r: &ContextRequestV3,
    term: &str,
    unknowns: &mut Vec<String>,
) -> T3Result<Vec<(SymbolHit, bool)>> {
    let mut found = a.resolve(term)?;
    if found.is_empty() {
        found = a.search(term, r.lang.as_deref(), None, 64)?;
    }
    if found.is_empty() {
        unknowns.push(format!("unmatched_term:{term}"));
    }
    found.retain(|s| {
        r.lang
            .as_deref()
            .is_none_or(|l| same_lang_family(&s.lang, l))
    });
    Ok(found
        .into_iter()
        .map(|s| {
            let exact = is_true_exact(&s, term);
            (s, exact)
        })
        .collect())
}
/// Deal one unadded hit per bucket per round, so the first round covers
/// every identifier before any identifier contributes a second hit.
fn add_round_robin(
    buckets: &[Vec<SymbolHit>],
    add: &mut impl FnMut(&SymbolHit) -> bool,
    rounds: &mut HashMap<String, usize>,
    record_rounds: bool,
) {
    let mut cursors = vec![0usize; buckets.len()];
    let mut round = 0usize;
    loop {
        let mut progressed = false;
        for (bucket, cursor) in buckets.iter().zip(&mut cursors) {
            while *cursor < bucket.len() {
                let s = &bucket[*cursor];
                *cursor += 1;
                if add(s) {
                    if record_rounds {
                        rounds.insert(s.id.clone(), round);
                    }
                    progressed = true;
                    break;
                }
            }
        }
        if !progressed {
            return;
        }
        round += 1;
    }
}
/// Append whole-query recall hits. True-exact seeds keep their definition
/// line instead of a recall match line; callers without exact marks pass
/// an empty round map and get the historical behavior.
fn add_recall_hits(
    view: ContextView<'_>,
    a: &dyn ContextAdapter,
    r: &ContextRequestV3,
    query: &str,
    lines: &mut HashMap<String, u32>,
    exact_rounds: &HashMap<String, usize>,
    add: &mut impl FnMut(&SymbolHit) -> bool,
) -> T3Result<()> {
    for hit in recall::search(view, a, query, r.lang.as_deref(), None, 50)? {
        if !exact_rounds.contains_key(&hit.symbol.id)
            && let Some(line) = hit.match_line
        {
            lines.insert(hit.symbol.id.clone(), line);
        }
        add(&hit.symbol);
    }
    Ok(())
}
fn seeds(
    view: ContextView<'_>,
    lines: &mut HashMap<String, u32>,
    cache: &mut HashMap<String, Vec<SymbolHit>>,
    a: &dyn ContextAdapter,
    r: &ContextRequestV3,
    unknowns: &mut Vec<String>,
) -> T3Result<Vec<SymbolHit>> {
    let mut selected = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |s: &SymbolHit| -> bool {
        if r.lang
            .as_deref()
            .is_none_or(|l| same_lang_family(&s.lang, l))
            && seen.insert(s.id.clone())
        {
            selected.push(s.clone());
            true
        } else {
            false
        }
    };
    let query = r.query.as_deref().unwrap_or_default().trim();
    let prefer_prod = !test_intent(r);
    let query_tokens: Vec<&str> = query
        .split_whitespace()
        .take(MAX_PURE_EXACT_TOKENS + 1)
        .collect();
    let pure_exact = (2..=MAX_PURE_EXACT_TOKENS).contains(&query_tokens.len())
        && query_tokens.iter().copied().all(is_exact_ident_token);
    let mut exact_rounds: HashMap<String, usize> = HashMap::new();
    if pure_exact {
        let mut terms = Vec::new();
        let mut seen_terms = HashSet::new();
        for t in r
            .symbols
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .chain(query_tokens.iter().copied())
        {
            if seen_terms.insert(t) {
                terms.push(t);
            }
        }
        // Partition each term's candidates into true-exact and fallback
        // hits; only the exact partition may be marked exact.
        let mut exact_buckets = Vec::with_capacity(terms.len());
        let mut fallback_buckets = Vec::with_capacity(terms.len());
        for t in terms {
            let (mut exact, mut fallback) = (Vec::new(), Vec::new());
            for (s, is_exact) in term_candidates(a, r, t, unknowns)? {
                if is_exact {
                    exact.push(s);
                } else {
                    fallback.push(s);
                }
            }
            if prefer_prod {
                exact.sort_by_cached_key(review_brief::is_test_symbol);
                fallback.sort_by_cached_key(review_brief::is_test_symbol);
            }
            exact_buckets.push(exact);
            fallback_buckets.push(fallback);
        }
        let all_exact = !exact_buckets.is_empty() && exact_buckets.iter().all(|b| !b.is_empty());
        add_round_robin(&exact_buckets, &mut add, &mut exact_rounds, true);
        if !all_exact {
            // Search fallback and whole-query recall only add unmarked
            // hits after every true-exact hit, never ahead of them.
            add_round_robin(&fallback_buckets, &mut add, &mut exact_rounds, false);
            add_recall_hits(view, a, r, query, lines, &exact_rounds, &mut add)?;
        }
        // All-exact: no whole-query recall and no partial-token noise is
        // appended behind the true hits.
    } else {
        if !query.is_empty() {
            add_recall_hits(view, a, r, query, lines, &exact_rounds, &mut add)?;
        }
        for t in r
            .symbols
            .iter()
            .chain(extract_prompt_code_tokens(r.query.as_deref().unwrap_or_default()).iter())
        {
            let t = t.trim();
            if t.is_empty() {
                continue;
            }
            for (s, _exact) in term_candidates(a, r, t, unknowns)? {
                add(&s);
            }
        }
    }
    for p in &r.files {
        let found = file_symbols(a, cache, &checked_rel_path(p)?)?;
        if found.is_empty() {
            unknowns.push(format!("unmatched_file:{p}"));
        }
        for s in found {
            add(s);
        }
    }
    for c in &r.changes {
        let new_path = checked_rel_path(&c.rel_path)?;
        let moved =
            matches!(&c.kind,DiffChangeKind::Renamed{from} if checked_rel_path(from)?!=new_path);
        for s in file_symbols(a, cache, &new_path)? {
            if moved
                || (c.new_line_start, c.new_line_end) == (0, 0)
                || s.line_start <= c.new_line_end && s.line_end >= c.new_line_start
            {
                add(s);
            }
        }
    }
    if prefer_prod {
        // Strict exactness outranks production preference: a true-exact
        // hit in a test file still precedes partial production hits.
        // Within the same exactness tier, production hits come first.
        selected.sort_by_cached_key(|s: &SymbolHit| {
            (
                !exact_rounds.contains_key(&s.id),
                review_brief::is_test_symbol(s),
            )
        });
    }
    // Preserve file coverage before the anchor cap, including prefix searches
    // where the strongest twelve declarations all live in the same file.
    if !query.is_empty() && selected.len() > r.max_anchors && lines.is_empty() {
        let mut visits = HashMap::new();
        let mut ranked = Vec::with_capacity(selected.len());
        for s in selected {
            let round = exact_rounds.get(&s.id).copied().unwrap_or(usize::MAX);
            let n = visits.entry(s.rel_path.clone()).or_insert(0);
            ranked.push((
                (round, prefer_prod && review_brief::is_test_symbol(&s), *n),
                s,
            ));
            *n += 1;
        }
        ranked.sort_by_key(|r| r.0);
        selected = ranked.into_iter().map(|r| r.1).collect();
    }
    Ok(selected)
}
fn interval(path: &str, start: u32, end: u32, reason: &str) -> EvidenceRef {
    EvidenceRef {
        id: String::new(),
        rel_path: path.into(),
        file_sha: String::new(),
        line_start: start.max(1),
        line_end: end.max(start).max(1),
        reason: reason.into(),
        obligation_ids: vec![],
        stamp: String::new(),
    }
}
fn evidence(a: &dyn ContextAdapter, p: &ContextPackV3, cap: u32) -> T3Result<Vec<EvidenceRef>> {
    let cap = if cap == 0 { 48 } else { cap };
    let mut ranges = vec![];
    let mut weights = BTreeMap::new();
    for s in &p.anchors {
        let start = s.match_line.map_or(s.line_start, |l| {
            l.saturating_sub(cap / 2)
                .max(s.line_start)
                .min(s.line_end.saturating_sub(cap - 1).max(s.line_start))
        });
        ranges.push(interval(
            &s.rel_path,
            start,
            s.line_end.min(start.saturating_add(cap.saturating_sub(1))),
            "anchor",
        ));
    }
    for o in &p.unresolved_obligations {
        let mut r = interval(
            &o.target_path,
            o.line.saturating_sub(2),
            o.line.saturating_add(2),
            "obligation",
        );
        weights.insert(&o.id, obligations::rank(&o.priority));
        r.obligation_ids.push(o.id.clone());
        ranges.push(r);
    }
    for site in &p.contract_peers {
        ranges.push(interval(&site.rel_path, site.line, site.line, "contract"));
    }
    ranges.sort_by(|a, b| {
        (&a.rel_path, a.line_start, a.line_end).cmp(&(&b.rel_path, b.line_start, b.line_end))
    });
    let mut merged: Vec<EvidenceRef> = vec![];
    let mut last_sha = None;
    for mut r in ranges {
        if let Some(last) = merged.last_mut()
            && last.rel_path == r.rel_path
            && r.line_start <= last.line_end.saturating_add(4)
        {
            last.line_end = last.line_end.max(r.line_end);
            last.obligation_ids.append(&mut r.obligation_ids);
            if !last.obligation_ids.is_empty() {
                last.reason = "obligation".into();
            }
            continue;
        }
        if last_sha
            .as_ref()
            .is_none_or(|(path, _)| path != &r.rel_path)
        {
            last_sha = Some((r.rel_path.clone(), a.file_sha(&r.rel_path)?));
        }
        let Some((_, Some(sha))) = &last_sha else {
            continue;
        };
        r.file_sha.clone_from(sha);
        merged.push(r);
    }
    for r in &mut merged {
        r.stamp = format!("{}:{}-{}", r.file_sha, r.line_start, r.line_end);
        r.id = sha256_hex(format!("{}:{}-{}", r.rel_path, r.line_start, r.line_end).as_bytes())
            [..20]
            .into();
    }
    let score = |r: &EvidenceRef| {
        r.obligation_ids
            .iter()
            .map(|id| u64::from(weights[id]) + 1)
            .sum::<u64>()
    };
    let span = |r: &EvidenceRef| u64::from(r.line_end - r.line_start) + 1;
    merged.sort_by(|a, b| {
        (score(b) * span(a))
            .cmp(&(score(a) * span(b)))
            .then_with(|| a.reason.cmp(&b.reason))
            .then_with(|| {
                (&a.rel_path, a.line_start, a.line_end).cmp(&(
                    &b.rel_path,
                    b.line_start,
                    b.line_end,
                ))
            })
    });
    Ok(merged)
}
/// Build a layered summary from one shared reverse traversal.
pub fn context_pack_v3(view: ContextView<'_>, req: &ContextRequestV3) -> T3Result<ContextPackV3> {
    pack_with_limit(
        view,
        req,
        if req.query.is_some() {
            4
        } else {
            inline::MAX_SNIPPETS
        },
        false,
    )
}

/// Interactive tools can spend their larger budget on four bodies and one caller.
pub fn tool_context_pack(view: ContextView<'_>, req: &ContextRequestV3) -> T3Result<ContextPackV3> {
    pack_with_limit(view, req, 4, true)
}
fn pack_with_limit(
    view: ContextView<'_>,
    req: &ContextRequestV3,
    limit: usize,
    caller: bool,
) -> T3Result<ContextPackV3> {
    let _pin = pin(view)?;
    with_adapter(view, |a| {
        let mut unknowns = vec![];
        let mut cache = HashMap::new();
        let mut lines = HashMap::new();
        let mut seeds = seeds(view, &mut lines, &mut cache, a, req, &mut unknowns)?;
        let cap = req.max_anchors.clamp(1, 64);
        let mut truncated = seeds.len() > cap;
        seeds.truncate(cap);
        // Synthetic line anchors have no graph node. Never resolve their label as a name.
        let targets = seeds
            .iter()
            .filter(|s| s.kind != "line")
            .map(|s| s.id.clone())
            .collect();
        let bfs = multi_source_bfs(
            view,
            &MultiSeedRequest {
                targets,
                incoming: true,
                max_depth: 2,
                max_nodes: 2048,
                include_contract_peers: req.include_contract_peers,
            },
        )?;
        truncated |= bfs.truncated_seed_mask != 0 || bfs.seeds_truncated;
        let mut peers: BTreeSet<_> = bfs.contract_peers.iter().cloned().collect();
        let mut anchors = vec![];
        let mut tiered_items = vec![];
        let mut files = BTreeSet::new();
        let mut seen = HashSet::new();
        for s in seeds.iter().cloned() {
            if req.include_contract_peers && s.kind != "line" {
                foundation::peers(a, &s.id, Some("consumer"), &mut peers)?;
            }
            files.insert(s.rel_path.clone());
            seen.insert(s.id.clone());
            tiered_items.push(item(&s, 0, "anchor"));
            anchors.push(AnchorFact {
                match_line: lines.get(&s.id).copied(),
                id: s.id,
                rel_path: s.rel_path,
                qualified_name: s.qualified_name,
                kind: s.kind,
                line_start: s.line_start,
                line_end: s.line_end,
                caller_count: s.caller_count,
                callee_count: s.callee_count,
                score: 1.0,
            });
        }
        // The reverse traversal owns the seed masks. Fetch immediate callees
        // in one forward batch without starting per-anchor walks.
        let ids: Vec<_> = anchors.iter().map(|s| s.id.clone()).collect();
        let mut forward = a.batch_neighbors(&ids, false, 2049)?;
        let mut callees = vec![];
        let mut cross = HashSet::new();
        for anchor in &anchors {
            let origin = crate_bucket_for_path(&anchor.rel_path);
            for edge in forward.remove(&anchor.id).unwrap_or_default() {
                if callees.len() >= 2048 {
                    truncated = true;
                    break;
                }
                if let (Some(id), Some(path)) = (edge.dst_symbol_id, edge.dst_rel_path) {
                    if crate_bucket_for_path(&path) != origin {
                        cross.insert(id.clone());
                    }
                    callees.push((id, path));
                }
            }
        }

        let summary = |s: &SymbolHit, tier, relation: &str| TieredSummaryItem {
            cross_crate: relation == "callee" && cross.contains(&s.id),
            ..item(s, tier, relation)
        };
        for (id, path, tier, relation) in callees
            .iter()
            .map(|(id, path)| (id, path, 1, "callee"))
            .chain(
                bfs.nodes
                    .iter()
                    .map(|n| (&n.symbol_id, &n.rel_path, n.min_depth as u8, "caller")),
            )
            .chain(
                peers
                    .iter()
                    .map(|s| (&s.owner_symbol_id, &s.rel_path, 2, "contract")),
            )
        {
            files.insert(path.clone());
            if !seen.insert(id.clone()) {
                continue;
            }
            // The resident ID index can fetch one hit without hydrating an entire file.
            if !cache.contains_key(path)
                && (matches!(view, ContextView::Resident(_))
                    || bfs.nodes.len() + callees.len() + peers.len() <= 8)
            {
                if let Some(s) = a.resolve(id)?.iter().find(|s| s.id == *id) {
                    tiered_items.push(summary(s, tier, relation));
                }
                continue;
            }
            if let Some(s) = file_symbols(a, &mut cache, path)?
                .iter()
                .find(|s| s.id == *id)
            {
                tiered_items.push(summary(s, tier, relation));
            }
        }
        let (unresolved_obligations, test_plan) = if req.changes.is_empty() {
            (
                vec![],
                test_select::select(
                    view,
                    &[],
                    &files
                        .iter()
                        .filter(|p| !is_test_rel_path(p))
                        .cloned()
                        .collect::<Vec<_>>(),
                    req.test_profile.as_ref(),
                    req.max_tests,
                    Some(&bfs),
                )?,
            )
        } else {
            let report = obligations::impact_between_inner(
                None,
                view,
                &ImpactBetweenRequest {
                    changes: req.changes.clone(),
                    base_files: req.base_files.clone(),
                    max_tests: req.max_tests,
                    test_profile: req.test_profile.clone(),
                    ..Default::default()
                },
                false,
            )?;
            unknowns.extend(report.degraded_reasons);
            unknowns.extend(report.unknowns);
            files.extend(req.changes.iter().map(|c| normalize_rel_path(&c.rel_path)));
            files.extend(report.obligations.iter().map(|o| o.target_path.clone()));
            (report.unresolved_obligations, report.test_plan)
        };
        let paths: Vec<_> = req
            .files
            .iter()
            .chain(req.changes.iter().map(|c| &c.rel_path))
            .chain(anchors.iter().map(|a| &a.rel_path))
            .cloned()
            .collect();
        let mut p = ContextPackV3 {
            inline_snippets: vec![],
            cochange_related: cochange_peers(view, &paths, 12)?,
            freshness: if a.snapshot_stale()? {
                "stale"
            } else {
                "fresh"
            }
            .into(),
            coverage: if anchors.is_empty() && unresolved_obligations.is_empty() {
                "none"
            } else if !anchors.is_empty() && unknowns.is_empty() && !truncated {
                "full"
            } else {
                "partial"
            }
            .into(),
            anchors,
            tiered_items,
            evidence_refs: vec![],
            unresolved_obligations,
            contract_peers: peers.into_iter().collect(),
            test_plan,
            affected_files: files.into_iter().collect(),
            estimated_bytes: 0,
            truncated,
            unknowns,
        };
        p.evidence_refs = evidence(a, &p, req.max_evidence_span_lines)?;
        if p.evidence_refs.len() > req.max_evidence {
            p.truncated = true;
            p.evidence_refs.truncate(req.max_evidence);
        }
        let explicit = test_intent(req);
        p.tiered_items.sort_by(|a, b| item_key(a).cmp(&item_key(b)));
        if !explicit {
            // Classify each signature once, not on every sort comparison.
            p.tiered_items.sort_by_cached_key(item_is_test);
        }
        let preserve_evidence_refs = req.query.as_deref().is_some_and(|q| !q.trim().is_empty())
            || req.symbols.iter().any(|s| !s.trim().is_empty());
        let budget = req.budget_bytes.clamp(600, 32000);
        let inline_reserve_pct = if budget <= 6000 { 25 } else { 35 };
        fit_with_budget(
            &mut p,
            inline::metadata_budget(budget, req.inline_snippets, inline_reserve_pct),
            budget,
            preserve_evidence_refs,
        )?;
        if req.inline_snippets {
            // Reclaim only redundant navigation metadata and indirect
            // neighbors. Keep signatures, obligations, direct callers and tests.
            let mut candidate = p.clone();
            if budget.saturating_sub(candidate.estimated_bytes) < 512 {
                candidate.affected_files.clear();
                candidate.cochange_related.clear();
                candidate.tiered_items.retain(|s| s.tier < 2);
                candidate.truncated = true;
                if candidate.coverage == "full" {
                    candidate.coverage = "partial".into();
                }
                size(&mut candidate)?;
            }
            let trigger_ids: HashSet<&str> = seeds
                .iter()
                .take(2)
                .filter(|s| is_field_like_anchor(s))
                .map(|s| s.id.as_str())
                .collect();
            let mut refs = Vec::new();
            // Only seeds slots actually chose count as selected, so a
            // reader that is itself an unselected seed stays promotable.
            let mut chosen_ids: HashSet<String> = HashSet::new();
            let mut core_pos: Option<usize> = None;
            let candidates = seeds
                .iter()
                .map(|s| (s, lines.get(&s.id).copied()))
                .collect();
            for (s, line) in inline::slots(
                candidates,
                req.query.as_deref().unwrap_or_default(),
                explicit,
                limit,
            ) {
                chosen_ids.insert(s.id.clone());
                let focus = req
                    .changes
                    .iter()
                    .filter(|c| c.rel_path == s.rel_path)
                    .map(|c| c.new_line_start)
                    .find(|line| (s.line_start..=s.line_end).contains(line))
                    .or(line)
                    .unwrap_or(s.line_start);
                if let Some(r) = inline::body(a, s, focus, 100)? {
                    if core_pos.is_none() && trigger_ids.contains(s.id.as_str()) {
                        core_pos = Some(refs.len());
                    }
                    refs.push(r);
                }
            }
            let promoted =
                promote_field_anchor_readers(a, &mut cache, &seeds, req, &mut chosen_ids)?;
            if !promoted.is_empty() {
                // Promoted readers rank ahead of unrelated slotted seeds
                // inside the original slots limit, never past it. The
                // first core anchor (a slotted field anchor if any, else
                // the top slotted seed) stays first, so promotion cannot
                // sacrifice every core anchor; the caller body below
                // remains the one extra beyond the limit.
                let mut ordered: Vec<EvidenceRef> = Vec::with_capacity(limit);
                if !refs.is_empty() {
                    let core_idx = core_pos.unwrap_or(0).min(refs.len() - 1);
                    ordered.push(refs.remove(core_idx));
                }
                ordered.extend(promoted);
                ordered.extend(refs);
                let multi_file = ordered
                    .iter()
                    .map(|r| r.rel_path.as_str())
                    .collect::<HashSet<_>>()
                    .len()
                    > 1;
                if multi_file {
                    let mut per_file: HashMap<String, usize> = HashMap::new();
                    let mut kept: Vec<EvidenceRef> = Vec::with_capacity(ordered.len());
                    for r in ordered {
                        let count = per_file.entry(r.rel_path.clone()).or_insert(0);
                        if *count < 2 {
                            *count += 1;
                            kept.push(r);
                        }
                    }
                    ordered = kept;
                }
                ordered.truncate(limit);
                refs = ordered;
            }
            if caller {
                let mut best = None;
                for item in candidate.tiered_items.iter().filter(|t| {
                    t.tier == 1 && t.relation == "caller" && !is_test_rel_path(&t.rel_path)
                }) {
                    if let Some(s) = file_symbols(a, &mut cache, &item.rel_path)?
                        .iter()
                        .find(|s| {
                            s.line_start == item.line_start
                                && s.qualified_name == item.qualified_name
                                && !review_brief::is_test_symbol(s)
                                && !chosen_ids.contains(&s.id)
                        })
                        && best
                            .as_ref()
                            .is_none_or(|b: &SymbolHit| s.caller_count > b.caller_count)
                    {
                        best = Some(s.clone());
                    }
                }
                if let Some(s) = best
                    && let Some(r) = inline::body(a, &s, s.line_start, 100)?
                {
                    chosen_ids.insert(s.id);
                    refs.push(r);
                }
            }
            if budget.saturating_sub(candidate.estimated_bytes) < 512
                && let Some(first) = refs.first()
            {
                // Dropping the ref duplicated by the first inline body
                // must not strand a preserved pack below four refs.
                let removable = candidate
                    .evidence_refs
                    .iter()
                    .filter(|r| {
                        r.obligation_ids.is_empty()
                            && r.rel_path == first.rel_path
                            && r.line_start == first.line_start
                    })
                    .count();
                if !preserve_evidence_refs || candidate.evidence_refs.len() - removable >= 4 {
                    candidate.evidence_refs.retain(|r| {
                        !r.obligation_ids.is_empty()
                            || r.rel_path != first.rel_path
                            || r.line_start != first.line_start
                    });
                    size(&mut candidate)?;
                }
            }
            candidate.inline_snippets = inline::read(
                view,
                &refs,
                budget.saturating_sub(candidate.estimated_bytes),
            )?;
            if !candidate.inline_snippets.is_empty() {
                p = candidate;
            }
            size(&mut p)?;
        }
        Ok(p)
    })
}
fn is_field_like_anchor(s: &SymbolHit) -> bool {
    matches!(
        s.kind.as_str(),
        "field" | "property" | "struct" | "interface" | "type"
    ) || (!matches!(s.kind.as_str(), "function" | "method" | "line")
        && s.line_end.saturating_sub(s.line_start) <= 3)
}

fn split_ident_tokens(text: &str) -> HashSet<String> {
    let mut tokens = HashSet::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            if ch.is_ascii_uppercase() && prev_lower && !cur.is_empty() {
                tokens.insert(std::mem::take(&mut cur));
            }
            prev_lower = ch.is_ascii_lowercase() || ch.is_ascii_digit();
            cur.push(ch.to_ascii_lowercase());
        } else if !cur.is_empty() {
            tokens.insert(std::mem::take(&mut cur));
            prev_lower = false;
        } else {
            prev_lower = false;
        }
    }
    if !cur.is_empty() {
        tokens.insert(cur);
    }
    tokens
}

fn promote_field_anchor_readers(
    a: &dyn ContextAdapter,
    cache: &mut HashMap<String, Vec<SymbolHit>>,
    seeds: &[SymbolHit],
    req: &ContextRequestV3,
    chosen_ids: &mut HashSet<String>,
) -> T3Result<Vec<EvidenceRef>> {
    let trigger_anchors: Vec<&SymbolHit> = seeds
        .iter()
        .take(2)
        .filter(|s| is_field_like_anchor(s))
        .collect();
    if trigger_anchors.is_empty() {
        return Ok(Vec::new());
    }
    let trigger_ids: Vec<String> = trigger_anchors.iter().map(|s| s.id.clone()).collect();
    let trigger_files: HashSet<&str> = trigger_anchors
        .iter()
        .map(|s| s.rel_path.as_str())
        .collect();
    let incoming = a.batch_neighbors(&trigger_ids, true, 256)?;

    let mut query_tokens = HashSet::new();
    for text in req.query.iter().chain(&req.symbols) {
        query_tokens.extend(split_ident_tokens(text));
    }

    let mut pool: HashMap<String, (SymbolHit, u8, usize)> = HashMap::new();
    for anchor in &trigger_anchors {
        let Some(edges) = incoming.get(&anchor.id) else {
            continue;
        };
        for edge in edges {
            let edge_rank = match edge.edge_kind.as_str() {
                "references" | "reads_field" | "writes_field" => 0u8,
                "calls" => 1u8,
                "type_ref" => 2u8,
                _ => continue,
            };
            if chosen_ids.contains(&edge.src_symbol_id) {
                continue;
            }
            if let Some(existing) = pool.get_mut(&edge.src_symbol_id) {
                existing.1 = existing.1.min(edge_rank);
                continue;
            }
            let resolved = if !edge.src_rel_path.is_empty() {
                file_symbols(a, cache, &edge.src_rel_path)?
                    .iter()
                    .find(|s| s.id == edge.src_symbol_id)
                    .cloned()
            } else {
                None
            };
            let sym = match resolved {
                Some(s) => Some(s),
                None => a
                    .resolve(&edge.src_symbol_id)?
                    .into_iter()
                    .find(|s| s.id == edge.src_symbol_id),
            };
            let Some(sym) = sym else {
                continue;
            };
            if !matches!(sym.kind.as_str(), "function" | "method") {
                continue;
            }
            // Promotion never admits test functions, even on test intent.
            if review_brief::is_test_symbol(&sym) || is_test_rel_path(&sym.rel_path) {
                continue;
            }
            let mut cand_tokens = split_ident_tokens(&sym.qualified_name);
            cand_tokens.extend(split_ident_tokens(&sym.name));
            cand_tokens.extend(split_ident_tokens(&sym.signature));
            let overlap = query_tokens.intersection(&cand_tokens).count();
            pool.insert(sym.id.clone(), (sym, edge_rank, overlap));
        }
    }

    let mut remaining: Vec<(SymbolHit, u8, usize)> = pool.into_values().collect();
    let mut picked_files: HashSet<String> = HashSet::new();
    let mut promoted: Vec<EvidenceRef> = Vec::new();
    while promoted.len() < 2 {
        let best_idx = remaining
            .iter()
            .enumerate()
            .min_by_key(|(_, (s, edge_rank, overlap))| {
                (
                    *edge_rank,
                    std::cmp::Reverse(*overlap),
                    trigger_files.contains(s.rel_path.as_str()),
                    picked_files.contains(&s.rel_path),
                    std::cmp::Reverse(s.caller_count),
                    s.rel_path.as_str(),
                    s.line_start,
                )
            })
            .map(|(idx, _)| idx);
        let Some(idx) = best_idx else {
            break;
        };
        let (sym, _, _) = remaining.swap_remove(idx);
        if let Some(r) = inline::body(a, &sym, sym.line_start, 100)? {
            chosen_ids.insert(sym.id.clone());
            picked_files.insert(sym.rel_path.clone());
            promoted.push(r);
        }
    }
    Ok(promoted)
}

fn item_is_test(s: &TieredSummaryItem) -> bool {
    crate::query::priority::test_parts(&s.rel_path, &s.qualified_name, &s.signature)
}
fn item_key(s: &TieredSummaryItem) -> (u8, u8, &str, u32, &str) {
    let priority = match s.relation.as_str() {
        "anchor" => 0,
        "obligation" | "contract" => 1,
        "caller" => 2,
        "callee" => 3,
        _ => 4,
    };
    (
        s.tier,
        priority,
        &s.rel_path,
        s.line_start,
        &s.qualified_name,
    )
}

fn size(p: &mut ContextPackV3) -> T3Result<usize> {
    p.estimated_bytes = fixed_size(json_len(p)? - digits(p.estimated_bytes));
    Ok(p.estimated_bytes)
}
#[cfg(test)]
fn fit(p: &mut ContextPackV3, budget: usize, preserve_evidence_refs: bool) -> T3Result<()> {
    fit_with_budget(p, budget, budget, preserve_evidence_refs)
}
fn fit_with_budget(
    p: &mut ContextPackV3,
    budget: usize,
    raw_budget: usize,
    preserve_evidence_refs: bool,
) -> T3Result<()> {
    p.unresolved_obligations
        .sort_by_key(|o| match o.priority.as_str() {
            "P0" | "critical" => 0,
            "high" => 1,
            "medium" => 2,
            _ => 3,
        });
    if size(p)? <= budget {
        return Ok(());
    }
    p.truncated = true;
    if p.coverage == "full" {
        p.coverage = "partial".into();
    }
    macro_rules! trim {
        ($field:expr,$min:expr) => {
            trim!($field, $min, false)
        };
        ($field:expr,$min:expr,$skip_empty:expr) => {{
            let min = $min;
            if $field.len() > min {
                let suffix = $field.split_off(min);
                if size(p)? <= budget {
                    let mut tail = suffix.into_iter();
                    // An omitted array gains its key and brackets with its first item.
                    if $skip_empty && min == 0 {
                        $field.extend(tail.next());
                        if size(p)? > budget {
                            $field.pop();
                            size(p)?;
                            return Ok(());
                        }
                    }
                    let mut fixed = p.estimated_bytes - digits(p.estimated_bytes);
                    for item in tail {
                        fixed += json_len(&item)? + usize::from(!$field.is_empty());
                        if fixed_size(fixed) > budget {
                            break;
                        }
                        $field.push(item);
                    }
                    size(p)?;
                    return Ok(());
                }
            }
        }};
    }
    let core: HashSet<_> = p
        .anchors
        .iter()
        .map(|s| &s.rel_path)
        .chain(
            p.unresolved_obligations
                .iter()
                .flat_map(|o| [&o.source_path, &o.target_path]),
        )
        .chain(p.evidence_refs.iter().map(|r| &r.rel_path))
        .chain(p.contract_peers.iter().map(|s| &s.rel_path))
        .collect();
    p.affected_files.sort_by(|a, b| {
        (!core.contains(a), is_test_rel_path(a), a).cmp(&(
            !core.contains(b),
            is_test_rel_path(b),
            b,
        ))
    });
    let core_count = p.affected_files.partition_point(|f| core.contains(f));
    trim!(p.affected_files, core_count);
    let mut shortened = false;
    for s in &mut p.tiered_items {
        if !s.cross_crate && s.signature.len() > 96 {
            s.signature.truncate(s.signature.floor_char_boundary(96));
            shortened = true;
        }
    }
    if shortened && size(p)? <= budget {
        return Ok(());
    }
    // Keep a small direct-call prefix alongside the highest priority
    // obligations and evidence before reducing to the diagnostic core.
    let k2 = p.tiered_items.partition_point(|s| s.tier < 2);
    trim!(p.tiered_items, k2);
    trim!(p.cochange_related, 2);
    let k1 = p.tiered_items.partition_point(|s| s.tier < 1);
    trim!(p.tiered_items, k1 + 4);
    trim!(p.contract_peers, 4);
    trim!(p.evidence_refs, 4);
    trim!(p.cochange_related, 0, true);
    trim!(p.affected_files, 0);
    trim!(p.tiered_items, k1 + 2);
    trim!(p.contract_peers, 0);
    if preserve_evidence_refs || !p.unresolved_obligations.is_empty() || !p.unknowns.is_empty() {
        trim!(p.test_plan.selected_tests, 0);
        trim!(p.test_plan.covered_obligation_ids, 0);
        trim!(p.test_plan.uncovered_obligation_ids, 0);
        trim!(p.test_plan.modules, 0);
    }
    if preserve_evidence_refs {
        // Keep the direct-call core and gently tighten anchors before
        // collapsing tiered items or shrinking anchors to four.
        let direct_core = k1.max(2).min(p.tiered_items.len());
        trim!(p.tiered_items, direct_core);
        trim!(p.anchors, 6);
        if raw_budget <= 6000 {
            trim!(p.evidence_refs, 2);
        }
        trim!(p.tiered_items, k1);
        trim!(p.tiered_items, 0);
        trim!(p.anchors, 4);
    }
    trim!(p.evidence_refs, 2);
    trim!(p.unresolved_obligations, 3);
    trim!(p.tiered_items, k1);
    if !preserve_evidence_refs {
        trim!(p.evidence_refs, 0);
    }
    trim!(p.test_plan.selected_tests, 0);
    trim!(p.test_plan.covered_obligation_ids, 0);
    trim!(p.test_plan.uncovered_obligation_ids, 0);
    trim!(p.test_plan.modules, 0);
    trim!(p.tiered_items, 0);
    let p0 = p
        .unresolved_obligations
        .partition_point(|o| matches!(o.priority.as_str(), "critical" | "P0"));
    trim!(p.unresolved_obligations, p0);
    trim!(p.unknowns, 0);
    trim!(p.anchors, 1);
    trim!(p.unresolved_obligations, 1);
    if preserve_evidence_refs {
        // Shed refs before the last anchor or a critical/P0 obligation:
        // excess anchors are already gone, so at critical budgets the
        // diagnostic core outlives the refs that described it.
        trim!(p.evidence_refs, 0);
    }
    trim!(p.anchors, 0);
    trim!(p.unresolved_obligations, 0);
    p.test_plan.escalation_reason = p
        .test_plan
        .escalation_reason
        .as_ref()
        .map(|_| "risk escalation".into());
    size(p)?;
    Ok(())
}
impl EvidenceRef {
    /// Read a live range without requiring a prior context pack.
    pub fn from_line_range(rel_path: impl Into<String>, line_start: u32, line_end: u32) -> Self {
        let path = rel_path.into().replace('\\', "/");
        let rel_path = path.trim_start_matches("./").to_owned();
        Self {
            id: format!("{rel_path}:{line_start}-{line_end}"),
            rel_path,
            line_start,
            line_end,
            file_sha: String::new(),
            reason: "line range".into(),
            obligation_ids: vec![],
            stamp: String::new(),
        }
    }
}

/// Parse a one-based inclusive range. The reader enforces the project boundary.
pub fn parse_evidence_shorthand(spec: &str) -> T3Result<EvidenceRef> {
    let invalid = || {
        t3_core::T3Error::Other(
            "expected path:42 or path:L10-L40 with positive, ordered lines".into(),
        )
    };
    let (path, range) = spec.trim().rsplit_once(':').ok_or_else(invalid)?;
    let number = |s: &str| {
        let s = s.strip_prefix('L').unwrap_or(s);
        s.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| s.parse::<u32>().ok())
            .flatten()
            .filter(|n| *n > 0)
            .ok_or_else(invalid)
    };
    let (start, end) = range.split_once('-').unwrap_or((range, range));
    let r = EvidenceRef::from_line_range(path, number(start)?, number(end)?);
    if r.rel_path.trim().is_empty() || r.line_end < r.line_start {
        return Err(invalid());
    }
    Ok(r)
}

fn needs_content(
    r: &EvidenceRef,
    s: &mut EvidenceSnippet,
    sha: &str,
    prev: &BTreeMap<String, String>,
) -> bool {
    let stamp = format!("{sha}:{}-{}", r.line_start, r.line_end);
    if r.file_sha.is_empty() {
        s.current_file_sha = Some(sha.into());
        if s.stamp.is_empty() {
            s.stamp.clone_from(&stamp);
        }
    } else if r.file_sha != sha {
        s.current_file_sha = Some(sha.into());
        s.status = "stale".into();
        return false;
    }
    if prev.get(&r.id) == Some(&stamp) && (r.file_sha.is_empty() || r.stamp == stamp) {
        s.status = "unchanged".into();
        return false;
    }
    true
}

/// Validate the live content hash before suppressing or returning a snippet.
pub fn read_evidence(
    project_root: &Path,
    refs: &[EvidenceRef],
    prev_stamps: &BTreeMap<String, String>,
    max_total_bytes: usize,
) -> T3Result<ReadEvidenceReport> {
    let guard = t3_core::SafePathGuard::open_existing_dir_no_follow(project_root).ok();
    let mut out = ReadEvidenceReport::default();
    for r in refs {
        let mut s = EvidenceSnippet {
            id: r.id.clone(),
            rel_path: r.rel_path.clone(),
            line_start: r.line_start,
            line_end: r.line_end,
            stamp: r.stamp.clone(),
            status: "missing".into(),
            content: None,
            current_file_sha: None,
        };
        let path = Path::new(&r.rel_path);
        if r.line_start > 0
            && r.line_end >= r.line_start
            && path
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
            && let Some(g) = &guard
            && let Ok(bytes) = g.read_regular_limited(path, 512 * 1024)
        {
            let sha = sha256_hex(&bytes);
            if !needs_content(r, &mut s, &sha, prev_stamps) {
                out.snippets.push(s);
                continue;
            }
            if out.truncated || out.total_bytes >= max_total_bytes {
                out.truncated = true;
                s.status = "truncated".into();
            } else if let Ok(text) = std::str::from_utf8(&bytes) {
                let mut lines = text
                    .lines()
                    .skip(r.line_start as usize - 1)
                    .take((r.line_end - r.line_start + 1) as usize)
                    .peekable();
                if lines.peek().is_some() {
                    let raw = lines.collect::<Vec<_>>().join("\n");
                    let cut = truncate_utf8(&raw, max_total_bytes - out.total_bytes);
                    out.truncated |= cut.len() < raw.len();
                    out.total_bytes += cut.len();
                    s.status = "ok".into();
                    s.content = Some(cut.into());
                }
            }
        }
        out.snippets.push(s);
    }
    Ok(out)
}

/// Allocate only across live, changed slices. A zero per-slice cap shares the
/// remaining bytes equally, carrying unused bytes forward.
pub fn read_evidence_fair(
    project_root: &Path,
    refs: &[EvidenceRef],
    prev_stamps: &BTreeMap<String, String>,
    max_total_bytes: usize,
    max_bytes_per_snippet: usize,
) -> T3Result<ReadEvidenceReport> {
    let mut out = ReadEvidenceReport::default();
    let guard = t3_core::SafePathGuard::open_existing_dir_no_follow(project_root).ok();
    let mut files = HashMap::new();
    let mut remaining = 0;
    for r in refs {
        let mut s = EvidenceSnippet {
            id: r.id.clone(),
            rel_path: r.rel_path.clone(),
            line_start: r.line_start,
            line_end: r.line_end,
            stamp: r.stamp.clone(),
            status: "missing".into(),
            content: None,
            current_file_sha: None,
        };
        let path = Path::new(&r.rel_path);
        if r.line_start > 0
            && r.line_end >= r.line_start
            && path
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
            && let Some((text, sha)) = files
                .entry(r.rel_path.as_str())
                .or_insert_with(|| {
                    let bytes = guard
                        .as_ref()?
                        .read_regular_limited(path, 512 * 1024)
                        .ok()?;
                    let sha = sha256_hex(&bytes);
                    Some((String::from_utf8(bytes).ok(), sha))
                })
                .as_ref()
            && needs_content(r, &mut s, sha, prev_stamps)
            && let Some(text) = text
        {
            let mut lines = text
                .lines()
                .skip(r.line_start as usize - 1)
                .take((r.line_end - r.line_start + 1) as usize)
                .peekable();
            if lines.peek().is_some() {
                s.status = "ok".into();
                s.content = Some(lines.collect::<Vec<_>>().join("\n"));
                remaining += 1;
            }
        }
        out.snippets.push(s);
    }
    for s in &mut out.snippets {
        let Some(raw) = s.content.take() else {
            continue;
        };
        let available = max_total_bytes - out.total_bytes;
        let quota = if max_bytes_per_snippet == 0 {
            available.div_ceil(remaining)
        } else {
            available.min(max_bytes_per_snippet)
        };
        remaining -= 1;
        let cut = truncate_utf8(&raw, quota);
        out.truncated |= cut.len() < raw.len();
        if cut.is_empty() && !raw.is_empty() {
            s.status = "truncated".into();
        } else {
            out.total_bytes += cut.len();
            s.content = Some(cut.into());
        }
    }
    Ok(out)
}

impl ContextPackV3 {
    /// Render a byte-bounded Markdown outline.
    pub fn render_prompt(&self, max_bytes: usize) -> String {
        format_context_pack_v3(self, max_bytes)
    }
}

/// Admit one complete row per section per round, then emit in section order.
pub fn format_context_pack_v3(pack: &ContextPackV3, max_bytes: usize) -> String {
    let headings = [
        "## Anchors\n",
        "## Obligations & Contracts\n",
        "## Direct Callers/Callees\n",
        "## Read Slices\n",
        "## Co-change Peers\n",
        "## Suggested Tests\n",
    ];
    let mut sections: [Vec<String>; 6] = Default::default();
    let site = |path: &str, start: u32, end: u32| format!("{path}:L{start}-L{end}");
    for a in &pack.anchors {
        sections[0].push(format!(
            "- {} {}{}\n",
            site(&a.rel_path, a.line_start, a.line_end),
            a.qualified_name,
            a.match_line
                .map_or_else(String::new, |l| format!(" · match {}:L{l}", a.rel_path))
        ));
    }
    for o in &pack.unresolved_obligations {
        sections[1].push(format!(
            "- {} {} {} → {}\n",
            site(&o.target_path, o.line, o.line),
            o.priority,
            o.source_symbol,
            o.target_symbol.as_deref().unwrap_or(&o.reason)
        ));
    }
    for c in &pack.contract_peers {
        sections[1].push(format!(
            "- {} {} {}\n",
            site(&c.rel_path, c.line, c.line),
            c.role,
            c.contract_key
        ));
    }
    let mut calls: Vec<_> = pack
        .tiered_items
        .iter()
        .filter(|s| s.tier >= 1 && matches!(s.relation.as_str(), "caller" | "callee"))
        .collect();
    calls.sort_by_cached_key(|s| (item_is_test(s), item_key(s)));
    let anchor_crates: BTreeSet<_> = pack
        .anchors
        .iter()
        .map(|a| crate_bucket_for_path(&a.rel_path))
        .collect();
    let fallback = anchor_crates.len() == 1 && !pack.tiered_items.iter().any(|s| s.cross_crate);
    for s in calls {
        let signature = if s.relation == "callee"
            && !s.signature.is_empty()
            && (s.cross_crate
                || (fallback && !anchor_crates.contains(&crate_bucket_for_path(&s.rel_path))))
        {
            format!(" — {}", s.signature)
        } else {
            String::new()
        };
        sections[2].push(format!(
            "- T{} {} {} {}{signature}\n",
            s.tier,
            s.relation,
            site(&s.rel_path, s.line_start, s.line_end),
            s.qualified_name
        ));
    }
    for r in &pack.evidence_refs {
        sections[3].push(format!(
            "- {} {}\n",
            site(&r.rel_path, r.line_start, r.line_end),
            r.reason
        ));
    }
    for c in &pack.cochange_related {
        sections[4].push(format!(
            "- {} → {} ({})\n",
            c.rel_path, c.peer_path, c.weight
        ));
    }
    for t in &pack.test_plan.selected_tests {
        sections[5].push(format!(
            "- {} {}\n",
            t.rel_path,
            t.test_symbol.as_deref().unwrap_or(&t.evidence_reason)
        ));
    }
    let mut output: [String; 6] = Default::default();
    let total = max_bytes;
    let max_bytes = inline::metadata_budget(total, !pack.inline_snippets.is_empty(), 38);
    let mut left = max_bytes;
    let mut stopped = [false; 6];
    for row in 0..sections.iter().map(Vec::len).max().unwrap_or_default() {
        for (i, section) in sections.iter().enumerate() {
            if stopped[i] {
                continue;
            }
            let Some(line) = section.get(row) else {
                continue;
            };
            let heading = if output[i].is_empty() {
                headings[i]
            } else {
                ""
            };
            let cost = heading.len() + line.len();
            if cost <= left {
                output[i].push_str(heading);
                output[i].push_str(line);
                left -= cost;
            } else {
                stopped[i] = true;
            }
        }
    }
    if left == max_bytes
        && let Some((heading, line)) = headings
            .into_iter()
            .zip(&sections)
            .find_map(|(h, rows)| rows.first().map(|line| (h, line)))
        && max_bytes > heading.len() + 1
    {
        let cut = truncate_utf8(line, max_bytes - heading.len() - 1);
        if !cut.is_empty() {
            output[0] = format!("{heading}{cut}\n");
        }
    }
    let mut out = output.concat();
    let refs = pack
        .evidence_refs
        .iter()
        .map(|r| (r.rel_path.as_str(), r.line_start, r.line_end))
        .chain(
            pack.anchors
                .iter()
                .map(|a| (a.rel_path.as_str(), a.line_start, a.line_end)),
        );
    inline::append(&mut out, total, &pack.inline_snippets, None, refs);
    out
}
#[test]
fn r22_fit_urgent() -> T3Result<()> {
    let ob = |priority: &str| ChangeObligation {
        id: priority.into(),
        kind: ObligationKind::CallerUpdate,
        priority: priority.into(),
        source_path: "s".into(),
        source_symbol: "f".into(),
        target_path: "t".into(),
        target_symbol: None,
        line: 1,
        reason: "check".into(),
        satisfied: false,
        contract_key: None,
    };
    let mut p = ContextPackV3 {
        inline_snippets: vec![],
        cochange_related: vec![],
        freshness: String::new(),
        coverage: "partial".into(),
        anchors: vec![],
        tiered_items: vec![],
        evidence_refs: vec![],
        unresolved_obligations: vec![ob("critical")],
        contract_peers: vec![],
        test_plan: ObligationTestPlan::default(),
        affected_files: vec![],
        estimated_bytes: 0,
        truncated: true,
        unknowns: vec![],
    };
    let budget = size(&mut p)?;
    p.unresolved_obligations.insert(0, ob("medium"));
    p.test_plan.modules.push("x".repeat(budget));
    fit(&mut p, budget, false)?;
    assert_eq!(p.unresolved_obligations, [ob("critical")]);
    Ok(())
}
#[test]
fn preserve_fit_keeps_critical_core_at_critical_budget() -> T3Result<()> {
    let ob = |id: &str, priority: &str| ChangeObligation {
        id: id.into(),
        kind: ObligationKind::CallerUpdate,
        priority: priority.into(),
        source_path: "source/module_for_obligation.rs".into(),
        source_symbol: "source_symbol_for_obligation".into(),
        target_path: "target/module_for_obligation.rs".into(),
        target_symbol: None,
        line: 7,
        reason: "check the critical caller update".into(),
        satisfied: false,
        contract_key: None,
    };
    let anchor = |i: usize| AnchorFact {
        match_line: None,
        id: format!("anchor-symbol-identifier-{i:02}-with-extra-padding"),
        rel_path: format!("src/module_path_for_anchor_{i:02}.rs"),
        qualified_name: format!("anchor_qualified_name_{i:02}_with_padding"),
        kind: "function".into(),
        line_start: 10,
        line_end: 20,
        caller_count: 0,
        callee_count: 0,
        score: 1.0,
    };
    let evref = |i: usize| EvidenceRef {
        id: format!("evidence-ref-identifier-{i:02}-with-padding"),
        rel_path: format!("src/module_path_for_evidence_{i:02}.rs"),
        file_sha: "a".repeat(64),
        line_start: 10,
        line_end: 20,
        reason: "anchor".into(),
        obligation_ids: vec![],
        stamp: format!("stamp-{i:02}-with-padding"),
    };
    let critical = ob("critical-obligation-id", "critical");
    let mut p = ContextPackV3 {
        inline_snippets: vec![],
        cochange_related: vec![],
        freshness: String::new(),
        coverage: "partial".into(),
        anchors: vec![anchor(0)],
        tiered_items: vec![],
        evidence_refs: vec![],
        unresolved_obligations: vec![critical.clone()],
        contract_peers: vec![],
        test_plan: ObligationTestPlan::default(),
        affected_files: vec![],
        estimated_bytes: 0,
        truncated: true,
        unknowns: vec![],
    };
    let budget = size(&mut p)?;
    // Excess anchors, a non-critical obligation, and four refs must be
    // shed before the last anchor or the critical obligation.
    p.anchors.extend((1..6).map(anchor));
    p.unresolved_obligations
        .push(ob("medium-obligation-id", "medium"));
    p.evidence_refs.extend((0..4).map(evref));
    fit(&mut p, budget, true)?;
    assert_eq!(
        p.anchors.len(),
        1,
        "last anchor must survive at critical budget: {:?}",
        p.anchors
    );
    assert_eq!(p.unresolved_obligations, [critical]);
    assert!(
        p.estimated_bytes <= budget,
        "over critical budget: {} > {budget}",
        p.estimated_bytes
    );
    Ok(())
}
