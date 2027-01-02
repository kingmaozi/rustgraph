use std::collections::{BTreeSet, HashSet};

use serde::{Deserialize, Serialize};
use t3_core::T3Result;

use super::{
    BlastRequest, ContextPackV3, ContextView, blast_radius_and_siblings, format_context_pack_v3,
    pin, review_brief, truncate_utf8,
};
use crate::census::module_bucket_for_path;
use crate::store::is_test_rel_path;
use crate::test_select::select_minimal_tests;
use crate::types::{EdgeHit, ProjectSkeleton};

const HINT_WORKER: &str = "_Worker profile: verify target symbols and nearby tests before editing; batch any follow-up read-evidence calls._";
const HINT_BUILD: &str = "_Build profile: read target files and related test/sibling files natively in full before editing to preserve exact contracts, schemas, and error messages; avoid replacing full-file reads with repeated read-evidence calls._";
const HINT_CODING: &str = "_Coding profile: inspect full invariant-bearing files, lock/state callers, and sibling regression tests natively before editing; verify with review-brief --diff and select-tests --diff._";
const HINT_REVIEW: &str = "_Review profile: inspect full caller/contract context and changed lines before reporting BLOCKs; use review-brief --diff for diff-centric audits._";
const HINT_EXPLORER: &str = "_Explorer profile: follow exact file:line anchors above; batch read-evidence or read full enclosing functions natively to verify preconditions/early-returns before reporting root causes or BLOCKs._";

const MAX_TARGETS: usize = 6;
const MAX_SIBLING_FILES: usize = 6;
const MAX_TESTS: usize = 6;
const MAX_CONTRACT_AND_SIBLINGS: usize = 8;
const MAX_ANCHOR_QUERIES_BUILD: usize = 4;
const MAX_ANCHOR_QUERIES_CODING: usize = 3;
const MAX_ANCHOR_QUERIES_EXPLORER: usize = 4;
const MAX_CALL_HITS: usize = 6;
const MAX_MODULE_LINES: usize = 6;
const MAX_PROFILE_RESERVE: usize = 1800;

/// Optional role profile that appends targeted, read-only context sections
/// to [`ContextPackV3`] Markdown output without altering the underlying pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextProfile {
    Worker,
    Build,
    Coding,
    Review,
    Explorer,
}

impl ContextProfile {
    /// Parses a profile name, trimming whitespace and ignoring ASCII case.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "worker" => Some(Self::Worker),
            "build" => Some(Self::Build),
            "coding" => Some(Self::Coding),
            "review" => Some(Self::Review),
            "explorer" => Some(Self::Explorer),
            _ => None,
        }
    }

    /// Returns the canonical `snake_case` name of this profile.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Worker => "worker",
            Self::Build => "build",
            Self::Coding => "coding",
            Self::Review => "review",
            Self::Explorer => "explorer",
        }
    }
}

struct SupplementGroup {
    header: &'static str,
    entries: Vec<String>,
}

struct Supplement {
    heading: Option<&'static str>,
    groups: Vec<SupplementGroup>,
    hint: &'static str,
}

impl Supplement {
    fn hint_only(hint: &'static str) -> Self {
        Self {
            heading: None,
            groups: Vec::new(),
            hint,
        }
    }

    fn render_full(&self) -> String {
        let mut lines = Vec::new();
        if let Some(heading) = self.heading {
            lines.push(heading);
        }
        for group in &self.groups {
            if group.entries.is_empty() {
                continue;
            }
            lines.push(group.header);
            for entry in &group.entries {
                lines.push(entry.as_str());
            }
        }
        lines.push(self.hint);
        lines.join("\n")
    }

