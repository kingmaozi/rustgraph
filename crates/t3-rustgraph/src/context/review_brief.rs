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
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewExtras {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audit_hints: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inline_snippets: Vec<EvidenceSnippet>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub snippet_changes: BTreeMap<String, u32>,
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
    let (report, base_exports) = obligations::impact_between_with_exports(
        base,
        head,
        &ImpactBetweenRequest {
            changes: changes.clone(),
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
    let (alerts, siblings, cross_crate_callees, signals, selected) = with_adapter(head, |a| {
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
    pub(super) fn ranges(&self) -> impl Iterator<Item = (&str, u32, u32)> {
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

/// Render evidence in review order and cut only at UTF-8 boundaries.
pub fn format_review_brief(b: &ReviewBrief, max_bytes: usize) -> String {
    let hints_reserve = if b.audit_hints.is_empty() {
        0
    } else {
        let raw =
            "## Audit hints\n".len() + b.audit_hints.iter().map(|h| h.len() + 3).sum::<usize>();
        raw.min(max_bytes * 2 / 5)
    };
    let effective_max = max_bytes.saturating_sub(hints_reserve);
    // Guarantee the title and risk metadata a bounded share first, as in
    // format_context_pack_v3. metadata_budget only reserves its 38%
    // evidence share at >= 3000 bytes, so apply the same reserve below.
    let metadata_cap = if b.inline_snippets.is_empty() {
        effective_max
    } else if effective_max >= 3000 {
        inline::metadata_budget(effective_max, true, 38)
    } else {
        effective_max - (effective_max / 100 * 38 + effective_max % 100 * 38 / 100)
    };
    let mut s = render_metadata(b, metadata_cap);
    if !b.audit_hints.is_empty() {
        let hint_limit = if b.inline_snippets.is_empty() {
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
    inline::append(
        &mut s,
        max_bytes,
        &b.inline_snippets,
        Some(&b.snippet_changes),
        b.ranges(),
    );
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

fn render_metadata(b: &ReviewBrief, max_bytes: usize) -> String {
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
    let direct_rows: Vec<String> = direct.iter().map(|c| format_caller_row(c)).collect();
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
    if !other_changes.is_empty() {
        let total_other = other_changes.len() + b.omitted_counts.changed_symbols;
        let avail = max_bytes.saturating_sub(s.len());
        let prod_reserve = (direct_prod_bytes + remaining_prod_bytes + guard_bytes).min(avail / 2);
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
