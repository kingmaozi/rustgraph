//! Bounded review evidence derived from pinned generations, without a repository-wide audit.
mod signals;
use super::*;
use crate::census::crate_bucket_for_path;
use crate::{AnchorProbe, CoChangeHit};
use rusqlite::OptionalExtension;
use std::cmp::Reverse;

fn default_review_brief_bytes() -> usize {
    4096
}
fn default_review_depth() -> u32 {
    2
}
fn default_min_cochange_commits() -> u32 {
    2
}
fn default_min_cochange_weight() -> f64 {
    0.25
}
fn default_review_max_tests() -> usize {
    8
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewBriefRequest {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub inline_snippets: bool,
    pub changes: Vec<ChangedRange>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub base_files: BTreeMap<String, String>,
    #[serde(default)]
    pub memory_anchors: Vec<AnchorProbe>,
    #[serde(default)]
    pub arch_rules: Option<ArchRuleSet>,
    #[serde(default = "default_review_brief_bytes")]
    pub budget_bytes: usize,
    #[serde(default = "default_review_depth")]
    pub max_depth: u32,
    #[serde(default = "default_min_cochange_commits")]
    pub min_cochange_commits: u32,
    #[serde(default = "default_min_cochange_weight")]
    pub min_cochange_weight: f64,
    #[serde(default = "default_review_max_tests")]
    pub max_tests: usize,
}
impl Default for ReviewBriefRequest {
    fn default() -> Self {
        Self {
            inline_snippets: false,
            changes: vec![],
            base_files: BTreeMap::new(),
            memory_anchors: vec![],
            arch_rules: None,
            budget_bytes: default_review_brief_bytes(),
            max_depth: default_review_depth(),
            min_cochange_commits: default_min_cochange_commits(),
            min_cochange_weight: default_min_cochange_weight(),
            max_tests: default_review_max_tests(),
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewCrossCrateCallee {
    pub rel_path: String,
    pub qualified_name: String,
    pub line: u32,
    pub signature: String,
    pub called_by: String,
}
fn is_zero(n: &usize) -> bool {
    *n == 0
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewChangedSymbol {
    pub rel_path: String,
    pub qualified_name: String,
    pub kind: String,
    pub change_type: SymbolChangeKind,
    pub line: u32,
    pub is_exported: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewCallerHit {
    pub rel_path: String,
    pub symbol: String,
    pub line: u32,
    pub target_symbol: String,
    pub depth: u32,
    pub edge_kind: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewSiblingHit {
    pub rel_path: String,
    pub symbol: String,
    pub line: u32,
    pub peer_of: String,
    pub reason: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewObligationHit {
    pub priority: String,
    pub kind: ObligationKind,
    pub target_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_symbol: Option<String>,
    pub line: u32,
    pub source_symbol: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract_key: Option<String>,
    pub reason: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewBriefOmitted {
    #[serde(skip)]
    pub extras: ReviewExtras,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cross_crate_callees: usize,
    pub changed_symbols: usize,
    pub unmodified_callers: usize,
    pub blast_siblings: usize,
    pub missed_cochange_peers: usize,
    pub unresolved_obligations: usize,
    pub incremental_arch_alerts: usize,
    pub suggested_tests: usize,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewBrief {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cross_crate_callees: Vec<ReviewCrossCrateCallee>,
    pub risk_level: String,
    pub baseline_degraded: bool,
    pub changed_symbols: Vec<ReviewChangedSymbol>,
    pub unmodified_callers: Vec<ReviewCallerHit>,
    pub blast_siblings: Vec<ReviewSiblingHit>,
    pub missed_cochange_peers: Vec<CoChangeHit>,
    pub unresolved_obligations: Vec<ReviewObligationHit>,
    pub incremental_arch_alerts: Vec<ArchViolation>,
    pub suggested_tests: Vec<String>,
    pub estimated_bytes: usize,
    pub truncated: bool,
    #[serde(flatten, with = "brief_tail")]
    pub omitted_counts: ReviewBriefOmitted,
}

// Keep exhaustive ReviewBrief literals source-compatible. The defaulted
// tail owns extensions, but their wire fields live beside omittedCounts.
#[derive(Debug, Clone, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewExtras {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audit_hints: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inline_snippets: Vec<EvidenceSnippet>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub snippet_changes: BTreeMap<String, u32>,
    #[serde(skip)]
    pub(crate) diff_hunks: String,
    #[serde(skip)]
    pub(crate) extra_snippets: Vec<(EvidenceSnippet, String)>,
}
impl PartialEq for ReviewExtras {
    fn eq(&self, other: &Self) -> bool {
        self.audit_hints == other.audit_hints
            && self.inline_snippets == other.inline_snippets
            && self.snippet_changes == other.snippet_changes
    }
}
impl std::ops::DerefMut for ReviewBrief {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.omitted_counts.extras
    }
}
impl std::ops::Deref for ReviewBrief {
    type Target = ReviewExtras;
    fn deref(&self) -> &Self::Target {
        &self.omitted_counts.extras
    }
}
mod brief_tail {
    use super::*;
    #[derive(Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Tail<C, E> {
        omitted_counts: C,
        #[serde(flatten)]
        extras: E,
    }
    pub(super) fn serialize<S: serde::Serializer>(
        counts: &ReviewBriefOmitted,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        Tail {
            omitted_counts: counts,
            extras: &counts.extras,
        }
        .serialize(s)
    }
    pub(super) fn deserialize<'de, D: serde::Deserializer<'de>>(
        d: D,
    ) -> Result<ReviewBriefOmitted, D::Error> {
        let Tail {
            mut omitted_counts,
            extras,
        } = Tail::<ReviewBriefOmitted, ReviewExtras>::deserialize(d)?;
        omitted_counts.extras = extras;
        Ok(omitted_counts)
    }
}
type Files = BTreeMap<String, Vec<SymbolHit>>;
// Hunk context can include unchanged declarations. Reuse the comparison's
// live identities for both sibling exclusion and function-level limits.
fn modified_ids<'a>(files: &'a Files, facts: &[ReviewChangedSymbol]) -> HashSet<&'a str> {
    let live_fact_keys: HashSet<_> = facts
        .iter()
        .filter(|f| f.change_type != SymbolChangeKind::Deleted)
        .map(|f| {
            (
                f.rel_path.as_str(),
                f.qualified_name.as_str(),
                f.kind.as_str(),
                f.line,
            )
        })
        .collect();
    files
        .values()
        .flatten()
        .filter(|s| {
            live_fact_keys.contains(&(
                s.rel_path.as_str(),
                s.qualified_name.as_str(),
                s.kind.as_str(),
                s.line_start,
            ))
        })
        .map(|s| s.id.as_str())
        .collect()
}
fn peer_rank(path: &str) -> u8 {
    let p = path.to_ascii_lowercase();
    if [
        "contract",
        "schema",
        "migration",
        "manifest",
        "drift",
        "upgrade",
        "checklist",
        "workflow",
        "gate",
        "wire",
        "scripts/",
    ]
    .iter()
    .any(|k| p.contains(k))
    {
        0
    } else if is_test_rel_path(&p)
        || p.contains("test")
        || p.ends_with("cargo.toml")
        || p.ends_with("package.json")
    {
        1
    } else {
        2
    }
}
fn priority(s: &str) -> u8 {
    match s {
        "critical" => 0,
        "high" => 1,
        "medium" => 2,
        _ => 3,
    }
}
fn urgent(o: &ReviewObligationHit) -> bool {
    !guard_read(o) && priority(&o.priority) <= 1
}
fn order_for_budget(rows: &mut [ReviewObligationHit]) {
    rows.sort_by_key(|o| {
        let test = is_test_rel_path(&o.target_path);
        if guard_read(o) {
            (test, 1, 0)
        } else {
            let p = priority(&o.priority);
            (test, if p <= 1 { 0 } else { 2 }, p)
        }
    });
}
fn guard_read(o: &ReviewObligationHit) -> bool {
    o.kind == ObligationKind::CallerUpdate && o.reason.starts_with("guard field ")
}
fn obligation_key(o: &ReviewObligationHit) -> (u8, u8, bool, &str, u32, &Option<String>, &str) {
    use ObligationKind::*;
    (
        if guard_read(o) {
            5
        } else {
            priority(&o.priority) + 1
        },
        match o.kind {
            ContractConsumerUpdate => 0,
            ImplementorUpdate => 1,
            MemoryAnchorReview => 3,
            CallerUpdate => 2,
        },
        is_test_rel_path(&o.target_path),
        &o.target_path,
        o.line,
        &o.target_symbol,
        &o.source_symbol,
    )
}
// Keep the highest-priority witness for each consumer. A generated owner
// can span several lines, and a single line can mention many contract keys.
fn compact_consumers(rows: &mut Vec<ReviewObligationHit>) -> ReviewBriefOmitted {
    let mut omitted = ReviewBriefOmitted::default();
    // Keep the first contract witness critical. Repeated client files for
    // the same live RPC must not exhaust the budget ahead of local callers.
    let mut rpc_contracts = HashSet::new();
    // Guard witnesses are already ranked by strength and propagation depth.
    rows.sort_by_key(guard_read);
    let guards = rows.split_off(rows.partition_point(|o| !guard_read(o)));
    rows.sort_by(|a, b| obligation_key(a).cmp(&obligation_key(b)));
    for o in rows.iter_mut() {
        let repeated = o.kind == ObligationKind::ContractConsumerUpdate
            && o.contract_key.as_deref().is_some_and(|key| {
                key.starts_with("rpc:") && !rpc_contracts.insert((&o.source_symbol, key))
            });
        if o.reason.starts_with("rpc_dispatch at depth ") || repeated {
            o.priority = "medium".into();
        }
    }
    rows.sort_by(|a, b| {
        obligation_key(a)
            .cmp(&obligation_key(b))
            .then_with(|| a.reason.cmp(&b.reason))
    });
    // A breaking change needs each distinct caller identity. Ordinary
    // fan-out needs one witness per source, file, edge kind and depth.
    let mut first = HashMap::new();
    let mut counts = vec![1usize; rows.len()];
    for (i, o) in rows.iter().enumerate() {
        if o.kind != ObligationKind::CallerUpdate {
            continue;
        }
        let critical_target = (o.priority == "critical").then_some(&o.target_symbol);
        let key = (&o.target_path, &o.source_symbol, &o.reason, critical_target);
        let pos = *first.entry(key).or_insert(i);
        if pos != i {
            counts[pos] += 1;
            counts[i] = 0;
            omitted.unresolved_obligations += 1;
            omitted.unmodified_callers += usize::from(o.reason.contains(" at depth "));
        }
    }
    let mut counts = counts.into_iter();
    rows.retain_mut(|o| {
        let n = counts.next().unwrap_or(1);
        if n > 1 {
            o.reason.push_str(&format!(" (×{n} refs)"));
        }
        n > 0
    });
    let mut owners = HashMap::new();
    let mut locations = HashMap::new();
    let mut groups = BTreeMap::new();
    for (i, o) in rows.iter().enumerate() {
        if o.kind != ObligationKind::ContractConsumerUpdate {
            continue;
        }
        let path = o.target_path.as_str();
        let owner = if o
            .contract_key
            .as_deref()
            .is_some_and(|k| k.starts_with("rpc:"))
        {
            Some(o.source_symbol.as_str())
        } else {
            o.target_symbol
                .as_deref()
                .filter(|s| !s.is_empty())
                .or(o.contract_key.as_deref())
        };
        let index = owner
            .and_then(|name| owners.get(&(path, name)).copied())
            .or_else(|| locations.get(&(path, o.line)).copied())
            .unwrap_or(i);
        if let Some(name) = owner {
            owners.insert((path, name), index);
        }
        if o.line > 0 {
            locations.insert((path, o.line), index);
        }
        let (count, keys) = groups.entry(index).or_insert_with(|| (0, BTreeSet::new()));
        *count += 1;
        if let Some(key) = &o.contract_key {
            keys.insert(key.clone());
        }
    }
    let mut i = 0;
    rows.retain_mut(|o| {
        let index = i;
        i += 1;
        if o.kind != ObligationKind::ContractConsumerUpdate {
            return true;
        }
        let Some((count, mut keys)) = groups.remove(&index) else {
            return false;
        };
        if count > 1 {
            if let Some(key) = &o.contract_key {
                keys.remove(key);
            }
            let mut summary = format!("(×{count} refs)");
            for key in keys {
                if summary.len() + key.len() + 2 > 256 {
                    summary.push_str(" …");
                    break;
                }
                summary.push_str(", ");
                summary.push_str(&key);
            }
            o.reason = format!("{summary} {}", o.reason);
        }
        true
    });
    rows.extend(guards);
    omitted
}
fn caller_key(c: &ReviewCallerHit) -> (u32, bool, u8, &str, u32, &str, &str, &str) {
    (
        if c.edge_kind == "rpc_dispatch" {
            u32::MAX
        } else {
            c.depth
        },
        is_test_rel_path(&c.rel_path),
        match c.edge_kind.as_str() {
            "calls" | "call" => 0,
            "implements" | "extends" => 1,
            _ => 2,
        },
        &c.rel_path,
        c.line,
        &c.symbol,
        &c.target_symbol,
        &c.edge_kind,
    )
}
fn callers(obs: &[ReviewObligationHit]) -> Vec<ReviewCallerHit> {
    let mut hits = vec![];
    for o in obs.iter().filter(|o| {
        matches!(
            o.kind,
            ObligationKind::CallerUpdate | ObligationKind::ImplementorUpdate
        )
    }) {
        // impact_between encodes the BFS witness as "<edge_kind> at depth <n>".
        if let Some((edge, depth)) = o.reason.split_once(" at depth ")
            && let Some(depth) = depth.split_whitespace().next().and_then(|v| v.parse().ok())
        {
            hits.push(ReviewCallerHit {
                rel_path: o.target_path.clone(),
                symbol: o.target_symbol.clone().unwrap_or_default(),
                line: o.line,
                target_symbol: o.source_symbol.clone(),
                depth,
                edge_kind: edge.into(),
            });
        }
    }
    hits.sort_by(|a, b| caller_key(a).cmp(&caller_key(b)));
    hits.dedup();
    hits
}
/// Build a deterministic JSON brief. The byte limit includes counters and framing.
pub fn review_brief(
    head: ContextView<'_>,
    base: Option<ContextView<'_>>,
    req: &ReviewBriefRequest,
) -> T3Result<ReviewBrief> {
    review_brief_with_metadata_limit(head, base, req, usize::MAX)
}

/// Retain the single-file JSON summary size while expanding the source budget.
pub fn compact_review_brief(
    head: ContextView<'_>,
    req: &ReviewBriefRequest,
) -> T3Result<ReviewBrief> {
    review_brief_with_metadata_limit(head, None, req, inline::metadata_budget(6144, true, 38))
}

fn review_brief_with_metadata_limit(
    head: ContextView<'_>,
    base: Option<ContextView<'_>>,
    req: &ReviewBriefRequest,
    metadata_limit: usize,
) -> T3Result<ReviewBrief> {
    let _head = pin(head)?;
    let _base = base.map(pin).transpose()?;
    let mut changes = req.changes.clone();
    let mut paths = BTreeSet::new();
    for c in &mut changes {
        c.rel_path = checked_rel_path(&c.rel_path)?;
        paths.insert(c.rel_path.clone());
        if let DiffChangeKind::Renamed { from } = &mut c.kind {
            *from = checked_rel_path(from)?;
            paths.insert(from.clone());
        }
    }
    let paths: Vec<_> = paths.into_iter().collect();
    let defaults = ArchRuleSet {
        check_build_rs_rerun: paths
            .iter()
            .any(|p| p == "build.rs" || p.ends_with("/build.rs")),
        max_cycles: base.map(|_| 0),
        check_new_cycles_only: true,
        ..Default::default()
    };
    let rules = req.arch_rules.as_ref().unwrap_or(&defaults);
    let mut impact_changes = changes.clone();
    for c in &mut impact_changes {
        if c.old_line_start > 0 && c.old_line_end.saturating_add(1) == c.old_line_start {
            c.old_line_end = 0;
        } else if c.old_line_start == 0 && c.old_line_end > 0 {
            c.old_line_start = 1;
        }
        if c.new_line_start > 0 && c.new_line_end.saturating_add(1) == c.new_line_start {
            c.new_line_end = 0;
        } else if c.new_line_start == 0 && c.new_line_end > 0 {
            c.new_line_start = 1;
        }
    }
    let (report, base_exports) = obligations::impact_between_with_exports(
        base,
        head,
        &ImpactBetweenRequest {
            changes: impact_changes,
            base_files: req.base_files.clone(),
            memory_anchors: req.memory_anchors.clone(),
            max_depth: req.max_depth.clamp(1, 4),
            max_obligations: usize::MAX,
            max_tests: req.max_tests,
            ..Default::default()
        },
        false,
        base.is_none() && !req.base_files.is_empty() && rules.public_api_baseline.is_none(),
    )?;
    let mut peers = cochange_peers(head, &paths, 64)?;
    peers.retain(|p| {
        p.co_commits >= req.min_cochange_commits
            && p.weight >= req.min_cochange_weight
            && paths.binary_search(&p.peer_path).is_err()
    });
    peers.sort_by(|a, b| {
        peer_rank(&a.peer_path)
            .cmp(&peer_rank(&b.peer_path))
            .then_with(|| b.weight.total_cmp(&a.weight))
            .then_with(|| {
                (Reverse(a.co_commits), &a.peer_path).cmp(&(Reverse(b.co_commits), &b.peer_path))
            })
    });
    let mut obs: Vec<_> = report
        .unresolved_obligations
        .into_iter()
        .map(|o| ReviewObligationHit {
            kind: o.kind,
            priority: o.priority,
            target_path: o.target_path,
            target_symbol: o.target_symbol,
            line: o.line,
            source_symbol: o.source_symbol,
            contract_key: o.contract_key,
            reason: o.reason,
        })
        .collect();
    let changed_symbols: Vec<_> = report
        .changed_symbols
        .into_iter()
        .map(|s| ReviewChangedSymbol {
            rel_path: s.rel_path,
            qualified_name: s.qualified_name,
            kind: s.kind,
            change_type: s.change_type,
            line: s.new_line_start.or(s.old_line_start).unwrap_or(1),
            is_exported: s.is_exported,
        })
        .collect();
    let (alerts, siblings, cross_crate_callees, signals, selected, diff_hunks) =
        with_adapter(head, |a| {
            let files = paths
                .iter()
                .map(|p| Ok((p.clone(), a.symbols_in_file(p)?)))
                .collect::<T3Result<Files>>()?;
            let modified_ids = modified_ids(&files, &changed_symbols);
            let mut alerts = topology(a, base, &paths, rules)?;
            alerts.extend(file_alerts(
                head,
                a,
                base,
                &base_exports,
                &files,
                &modified_ids,
                rules,
            )?);
            for v in &mut alerts {
                v.severity = if rules.advisory_mode {
                    "advisory"
                } else {
                    "error"
                }
                .into();
            }
            let diff_hunks = if req.inline_snippets && !req.base_files.is_empty() {
                collect_diff_hunks(head, a, &files, &changed_symbols, &changes, &req.base_files)?
            } else {
                String::new()
            };
            Ok((
                alerts,
                siblings(a, &files, &modified_ids)?,
                cross_callees(a, &files, &modified_ids, &mut obs)?,
                signals::collect(head, a, &files, &changed_symbols, &changes, &req.base_files)?,
                if req.inline_snippets {
                    review_refs(a, &files, &modified_ids, &changed_symbols, &changes)?
                } else {
                    Vec::new()
                },
                diff_hunks,
            ))
        })?;
    let omitted_counts = compact_consumers(&mut obs);
    let risk_level = if !alerts.is_empty() || report.risk_level == "high" {
        "high"
    } else if !siblings.is_empty() || !peers.is_empty() || !obs.is_empty() {
        "medium"
    } else if changed_symbols.is_empty() {
        "unknown"
    } else {
        &report.risk_level
    };
    let mut tests = vec![];
    for p in report
        .test_plan
        .selected_tests
        .into_iter()
        .map(|t| t.rel_path)
        .chain(
            peers
                .iter()
                .filter(|p| is_test_rel_path(&p.peer_path))
                .map(|p| p.peer_path.clone()),
        )
    {
        if tests.len() >= req.max_tests {
            break;
        }
        if !tests.contains(&p) {
            tests.push(p);
        }
    }
    let all_changed = changed_symbols.clone();
    let mut brief = ReviewBrief {
        cross_crate_callees,
        risk_level: risk_level.into(),
        baseline_degraded: report.baseline_degraded,
        changed_symbols,
        unmodified_callers: callers(&obs),
        blast_siblings: siblings,
        missed_cochange_peers: peers,
        unresolved_obligations: obs,
        incremental_arch_alerts: alerts,
        suggested_tests: tests,
        estimated_bytes: 0,
        truncated: false,
        omitted_counts,
    };
    let max_cap = if req.inline_snippets { 16384 } else { 8192 };
    let budget = req.budget_bytes.clamp(512, max_cap);
    let mut refs = Vec::new();
    for (r, line) in selected {
        if budget >= 3000 {
            brief.snippet_changes.insert(r.id.clone(), line);
        }
        refs.push(r);
    }
    // Large briefs reserve space for the selected source first. Return unused
    // space to callers and obligations instead of truncating a short review.
    let reserve_source = budget > 8192 && !refs.is_empty() && metadata_limit >= budget;
    if reserve_source {
        let percent = 30 + 10 * refs.len().saturating_sub(1);
        let floor = inline::metadata_budget(budget, true, percent);
        let occupied = brief.sync_bytes()?.min(floor);
        // Reserve bounded independent space for audit hints before
        // allocating source: fit() adds metadata back up to its target,
        // so without the reserve it would fill the budget and starve
        // hints, while attaching hints first at usize::MAX let fit()
        // evict callers/obligations/breaking exports/alerts for them.
        // attach(budget) after the fit only ever drops a non-breaking
        // changed symbol or the hint itself.
        const HINT_RESERVE: usize = 2048;
        brief.inline_snippets =
            inline::read_shared(head, &refs, budget.saturating_sub(occupied + HINT_RESERVE))?;
        brief.fit(budget - HINT_RESERVE)?;
        signals.attach(&mut brief, budget)?;
        brief.fit(budget)?;
    } else {
        let hint_reserve = signals.reserve_bytes().min(budget / 4);
        let target = budget.saturating_sub(hint_reserve).max(budget.min(512));
        let metadata = inline::metadata_budget(target, req.inline_snippets, 38).min(metadata_limit);
        brief.fit(metadata)?;
        signals.attach(&mut brief, budget)?;
        if !refs.is_empty() {
            brief.inline_snippets =
                inline::read_shared(head, &refs, budget.saturating_sub(brief.estimated_bytes))?;
        }
    }
    order_for_budget(&mut brief.unresolved_obligations);
    if !refs.is_empty() {
        let extras = &mut brief.omitted_counts.extras;
        extras
            .snippet_changes
            .retain(|id, _| extras.inline_snippets.iter().any(|s| s.id == *id));
        brief.sync_bytes()?;
    }
    brief.diff_hunks = diff_hunks;
    if req.inline_snippets && req.budget_bytes >= 8192 {
        brief.extra_snippets = collect_extra_snippets(head, &brief, &all_changed)?;
    }
    Ok(brief)
}

fn alert(
    rule: &str,
    message: String,
    module: Option<&str>,
    path: Option<&str>,
    symbol: Option<&str>,
) -> ArchViolation {
    ArchViolation {
        rule: rule.into(),
        severity: String::new(),
        message,
        module: module.map(String::from),
        rel_path: path.map(String::from),
        symbol: symbol.map(String::from),
    }
}
fn deps(a: &dyn ContextAdapter) -> T3Result<BTreeSet<(String, String)>> {
    Ok(a.module_dependencies()?
        .into_iter()
        .map(|(x, y, _)| (x, y))
        .collect())
}
fn included(r: &ArchRuleSet, p: &str) -> bool {
    !r.exclude_path_prefixes
        .iter()
        .any(|prefix| p.starts_with(prefix))
}
fn topology(
    a: &dyn ContextAdapter,
    base: Option<ContextView<'_>>,
    paths: &[String],
    r: &ArchRuleSet,
) -> T3Result<Vec<ArchViolation>> {
    let modules: BTreeSet<_> = paths
        .iter()
        .filter(|p| included(r, p))
        .map(|p| module_bucket_for_path(p))
        .collect();
    let mut out = vec![];
    if modules.is_empty() {
        return Ok(out);
    }
    if !r.forbidden_deps.is_empty() {
        let old = base
            .map(|v| with_adapter(v, deps))
            .transpose()?
            .unwrap_or_default();
        for (from, to) in deps(a)?.difference(&old) {
            if (modules.contains(from) || (base.is_some() && modules.contains(to)))
                && let Some(rule) = r.forbidden_deps.iter().find(|d| {
                    arch_rules::prefix(from, &d.from_module) && arch_rules::prefix(to, &d.to_module)
                })
            {
                out.push(alert(
                    "forbidden_dep",
                    format!("{from} -> {to}: {}", rule.reason),
                    Some(from),
                    None,
                    None,
                ));
            }
        }
    }
    if let Some(max) = r.max_cycles
        && (base.is_some() || !r.check_new_cycles_only)
    {
        let old = base
            .map(|v| with_adapter(v, |a| a.cycles()))
            .transpose()?
            .unwrap_or_default();
        let components: HashMap<_, _> = old
            .into_iter()
            .enumerate()
            .flat_map(|(i, c)| c.modules.into_iter().map(move |m| (m, i)))
            .collect();
        let mut members = BTreeSet::new();
        let mut count = 0;
        for c in a.cycles()? {
            if !c.modules.iter().any(|m| modules.contains(m)) {
                continue;
            }
            // A subset of one previous SCC has no new mutual reachability.
            if let Some(id) = c.modules.first().and_then(|m| components.get(m))
                && c.modules.iter().all(|m| components.get(m) == Some(id))
            {
                continue;
            }
            count += 1;
            members.extend(c.modules);
        }
        if count > max {
            for m in members {
                out.push(alert(
                    "cycles",
                    format!("{m} participates in a dependency cycle"),
                    Some(&m),
                    None,
                    None,
                ));
            }
        }
    }
    Ok(out)
}
fn exports(
    a: &dyn ContextAdapter,
    path: &str,
    syms: &[SymbolHit],
) -> T3Result<Vec<ExportedApiEntry>> {
    let mut fps = a.file_fingerprints(path, syms)?;
    Ok(syms
        .iter()
        .filter(|s| s.is_exported)
        .map(|s| ExportedApiEntry {
            rel_path: path.into(),
            qualified_name: s.qualified_name.clone(),
            kind: s.kind.clone(),
            sig_fp: fps.remove(&s.id).unwrap_or_default().0,
        })
        .collect())
}
pub(super) use crate::query::priority::is_test_symbol;

fn production_function(s: &SymbolHit) -> bool {
    matches!(s.kind.as_str(), "function" | "method") && !is_test_symbol(s)
}

// A plain compound field is weaker evidence than an explicit policy switch.
fn guard_strength(name: &str) -> Option<bool> {
    let normalized = crate::store::split_identifier_tokens(name);
    let mut words = normalized.split_ascii_whitespace();
    let first = words.next()?;
    let last = words.next_back().unwrap_or(first);
    if matches!(
        last,
        "id" | "ids"
            | "path"
            | "paths"
            | "text"
            | "name"
            | "url"
            | "key"
            | "hash"
            | "sha"
            | "time"
            | "ms"
            | "at"
            | "ts"
            | "count"
            | "len"
            | "bytes"
            | "json"
            | "title"
            | "summary"
            | "label"
            | "goals"
            | "commands"
            | "reasons"
    ) {
        return None;
    }
    let explicit = matches!(
        first,
        "is" | "has" | "should" | "can" | "allow" | "deny" | "force" | "strict" | "require"
    ) || matches!(
        last,
        "rejected" | "enabled" | "disabled" | "allowed" | "blocked" | "flag" | "mode" | "code"
    ) || normalized
        .split_ascii_whitespace()
        .any(|w| ["guard", "skip", "bypass"].iter().any(|p| w.starts_with(p)));
    (explicit || (name.len() >= 8 && first != last)).then_some(explicit)
}

fn guard_reads(
    a: &dyn ContextAdapter,
    sources: &[&SymbolHit],
    modified: &HashSet<&str>,
) -> T3Result<Vec<ReviewObligationHit>> {
    let mut functions: Vec<_> = sources
        .iter()
        .copied()
        .filter(|s| production_function(s))
        .collect();
    let mut direct = Vec::new();
    let mut callers = BTreeMap::<String, HashSet<String>>::new();
    let ids: Vec<_> = functions.iter().map(|s| s.id.clone()).collect();
    for batch in ids.chunks(64) {
        for e in a
            .batch_neighbors(batch, true, usize::MAX)?
            .into_values()
            .flatten()
        {
            if matches!(e.edge_kind.as_str(), "call" | "calls")
                && !modified.contains(e.src_symbol_id.as_str())
                && !is_test_rel_path(&e.src_rel_path)
            {
                callers
                    .entry(e.src_rel_path)
                    .or_default()
                    .insert(e.src_symbol_id);
            }
        }
    }
    for (path, ids) in callers {
        direct.extend(
            a.symbols_in_file(&path)?
                .into_iter()
                .filter(|s| ids.contains(&s.id) && production_function(s)),
        );
    }
    functions.extend(&direct);
    let mut fields = BTreeMap::<String, BTreeMap<String, Vec<&SymbolHit>>>::new();
    let ids: Vec<_> = functions.iter().map(|s| s.id.clone()).collect();
    for (seeds, chunk) in functions.chunks(64).zip(ids.chunks(64)) {
        let mut edges = a.batch_neighbors(chunk, false, usize::MAX)?;
        for (src, id) in seeds.iter().zip(chunk) {
            for e in edges.remove(id).unwrap_or_default() {
                if e.edge_kind == "references"
                    && let (Some(path), Some(field)) = (e.dst_rel_path, e.dst_symbol_id)
                {
                    fields
                        .entry(path)
                        .or_default()
                        .entry(field)
                        .or_default()
                        .push(*src);
                }
            }
        }
    }
    let mut hits = vec![];
    let mut tests = HashMap::new();
    for (path, ids) in fields {
        for field in a.symbols_in_file(&path)? {
            let Some(origins) = ids.get(&field.id) else {
                continue;
            };
            if field.kind != "field" || is_test_symbol(&field) {
                continue;
            }
            let Some(strong) = guard_strength(&field.name) else {
                continue;
            };
            let incoming = a.batch_neighbors(std::slice::from_ref(&field.id), true, usize::MAX)?;
            let reads = incoming.values().flatten().filter(|e| {
                e.edge_kind == "references"
                    && e.dst_symbol_id.as_ref() == Some(&field.id)
                    && !is_test_rel_path(&e.src_rel_path)
            });
            if reads
                .clone()
                .map(|e| &e.src_rel_path)
                .collect::<HashSet<_>>()
                .len()
                > 10
            {
                continue;
            }
            for e in reads {
                if modified.contains(e.src_symbol_id.as_str()) {
                    continue;
                }
                if !tests.contains_key(&e.src_rel_path) {
                    let symbols = a.symbols_in_file(&e.src_rel_path)?;
                    tests.insert(
                        e.src_rel_path.clone(),
                        symbols
                            .into_iter()
                            .filter(is_test_symbol)
                            .map(|s| s.id)
                            .collect::<HashSet<_>>(),
                    );
                }
                if tests[&e.src_rel_path].contains(&e.src_symbol_id) {
                    continue;
                }
                let Some(origin) = origins
                    .iter()
                    .copied()
                    .find(|s| s.rel_path != e.src_rel_path)
                else {
                    continue;
                };
                let via = !modified.contains(origin.id.as_str());
                let mut reason = format!("guard field {} cross-file read", field.name);
                if via {
                    reason.push_str(" via ");
                    reason.push_str(&origin.qualified_name);
                }
                hits.push((
                    !strong,
                    via,
                    field.id.clone(),
                    ReviewObligationHit {
                        kind: ObligationKind::CallerUpdate,
                        priority: "high".into(),
                        target_path: e.src_rel_path.clone(),
                        target_symbol: Some(e.src_name.clone()),
                        line: e.line,
                        source_symbol: origin.qualified_name.clone(),
                        contract_key: None,
                        reason,
                    },
                ));
            }
        }
    }
    hits.sort_by(|(weak, via, id, x), (w, v, j, y)| {
        (weak, via, &x.target_path, x.line, id, &x.target_symbol).cmp(&(
            w,
            v,
            &y.target_path,
            y.line,
            j,
            &y.target_symbol,
        ))
    });
    hits.dedup_by(|(_, _, i, x), (_, _, j, y)| {
        i == j
            && x.target_path == y.target_path
            && x.line == y.line
            && x.target_symbol == y.target_symbol
    });
    Ok(hits.into_iter().take(4).map(|(_, _, _, o)| o).collect())
}
fn cross_callees(
    a: &dyn ContextAdapter,
    files: &Files,
    modified: &HashSet<&str>,
    obs: &mut Vec<ReviewObligationHit>,
) -> T3Result<Vec<ReviewCrossCrateCallee>> {
    let sources: Vec<_> = files
        .values()
        .flatten()
        .filter(|s| modified.contains(s.id.as_str()))
        .collect();
    let ids: Vec<_> = sources.iter().map(|s| s.id.clone()).collect();
    let mut targets: BTreeMap<String, HashMap<String, &str>> = BTreeMap::new();
    for (batch, seeds) in ids.chunks(64).zip(sources.chunks(64)) {
        let mut edges = a.batch_neighbors(batch, false, 2049)?;
        for src in seeds {
            let origin = crate_bucket_for_path(&src.rel_path);
            for edge in edges.remove(&src.id).unwrap_or_default() {
                if let (Some(id), Some(path)) = (edge.dst_symbol_id, edge.dst_rel_path)
                    && origin != crate_bucket_for_path(&path)
                {
                    let caller = src.qualified_name.as_str();
                    targets
                        .entry(path)
                        .or_default()
                        .entry(id)
                        .and_modify(|old| *old = caller.min(*old))
                        .or_insert(caller);
                }
            }
        }
    }
    obs.extend(guard_reads(a, &sources, modified)?);
    let mut rows = vec![];
    for (path, ids) in targets {
        for dst in a.symbols_in_file(&path)? {
            if let Some(caller) = ids.get(&dst.id)
                && !dst.signature.is_empty()
            {
                rows.push(ReviewCrossCrateCallee {
                    rel_path: dst.rel_path,
                    qualified_name: dst.qualified_name,
                    line: dst.line_start,
                    signature: dst.signature,
                    called_by: (*caller).into(),
                });
            }
        }
    }
    rows.sort_by(|a, b| {
        (&a.rel_path, a.line, &a.qualified_name, &a.called_by).cmp(&(
            &b.rel_path,
            b.line,
            &b.qualified_name,
            &b.called_by,
        ))
    });
    rows.dedup_by(|a, b| {
        a.rel_path == b.rel_path && a.line == b.line && a.qualified_name == b.qualified_name
    });
    Ok(rows)
}

fn file_alerts(
    head: ContextView<'_>,
    a: &dyn ContextAdapter,
    base: Option<ContextView<'_>>,
    base_exports: &[ExportedApiEntry],
    files: &Files,
    modified_ids: &HashSet<&str>,
    r: &ArchRuleSet,
) -> T3Result<Vec<ArchViolation>> {
    let mut out = arch_rules::build_alerts(a, r, |p| files.contains_key(p) && included(r, p))?;
    let old = if let Some(api) = &r.public_api_baseline {
        api.exported_symbols
            .iter()
            .filter_map(|s| {
                let rel_path = normalize_rel_path(&s.rel_path);
                (files.contains_key(&rel_path) && included(r, &rel_path)).then(|| {
                    ExportedApiEntry {
                        rel_path,
                        ..s.clone()
                    }
                })
            })
            .collect()
    } else if let Some(v) = base {
        with_adapter(v, |before| {
            let mut old = vec![];
            for path in files.keys().filter(|p| included(r, p)) {
                old.extend(exports(before, path, &before.symbols_in_file(path)?)?);
            }
            Ok(old)
        })?
    } else {
        base_exports
            .iter()
            .filter(|s| files.contains_key(&s.rel_path) && included(r, &s.rel_path))
            .cloned()
            .collect()
    };
    let mut current = BTreeMap::new();
    let store_has_files = match head {
        ContextView::Store(g) if r.max_file_lines.is_some() => has_table(&g.conn, "cg_files")?,
        _ => false,
    };
    let resident_lines = match (head, r.max_file_lines) {
        (ContextView::Resident(s), Some(_)) => s.file_lines(),
        _ => BTreeMap::new(),
    };
    for (p, syms) in files.iter().filter(|(p, _)| included(r, p)) {
        if !old.is_empty() {
            for s in exports(a, p, syms)? {
                current
                    .entry((s.rel_path, s.qualified_name, s.kind))
                    .or_insert_with(BTreeSet::new)
                    .insert(s.sig_fp);
            }
        }
        if let Some(limit) = r.max_cross_crate_fanout {
            for s in syms.iter().filter(|s| modified_ids.contains(s.id.as_str())) {
                out.extend(arch_rules::fanout(a, s, limit)?);
            }
        }
        let mut check = |rule: &str, value: u32, limit: Option<u32>, name: Option<&str>| {
            if let Some(max) = limit
                && value > max
            {
                out.push(alert(
                    rule,
                    format!("{value} exceeds {max}"),
                    None,
                    Some(p),
                    name,
                ));
            }
        };
        if r.max_file_lines.is_some() {
            let lines = match head {
                ContextView::Resident(_) => resident_lines.get(p).copied(),
                ContextView::Store(_) if !store_has_files => None,
                ContextView::Store(g) => {
                    let wt = &g.storage_wt();
                    let sql = format!(
                        "SELECT line_count FROM cg_files f WHERE rel_path=?2 AND {}",
                        VisibleScope::for_conn(&g.conn, wt)?.file_visible("f", 1, true)
                    );
                    g.conn
                        .prepare_cached(&sql)
                        .map_err(sqlite_err)?
                        .query_row(params![wt, p], |row| row.get(0))
                        .optional()
                        .map_err(sqlite_err)?
                }
            };
            if let Some(n) = lines {
                check("max_file_lines", n, r.max_file_lines, None);
            }
        }
        if r.max_fn_lines.is_some() || r.max_params.is_some() {
            for s in syms.iter().filter(|s| {
                matches!(s.kind.as_str(), "function" | "method")
                    && modified_ids.contains(s.id.as_str())
            }) {
                check(
                    "max_fn_lines",
                    s.line_span,
                    r.max_fn_lines,
                    Some(&s.qualified_name),
                );
                check(
                    "max_params",
                    s.param_count,
                    r.max_params,
                    Some(&s.qualified_name),
                );
            }
        }
    }
    for s in old {
        let key = (s.rel_path, s.qualified_name, s.kind);
        let msg = match current.get(&key) {
            None => "export deleted",
            Some(fps) if s.sig_fp.is_some() && !fps.contains(&s.sig_fp) => {
                "export signature changed"
            }
            _ => continue,
        };
        out.push(alert(
            "public_api_guard",
            msg.into(),
            None,
            Some(&key.0),
            Some(&key.1),
        ));
    }
    Ok(out)
}

fn roots(name: &str) -> Vec<String> {
    let mut words = vec![];
    let mut word = String::new();
    for ch in name.chars() {
        if (!ch.is_alphanumeric() || ch.is_uppercase()) && !word.is_empty() {
            words.push(std::mem::take(&mut word));
        }
        if ch.is_alphanumeric() {
            word.push(ch.to_ascii_lowercase());
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}
fn paired(a: &[String], b: &[String]) -> bool {
    let strong = |x: Option<&String>, y: Option<&String>| {
        x == y && x.is_some_and(|s| s.chars().count() >= 4)
    };
    strong(a.first(), b.first())
        || strong(a.last(), b.last())
        || a.iter()
            .filter(|w| b.contains(w))
            .collect::<BTreeSet<_>>()
            .len()
            >= 2
}
fn siblings(
    a: &dyn ContextAdapter,
    files: &Files,
    modified_ids: &HashSet<&str>,
) -> T3Result<Vec<ReviewSiblingHit>> {
    let mut parent_cache = HashMap::new();
    let mut owners = HashMap::new();
    let mut extra = Files::new();
    let mut name_roots = HashMap::new();
    let mut prefix_hits = HashMap::new();
    let mut best = BTreeMap::new();
    let seeds: Vec<_> = files
        .values()
        .flatten()
        .filter(|s| modified_ids.contains(s.id.as_str()))
        .collect();
    let ids: Vec<_> = seeds.iter().map(|s| s.id.clone()).collect();
    let mut edges = HashMap::new();
    for batch in ids.chunks(64) {
        edges.extend(a.batch_neighbors(batch, false, 64)?);
    }
    for seed in seeds {
        let words = roots(&seed.name);
        let module = module_bucket_for_path(&seed.rel_path);
        let parents = parent_types_for_symbol(a, seed, &mut parent_cache, &mut owners)?;
        let mut candidates = BTreeMap::new();
        let mut paths = BTreeSet::from([seed.rel_path.clone()]);
        let mut shared = HashSet::new();
        for parent in &parents {
            for e in a.callers(parent, 1, MAX_SIBLING_CANDIDATES)? {
                if matches!(e.edge_kind.as_str(), "extends" | "implements") {
                    paths.insert(e.src_rel_path);
                }
            }
        }
        let callees: Vec<_> = edges
            .get(&seed.id)
            .into_iter()
            .flatten()
            .filter(|e| matches!(e.edge_kind.as_str(), "calls" | "call"))
            .filter_map(|e| e.dst_symbol_id.clone())
            .collect();
        if !callees.is_empty() {
            for e in a
                .batch_neighbors(&callees, true, MAX_SIBLING_CANDIDATES)?
                .into_values()
                .flatten()
            {
                if matches!(e.edge_kind.as_str(), "calls" | "call") {
                    paths.insert(e.src_rel_path);
                    shared.insert(e.src_symbol_id);
                }
            }
        }
        // Borrow cached file symbols. A large diff visits the same file for
        // many seeds, while only a few of those candidates become hits.
        for p in &paths {
            if !files.contains_key(p) && !extra.contains_key(p) {
                extra.insert(p.clone(), a.symbols_in_file(p)?);
            }
        }
        for p in &paths {
            for s in files.get(p).unwrap_or_else(|| &extra[p]) {
                if !modified_ids.contains(s.id.as_str())
                    && s.kind == seed.kind
                    && same_lang_family(&s.lang, &seed.lang)
                {
                    candidates.insert(s.id.clone(), std::borrow::Cow::Borrowed(s));
                }
            }
        }
        for s in a.resolve(&seed.name)? {
            if s.name == seed.name {
                candidates.insert(s.id.clone(), std::borrow::Cow::Owned(s));
            }
        }
        if words.len() > 1
            && let Some(prefix) = words.first().filter(|w| w.len() >= 4)
        {
            let key = (prefix.clone(), seed.kind.clone());
            if !prefix_hits.contains_key(&key) {
                prefix_hits.insert(key.clone(), a.search(prefix, None, Some(&seed.kind), 50)?);
            }
            for s in &prefix_hits[&key] {
                if module_bucket_for_path(&s.rel_path) == module {
                    candidates.insert(s.id.clone(), std::borrow::Cow::Borrowed(s));
                }
            }
        }
        for s in candidates.into_values() {
            if modified_ids.contains(s.id.as_str())
                || s.kind != seed.kind
                || !same_lang_family(&s.lang, &seed.lang)
            {
                continue;
            }
            let local =
                s.rel_path == seed.rel_path || module_bucket_for_path(&s.rel_path) == module;
            let is_type = is_type_kind(&seed.kind);
            let same_owner = owner_prefix(&seed.qualified_name)
                .is_some_and(|owner| owner_prefix(&s.qualified_name) == Some(owner));
            let same_name = s.name == seed.name;
            let paired_name = paired(
                &words,
                name_roots
                    .entry(s.name.clone())
                    .or_insert_with(|| roots(&s.name)),
            );
            let heritage = (is_type || (!same_owner && (same_name || paired_name)))
                && !parents.is_empty()
                && !parents.is_disjoint(&parent_types_for_symbol(
                    a,
                    &s,
                    &mut parent_cache,
                    &mut owners,
                )?);
            let (anchor, reason) = if heritage {
                let weight = if is_type {
                    65
                } else if same_name {
                    75
                } else {
                    55
                };
                (weight, "shared parent")
            } else if same_name {
                (50, "same name")
            } else if local && paired_name {
                (35, "paired name")
            } else if shared.contains(&s.id) {
                (30, "shared callee")
            } else {
                continue;
            };
            let score =
                anchor + 10 * u32::from(local) + 5 * u32::from(s.param_count == seed.param_count);
            if score < 35 {
                continue;
            }
            let s = s.into_owned();
            let hit = ReviewSiblingHit {
                rel_path: s.rel_path,
                symbol: s.qualified_name,
                line: s.line_start,
                peer_of: seed.qualified_name.clone(),
                reason: reason.into(),
            };
            let rank = (
                Reverse(score),
                is_test_rel_path(&hit.rel_path),
                hit.rel_path.clone(),
                hit.line,
                hit.symbol.clone(),
                hit.peer_of.clone(),
            );
            if best.get(&s.id).is_none_or(|(prev, _)| rank < *prev) {
                best.insert(s.id, (rank, hit));
            }
        }
    }
    let mut hits: Vec<_> = best.into_values().collect();
    hits.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(hits.into_iter().map(|(_, h)| h).collect())
}

fn review_refs(
    a: &dyn ContextAdapter,
    files: &Files,
    modified: &HashSet<&str>,
    changed_symbols: &[ReviewChangedSymbol],
    changes: &[ChangedRange],
) -> T3Result<Vec<(EvidenceRef, u32)>> {
    let is_breaking = |s: &SymbolHit| {
        changed_symbols.iter().any(|c| {
            c.rel_path == s.rel_path
                && c.line == s.line_start
                && c.qualified_name == s.qualified_name
                && breaking(c)
        })
    };
    let symbol_tier = |s: &SymbolHit| -> u8 {
        let lines = s.line_end.saturating_sub(s.line_start) + 1;
        if is_breaking(s) {
            0
        } else if s.kind == "struct" && lines > 3 {
            1
        } else if matches!(s.kind.as_str(), "function" | "method") && lines > 3 {
            2
        } else if !matches!(s.kind.as_str(), "struct" | "function" | "method") && lines > 3 {
            3
        } else {
            4
        }
    };
    let mut candidates = Vec::new();
    for (path, symbols) in files {
        let mut changed = symbols
            .iter()
            .filter(|s| modified.contains(s.id.as_str()) && !is_test_symbol(s))
            .collect::<Vec<_>>();
        let snapshot = changed.clone();
        changed.retain(|s| {
            !snapshot.iter().any(|outer| {
                !std::ptr::eq(*outer, *s)
                    && outer.line_start <= s.line_start
                    && s.line_end <= outer.line_end
                    && ((outer.line_start, outer.line_end) != (s.line_start, s.line_end)
                        || (s.kind == "field" && outer.kind != "field")
                        || (s.kind == outer.kind && outer.id < s.id))
            })
        });
        changed.sort_by(|x, y| {
            (symbol_tier(x), x.line_start, &x.qualified_name).cmp(&(
                symbol_tier(y),
                y.line_start,
                &y.qualified_name,
            ))
        });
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
            candidates.push((symbol_tier(s), slot, s, line));
        }
    }
    if candidates.iter().any(|&(tier, _, _, _)| tier <= 2) {
        candidates.retain(|&(tier, _, _, _)| tier < 4);
    }
    candidates.sort_by(|x, y| {
        (x.0 > 2, x.1, x.0, &x.2.rel_path, x.2.line_start).cmp(&(
            y.0 > 2,
            y.1,
            y.0,
            &y.2.rel_path,
            y.2.line_start,
        ))
    });
    let mut out: Vec<(EvidenceRef, u32)> = Vec::new();
    for (_, _, s, line) in candidates {
        let Some(r) = inline::body(a, s, line, 100)? else {
            continue;
        };
        if out.iter().any(|(prev, _)| {
            prev.rel_path == r.rel_path
                && prev.line_start <= r.line_start
                && r.line_end <= prev.line_end
        }) {
            continue;
        }
        out.retain(|(prev, _)| {
            !(prev.rel_path == r.rel_path
                && r.line_start <= prev.line_start
                && prev.line_end <= r.line_end)
        });
        out.push((r, line));
        if out.len() == 4 {
            break;
        }
    }
    Ok(out)
}

const DIFF_HEADING: &str = "## Diff hunks\n";
const DIFF_LEGEND: &str = "_Diff legend: context lines without +/- are pre-existing in base; only + lines were added and - lines removed._\n";
const DIFF_SECTION_MAX: usize = 2200;
const DIFF_FRAGMENT_MAX: usize = 768;
const DIFF_ALIGN_CELL_LIMIT: usize = 262_144;
const DIFF_ALIGN_WORK_LIMIT: usize = DIFF_ALIGN_CELL_LIMIT * 8;
const EXTRAS_BLOCK_MAX: usize = 1800;
const OBLIGATIONS_SECTION_MAX: usize = 2000;
const CALLER_GUARD_SUMMARY_MAX: usize = 900;
const VERIFY_CHECKLIST: &str = "_Verify before BLOCK: (1) confirm defect is introduced by +/- diff (not pre-existing in base); (2) trace 1-hop caller filters/early-returns to prove reachability; (3) read full enclosing branch via read-evidence before asserting absence._";
const VERIFY_TAIL: &str = "_Verify upstream guards & branch reachability via ONE batched read_evidence call before reporting any defect; do NOT re-read already-shown ranges or report unverified hypotheses._";

#[derive(Clone, Copy, PartialEq, Eq)]
enum DiffLineKind {
    Context,
    Deleted,
    Added,
}

struct ChangeGroup {
    old_lo: usize,
    old_hi: usize,
    new_lo: usize,
    new_hi: usize,
}

struct RawDiffFragment {
    tier: u8,
    new_start: u32,
    old_start: u32,
    entries: Vec<(DiffLineKind, usize, String)>,
}

struct DiffFragment {
    tier: u8,
    new_start: u32,
    old_start: u32,
    text: String,
}

fn slice_bounds(len: usize, start: u32, end: u32) -> (usize, usize) {
    let clamp = |v: u32| usize::try_from(v).unwrap_or(len).min(len);
    if start == 0 && end == 0 {
        (0, 0)
    } else if start > 0 && end == start - 1 {
        let idx = clamp(start - 1);
        (idx, idx)
    } else if end == 0 || end < start {
        let idx = clamp(start);
        (idx, idx)
    } else {
        let lo = clamp(start.saturating_sub(1));
        let hi = clamp(end).max(lo);
        (lo, hi)
    }
}

fn align_range_changes(
    old_lines: &[&str],
    (old_lo, old_hi): (usize, usize),
    new_lines: &[&str],
    (new_lo, new_hi): (usize, usize),
    dp: &mut Vec<usize>,
) -> Vec<ChangeGroup> {
    let mut out = Vec::new();
    let mut stack = vec![(old_lo, old_hi, new_lo, new_hi)];
    let mut work_used = 0usize;
    while let Some((o0, o1, n0, n1)) = stack.pop() {
        let common_max = (o1 - o0).min(n1 - n0);
        let mut prefix = 0usize;
        while prefix < common_max && old_lines[o0 + prefix] == new_lines[n0 + prefix] {
            prefix += 1;
        }
        let mut suffix = 0usize;
        while prefix + suffix < common_max
            && old_lines[o1 - 1 - suffix] == new_lines[n1 - 1 - suffix]
        {
            suffix += 1;
        }
        let mo0 = o0 + prefix;
        let mo1 = o1 - suffix;
        let mn0 = n0 + prefix;
        let mn1 = n1 - suffix;
        let m_old = mo1 - mo0;
        let m_new = mn1 - mn0;
        if m_old == 0 && m_new == 0 {
            continue;
        }
        let area = m_old.saturating_mul(m_new);
        if m_old == 0
            || m_new == 0
            || area > DIFF_ALIGN_CELL_LIMIT
            || work_used.saturating_add(area) > DIFF_ALIGN_WORK_LIMIT
        {
            out.push(ChangeGroup {
                old_lo: mo0,
                old_hi: mo1,
                new_lo: mn0,
                new_hi: mn1,
            });
            continue;
        }
        work_used += area;
        dp.clear();
        dp.resize(m_new + 1, 0);
        let mut best_len = 0usize;
        let mut best_i = 0usize;
        let mut best_j = 0usize;
        for i in (0..m_old).rev() {
            let old_line = old_lines[mo0 + i];
            for j in 0..m_new {
                let run = if old_line == new_lines[mn0 + j] {
                    dp[j + 1] + 1
                } else {
                    0
                };
                dp[j] = run;
                if run > best_len || (run == best_len && run > 0 && (i, j) < (best_i, best_j)) {
                    best_len = run;
                    best_i = i;
                    best_j = j;
                }
            }
        }
        if best_len == 0 {
            out.push(ChangeGroup {
                old_lo: mo0,
                old_hi: mo1,
                new_lo: mn0,
                new_hi: mn1,
            });
        } else {
            let ro0 = mo0 + best_i + best_len;
            let rn0 = mn0 + best_j + best_len;
            if ro0 < mo1 || rn0 < mn1 {
                stack.push((ro0, mo1, rn0, mn1));
            }
            let lo1 = mo0 + best_i;
            let ln1 = mn0 + best_j;
            if mo0 < lo1 || mn0 < ln1 {
                stack.push((mo0, lo1, mn0, ln1));
            }
        }
    }
    out
}

fn format_diff_entry(
    out: &mut String,
    kind: DiffLineKind,
    line_no: usize,
    width: usize,
    text: &str,
) {
    use std::fmt::Write;
    match kind {
        DiffLineKind::Context => {
            let _ = writeln!(out, "{line_no}|  {text}");
        }
        DiffLineKind::Added => {
            let _ = writeln!(out, "{line_no}|+ {text}");
        }
        DiffLineKind::Deleted => {
            let _ = writeln!(out, "{:width$}|- {text}", "");
        }
    }
}

fn has_diff_change_line(chunk: &str) -> bool {
    chunk.lines().any(|line| {
        if line.starts_with("### ") {
            return false;
        }
        let Some((prefix, rest)) = line.split_once('|') else {
            return false;
        };
        !prefix.is_empty()
            && ((prefix.bytes().all(|b| b.is_ascii_digit()) && rest.starts_with("+ "))
                || (prefix.bytes().all(|b| b == b' ') && rest.starts_with("- ")))
    })
}

fn is_enclosing_header(trimmed: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "pub(crate) fn ",
        "pub(super) fn ",
        "pub async fn ",
        "pub const fn ",
        "pub fn ",
        "async fn ",
        "const fn ",
        "fn ",
        "async def ",
        "def ",
        "export async function ",
        "export function ",
        "function ",
        "export class ",
        "class ",
        "impl ",
        "if ",
        "match ",
        "switch ",
    ];
    PREFIXES.iter().any(|p| trimmed.starts_with(p))
}

fn leading_indent(line: &str) -> usize {
    line.bytes()
        .take_while(|b| matches!(b, b' ' | b'\t'))
        .count()
}

fn find_enclosing_guard_header(
    new_lines: &[&str],
    first_change_idx: usize,
    lead_lo: usize,
) -> Option<(usize, String)> {
    if lead_lo == 0 {
        return None;
    }
    let cur_line = new_lines.get(first_change_idx)?;
    let cur_indent = leading_indent(cur_line);
    if cur_indent == 0 {
        return None;
    }
    let stop = lead_lo.saturating_sub(80);
    for idx in (stop..lead_lo).rev() {
        let line = new_lines.get(idx)?;
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("//")
            || trimmed.starts_with('#')
            || trimmed.starts_with("/*")
            || trimmed.starts_with('*')
        {
            continue;
        }
        let indent = leading_indent(line);
        if indent < cur_indent && is_enclosing_header(trimmed) {
            let text = if line.len() > 100 {
                format!("{}...", truncate_utf8(line, 97))
            } else {
                (*line).to_owned()
            };
            return Some((idx + 1, text));
        }
    }
    None
}

fn build_diff_fragment_text(
    rel_path: &str,
    entries: &[(DiffLineKind, usize, String)],
    initial_max_line: usize,
) -> Option<String> {
    let first_change = entries
        .iter()
        .position(|(k, _, _)| !matches!(k, DiffLineKind::Context))?;
    let header = format!("### {rel_path}\n");
    if header.len() >= DIFF_FRAGMENT_MAX {
        return None;
    }
    let mut leading_ctx = Vec::new();
    let mut deletions = Vec::new();
    let mut additions = Vec::new();
    let mut trailing_ctx = Vec::new();
    for (idx, (kind, _, _)) in entries.iter().enumerate() {
        match kind {
            DiffLineKind::Context if idx < first_change => leading_ctx.push(idx),
            DiffLineKind::Context => trailing_ctx.push(idx),
            DiffLineKind::Deleted => deletions.push(idx),
            DiffLineKind::Added => additions.push(idx),
        }
    }
    let pairs = deletions.len().min(additions.len());
    let mut order = Vec::with_capacity(entries.len());
    for i in 0..pairs {
        order.push(deletions[i]);
        order.push(additions[i]);
    }
    order.extend_from_slice(&deletions[pairs..]);
    order.extend_from_slice(&additions[pairs..]);
    order.extend_from_slice(&leading_ctx);
    order.extend_from_slice(&trailing_ctx);

    let width0 = digits(initial_max_line.max(1));
    let mut used = header.len();
    let mut selected = vec![false; entries.len()];
    let mut line_buf = String::new();
    for idx in order {
        let (kind, n, ref text) = entries[idx];
        line_buf.clear();
        format_diff_entry(&mut line_buf, kind, n, width0, text);
        if used + line_buf.len() > DIFF_FRAGMENT_MAX {
            continue;
        }
        used += line_buf.len();
        selected[idx] = true;
    }
    let has_change = entries
        .iter()
        .enumerate()
        .any(|(i, (k, _, _))| selected[i] && !matches!(k, DiffLineKind::Context));
    if !has_change {
        return None;
    }
    let max_shown = entries
        .iter()
        .enumerate()
        .filter(|&(i, &(k, _, _))| selected[i] && !matches!(k, DiffLineKind::Deleted))
        .map(|(_, &(_, n, _))| n)
        .max()
        .unwrap_or(1);
    let actual_width = digits(max_shown.max(1));
    let mut out = String::with_capacity(used);
    out.push_str(&header);
    for (i, &(kind, n, ref text)) in entries.iter().enumerate() {
        if selected[i] {
            format_diff_entry(&mut out, kind, n, actual_width, text);
        }
    }
    Some(out)
}

fn fragment_tier(
    path: &str,
    files: &Files,
    changed: &[ReviewChangedSymbol],
    (diff_new_lo, diff_new_hi): (usize, usize),
    (old_lo, old_hi): (usize, usize),
) -> u8 {
    let (new_a, new_b) = if diff_new_lo < diff_new_hi {
        (
            u32::try_from(diff_new_lo)
                .unwrap_or(u32::MAX)
                .saturating_add(1),
            u32::try_from(diff_new_hi).unwrap_or(u32::MAX),
        )
    } else {
        let pt = u32::try_from(diff_new_lo).unwrap_or(u32::MAX);
        (pt, pt.saturating_add(1).max(1))
    };
    let (old_a, old_b) = if old_lo < old_hi {
        (
            u32::try_from(old_lo).unwrap_or(u32::MAX).saturating_add(1),
            u32::try_from(old_hi).unwrap_or(u32::MAX),
        )
    } else {
        let pt = u32::try_from(old_lo).unwrap_or(u32::MAX);
        (pt, pt.saturating_add(1).max(1))
    };
    let live_syms = files.get(path);
    let mut best = 4u8;
    for cs in changed.iter().filter(|cs| cs.rel_path == path) {
        let overlaps = if cs.change_type == SymbolChangeKind::Deleted {
            cs.line >= old_a && cs.line <= old_b
        } else {
            let (sym_lo, sym_hi) = live_syms
                .and_then(|list| {
                    list.iter().find(|s| {
                        s.qualified_name == cs.qualified_name
                            && s.kind == cs.kind
                            && s.line_start == cs.line
                    })
                })
                .map_or((cs.line, cs.line), |s| (s.line_start, s.line_end));
            sym_lo <= new_b && sym_hi >= new_a
        };
        if overlaps {
            let t = if cs.kind == "struct" {
                0
            } else if cs.change_type == SymbolChangeKind::SignatureChanged {
                1
            } else if matches!(cs.kind.as_str(), "function" | "method") {
                2
            } else {
                3
            };
            if t < best {
                best = t;
            }
        }
    }
    best
}

fn truncate_diff_at_line_boundary(body: &str, room: usize) -> &str {
    if room == 0 {
        return "";
    }
    let mut cut = if body.len() <= room {
        body
    } else {
        let bound = body.floor_char_boundary(room);
        match body[..bound].rfind('\n') {
            Some(nl) => &body[..=nl],
            None => return "",
        }
    };
    while !cut.is_empty() {
        let last_hdr = if cut.starts_with("### ") {
            cut.rfind("\n### ").map_or(0, |i| i + 1)
        } else {
            cut.rfind("\n### ").map_or(cut.len(), |i| i + 1)
        };
        if last_hdr < cut.len() && !has_diff_change_line(&cut[last_hdr..]) {
            cut = &cut[..last_hdr];
        } else {
            break;
        }
    }
    cut
}

fn collect_diff_hunks(
    view: ContextView<'_>,
    a: &dyn ContextAdapter,
    files: &Files,
    changed: &[ReviewChangedSymbol],
    changes: &[ChangedRange],
    base_files: &BTreeMap<String, String>,
) -> T3Result<String> {
    let root = match view {
        ContextView::Store(g) => &g.project_root,
        ContextView::Resident(g) => &g.project_root,
    };
    let Ok(guard) = t3_core::SafePathGuard::open_existing_dir_no_follow(root) else {
        return Ok(String::new());
    };
    let normalized_base: BTreeMap<String, &str> = base_files
        .iter()
        .filter_map(|(k, v)| checked_rel_path(k).ok().map(|p| (p, v.as_str())))
        .collect();
    if normalized_base.is_empty() {
        return Ok(String::new());
    }
    let mut cur_cache: HashMap<String, Option<String>> = HashMap::new();
    let mut raw_per_file: BTreeMap<String, Vec<RawDiffFragment>> = BTreeMap::new();
    let mut dp_buf = Vec::new();
    for c in changes {
        if is_test_rel_path(&c.rel_path) {
            continue;
        }
        let base_src = match &c.kind {
            DiffChangeKind::Renamed { from } => normalized_base
                .get(from.as_str())
                .or_else(|| normalized_base.get(c.rel_path.as_str()))
                .copied(),
            _ => normalized_base.get(c.rel_path.as_str()).copied(),
        };
        let Some(base_src) = base_src else {
            continue;
        };
        if !cur_cache.contains_key(&c.rel_path) {
            let loaded = match a.file_sha(&c.rel_path)? {
                Some(sha) => guard
                    .read_regular_limited(Path::new(&c.rel_path), 512 * 1024)
                    .ok()
                    .filter(|bytes| sha256_hex(bytes) == sha)
                    .and_then(|bytes| String::from_utf8(bytes).ok()),
                None => None,
            };
            cur_cache.insert(c.rel_path.clone(), loaded);
        }
        let Some(cur_src) = cur_cache.get(&c.rel_path).and_then(Option::as_deref) else {
            continue;
        };
        let old_lines: Vec<&str> = base_src.lines().collect();
        let new_lines: Vec<&str> = cur_src.lines().collect();
        let (old_lo, old_hi) = slice_bounds(old_lines.len(), c.old_line_start, c.old_line_end);
        let (new_lo, new_hi) = slice_bounds(new_lines.len(), c.new_line_start, c.new_line_end);
        let groups = align_range_changes(
            &old_lines,
            (old_lo, old_hi),
            &new_lines,
            (new_lo, new_hi),
            &mut dp_buf,
        );
        if groups.is_empty() {
            continue;
        }
        let mut entries = Vec::new();
        let lead_lo = groups[0].new_lo.saturating_sub(2);
        if let Some((hdr_ln, hdr_text)) =
            find_enclosing_guard_header(&new_lines, groups[0].new_lo, lead_lo)
        {
            entries.push((DiffLineKind::Context, hdr_ln, hdr_text));
        }
        for (offset, &line) in new_lines[lead_lo..groups[0].new_lo].iter().enumerate() {
            entries.push((DiffLineKind::Context, lead_lo + offset + 1, line.to_owned()));
        }
        for (gi, g) in groups.iter().enumerate() {
            for &line in &old_lines[g.old_lo..g.old_hi] {
                entries.push((DiffLineKind::Deleted, 0, line.to_owned()));
            }
            for (offset, &line) in new_lines[g.new_lo..g.new_hi].iter().enumerate() {
                entries.push((DiffLineKind::Added, g.new_lo + offset + 1, line.to_owned()));
            }
            if let Some(next) = groups.get(gi + 1) {
                for (offset, &line) in new_lines[g.new_hi..next.new_lo].iter().enumerate() {
                    let idx = g.new_hi + offset;
                    if idx < g.new_hi.saturating_add(2) || idx >= next.new_lo.saturating_sub(2) {
                        entries.push((DiffLineKind::Context, idx + 1, line.to_owned()));
                    }
                }
            } else {
                let tail_hi = g.new_hi.saturating_add(2).min(new_lines.len());
                for (offset, &line) in new_lines[g.new_hi..tail_hi].iter().enumerate() {
                    entries.push((
                        DiffLineKind::Context,
                        g.new_hi + offset + 1,
                        line.to_owned(),
                    ));
                }
            }
        }
        let first = &groups[0];
        let tier = fragment_tier(
            &c.rel_path,
            files,
            changed,
            (first.new_lo, first.new_hi),
            (first.old_lo, first.old_hi),
        );
        let new_start = u32::try_from(first.new_lo)
            .unwrap_or(u32::MAX)
            .saturating_add(1);
        let old_start = u32::try_from(first.old_lo)
            .unwrap_or(u32::MAX)
            .saturating_add(1);
        raw_per_file
            .entry(c.rel_path.clone())
            .or_default()
            .push(RawDiffFragment {
                tier,
                new_start,
                old_start,
                entries,
            });
    }
    if raw_per_file.is_empty() {
        return Ok(String::new());
    }
    let mut file_groups: Vec<(u8, String, Vec<DiffFragment>)> =
        Vec::with_capacity(raw_per_file.len());
    for (path, raw_frags) in raw_per_file {
        let added_lines: HashSet<usize> = raw_frags
            .iter()
            .flat_map(|f| f.entries.iter())
            .filter(|(k, _, _)| matches!(k, DiffLineKind::Added))
            .map(|&(_, n, _)| n)
            .collect();
        let mut frags = Vec::with_capacity(raw_frags.len());
        for mut rf in raw_frags {
            rf.entries.retain(|&(k, n, _)| {
                !(matches!(k, DiffLineKind::Context) && added_lines.contains(&n))
            });
            if !rf
                .entries
                .iter()
                .any(|(k, _, _)| !matches!(k, DiffLineKind::Context))
            {
                continue;
            }
            let initial_max = rf
                .entries
                .iter()
                .filter(|(k, _, _)| !matches!(k, DiffLineKind::Deleted))
                .map(|&(_, n, _)| n)
                .max()
                .unwrap_or(1);
            let Some(text) = build_diff_fragment_text(&path, &rf.entries, initial_max) else {
                continue;
            };
            frags.push(DiffFragment {
                tier: rf.tier,
                new_start: rf.new_start,
                old_start: rf.old_start,
                text,
            });
        }
        if frags.is_empty() {
            continue;
        }
        frags.sort_by(|x, y| {
            (x.tier, x.new_start, x.old_start).cmp(&(y.tier, y.new_start, y.old_start))
        });
        frags.dedup_by(|x, y| x.new_start == y.new_start && x.text == y.text);
        let best_tier = frags.first().map_or(4, |f| f.tier);
        file_groups.push((best_tier, path, frags));
    }
    if file_groups.is_empty() {
        return Ok(String::new());
    }
    file_groups.sort_by(|x, y| (x.0, &x.1).cmp(&(y.0, &y.1)));

    let body_cap = DIFF_SECTION_MAX - DIFF_HEADING.len() - DIFF_LEGEND.len();
    let mut stored = String::new();
    let max_rounds = file_groups.iter().map(|g| g.2.len()).max().unwrap_or(0);
    for round in 0..max_rounds {
        if body_cap.saturating_sub(stored.len()) == 0 {
            break;
        }
        let mut progress = false;
        for (_, _, frags) in &file_groups {
            let Some(frag) = frags.get(round) else {
                continue;
            };
            let rem = body_cap.saturating_sub(stored.len());
            if rem == 0 {
                break;
            }
            if frag.text.len() <= rem {
                if has_diff_change_line(&frag.text) {
                    stored.push_str(&frag.text);
                    progress = true;
                }
            } else {
                let cut = truncate_diff_at_line_boundary(&frag.text, rem);
                if cut.is_empty() || !has_diff_change_line(cut) {
                    continue;
                }
                stored.push_str(cut);
                progress = true;
            }
        }
        if !progress || body_cap.saturating_sub(stored.len()) == 0 {
            break;
        }
    }
    Ok(stored)
}

fn collect_extra_snippets(
    head: ContextView<'_>,
    brief: &ReviewBrief,
    all_changed: &[ReviewChangedSymbol],
) -> T3Result<Vec<(EvidenceSnippet, String)>> {
    with_adapter(head, |a| {
        let mut sym_cache: HashMap<String, Vec<SymbolHit>> = HashMap::new();
        let mut caller_candidates: Vec<(bool, &ReviewCallerHit)> = Vec::new();
        for c in &brief.unmodified_callers {
            if c.depth != 1
                || c.edge_kind == "rpc_dispatch"
                || c.line == 0
                || is_test_rel_path(&c.rel_path)
            {
                continue;
            }
            let targets: Vec<&ReviewChangedSymbol> = all_changed
                .iter()
                .filter(|cs| cs.qualified_name == c.target_symbol)
                .collect();
            if !targets.is_empty() {
                if !targets.iter().any(|cs| cs.rel_path != c.rel_path) {
                    continue;
                }
            } else if let Some((prefix, _)) = c.target_symbol.split_once("::")
                && (prefix.contains('/') || prefix.contains('.'))
                && prefix == c.rel_path
            {
                continue;
            }
            if !sym_cache.contains_key(&c.rel_path) {
                sym_cache.insert(c.rel_path.clone(), a.symbols_in_file(&c.rel_path)?);
            }
            if sym_cache.get(&c.rel_path).is_some_and(|syms| {
                syms.iter().any(|s| {
                    s.line_start <= c.line
                        && c.line <= s.line_end
                        && crate::test_select::test_attribute(&s.signature)
                })
            }) {
                continue;
            }
            let is_breaking = targets.iter().any(|cs| breaking(cs));
            caller_candidates.push((is_breaking, c));
        }
        caller_candidates.sort_by_key(|&(brk, _)| !brk);

        let mut guard_candidates: Vec<(bool, &ReviewObligationHit)> = Vec::new();
        for o in &brief.unresolved_obligations {
            if !guard_read(o) || o.line == 0 || is_test_rel_path(&o.target_path) {
                continue;
            }
            let mut src_paths: Vec<&str> = all_changed
                .iter()
                .filter(|cs| cs.qualified_name == o.source_symbol)
                .map(|cs| cs.rel_path.as_str())
                .chain(
                    brief
                        .unmodified_callers
                        .iter()
                        .filter(|c| c.symbol == o.source_symbol)
                        .map(|c| c.rel_path.as_str()),
                )
                .collect();
            if src_paths.is_empty()
                && let Some((prefix, _)) = o.source_symbol.split_once("::")
                && (prefix.contains('/') || prefix.contains('.'))
            {
                src_paths.push(prefix);
            }
            if !src_paths.is_empty() && !src_paths.iter().any(|&p| p != o.target_path) {
                continue;
            }
            let is_breaking = all_changed
                .iter()
                .any(|cs| cs.qualified_name == o.source_symbol && breaking(cs))
                || brief.unmodified_callers.iter().any(|c| {
                    c.symbol == o.source_symbol
                        && all_changed
                            .iter()
                            .any(|cs| cs.qualified_name == c.target_symbol && breaking(cs))
                });
            guard_candidates.push((is_breaking, o));
        }
        guard_candidates.sort_by_key(|&(brk, _)| !brk);

        let mut accepted: Vec<(EvidenceRef, String)> = Vec::new();
        let try_accept = |path: &str,
                          center: u32,
                          label: String,
                          accepted: &mut Vec<(EvidenceRef, String)>|
         -> T3Result<bool> {
            if is_test_rel_path(path) {
                return Ok(false);
            }
            let lo = center.saturating_sub(3).max(1);
            let hi = center.saturating_add(3);
            if brief
                .inline_snippets
                .iter()
                .any(|s| s.rel_path == path && !(hi < s.line_start || lo > s.line_end))
            {
                return Ok(false);
            }
            if accepted
                .iter()
                .any(|(r, _)| r.rel_path == path && !(hi < r.line_start || lo > r.line_end))
            {
                return Ok(false);
            }
            let Some(sha) = a.file_sha(path)? else {
                return Ok(false);
            };
            let mut r = EvidenceRef::from_line_range(path, lo, hi);
            r.id = format!("extra:{}", accepted.len());
            r.stamp = format!("{sha}:{lo}-{hi}");
            r.file_sha = sha;
            accepted.push((r, label));
            Ok(true)
        };

        let mut ci = 0usize;
        let mut gi = 0usize;
        let mut prefer_caller = true;
        let mut deferred: Vec<(&str, u32, String)> = Vec::new();
        while accepted.len() < 3 && (ci < caller_candidates.len() || gi < guard_candidates.len()) {
            if prefer_caller {
                let mut took = false;
                while ci < caller_candidates.len() {
                    let (_, c) = caller_candidates[ci];
                    ci += 1;
                    let label = format!("(caller of {})", c.target_symbol);
                    if accepted.iter().any(|(r, _)| r.rel_path == c.rel_path) {
                        deferred.push((&c.rel_path, c.line, label));
                        continue;
                    }
                    if try_accept(&c.rel_path, c.line, label, &mut accepted)? {
                        took = true;
                        break;
                    }
                }
                prefer_caller = false;
                if took {
                    continue;
                }
            }
            if !prefer_caller {
                let mut took = false;
                while gi < guard_candidates.len() {
                    let (_, o) = guard_candidates[gi];
                    gi += 1;
                    let label = format!("(guard of {})", o.source_symbol);
                    if accepted.iter().any(|(r, _)| r.rel_path == o.target_path) {
                        deferred.push((&o.target_path, o.line, label));
                        continue;
                    }
                    if try_accept(&o.target_path, o.line, label, &mut accepted)? {
                        took = true;
                        break;
                    }
                }
                prefer_caller = true;
                if took {
                    continue;
                }
            }
        }
        for (path, line, label) in deferred {
            if accepted.len() >= 3 {
                break;
            }
            let _ = try_accept(path, line, label, &mut accepted)?;
        }
        if accepted.is_empty() {
            return Ok(Vec::new());
        }
        let refs: Vec<EvidenceRef> = accepted.iter().map(|(r, _)| r.clone()).collect();
        let labels: HashMap<String, String> = accepted
            .into_iter()
            .map(|(r, label)| (r.id, label))
            .collect();
        let snippets = inline::read_shared(head, &refs, EXTRAS_BLOCK_MAX)?;
        Ok(snippets
            .into_iter()
            .filter_map(|s| {
                let label = labels.get(&s.id)?.clone();
                Some((s, label))
            })
            .collect())
    })
}

fn breaking(c: &ReviewChangedSymbol) -> bool {
    c.is_exported
        && matches!(
            c.change_type,
            SymbolChangeKind::Deleted
                | SymbolChangeKind::Renamed
                | SymbolChangeKind::SignatureChanged
        )
}

impl ReviewBrief {
    fn ranges(&self) -> impl Iterator<Item = (&str, u32, u32)> {
        let mut symbols: Vec<_> = self
            .changed_symbols
            .iter()
            .filter(|c| c.change_type != SymbolChangeKind::Deleted)
            .collect();
        symbols.sort_by_key(|c| {
            (
                is_test_rel_path(&c.rel_path),
                !matches!(c.kind.as_str(), "function" | "method"),
                !breaking(c),
            )
        });
        let mut symbols = symbols
            .into_iter()
            .map(|c| (c.rel_path.as_str(), c.line, c.line));
        let callers = self
            .unmodified_callers
            .iter()
            .filter(|c| {
                c.depth == 1
                    && c.edge_kind != "rpc_dispatch"
                    && c.line > 0
                    && !is_test_rel_path(&c.rel_path)
            })
            .map(|c| (c.rel_path.as_str(), c.line, c.line.saturating_add(8)));
        let reads = self
            .unresolved_obligations
            .iter()
            .filter(|o| o.line > 0 && guard_read(o))
            .map(|o| (o.target_path.as_str(), o.line, o.line.saturating_add(8)));
        symbols
            .next()
            .into_iter()
            .chain(callers.clone().take(1))
            .chain(reads)
            .chain(symbols)
            .chain(callers.skip(1))
            .chain(
                self.unresolved_obligations
                    .iter()
                    .filter(|o| !guard_read(o) && o.line > 0 && priority(&o.priority) <= 1)
                    .map(|o| (o.target_path.as_str(), o.line, o.line.saturating_add(8))),
            )
    }
    fn sync_bytes(&mut self) -> T3Result<usize> {
        self.estimated_bytes = fixed_size(json_len(self)? - digits(self.estimated_bytes));
        Ok(self.estimated_bytes)
    }
    fn fit(&mut self, budget: usize) -> T3Result<()> {
        order_for_budget(&mut self.unresolved_obligations);
        self.unmodified_callers
            .sort_by(|a, b| caller_key(a).cmp(&caller_key(b)));
        self.changed_symbols
            .sort_by_key(|c| (!breaking(c), is_test_rel_path(&c.rel_path)));
        self.incremental_arch_alerts
            .sort_by_key(|v| v.rule != "public_api_guard");
        if self.sync_bytes()? <= budget {
            return Ok(());
        }
        self.truncated = true;
        // Probe actual serialized prefixes, including decimal-width changes in both counters.
        macro_rules! trim {
            ($field:ident,$floor:expr) => {{
                let floor = $floor;
                let len = self.$field.len();
                if len > floor {
                    let total = len + self.omitted_counts.$field;
                    let tail = self.$field.split_off(floor);
                    self.omitted_counts.$field = total - floor;
                    if self.sync_bytes()? <= budget {
                        let mut fixed = self.estimated_bytes
                            - digits(self.estimated_bytes)
                            - digits(total - floor);
                        // The original full tail is the exclusive upper bound.
                        let upper = tail.len() - 1;
                        for item in tail.into_iter().take(upper) {
                            fixed += json_len(&item)? + usize::from(!self.$field.is_empty());
                            let omitted = self.omitted_counts.$field - 1;
                            if fixed_size(fixed + digits(omitted)) > budget {
                                break;
                            }
                            self.$field.push(item);
                            self.omitted_counts.$field = omitted;
                        }
                        self.sync_bytes()?;
                        return Ok(());
                    }
                }
            }};
        }
        let breaking_end = self.changed_symbols.partition_point(breaking);
        let changed_floor = if budget >= 768 {
            (breaking_end + 1).min(self.changed_symbols.len())
        } else {
            breaking_end
        };
        trim!(changed_symbols, changed_floor);
        let prod_end = self
            .unresolved_obligations
            .partition_point(|o| !is_test_rel_path(&o.target_path));
        let test_ug = prod_end
            + self.unresolved_obligations[prod_end..]
                .partition_point(|o| urgent(o) || guard_read(o));
        let (normal_floor, prod_ug_floor, stage1_floor) = if prod_end > 0 {
            let urgent_normal = self.unresolved_obligations[..prod_end].partition_point(urgent);
            let urgent_and_guards = self.unresolved_obligations[..prod_end]
                .partition_point(|o| urgent(o) || guard_read(o));
            // Keep a normal witness ahead of guards even when all ordinary work is low priority.
            let (nf, ugf) = if urgent_normal == 0 && urgent_and_guards < prod_end {
                self.unresolved_obligations[..=urgent_and_guards].rotate_right(1);
                (1, urgent_and_guards + 1)
            } else {
                (urgent_normal, urgent_and_guards)
            };
            let s1 = if test_ug > prod_end { test_ug } else { ugf };
            (nf, ugf, s1)
        } else {
            let urgent_normal = self.unresolved_obligations.partition_point(urgent);
            let urgent_and_guards = self
                .unresolved_obligations
                .partition_point(|o| urgent(o) || guard_read(o));
            if urgent_normal == 0 && urgent_and_guards < self.unresolved_obligations.len() {
                self.unresolved_obligations[..=urgent_and_guards].rotate_right(1);
                (1, urgent_and_guards + 1, urgent_and_guards + 1)
            } else {
                (urgent_normal, urgent_and_guards, urgent_and_guards)
            }
        };
        trim!(unresolved_obligations, stage1_floor);
        trim!(blast_siblings, 0);
        // Both the array and its omission counter disappear at zero. Recompute
        // the actual wire size at each prefix, bounded by the small byte budget.
        if !self.cross_crate_callees.is_empty() {
            let rows = std::mem::take(&mut self.cross_crate_callees);
            self.omitted_counts.cross_crate_callees += rows.len();
            if self.sync_bytes()? <= budget {
                for row in rows {
                    self.cross_crate_callees.push(row);
                    self.omitted_counts.cross_crate_callees -= 1;
                    if self.sync_bytes()? > budget {
                        self.cross_crate_callees.pop();
                        self.omitted_counts.cross_crate_callees += 1;
                        self.sync_bytes()?;
                        break;
                    }
                }
                return Ok(());
            }
        }
        trim!(suggested_tests, 0);
        trim!(missed_cochange_peers, 0);
        trim!(
            unmodified_callers,
            self.unmodified_callers
                .partition_point(|c| c.edge_kind != "rpc_dispatch")
        );

        let direct = self
            .unmodified_callers
            .partition_point(|c| c.depth == 1 && c.edge_kind != "rpc_dispatch");
        trim!(unmodified_callers, direct);
        if prod_end > 0 {
            trim!(unresolved_obligations, prod_end);
            trim!(unresolved_obligations, prod_ug_floor);
        }
        trim!(unresolved_obligations, normal_floor);
        if !self.inline_snippets.is_empty() {
            // Preserve a direct caller and an obligation even under a large API diff.
            trim!(changed_symbols, 1);
            trim!(incremental_arch_alerts, 1);
        }
        trim!(unmodified_callers, direct.min(1));
        trim!(unresolved_obligations, normal_floor.min(1));
        trim!(changed_symbols, 1);
        trim!(incremental_arch_alerts, 1);
        // Heuristic hints are reclaimed before the last core rows.
        while self.audit_hints.pop().is_some() {
            if self.sync_bytes()? <= budget {
                return Ok(());
            }
        }
        trim!(unmodified_callers, 0);
        trim!(unresolved_obligations, 0);
        trim!(changed_symbols, 0);
        trim!(incremental_arch_alerts, 0);
        Err(t3_core::T3Error::Other(
            "review brief framing exceeds budget".into(),
        ))
    }
    pub fn render_markdown(&self, max_bytes: usize) -> String {
        format_review_brief(self, max_bytes)
    }
}
// Render one section lazily. Never spend the remaining budget on a lower
// priority section once a row has been omitted.
fn append_section(
    out: &mut String,
    limit: usize,
    title: &str,
    rows: impl ExactSizeIterator<Item = String>,
) -> bool {
    let count = rows.len();
    if count == 0 {
        return true;
    }
    let heading = format!("## {title}\n");
    if out.len() + heading.len() >= limit {
        return false;
    }
    out.push_str(&heading);
    let mut previous = out.len();
    for (i, row) in rows.enumerate() {
        if row.len() < limit - out.len() {
            previous = out.len();
            out.push_str(&row);
            out.push('\n');
            continue;
        }
        // A single pathological signature or reason must not consume the
        // entire brief. Keep its identifying prefix and continue in order.
        const PREFIX: usize = 256;
        if limit - out.len() > PREFIX + 4 {
            previous = out.len();
            out.push_str(truncate_utf8(&row, PREFIX));
            out.push_str("...\n");
            continue;
        }
        let mut notice = format!("- ... (+{} more omitted)\n", count - i);
        if i > 1 && notice.len() > limit - out.len() {
            let longer = format!("- ... (+{} more omitted)\n", count - i + 1);
            if longer.len() <= limit - previous {
                out.truncate(previous);
                notice = longer;
            }
        }
        let space = limit - out.len();
        if i == 0 {
            let reserve = if space > notice.len() + 8 {
                notice.len() + 1
            } else {
                0
            };
            out.push_str(truncate_utf8(&row, space - reserve));
            if reserve > 0 {
                out.push('\n');
            }
        }
        if notice.len() <= limit - out.len() {
            out.push_str(&notice);
        }
        return false;
    }
    true
}

fn truncate_numbered_lines(numbered: &str, room: usize) -> &str {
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
    match numbered[..bound].rfind('\n') {
        Some(nl) => &numbered[..nl],
        None => "",
    }
}

fn estimate_extras_bytes(extras: &[(EvidenceSnippet, String)]) -> usize {
    let mut total = 0usize;
    for (s, label) in extras {
        let Some(content) = &s.content else {
            continue;
        };
        let numbered = crate::format::number_lines(content, s.line_start);
        let longest = numbered
            .split(|c| c != '`')
            .map(str::len)
            .max()
            .unwrap_or_default();
        let fence_len = (longest + 1).max(3);
        let block_len = format!(
            "\n### {}:L{}-L{} {label}\n",
            s.rel_path, s.line_start, s.line_end
        )
        .len()
            + fence_len
            + 1
            + numbered.len()
            + 1
            + fence_len
            + 1;
        total += block_len;
    }
    total.min(EXTRAS_BLOCK_MAX)
}

fn append_extra_snippets(
    out: &mut String,
    max: usize,
    extras: &[(EvidenceSnippet, String)],
    has_section_heading: &mut bool,
) {
    let mut block_left = EXTRAS_BLOCK_MAX;
    for (s, label) in extras {
        let Some(content) = &s.content else {
            continue;
        };
        if content.is_empty() {
            continue;
        }
        let numbered = crate::format::number_lines(content, s.line_start);
        let longest = numbered
            .split(|c| c != '`')
            .map(str::len)
            .max()
            .unwrap_or_default();
        let fence = "`".repeat((longest + 1).max(3));
        let section_hdr = if *has_section_heading {
            ""
        } else {
            "\n## Evidence Snippets\n"
        };
        let suffix = format!("\n{fence}\n");
        let worst_prefix = format!(
            "{section_hdr}\n### {}:L{}-L{} {label}\n{fence}\n",
            s.rel_path, s.line_start, s.line_end
        );
        let block_worst_prefix_len = worst_prefix.len() - section_hdr.len();
        let avail_total = max.saturating_sub(out.len());
        if avail_total <= worst_prefix.len() + suffix.len() {
            continue;
        }
        if block_left <= block_worst_prefix_len + suffix.len() {
            break;
        }
        let room_total = avail_total - worst_prefix.len() - suffix.len();
        let room_block = block_left - block_worst_prefix_len - suffix.len();
        let cut = truncate_numbered_lines(&numbered, room_total.min(room_block));
        if cut.is_empty() {
            continue;
        }
        let shown_end = if cut.len() == numbered.len() {
            s.line_end
        } else {
            let newlines = u32::try_from(cut.bytes().filter(|&b| b == b'\n').count()).unwrap_or(0);
            s.line_start.saturating_add(newlines)
        };
        let prefix = format!(
            "{section_hdr}\n### {}:L{}-L{} {label}\n{fence}\n",
            s.rel_path, s.line_start, shown_end
        );
        let block_used = (prefix.len() - section_hdr.len()) + cut.len() + suffix.len();
        if out.len() + prefix.len() + cut.len() + suffix.len() > max || block_used > block_left {
            continue;
        }
        *has_section_heading = true;
        out.push_str(&prefix);
        out.push_str(cut);
        out.push_str(&suffix);
        block_left -= block_used;
    }
}

/// Render evidence in review order and cut only at UTF-8 boundaries.
pub fn format_review_brief(b: &ReviewBrief, max_bytes: usize) -> String {
    let show_diff = max_bytes >= 4096 && !b.diff_hunks.is_empty();
    let show_extras = max_bytes >= 8192 && !b.extra_snippets.is_empty();
    let max_bytes = max_bytes.saturating_sub(1);
    if max_bytes == 0 {
        return String::new();
    }
    let hints_reserve = if b.audit_hints.is_empty() {
        0
    } else {
        let raw =
            "## Audit hints\n".len() + b.audit_hints.iter().map(|h| h.len() + 3).sum::<usize>();
        raw.min(max_bytes * 2 / 5)
    };
    let effective_max = max_bytes.saturating_sub(hints_reserve);
    let has_evidence = !b.inline_snippets.is_empty() || show_extras;
    // Guarantee the title and risk metadata a bounded share first, as in
    // format_context_pack_v3. metadata_budget only reserves its 38%
    // evidence share at >= 3000 bytes, so apply the same reserve below.
    let metadata_cap = if !has_evidence {
        effective_max
    } else if effective_max >= 3000 {
        inline::metadata_budget(effective_max, true, 38)
    } else {
        effective_max - (effective_max / 100 * 38 + effective_max % 100 * 38 / 100)
    };
    let mut s = render_metadata(b, metadata_cap, show_diff, max_bytes >= 8192);
    if !b.audit_hints.is_empty() {
        let hint_limit = if !has_evidence {
            max_bytes
        } else {
            (s.len() + hints_reserve).min(max_bytes)
        };
        let _ = append_section(
            &mut s,
            hint_limit,
            "Audit hints",
            b.audit_hints.iter().map(|h| format!("- {h}")),
        );
    }
    let append_verify = |s: &mut String| {
        let both = format!("{VERIFY_CHECKLIST}\n{VERIFY_TAIL}");
        if s.len() + both.len() < max_bytes {
            s.push_str(&both);
            s.push('\n');
        } else if s.len() + both.len() <= max_bytes {
            s.push_str(&both);
        } else if s.len() + VERIFY_TAIL.len() < max_bytes {
            s.push_str(VERIFY_TAIL);
            s.push('\n');
        } else if s.len() + VERIFY_TAIL.len() <= max_bytes {
            s.push_str(VERIFY_TAIL);
        }
    };
    if has_evidence {
        let rem_for_ev = max_bytes.saturating_sub(s.len());
        let verify_reserve = if rem_for_ev >= 512 {
            VERIFY_CHECKLIST.len() + 1 + VERIFY_TAIL.len() + 1
        } else {
            VERIFY_TAIL.len() + 1
        };
        let ev_cap = max_bytes.saturating_sub(verify_reserve);
        let extras_reserve = if show_extras {
            let ev_avail = ev_cap.saturating_sub(s.len());
            estimate_extras_bytes(&b.extra_snippets).min(ev_avail * 2 / 5)
        } else {
            0
        };
        let before_ev = s.len();
        inline::append(
            &mut s,
            ev_cap.saturating_sub(extras_reserve),
            &b.inline_snippets,
            Some(&b.snippet_changes),
            std::iter::empty(),
        );
        let mut evidence_shown = s.len() > before_ev;
        if show_extras {
            append_extra_snippets(&mut s, ev_cap, &b.extra_snippets, &mut evidence_shown);
        }
        if evidence_shown {
            append_verify(&mut s);
        }
    } else if b.ranges().next().is_some() {
        append_verify(&mut s);
    }
    s
}

fn format_obligation_row(o: &ReviewObligationHit) -> String {
    format!(
        "- {} {:?} {}:{} {} ← {} {} {}",
        o.priority,
        o.kind,
        o.target_path,
        o.line,
        o.target_symbol.as_deref().unwrap_or(""),
        o.source_symbol,
        o.contract_key.as_deref().unwrap_or(""),
        o.reason
    )
}

fn format_caller_row(c: &ReviewCallerHit) -> String {
    format!(
        "- {}:{} {} → {} ({}, depth {})",
        c.rel_path, c.line, c.symbol, c.target_symbol, c.edge_kind, c.depth
    )
}

fn append_diff_hunks(out: &mut String, diff_body: &str, room: usize) {
    let prefix_len = DIFF_HEADING.len() + DIFF_LEGEND.len();
    if room <= prefix_len || diff_body.is_empty() {
        return;
    }
    let cut = truncate_diff_at_line_boundary(diff_body, room - prefix_len);
    if !cut.is_empty() && has_diff_change_line(cut) {
        out.push_str(DIFF_HEADING);
        out.push_str(DIFF_LEGEND);
        out.push_str(cut);
    }
}

const CALLER_WINDOW_BODY_BYTES: usize = 420;
const CALLER_WINDOW_SOURCE_LIMIT: u64 = 512 * 1024;

/// Build SHA-verified ±3-line guard windows for top 1-hop production callers
/// when deduplicated caller count is compact (<= 8). Purely read-only.
pub fn caller_guard_windows(
    view: ContextView<'_>,
    hits: &[EdgeHit],
    total_budget: usize,
) -> T3Result<BTreeMap<(String, String, String), String>> {
    let mut out = BTreeMap::new();
    if hits.is_empty() || total_budget <= 1 {
        return Ok(out);
    }
    let mut groups = HashSet::new();
    for e in hits {
        groups.insert((
            e.depth,
            e.src_name.as_str(),
            e.dst_name.as_str(),
            e.src_rel_path.as_str(),
            e.edge_kind.as_str(),
            e.dst_rel_path.as_deref(),
        ));
    }
    if groups.len() > 8 {
        return Ok(out);
    }
    let mut candidates: Vec<&EdgeHit> = hits
        .iter()
        .filter(|e| e.depth == 1 && e.line > 0 && !is_test_rel_path(&e.src_rel_path))
        .collect();
    candidates.sort_by_key(|e| (e.depth, e.src_rel_path.as_str(), e.line));
    let mut seen_sites = HashSet::new();
    let mut selected: Vec<&EdgeHit> = Vec::new();
    for e in candidates {
        if seen_sites.insert((e.src_rel_path.as_str(), e.line)) {
            selected.push(e);
            if selected.len() == 8 {
                break;
            }
        }
    }
    if selected.is_empty() {
        return Ok(out);
    }
    let mut point_refs: Vec<EvidenceRef> = selected
        .iter()
        .map(|e| EvidenceRef::from_line_range(&e.src_rel_path, e.line, e.line))
        .collect();
    let points: Vec<usize> = (0..point_refs.len()).collect();
    inline::expand_points(view, &mut point_refs, &points)?;
    let root = match view {
        ContextView::Store(g) => &g.project_root,
        ContextView::Resident(g) => &g.project_root,
    };
    let Ok(guard) = t3_core::SafePathGuard::open_existing_dir_no_follow(root) else {
        return Ok(out);
    };
    with_adapter(view, |a| {
        let mut cache: HashMap<String, Option<Vec<String>>> = HashMap::new();
        let mut used = 0usize;
        for (i, e) in selected.iter().enumerate() {
            let rem = total_budget.saturating_sub(used);
            if rem <= 1 {
                break;
            }
            let key = (
                e.src_name.clone(),
                e.dst_name.clone(),
                e.src_rel_path.clone(),
            );
            if out.contains_key(&key) {
                continue;
            }
            let Ok(rel) = checked_rel_path(&e.src_rel_path) else {
                continue;
            };
            let lines = cache
                .entry(rel)
                .or_insert_with_key(|path| {
                    a.file_sha(path).ok().flatten().and_then(|expected| {
                        let bytes = guard
                            .read_regular_limited(Path::new(path), CALLER_WINDOW_SOURCE_LIMIT)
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
                continue;
            };
            let total_lines = u32::try_from(lines.len()).unwrap_or(u32::MAX);
            if total_lines == 0 || e.line > total_lines {
                continue;
            }
            let r = &point_refs[i];
            let lo = r.line_start.max(e.line.saturating_sub(3)).max(1);
            let hi = r.line_end.min(e.line.saturating_add(3)).min(total_lines);
            if lo > hi {
                continue;
            }
            let per_cap = CALLER_WINDOW_BODY_BYTES.min(rem - 1);
            let mut entries: Vec<(u32, bool, bool, String)> = Vec::new();
            for ln in lo..=hi {
                let raw = lines
                    .get(usize::try_from(ln - 1).unwrap_or(0))
                    .map_or("", String::as_str);
                let is_hit = ln == e.line;
                let is_guard = crate::format::is_guard_line(raw);
                let prefix = if is_hit {
                    format!("{ln}|>")
                } else {
                    format!("{ln}|")
                };
                let max_text = per_cap.saturating_sub(prefix.len() + 1).min(120);
                let shown = if raw.len() > max_text {
                    truncate_utf8(raw, max_text)
                } else {
                    raw
                };
                let rendered = if shown.is_empty() {
                    prefix
                } else {
                    format!("{prefix} {shown}")
                };
                entries.push((ln, is_hit, is_guard, rendered));
            }
            let block_len = |es: &[(u32, bool, bool, String)]| -> usize {
                es.iter().map(|(_, _, _, s)| s.len()).sum::<usize>() + es.len().saturating_sub(1)
            };
            while block_len(&entries) > per_cap && entries.len() > 1 {
                let drop_idx = entries
                    .iter()
                    .enumerate()
                    .filter(|(_, (_, is_hit, _, _))| !*is_hit)
                    .max_by_key(|(_, (ln, _, is_guard, _))| (!*is_guard, ln.abs_diff(e.line)))
                    .map(|(idx, _)| idx);
                match drop_idx {
                    Some(idx) => {
                        entries.remove(idx);
                    }
                    None => break,
                }
            }
            let len = block_len(&entries);
            if len == 0 || len > per_cap {
                continue;
            }
            let block = entries
                .into_iter()
                .map(|(_, _, _, s)| s)
                .collect::<Vec<_>>()
                .join("\n");
            used += block.len() + 1;
            out.insert(key, block);
        }
        Ok(out)
    })
}

fn caller_guard_summary(
    extras: &[(EvidenceSnippet, String)],
    caller: &ReviewCallerHit,
) -> Option<String> {
    let lo = caller.line.saturating_sub(3).max(1);
    let hi = caller.line.saturating_add(3);
    for (s, _) in extras {
        if s.rel_path != caller.rel_path || s.line_end < lo || s.line_start > hi {
            continue;
        }
        let Some(content) = &s.content else {
            continue;
        };
        let mut best: Option<(u32, &str)> = None;
        for (idx, line) in content.lines().enumerate() {
            let ln = s.line_start.saturating_add(u32::try_from(idx).unwrap_or(0));
            if ln < lo || ln > hi || !crate::format::is_guard_line(line) {
                continue;
            }
            let dist = ln.abs_diff(caller.line);
            if best.is_none_or(|(d, _)| dist < d) {
                best = Some((dist, line.trim()));
            }
        }
        if let Some((_, text)) = best {
            let shown = if text.len() > 96 {
                format!("{}...", truncate_utf8(text, 93))
            } else {
                text.to_owned()
            };
            return Some(format!(" | guard: {shown}"));
        }
    }
    None
}

fn cap_section_rows(heading: &str, rows: Vec<String>, max_section_bytes: usize) -> Vec<String> {
    if rows.is_empty() {
        return rows;
    }
    let heading_len = heading.len();
    let total_len = rows.len();
    let raw: usize = heading_len + rows.iter().map(|r| r.len() + 1).sum::<usize>();
    if raw <= max_section_bytes {
        return rows;
    }
    let mut keep = total_len;
    while keep > 1 {
        let more = total_len - keep;
        let tail_len = if more > 0 {
            format!("- ... +{more} more\n").len()
        } else {
            0
        };
        let body_len: usize = rows[..keep].iter().map(|r| r.len() + 1).sum();
        if heading_len + body_len + tail_len <= max_section_bytes {
            break;
        }
        keep -= 1;
    }
    let mut out: Vec<String> = rows.into_iter().take(keep).collect();
    let more = total_len - keep;
    if more > 0 {
        out.push(format!("- ... +{more} more"));
    }
    out
}

fn render_metadata(b: &ReviewBrief, max_bytes: usize, show_diff: bool, large_mode: bool) -> String {
    let mut s = format!(
        "# Review · {}{}{}\n",
        b.risk_level,
        if b.baseline_degraded {
            " · missing base"
        } else {
            ""
        },
        if b.truncated { " · truncated" } else { "" }
    );
    if s.len() >= max_bytes {
        return truncate_utf8(&s, max_bytes).to_owned();
    }
    macro_rules! section {
        ($title:expr, $rows:expr, $item:ident, $($arg:tt)*) => {
            if !append_section(&mut s,max_bytes,$title,($rows).iter().map(|$item|format!($($arg)*))){
                return s;
            }
        };
    }
    macro_rules! preformatted_section {
        ($title:expr, $rows:expr) => {
            if !append_section(&mut s, max_bytes, $title, ($rows).into_iter()) {
                return s;
            }
        };
    }
    // Public DTOs may also be supplied by callers in arbitrary order.
    let (api, mut other_changes): (Vec<_>, Vec<_>) =
        b.changed_symbols.iter().partition(|c| breaking(c));
    other_changes.sort_by(|x, y| {
        (
            is_test_rel_path(&x.rel_path),
            &x.rel_path,
            x.line,
            &x.qualified_name,
        )
            .cmp(&(
                is_test_rel_path(&y.rel_path),
                &y.rel_path,
                y.line,
                &y.qualified_name,
            ))
    });
    let mut alerts: Vec<_> = b.incremental_arch_alerts.iter().collect();
    alerts.sort_by_key(|v| v.rule != "public_api_guard");
    section!(
        "Which boundaries broke?",
        alerts,
        v,
        "- {} {} {} {}",
        v.rule,
        v.rel_path
            .as_ref()
            .or(v.module.as_ref())
            .map_or("", String::as_str),
        v.symbol.as_deref().unwrap_or(""),
        v.message
    );
    section!(
        "Breaking exports",
        api,
        c,
        "- {}:{} {} {:?}",
        c.rel_path,
        c.line,
        c.qualified_name,
        c.change_type
    );
    let mut obs = b.unresolved_obligations.clone();
    compact_consumers(&mut obs);
    order_for_budget(&mut obs);
    let (prod_obs, test_obs) =
        obs.split_at(obs.partition_point(|o| !is_test_rel_path(&o.target_path)));
    let (prod_urgent, prod_rest) = prod_obs.split_at(prod_obs.partition_point(urgent));
    let (prod_guards, prod_low) = prod_rest.split_at(prod_rest.partition_point(guard_read));
    let (test_urgent, test_rest) = test_obs.split_at(test_obs.partition_point(urgent));
    let (test_guards, test_low) = test_rest.split_at(test_rest.partition_point(guard_read));
    let has_urgent = !prod_urgent.is_empty() || !test_urgent.is_empty();
    let (rem_prod, oth_prod, rem_test, oth_test) = if has_urgent {
        (prod_urgent, prod_low, test_urgent, test_low)
    } else if !prod_low.is_empty() {
        let (first, tail) = prod_low.split_at(1);
        (first, tail, &[][..], test_low)
    } else {
        let (first, tail) = test_low.split_at(test_low.len().min(1));
        (&[][..], &[][..], first, tail)
    };
    let total_test_obs = rem_test.len() + test_guards.len() + oth_test.len();
    let omitted_test_obs = total_test_obs.saturating_sub(2);
    let mut test_shown = 0usize;
    let mut last_test_section = 0u8;
    let mut remaining_rows = Vec::new();
    let mut remaining_prod_bytes = 0usize;
    for o in rem_prod {
        let row = format_obligation_row(o);
        remaining_prod_bytes += row.len().min(260) + 1;
        remaining_rows.push(row);
    }
    for o in rem_test {
        if test_shown < 2 {
            test_shown += 1;
            last_test_section = 0;
            remaining_rows.push(format_obligation_row(o));
        }
    }
    let mut guard_rows = Vec::new();
    let mut guard_prod_bytes = 0usize;
    for o in prod_guards {
        let row = format_obligation_row(o);
        guard_prod_bytes += row.len().min(260) + 1;
        guard_rows.push(row);
    }
    for o in test_guards {
        if test_shown < 2 {
            test_shown += 1;
            last_test_section = 1;
            guard_rows.push(format_obligation_row(o));
        }
    }
    let mut other_rows: Vec<String> = oth_prod.iter().map(format_obligation_row).collect();
    for o in oth_test {
        if test_shown < 2 {
            test_shown += 1;
            last_test_section = 2;
            other_rows.push(format_obligation_row(o));
        }
    }
    if omitted_test_obs > 0 {
        let notice = format!("- ... +{omitted_test_obs} more test obligations omitted");
        match last_test_section {
            2 => other_rows.push(notice),
            1 => guard_rows.push(notice),
            _ => remaining_rows.push(notice),
        }
    }
    if remaining_prod_bytes > 0 {
        remaining_prod_bytes += "## Which obligations remain?\n".len() + 32;
        if large_mode {
            remaining_prod_bytes = remaining_prod_bytes.min(OBLIGATIONS_SECTION_MAX);
        }
    }
    if large_mode {
        remaining_rows = cap_section_rows(
            "## Which obligations remain?\n",
            remaining_rows,
            OBLIGATIONS_SECTION_MAX,
        );
    }
    let guard_bytes = if guard_prod_bytes == 0 {
        0
    } else {
        "## Guard field reads\n".len() + guard_prod_bytes
    };
    let mut callers: Vec<_> = b.unmodified_callers.iter().collect();
    callers.sort_by(|x, y| caller_key(x).cmp(&caller_key(y)));
    let (direct, indirect) = callers
        .split_at(callers.partition_point(|c| c.depth == 1 && c.edge_kind != "rpc_dispatch"));
    let mut guard_summary_used = 0usize;
    let direct_rows: Vec<String> = direct
        .iter()
        .map(|c| {
            let mut row = format_caller_row(c);
            if large_mode
                && !is_test_rel_path(&c.rel_path)
                && guard_summary_used < CALLER_GUARD_SUMMARY_MAX
                && let Some(summary) = caller_guard_summary(&b.extra_snippets, c)
                && guard_summary_used + summary.len() <= CALLER_GUARD_SUMMARY_MAX
            {
                guard_summary_used += summary.len();
                row.push_str(&summary);
            }
            row
        })
        .collect();
    let direct_prod_bytes = {
        let prod_sum: usize = direct
            .iter()
            .filter(|c| !is_test_rel_path(&c.rel_path))
            .zip(direct_rows.iter())
            .map(|(_, r)| r.len().min(260) + 1)
            .sum();
        if prod_sum == 0 {
            0
        } else {
            "## Which callers need updates?\n".len() + prod_sum + 32
        }
    };
    let following_prod_bytes = direct_prod_bytes + remaining_prod_bytes + guard_bytes;
    let diff_bytes = if show_diff {
        DIFF_HEADING.len() + DIFF_LEGEND.len() + b.diff_hunks.len()
    } else {
        0
    };
    if !other_changes.is_empty() {
        let total_other = other_changes.len() + b.omitted_counts.changed_symbols;
        let avail = max_bytes.saturating_sub(s.len());
        let prod_reserve = if show_diff {
            (following_prod_bytes + diff_bytes).min(avail / 2)
        } else {
            following_prod_bytes.min(avail / 2)
        };
        let wc_budget = avail.saturating_sub(prod_reserve);
        let max_show = other_changes.len().min(20);
        let formatted: Vec<String> = other_changes[..max_show]
            .iter()
            .map(|c| {
                format!(
                    "- {}:{} {} {:?}",
                    c.rel_path, c.line, c.qualified_name, c.change_type
                )
            })
            .collect();
        let heading_len = "## What changed?\n".len();
        let mut keep = max_show;
        while keep > 1 {
            let more = total_other - keep;
            let tail_len = if more > 0 {
                format!("- ... +{more} more\n").len()
            } else {
                0
            };
            let body_len: usize = formatted[..keep].iter().map(|r| r.len() + 1).sum();
            if heading_len + body_len + tail_len <= wc_budget {
                break;
            }
            keep -= 1;
        }
        let mut wc_rows: Vec<String> = formatted.into_iter().take(keep).collect();
        let more = total_other - keep;
        if more > 0 {
            wc_rows.push(format!("- ... +{more} more"));
        }
        preformatted_section!("What changed?", wc_rows);
    }
    if show_diff {
        let avail = max_bytes.saturating_sub(s.len());
        let reserve = following_prod_bytes.min(avail * 2 / 3);
        append_diff_hunks(&mut s, &b.diff_hunks, avail.saturating_sub(reserve));
    }
    preformatted_section!("Which callers need updates?", direct_rows);
    preformatted_section!("Which obligations remain?", remaining_rows);
    preformatted_section!("Guard field reads", guard_rows);
    section!(
        "Indirect and RPC callers",
        indirect,
        c,
        "{}",
        format_caller_row(c)
    );
    section!(
        "What usually changes together?",
        &b.missed_cochange_peers,
        p,
        "- {} ↔ {} ({} commits, {:.2})",
        p.rel_path,
        p.peer_path,
        p.co_commits,
        p.weight
    );
    section!("Which tests should run?", &b.suggested_tests, t, "- {t}");
    section!(
        "Cross-Crate Signatures",
        &b.cross_crate_callees,
        c,
        "- {}:{} {} (← {}) — {}",
        c.rel_path,
        c.line,
        c.qualified_name,
        c.called_by,
        c.signature
    );
    section!(
        "Which siblings diverged?",
        &b.blast_siblings,
        h,
        "- {}:{} {} ↔ {} ({})",
        h.rel_path,
        h.line,
        h.symbol,
        h.peer_of,
        h.reason
    );
    preformatted_section!("What else needs review?", other_rows);
    s
}
#[test]
fn r22_unsorted_urgent() -> T3Result<()> {
    let ob = |priority: &str| ReviewObligationHit {
        priority: priority.into(),
        kind: ObligationKind::CallerUpdate,
        target_path: "t".into(),
        target_symbol: None,
        line: 1,
        source_symbol: "s".into(),
        contract_key: None,
        reason: "check".into(),
    };
    let mut b = ReviewBrief {
        cross_crate_callees: vec![],
        risk_level: String::new(),
        baseline_degraded: false,
        changed_symbols: vec![],
        unmodified_callers: vec![],
        blast_siblings: vec![],
        missed_cochange_peers: vec![],
        unresolved_obligations: vec![ob("critical")],
        incremental_arch_alerts: vec![],
        suggested_tests: vec![],
        estimated_bytes: 0,
        truncated: true,
        omitted_counts: ReviewBriefOmitted::default(),
    };
    let budget = b.sync_bytes()? + 8;
    b.unresolved_obligations.insert(0, ob("medium"));
    b.fit(budget)?;
    assert_eq!(b.unresolved_obligations, [ob("critical")]);
    Ok(())
}