    fn render_within(&self, rem: usize) -> String {
        if rem == 0 {
            return String::new();
        }
        let full = self.render_full();
        if full.len() <= rem {
            return full;
        }
        let Some(heading) = self.heading else {
            return if self.hint.len() <= rem {
                self.hint.to_owned()
            } else {
                truncate_utf8(self.hint, rem).to_owned()
            };
        };
        if heading.len() > rem {
            return if self.hint.len() <= rem {
                self.hint.to_owned()
            } else {
                truncate_utf8(self.hint, rem).to_owned()
            };
        }

        let mut avail = rem - heading.len();
        let keep_hint = if self.hint.len() < avail {
            avail -= 1 + self.hint.len();
            true
        } else {
            false
        };

        let non_empty: Vec<&SupplementGroup> = self
            .groups
            .iter()
            .filter(|g| !g.entries.is_empty())
            .collect();
        let mut emitted: Vec<Vec<&str>> = vec![Vec::new(); non_empty.len()];
        let max_entries = non_empty.iter().map(|g| g.entries.len()).max().unwrap_or(0);

        // Round-robin across subgroups so every subgroup keeps its core items first.
        for round in 0..max_entries {
            for (gi, group) in non_empty.iter().enumerate() {
                let Some(entry) = group.entries.get(round) else {
                    continue;
                };
                let header_cost = if emitted[gi].is_empty() {
                    1 + group.header.len()
                } else {
                    0
                };
                let full_cost = header_cost + 1 + entry.len();
                if full_cost <= avail {
                    emitted[gi].push(entry.as_str());
                    avail -= full_cost;
                } else if let Some((first_line, _)) = entry.split_once('\n') {
                    let short_cost = header_cost + 1 + first_line.len();
                    if short_cost <= avail {
                        emitted[gi].push(first_line);
                        avail -= short_cost;
                    }
                }
            }
        }

        let any_emitted = emitted.iter().any(|items| !items.is_empty());
        if !any_emitted && !keep_hint {
            return truncate_utf8(&full, rem).to_owned();
        }

        let mut out = String::with_capacity(rem);
        out.push_str(heading);
        for (gi, group) in non_empty.iter().enumerate() {
            if emitted[gi].is_empty() {
                continue;
            }
            out.push('\n');
            out.push_str(group.header);
            for line in &emitted[gi] {
                out.push('\n');
                out.push_str(line);
            }
        }
        if keep_hint {
            out.push('\n');
            out.push_str(self.hint);
        }
        out
    }
}

/// Renders a [`ContextPackV3`] in Markdown, optionally appending read-only
/// role-specific guidance sections while strictly honoring `budget_bytes`.
///
/// When `profile` is `None`, returns [`format_context_pack_v3`] verbatim with
/// zero extra queries.
///
/// Caller guard windows (`|>`) are included only when `pack.inline_snippets`
/// is non-empty; use [`format_context_pack_v3_with_profile_snippets`] to control
/// source window reading explicitly.
pub fn format_context_pack_v3_with_profile(
    view: ContextView<'_>,
    pack: &ContextPackV3,
    budget_bytes: usize,
    profile: Option<ContextProfile>,
) -> T3Result<String> {
    format_context_pack_v3_with_profile_snippets(
        view,
        pack,
        budget_bytes,
        profile,
        !pack.inline_snippets.is_empty(),
    )
}

