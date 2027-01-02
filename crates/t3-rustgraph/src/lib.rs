//! Local Rust + SQLite + Tree-sitter code graph engine.
//!
//! Provides subproject- and worktree-isolated structural indexing (`graph.sqlite`),
//! non-blocking `flock`-guarded incremental Lazy Sync, zero-write `t3_strict_ro`
//! read-only mode for `<5ms` hooks, FTS5 symbol search, callers/callees/impact
//! traversal, Tarjan SCC cycle detection, and deterministic bloat signals.

pub mod census;
pub mod context;
pub mod extract;
pub mod format;
pub use format::*;
pub mod manifest;
pub mod query;
pub mod resident;
pub mod schema;
pub mod store;
pub mod types;

#[cfg(test)]
mod tests;

pub use store::{
    CodeGraph, LOCK_FILE_NAME, RustGraph, codegraph_dir_for, has_readable_graph,
    legacy_codegraph_dir_for, rustgraph_dir_for,
};
pub use types::{
    BloatReport, BloatThresholds, CodeGraphStatus, DuplicateWheelGroup, EdgeHit, EdgeKind,
    ImpactReport, Language, ModuleCycle, ModuleSummary, OversizedFileSignal, OversizedSymbolSignal,
    ProjectSkeleton, RustGraphStatus, SymbolHit, SymbolKind, SyncReport,
};

/// Crate version exported for CLI diagnostics.
pub const CRATE_VERSION: &str = env!("CARGO_PKG_VERSION");
pub use arch_rules::*;
pub use context::{
    ContextPackV3, ContextProfile, ContextRequestV3, EvidenceRef, EvidenceSnippet,
    ReadEvidenceReport, TieredSummaryItem, arch_rules, context_pack_v3, format_context_pack_v3,
    format_context_pack_v3_with_profile, format_context_pack_v3_with_profile_snippets, obligations,
    parse_evidence_shorthand, read_evidence, read_evidence_fair, test_select,
};
pub use context::{
    ReviewBrief, ReviewBriefOmitted, ReviewBriefRequest, ReviewCallerHit, ReviewChangedSymbol,
    ReviewCrossCrateCallee, ReviewObligationHit, ReviewSiblingHit, format_review_brief,
    review_brief,
};
pub use context::{
    cochange_peers, contract_peers, hook_recall_readonly, multi_source_bfs, verify_anchors,
};
pub use obligations::*;
pub use test_select::*;
pub use types::{
    AnchorCheckResult, AnchorDriftState, AnchorProbe, CoChangeHit, ContractSiteHit,
    HookRecallPayload, HookSymbolHit, MultiSeedNode, MultiSeedRequest, MultiSeedTraversal,
    SeedPathEdge,
};
