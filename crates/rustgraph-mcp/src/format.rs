//! Compact tool responses use the core renderer and a shared query budget.
use t3_rustgraph::{
    self as graph, CoChangeHit, EdgeHit, ImpactReport, ObligationTestPlan, ProjectSkeleton,
    context::{BlastReport, SearchMatch},
    format as md,
};
pub fn status(s: &graph::RustGraphStatus) -> String {
    md::format_status_markdown(s)
}
pub fn skeleton(s: &ProjectSkeleton) -> String {
    md::format_skeleton_markdown(s, md::DEFAULT_TOOL_MARKDOWN_BUDGET_BYTES)
}
pub fn search(items: &[SearchMatch]) -> String {
    md::format_matches_markdown(items, md::DEFAULT_TOOL_MARKDOWN_BUDGET_BYTES)
}
pub fn callers(items: &[EdgeHit]) -> String {
    md::format_callers_markdown(items, md::DEFAULT_TOOL_MARKDOWN_BUDGET_BYTES)
}
pub fn callees(items: &[EdgeHit]) -> String {
    md::format_callees_markdown(items, md::DEFAULT_TOOL_MARKDOWN_BUDGET_BYTES)
}
pub fn impact(r: &ImpactReport) -> String {
    md::format_impact_markdown(r, md::DEFAULT_TOOL_MARKDOWN_BUDGET_BYTES)
}
pub fn blast(r: &BlastReport) -> String {
    md::format_blast_markdown(r, md::DEFAULT_TOOL_MARKDOWN_BUDGET_BYTES)
}
pub fn peers(items: &[CoChangeHit]) -> String {
    md::format_cochange_peers_markdown(items, md::DEFAULT_TOOL_MARKDOWN_BUDGET_BYTES)
}
pub fn tests(p: &ObligationTestPlan) -> String {
    md::format_obligations_markdown(p, md::DEFAULT_TOOL_MARKDOWN_BUDGET_BYTES)
}
pub fn evidence(r: &graph::ReadEvidenceReport, budget: usize) -> String {
    // Multi-ref callers historically budget source bytes, excluding framing.
    if r.snippets.len() != 1 {
        return md::format_read_evidence_markdown(r, 0);
    }
    if budget == 0 {
        return String::new();
    }
    const TIP: &str = "\n_Tip: batch multiple refs in ONE call (path1:L1-L40 path2:L50-L90) to avoid serial turn overhead._";
    let mut text = md::format_read_evidence_markdown(r, budget);
    if text.len() + TIP.len() <= budget {
        text.push_str(TIP);
    }
    text
}