/// Renders a [`ContextPackV3`] in Markdown with an optional role profile and
/// explicit control over whether caller guard source windows (`|>`) are read
/// from disk and appended.
///
/// When `profile` is `None`, returns [`format_context_pack_v3`] verbatim with
/// zero extra queries. When `include_source_windows` is `false`,
/// `coding` and `explorer` profiles skip `caller_guard_windows` completely
/// (zero disk reads, zero `|>` lines) while retaining exact caller/callee
/// relations and `file:Lline` locations.
pub fn format_context_pack_v3_with_profile_snippets(
    view: ContextView<'_>,
    pack: &ContextPackV3,
    budget_bytes: usize,
    profile: Option<ContextProfile>,
    include_source_windows: bool,
) -> T3Result<String> {
    let Some(profile) = profile else {
        return Ok(format_context_pack_v3(pack, budget_bytes));
    };
    if budget_bytes == 0 {
        return Ok(String::new());
    }

    let base_full = format_context_pack_v3(pack, budget_bytes);
    let supplement = match profile {
        ContextProfile::Worker => Supplement::hint_only(HINT_WORKER),
        ContextProfile::Review => Supplement::hint_only(HINT_REVIEW),
        ContextProfile::Build => {
            let _pin = pin(view)?;
            build_supplement(view, pack)?
        }
        ContextProfile::Coding => {
            let _pin = pin(view)?;
            coding_supplement(view, pack, budget_bytes, include_source_windows)?
        }
        ContextProfile::Explorer => {
            let _pin = pin(view)?;
            explorer_supplement(view, pack, budget_bytes, include_source_windows)?
        }
    };

    let full_supp = supplement.render_full();
    if full_supp.is_empty() {
        return Ok(truncate_utf8(&base_full, budget_bytes).to_owned());
    }
    if base_full.is_empty() {
        return Ok(supplement.render_within(budget_bytes));
    }
    if base_full.len() + 1 + full_supp.len() <= budget_bytes {
        let mut out = String::with_capacity(base_full.len() + 1 + full_supp.len());
        out.push_str(&base_full);
        out.push('\n');
        out.push_str(&full_supp);
        return Ok(out);
    }

    let raw_reserve = match profile {
        ContextProfile::Worker | ContextProfile::Review => full_supp.len().min(budget_bytes / 5),
        ContextProfile::Build | ContextProfile::Coding | ContextProfile::Explorer => {
            let cap = (budget_bytes.saturating_mul(28) / 100).min(MAX_PROFILE_RESERVE);
            full_supp.len().min(cap)
        }
    };
    let max_reserve = raw_reserve.min(budget_bytes.saturating_sub(1));
    let must_keep_slices = !pack.evidence_refs.is_empty() && base_full.contains("## Read Slices\n");

    let mut base = format_context_pack_v3(pack, budget_bytes.saturating_sub(max_reserve + 1));

    // Preserve `## Read Slices` whenever the base pack had it at full budget.
    if must_keep_slices && !base.contains("## Read Slices\n") {
        let mut lo = 0usize;
        let mut hi = max_reserve;
        let mut best_base = base_full;
        while lo + 1 < hi {
            let mid = lo + (hi - lo) / 2;
            let candidate = format_context_pack_v3(pack, budget_bytes.saturating_sub(mid + 1));
            if candidate.contains("## Read Slices\n") {
                best_base = candidate;
                lo = mid;
            } else {
                hi = mid;
            }
        }
        base = best_base;
    }

    if base.len() > budget_bytes {
        base = truncate_utf8(&base, budget_bytes).to_owned();
    }

    let rem = if base.is_empty() {
        budget_bytes
    } else {
        budget_bytes.saturating_sub(base.len() + 1)
    };
    let rendered_supp = supplement.render_within(rem);
    if rendered_supp.is_empty() {
        return Ok(base);
    }

    let mut out = if base.is_empty() {
        rendered_supp
    } else {
        let mut buf = String::with_capacity(base.len() + 1 + rendered_supp.len());
        buf.push_str(&base);
        buf.push('\n');
        buf.push_str(&rendered_supp);
        buf
    };
    if out.len() > budget_bytes {
        out.truncate(out.floor_char_boundary(budget_bytes));
    }
    Ok(out)
}

fn target_files_from_pack(pack: &ContextPackV3, limit: usize) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for a in &pack.anchors {
        if seen.insert(a.rel_path.as_str()) {
            out.push(a.rel_path.clone());
            if out.len() >= limit {
                break;
            }
        }
    }
    out
}

fn blast_targets_from_pack(pack: &ContextPackV3, limit: usize) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for a in &pack.anchors {
        if is_test_rel_path(&a.rel_path) {
            continue;
        }
        let target = if a.kind == "line" {
            a.rel_path.as_str()
        } else {
            a.qualified_name.as_str()
        };
        if !target.is_empty() && seen.insert(target) {
            out.push(target.to_owned());
            if out.len() >= limit {
                break;
            }
        }
    }
    out
}

fn anchor_symbols_for_calls(pack: &ContextPackV3, limit: usize) -> Vec<String> {
    let mut ordered: Vec<&super::AnchorFact> =
        pack.anchors.iter().filter(|a| a.kind != "line").collect();
    ordered.sort_by_key(|a| is_test_rel_path(&a.rel_path));
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for a in ordered {
        if !a.qualified_name.is_empty() && seen.insert(a.qualified_name.as_str()) {
            out.push(a.qualified_name.clone());
            if out.len() >= limit {
                break;
            }
        }
    }
    out
}

fn query_calls(
    view: ContextView<'_>,
    symbol: &str,
    incoming: bool,
    limit: usize,
) -> T3Result<Vec<EdgeHit>> {
    match (view, incoming) {
        (ContextView::Resident(g), true) => Ok(g.callers(symbol, 1, limit)),
        (ContextView::Resident(g), false) => Ok(g.callees(symbol, 1, limit)),
        (ContextView::Store(g), true) => g.callers(symbol, 1, limit),
        (ContextView::Store(g), false) => g.callees(symbol, 1, limit),
    }
}

fn query_skeleton(
    view: ContextView<'_>,
    max_modules: usize,
    max_hubs: usize,
) -> T3Result<ProjectSkeleton> {
    match view {
        ContextView::Resident(g) => Ok(g.project_skeleton(max_modules, max_hubs)),
        ContextView::Store(g) => g.project_skeleton(max_modules, max_hubs),
    }
}

fn dedup_sorted_callers(mut hits: Vec<EdgeHit>, limit: usize) -> Vec<EdgeHit> {
    hits.sort_by(|a, b| {
        (
            is_test_rel_path(&a.src_rel_path),
            a.src_rel_path.as_str(),
            a.line,
            a.src_name.as_str(),
            a.dst_name.as_str(),
            a.edge_kind.as_str(),
        )
            .cmp(&(
                is_test_rel_path(&b.src_rel_path),
                b.src_rel_path.as_str(),
                b.line,
                b.src_name.as_str(),
                b.dst_name.as_str(),
                b.edge_kind.as_str(),
            ))
    });
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for hit in hits {
        let key = (
            hit.src_name.clone(),
            hit.dst_name.clone(),
            hit.src_rel_path.clone(),
        );
        if seen.insert(key) {
            out.push(hit);
            if out.len() >= limit {
                break;
            }
        }
    }
    out
}

fn dedup_sorted_callees(mut hits: Vec<EdgeHit>, limit: usize) -> Vec<EdgeHit> {
    hits.sort_by(|a, b| {
        let a_dst = a.dst_rel_path.as_deref().unwrap_or(&a.src_rel_path);
        let b_dst = b.dst_rel_path.as_deref().unwrap_or(&b.src_rel_path);
        (
            is_test_rel_path(a_dst),
            a_dst,
            a.line,
            a.src_name.as_str(),
            a.dst_name.as_str(),
            a.edge_kind.as_str(),
        )
            .cmp(&(
                is_test_rel_path(b_dst),
                b_dst,
                b.line,
                b.src_name.as_str(),
                b.dst_name.as_str(),
                b.edge_kind.as_str(),
            ))
    });
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for hit in hits {
        let dst_path = hit
            .dst_rel_path
            .as_deref()
            .unwrap_or(&hit.src_rel_path)
            .to_owned();
        let key = (
            hit.src_name.clone(),
            hit.dst_name.clone(),
            dst_path,
            hit.line,
        );
        if seen.insert(key) {
            out.push(hit);
            if out.len() >= limit {
                break;
            }
        }
    }
    out
}

fn merge_related_tests(
    view: ContextView<'_>,
    pack: &ContextPackV3,
    target_files: &[String],
    fallback_files: &[String],
    limit: usize,
) -> T3Result<Vec<String>> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for t in &pack.test_plan.selected_tests {
        if seen.insert(t.rel_path.clone()) {
            out.push(t.rel_path.clone());
            if out.len() >= limit {
                return Ok(out);
            }
        }
    }
    if !target_files.is_empty() {
        let plan = select_minimal_tests(view, &[], target_files, None, limit)?;
        for t in plan.selected_tests {
            if seen.insert(t.rel_path.clone()) {
                out.push(t.rel_path);
                if out.len() >= limit {
                    return Ok(out);
                }
            }
        }
    }
    if out.is_empty() && !fallback_files.is_empty() {
        let slice = &fallback_files[..fallback_files.len().min(3)];
        let plan = select_minimal_tests(view, &[], slice, None, limit)?;
        for t in plan.selected_tests {
            if seen.insert(t.rel_path.clone()) {
                out.push(t.rel_path);
                if out.len() >= limit {
                    break;
                }
            }
        }
    }
    Ok(out)
}

fn build_supplement(view: ContextView<'_>, pack: &ContextPackV3) -> T3Result<Supplement> {
    let target_files = target_files_from_pack(pack, MAX_TARGETS);
    let target_set: HashSet<&str> = target_files.iter().map(String::as_str).collect();

    let mut sibling_seen = HashSet::new();
    let mut sibling_templates = Vec::new();
    let mut cochange_sorted: Vec<_> = pack.cochange_related.iter().collect();
    cochange_sorted.sort_by(|a, b| {
        is_test_rel_path(&a.peer_path)
            .cmp(&is_test_rel_path(&b.peer_path))
            .then_with(|| b.weight.total_cmp(&a.weight))
            .then_with(|| a.peer_path.cmp(&b.peer_path))
            .then_with(|| a.rel_path.cmp(&b.rel_path))
    });
    for c in cochange_sorted {
        if is_test_rel_path(&c.peer_path) || target_set.contains(c.peer_path.as_str()) {
            continue;
        }
        if sibling_seen.insert(c.peer_path.clone()) {
            sibling_templates.push(c.peer_path.clone());
            if sibling_templates.len() >= MAX_SIBLING_FILES {
                break;
            }
        }
    }
    if sibling_templates.len() < MAX_SIBLING_FILES {
        let blast_targets = blast_targets_from_pack(pack, MAX_ANCHOR_QUERIES_BUILD);
        if !blast_targets.is_empty() {
            let report = blast_radius_and_siblings(
                view,
                &BlastRequest {
                    targets: blast_targets,
                    depth: 1,
                    max_siblings: MAX_SIBLING_FILES,
                    max_tests: 0,
                },
            )?;
            let mut siblings = report.siblings;
            siblings.sort_by(|a, b| {
                (a.rel_path.as_str(), a.qualified_name.as_str())
                    .cmp(&(b.rel_path.as_str(), b.qualified_name.as_str()))
            });
            for s in siblings {
                if is_test_rel_path(&s.rel_path) || target_set.contains(s.rel_path.as_str()) {
                    continue;
                }
                if sibling_seen.insert(s.rel_path.clone()) {
                    sibling_templates.push(s.rel_path);
                    if sibling_templates.len() >= MAX_SIBLING_FILES {
                        break;
                    }
                }
            }
        }
    }

    let tests = merge_related_tests(view, pack, &target_files, &sibling_templates, MAX_TESTS)?;

    Ok(Supplement {
        heading: Some("## Build Wiring & Reference Files"),
        groups: vec![
            SupplementGroup {
                header: "### Target Files",
                entries: target_files.into_iter().map(|p| format!("- {p}")).collect(),
            },
            SupplementGroup {
                header: "### Sibling Templates",
                entries: sibling_templates
                    .into_iter()
                    .map(|p| format!("- {p}"))
                    .collect(),
            },
            SupplementGroup {
                header: "### Related Tests & Fixtures",
                entries: tests.into_iter().map(|p| format!("- {p}")).collect(),
            },
        ],
        hint: HINT_BUILD,
    })
}

fn coding_supplement(
    view: ContextView<'_>,
    pack: &ContextPackV3,
    budget_bytes: usize,
    include_source_windows: bool,
) -> T3Result<Supplement> {
    let target_files = target_files_from_pack(pack, MAX_TARGETS);

    let mut peers_seen = HashSet::new();
    let mut peers_entries = Vec::new();
    let blast_targets = blast_targets_from_pack(pack, MAX_ANCHOR_QUERIES_BUILD);
    if !blast_targets.is_empty() {
        let report = blast_radius_and_siblings(
            view,
            &BlastRequest {
                targets: blast_targets,
                depth: 1,
                max_siblings: MAX_SIBLING_FILES,
                max_tests: 0,
            },
        )?;
        let mut siblings = report.siblings;
        siblings.sort_by(|a, b| {
            (a.rel_path.as_str(), a.qualified_name.as_str())
                .cmp(&(b.rel_path.as_str(), b.qualified_name.as_str()))
        });
        for s in siblings {
            let line = format!("- {} {}", s.rel_path, s.qualified_name);
            if peers_seen.insert(line.clone()) {
                peers_entries.push(line);
                if peers_entries.len() >= MAX_CONTRACT_AND_SIBLINGS {
                    break;
                }
            }
        }
    }
    if peers_entries.len() < MAX_CONTRACT_AND_SIBLINGS {
        let mut contracts: Vec<_> = pack.contract_peers.iter().collect();
        contracts.sort_by_key(|c| {
            (
                c.rel_path.as_str(),
                c.line,
                c.role.as_str(),
                c.contract_key.as_str(),
            )
        });
        for c in contracts {
            let line = format!("- {}:{} {} {}", c.rel_path, c.line, c.role, c.contract_key);
            if peers_seen.insert(line.clone()) {
                peers_entries.push(line);
                if peers_entries.len() >= MAX_CONTRACT_AND_SIBLINGS {
                    break;
                }
            }
        }
    }

    let call_targets = anchor_symbols_for_calls(pack, MAX_ANCHOR_QUERIES_CODING);
    let mut raw_callers = Vec::new();
    for sym in &call_targets {
        raw_callers.extend(query_calls(view, sym, true, MAX_CALL_HITS)?);
    }
    let callers = dedup_sorted_callers(raw_callers, MAX_CALL_HITS);
    let windows = if include_source_windows {
        let guard_budget = (budget_bytes.saturating_mul(18) / 100).min(900);
        review_brief::caller_guard_windows(view, &callers, guard_budget)?
    } else {
        std::collections::BTreeMap::new()
    };
    let caller_entries: Vec<String> = callers
        .iter()
        .map(|e| {
            let key = (
                e.src_name.clone(),
                e.dst_name.clone(),
                e.src_rel_path.clone(),
            );
            let mut item = format!(
                "- {}:L{} {} -> {}",
                e.src_rel_path, e.line, e.src_name, e.dst_name
            );
            if let Some(win) = windows.get(&key) {
                for wl in win.lines() {
                    item.push_str("\n  ");
                    item.push_str(wl);
                }
            }
            item
        })
        .collect();

    let tests = merge_related_tests(view, pack, &target_files, &[], MAX_TESTS)?;

    Ok(Supplement {
        heading: Some("## Redline Invariants & Blast Map"),
        groups: vec![
            SupplementGroup {
                header: "### Blast Siblings / Contract Peers",
                entries: peers_entries,
            },
            SupplementGroup {
                header: "### Caller Guard Context",
                entries: caller_entries,
            },
            SupplementGroup {
                header: "### Regression Tests",
                entries: tests.into_iter().map(|p| format!("- {p}")).collect(),
            },
        ],
        hint: HINT_CODING,
    })
}

fn explorer_supplement(
    view: ContextView<'_>,
    pack: &ContextPackV3,
    budget_bytes: usize,
    include_source_windows: bool,
) -> T3Result<Supplement> {
    let focused_modules: BTreeSet<String> = pack
        .anchors
        .iter()
        .map(|a| module_bucket_for_path(&a.rel_path))
        .collect();
    let skeleton = query_skeleton(view, 12, 8)?;
    let mut modules: Vec<_> = skeleton.top_modules.iter().collect();
    modules.sort_by_key(|m| !focused_modules.contains(&m.module));
    let module_entries: Vec<String> = modules
        .into_iter()
        .take(MAX_MODULE_LINES)
        .map(|m| {
            format!(
                "- {} ({}f, {}s, in:{}, out:{})",
                m.module, m.file_count, m.symbol_count, m.incoming_deps, m.outgoing_deps
            )
        })
        .collect();

    let call_targets = anchor_symbols_for_calls(pack, MAX_ANCHOR_QUERIES_EXPLORER);
    let mut raw_callers = Vec::new();
    let mut raw_callees = Vec::new();
    for sym in &call_targets {
        raw_callers.extend(query_calls(view, sym, true, 4)?);
        raw_callees.extend(query_calls(view, sym, false, 4)?);
    }
    let callers = dedup_sorted_callers(raw_callers, MAX_CALL_HITS);
    let callees = dedup_sorted_callees(raw_callees, MAX_CALL_HITS);
    let windows = if include_source_windows {
        let guard_budget = (budget_bytes.saturating_mul(12) / 100).min(600);
        review_brief::caller_guard_windows(view, &callers, guard_budget)?
    } else {
        std::collections::BTreeMap::new()
    };

    let mut chain_entries = Vec::new();
    for e in &callers {
        let key = (
            e.src_name.clone(),
            e.dst_name.clone(),
            e.src_rel_path.clone(),
        );
        let mut item = format!(
            "- caller {}:L{} {} -> {}",
            e.src_rel_path, e.line, e.src_name, e.dst_name
        );
        if let Some(win) = windows.get(&key) {
            for wl in win.lines() {
                item.push_str("\n  ");
                item.push_str(wl);
            }
        }
        chain_entries.push(item);
    }
    for e in &callees {
        let mut row = format!(
            "- callee {}:L{} {} -> {}",
            e.src_rel_path, e.line, e.src_name, e.dst_name
        );
        if let Some(dst_path) = e.dst_rel_path.as_deref()
            && dst_path != e.src_rel_path
        {
            row.push_str(" -> ");
            row.push_str(dst_path);
        }
        chain_entries.push(row);
    }

    Ok(Supplement {
        heading: Some("## Architecture Slice & Call Chain"),
        groups: vec![
            SupplementGroup {
                header: "### Module Slice",
                entries: module_entries,
            },
            SupplementGroup {
                header: "### 1-Hop Callers & Callees",
                entries: chain_entries,
            },
        ],
        hint: HINT_EXPLORER,
    })
}
