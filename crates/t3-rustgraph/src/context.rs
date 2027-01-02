//! Read-only Agent Context Compiler primitives over [`RustGraph`] and [`GraphSnapshot`].
//!
//! Provides four deterministic, zero-write analysis primitives:
//! - [`context_pack`] — budget-bounded anchor, call-chain, sibling, and test-plan assembly
//! - [`blast_radius_and_siblings`] — multi-target reverse impact and isomorphic sibling recall
//! - [`impact_diff`] — line-range diff mapping with hard-path escalation and cycle intersection
//! - [`architecture_slice`] — module topology, hubs, dependencies, cycles, and stability digest

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

use rusqlite::params;
use serde::{Deserialize, Serialize};
use t3_core::{T3Result, sha256_hex};

use crate::RustGraph;
use crate::census::module_bucket_for_path;
use crate::query::hydrate_symbols;
use crate::resident::GraphSnapshot;
use crate::schema::{has_table, sqlite_err};
use crate::store::is_test_rel_path;
use crate::store::scope::{LazyRebindings, ReadSnapshot, SnapshotStamp, VisibleScope};
use crate::types::{
    EdgeHit, ImpactReport, LangFamily, ModuleCycle, ModuleSummary, ProjectSkeleton,
    RustGraphStatus, SymbolHit, extract_prompt_code_tokens,
};

#[derive(Default)]
struct ByteCounter(usize);
impl std::io::Write for ByteCounter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 += bytes.len();
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
fn json_len<T: Serialize + ?Sized>(value: &T) -> T3Result<usize> {
    let mut count = ByteCounter::default();
    serde_json::to_writer(&mut count, value).map_err(|e| t3_core::T3Error::Other(e.to_string()))?;
    Ok(count.0)
}
fn digits(n: usize) -> usize {
    n.max(1).ilog10() as usize + 1
}
/// Least fixed point for the self-describing estimatedBytes field.
fn fixed_size(fixed: usize) -> usize {
    let mut n = fixed + 1;
    while n != fixed + digits(n) {
        n = fixed + digits(n);
    }
    n
}

pub(crate) fn sort_file_symbols(hits: &mut [SymbolHit]) {
    hits.sort_by(|a, b| {
        (a.line_start, &a.qualified_name, &a.id).cmp(&(b.line_start, &b.qualified_name, &b.id))
    });
}

// Store and Resident use the same directed endpoint and witness ordering.
pub(crate) fn add_neighbor(
    out: &mut bfs::Neighbors,
    key: &str,
    edge: EdgeHit,
    incoming: bool,
    limit: usize,
) {
    let next = if incoming {
        edge.src_symbol_id.clone()
    } else if let Some(id) = &edge.dst_symbol_id {
        id.clone()
    } else {
        return;
    };
    out.add(key, &next, edge, limit);
}

const HARD_PATH_KEYWORDS: &[&str] = &["schema", "migration", "contract", "auth", "lock"];
const MAX_SIBLING_CANDIDATES: usize = 96;
const MAX_CONTEXT_BLAST_TARGETS: usize = 64;
const MAX_RETURNED_AFFECTED_SYMBOLS: usize = 50;
const MAX_RETURNED_CHANGED_SYMBOLS: usize = 64;
const MAX_RETURNED_AFFECTED_FILES: usize = 64;
const MAX_FALLBACK_EXPORTED_PER_FILE: usize = 8;
const CONTEXT_IMPACT_EDGE_LIMIT: usize = 2048;

/// Read-only view over either an in-memory [`GraphSnapshot`] or a SQLite [`RustGraph`].
#[derive(Clone, Copy)]
pub enum ContextView<'a> {
    /// Zero-I/O resident CSR snapshot.
    Resident(&'a GraphSnapshot),
    /// Direct read-only SQLite store handle.
    Store(&'a RustGraph),
}

/// Request parameters for [`context_pack`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ContextRequestV2 {
    /// Optional free-form user prompt from which code identifiers are extracted.
    pub query: Option<String>,
    /// Explicit symbol names or qualified names to anchor on.
    pub symbols: Vec<String>,
    /// Explicit repository-relative file paths to include as anchors.
    pub files: Vec<String>,
    /// Optional language filter applied to symbol search.
    pub lang: Option<String>,
    /// Target serialized JSON character budget (clamped to `600..=32_000`).
    pub budget_chars: usize,
    /// Maximum number of ranked anchor facts returned.
    pub max_anchors: usize,
    /// Maximum number of anchor call chains expanded.
    pub max_call_chains: usize,
    /// Maximum number of isomorphic sibling facts returned.
    pub max_siblings: usize,
    /// Maximum number of targeted tests included in the test plan.
    pub max_tests: usize,
}

impl Default for ContextRequestV2 {
    fn default() -> Self {
        Self {
            query: None,
            symbols: Vec::new(),
            files: Vec::new(),
            lang: None,
            budget_chars: 6000,
            max_anchors: 12,
            max_call_chains: 8,
            max_siblings: 5,
            max_tests: 8,
        }
    }
}

/// Ranked symbol anchor included in a [`ContextPackV2`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AnchorFact {
    /// Source occurrence within this declaration, if selected by body search.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_line: Option<u32>,
    /// Stable or legacy symbol identifier.
    pub id: String,
    /// Repository-relative file path.
    pub rel_path: String,
    /// Qualified symbol name.
    pub qualified_name: String,
    /// Symbol kind (function, method, struct, class, etc.).
    pub kind: String,
    /// 1-based starting line number.
    pub line_start: u32,
    /// 1-based ending line number.
    pub line_end: u32,
    /// Incoming caller edge count.
    pub caller_count: u32,
    /// Outgoing callee edge count.
    pub callee_count: u32,
    /// Ranking relevance score.
    pub score: f64,
}

/// Direct and two-hop call neighborhood for a single anchor symbol.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CallChainFact {
    /// Qualified name of the anchor symbol.
    pub anchor: String,
    /// Incoming caller edges.
    pub callers: Vec<EdgeHit>,
    /// Outgoing callee edges.
    pub callees: Vec<EdgeHit>,
}

/// Structurally or behaviorally isomorphic sibling symbol.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SiblingFact {
    /// Qualified name of the sibling symbol.
    pub qualified_name: String,
    /// Repository-relative file path of the sibling symbol.
    pub rel_path: String,
    /// Composite similarity score in `[0.0, 1.0]`.
    pub score: f64,
    /// Human-readable evidence reasons contributing to the score.
    pub reasons: Vec<String>,
}

/// Concrete test file or test symbol target recommended for verification.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TestTarget {
    /// Repository-relative test file path.
    pub rel_path: String,
    /// Optional qualified name of a specific test symbol.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub qualified_name: Option<String>,
    /// Reason this test target was selected.
    pub reason: String,
}

/// Recommended verification scope derived from impact and risk signals.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum TestPlan {
    /// Run specific targeted test files or test symbols.
    Targeted {
        /// Concrete test targets to run.
        tests: Vec<TestTarget>,
    },
    /// Run module-level test suites for the affected modules.
    Module {
        /// Affected architectural module buckets.
        modules: Vec<String>,
        /// Reason module-level testing was chosen.
        reason: String,
    },
    /// Escalate to the full regression suite.
    FullRegression {
        /// Reason full regression is required.
        reason: String,
    },
}

/// Budget-bounded context pack compiled for an agent turn.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ContextPackV2 {
    /// Index freshness status (`"fresh"` or `"stale"`).
    pub freshness: String,
    /// Seed resolution coverage (`"ok"`, `"partial"`, or `"empty"`).
    pub coverage: String,
    /// Ranked anchor symbols.
    pub anchors: Vec<AnchorFact>,
    /// Expanded call chains for top anchors.
    pub call_chains: Vec<CallChainFact>,
    /// Sorted unique requested, matched, and impacted files, subject to the JSON budget.
    pub affected_files: Vec<String>,
    /// Isomorphic sibling symbols that may require coordinated edits.
    pub siblings: Vec<SiblingFact>,
    /// Recommended verification plan.
    pub required_tests: TestPlan,
    /// Unresolved seeds, fallbacks, or budget truncation markers.
    pub unknowns: Vec<String>,
    /// Whether staged budget truncation was applied.
    pub truncated: bool,
    /// Serialized JSON character length of this context pack.
    pub estimated_chars: usize,
}

/// Request parameters for [`blast_radius_and_siblings`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BlastRequest {
    /// Target symbol names, qualified names, or relative file paths.
    pub targets: Vec<String>,
    /// Reverse traversal depth (clamped to `1..=4`).
    pub depth: usize,
    /// Maximum number of sibling facts returned.
    pub max_siblings: usize,
    /// Maximum number of targeted tests returned.
    pub max_tests: usize,
}

impl Default for BlastRequest {
    fn default() -> Self {
        Self {
            targets: Vec::new(),
            depth: 2,
            max_siblings: 5,
            max_tests: 10,
        }
    }
}

/// Merged multi-target reverse blast radius, sibling list, and test plan.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BlastReport {
    /// Original target strings supplied in the request.
    pub targets: Vec<String>,
    /// Resolved seed symbols across all targets.
    pub matched_symbols: Vec<SymbolHit>,
    /// Aggregate risk level (`"low"`, `"medium"`, `"high"`, or `"unknown"`).
    pub risk_level: String,
    /// Reverse-impacted edges across all targets.
    pub affected_symbols: Vec<EdgeHit>,
    /// Sorted unique affected file paths.
    pub affected_files: Vec<String>,
    /// Sorted unique affected module buckets.
    pub affected_modules: Vec<String>,
    /// Ranked isomorphic sibling symbols.
    pub siblings: Vec<SiblingFact>,
    /// Recommended verification plan.
    pub test_plan: TestPlan,
    /// Unmatched target markers or coverage warnings.
    pub unknowns: Vec<String>,
    /// Total number of reverse-impacted edges before return truncation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_affected_symbols: Option<usize>,
    /// Total number of unique affected file paths before return truncation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_affected_files: Option<usize>,
}

/// Kind of file change represented by a [`ChangedRange`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum DiffChangeKind {
    /// File or hunk was newly added.
    Added,
    /// Existing file or hunk was modified.
    Modified,
    /// Existing file or hunk was deleted.
    Deleted,
    /// File was renamed from a previous path.
    Renamed {
        /// Previous repository-relative path.
        from: String,
    },
}

/// Single changed line range within a file for [`impact_diff`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ChangedRange {
    /// Current repository-relative file path.
    pub rel_path: String,
    /// 1-based start line in the pre-change file.
    pub old_line_start: u32,
    /// 1-based end line in the pre-change file.
    pub old_line_end: u32,
    /// 1-based start line in the post-change file.
    pub new_line_start: u32,
    /// 1-based end line in the post-change file.
    pub new_line_end: u32,
    /// Kind of diff change.
    pub kind: DiffChangeKind,
}

/// Request parameters for [`impact_diff`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DiffImpactRequest {
    /// Changed line ranges to map onto indexed symbols.
    pub changes: Vec<ChangedRange>,
    /// Reverse traversal depth (clamped to `1..=4`).
    pub max_depth: usize,
    /// Maximum number of sibling facts returned.
    pub max_siblings: usize,
    /// Maximum number of targeted tests returned.
    pub max_tests: usize,
}

impl Default for DiffImpactRequest {
    fn default() -> Self {
        Self {
            changes: Vec::new(),
            max_depth: 2,
            max_siblings: 5,
            max_tests: 10,
        }
    }
}

/// Diff-to-symbol impact report including siblings, test plan, and touched cycles.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DiffImpactReport {
    /// Indexed symbols overlapping the changed ranges.
    pub changed_symbols: Vec<SymbolHit>,
    /// Reverse-impacted edges from the changed symbols.
    pub affected_symbols: Vec<EdgeHit>,
    /// Sorted unique changed and impacted file paths.
    pub affected_files: Vec<String>,
    /// Ranked isomorphic sibling symbols.
    pub siblings: Vec<SiblingFact>,
    /// Recommended verification plan.
    pub test_plan: TestPlan,
    /// Module cycles intersecting affected or changed modules.
    pub touched_cycles: Vec<ModuleCycle>,
    /// Fallback or unmatched-range markers.
    pub unknowns: Vec<String>,
    /// Aggregate risk level computed before return truncation (`"low"`, `"medium"`, `"high"`, or `"unknown"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk_level: Option<String>,
    /// Total number of reverse-impacted edges before return truncation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_affected_symbols: Option<usize>,
    /// Total number of unique affected file paths before return truncation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_affected_files: Option<usize>,
}

/// Request parameters for [`architecture_slice`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ArchitectureRequest {
    /// Maximum number of top modules returned.
    pub max_modules: usize,
    /// Maximum number of hub symbols returned.
    pub max_hubs: usize,
    /// Maximum number of module dependency edges returned.
    pub max_deps: usize,
    /// Maximum number of module cycles returned.
    pub max_cycles: usize,
}

impl Default for ArchitectureRequest {
    fn default() -> Self {
        Self {
            max_modules: 12,
            max_hubs: 12,
            max_deps: 24,
            max_cycles: 3,
        }
    }
}

/// Architectural summary for a single module bucket.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ModuleFact {
    /// Module bucket name.
    pub module: String,
    /// Number of visible source files in the module.
    pub file_count: u32,
    /// Number of indexed symbols in the module.
    pub symbol_count: u32,
    /// Incoming cross-module dependency count.
    pub incoming_deps: u32,
    /// Outgoing cross-module dependency count.
    pub outgoing_deps: u32,
    /// Up to three sorted exported anchor symbols in this module.
    pub anchors: Vec<String>,
}

/// High-centrality hub symbol in the architecture slice.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HubFact {
    /// Qualified symbol name.
    pub qualified_name: String,
    /// Repository-relative file path.
    pub rel_path: String,
    /// Incoming caller count.
    pub caller_count: u32,
    /// Outgoing callee count.
    pub callee_count: u32,
}

/// Directed cross-module dependency edge with aggregated weight.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ModuleDepFact {
    /// Source module bucket.
    pub src_module: String,
    /// Destination module bucket.
    pub dst_module: String,
    /// Number of cross-module dependency edges.
    pub edge_count: u32,
}

/// Compact architectural topology slice and body-edit-invariant digest.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ArchitectureSlice {
    /// Ranked architectural modules.
    pub modules: Vec<ModuleFact>,
    /// High-centrality hub symbols.
    pub hubs: Vec<HubFact>,
    /// Directed module dependency edges.
    pub dependencies: Vec<ModuleDepFact>,
    /// Detected module cycles.
    pub cycles: Vec<ModuleCycle>,
    /// Topology coverage (`"ok"`, `"partial"`, or `"empty"`).
    pub coverage: String,
    /// SHA-256 hex digest over modules, dependencies, and exported symbols.
    pub topology_digest: String,
}

pub(crate) mod foundation;
pub use foundation::{cochange_peers, contract_peers, hook_recall_readonly, verify_anchors};
pub(crate) mod bfs;
pub use bfs::multi_source_bfs;
trait ContextAdapter: foundation::SideRead {
    fn file_reexports(&self, path: &str) -> T3Result<bool>;
    fn reexport_files_for(&self, target: &str, name: &str) -> T3Result<Vec<String>>;

    fn residual_edges(&self, name: &str) -> T3Result<Vec<ResidualEdge>>;

    fn file_fingerprints(&self, path: &str, symbols: &[SymbolHit]) -> T3Result<FileFingerprints> {
        let mut result = HashMap::new();
        if self.has_decls()? {
            for s in symbols {
                for d in self.declarations(path, Some(&s.qualified_name))? {
                    result.insert(d.id, (d.sig, d.body));
                }
            }
        }
        Ok(result)
    }
    fn batch_neighbors(
        &self,
        node_ids: &[String],
        incoming: bool,
        step_limit: usize,
    ) -> T3Result<HashMap<String, Vec<EdgeHit>>>;
    fn search(
        &self,
        query: &str,
        lang: Option<&str>,
        kind: Option<&str>,
        limit: usize,
    ) -> T3Result<Vec<SymbolHit>>;
    fn callers(&self, target: &str, depth: usize, limit: usize) -> T3Result<Vec<EdgeHit>>;
    fn callees(&self, target: &str, depth: usize, limit: usize) -> T3Result<Vec<EdgeHit>>;
    #[allow(dead_code, reason = "retained for V1 ContextAdapter parity")]
    fn impact(&self, target: &str, depth: usize) -> T3Result<ImpactReport>;
    fn impact_bounded(
        &self,
        target: &str,
        depth: usize,
        max_edges: usize,
    ) -> T3Result<(ImpactReport, bool)>;
    fn skeleton(&self, max_modules: usize, max_hubs: usize) -> T3Result<ProjectSkeleton>;
    fn cycles(&self) -> T3Result<Vec<ModuleCycle>>;
    fn status(&self) -> T3Result<RustGraphStatus>;
    fn symbols_in_file(&self, rel_path: &str) -> T3Result<Vec<SymbolHit>>;
    fn annotated_tests(&self, path: &str) -> T3Result<HashSet<String>> {
        Ok(self
            .symbols_in_file(path)?
            .into_iter()
            .filter(|s| test_select::test_attribute(&s.signature))
            .map(|s| s.id)
            .collect())
    }
    fn test_importers(&self, targets: &[&str]) -> T3Result<Vec<(String, String)>>;
    fn file_languages(&self) -> T3Result<Vec<(String, String)>>;
    fn module_dependencies(&self) -> T3Result<Vec<(String, String, u32)>>;
    fn has_module_deps_table(&self) -> T3Result<bool>;
    fn exported_symbols_by_module(&self) -> T3Result<BTreeMap<String, BTreeSet<String>>>;
    fn is_stale(&self) -> bool;
}

impl ContextAdapter for GraphSnapshot {
    fn file_reexports(&self, path: &str) -> T3Result<bool> {
        Ok(GraphSnapshot::file_reexports(self, path))
    }
    fn reexport_files_for(&self, target: &str, name: &str) -> T3Result<Vec<String>> {
        Ok(GraphSnapshot::reexport_files_for(self, target, name))
    }

    fn residual_edges(&self, name: &str) -> T3Result<Vec<ResidualEdge>> {
        Ok(GraphSnapshot::residual_edges(self, name))
    }

    fn batch_neighbors(
        &self,
        ids: &[String],
        incoming: bool,
        limit: usize,
    ) -> T3Result<HashMap<String, Vec<EdgeHit>>> {
        Ok(self.neighbors(ids, incoming, limit))
    }
    fn search(
        &self,
        query: &str,
        lang: Option<&str>,
        kind: Option<&str>,
        limit: usize,
    ) -> T3Result<Vec<SymbolHit>> {
        let mut hits = GraphSnapshot::search(self, query, lang, kind, limit);
        // Legacy stores lack BM25 scores. Use their rank scale for both context views.
        if !self.has_fts {
            for (index, hit) in hits.iter_mut().enumerate() {
                hit.score = Some(legacy_score(index));
            }
        }
        Ok(hits)
    }

    fn callers(&self, target: &str, depth: usize, limit: usize) -> T3Result<Vec<EdgeHit>> {
        Ok(GraphSnapshot::callers(self, target, depth, limit))
    }

    fn callees(&self, target: &str, depth: usize, limit: usize) -> T3Result<Vec<EdgeHit>> {
        Ok(GraphSnapshot::callees(self, target, depth, limit))
    }

    fn impact(&self, target: &str, depth: usize) -> T3Result<ImpactReport> {
        Ok(GraphSnapshot::impact(self, target, depth))
    }

    fn impact_bounded(
        &self,
        target: &str,
        depth: usize,
        max_edges: usize,
    ) -> T3Result<(ImpactReport, bool)> {
        Ok(GraphSnapshot::impact_bounded(
            self, target, depth, max_edges,
        ))
    }

    fn skeleton(&self, max_modules: usize, max_hubs: usize) -> T3Result<ProjectSkeleton> {
        Ok(GraphSnapshot::project_skeleton(self, max_modules, max_hubs))
    }

    fn cycles(&self) -> T3Result<Vec<ModuleCycle>> {
        Ok(GraphSnapshot::detect_cycles(self))
    }

    fn status(&self) -> T3Result<RustGraphStatus> {
        Ok(GraphSnapshot::status(self))
    }

    fn symbols_in_file(&self, rel_path: &str) -> T3Result<Vec<SymbolHit>> {
        Ok(GraphSnapshot::symbols_in_file(self, rel_path))
    }

    fn annotated_tests(&self, path: &str) -> T3Result<HashSet<String>> {
        Ok(GraphSnapshot::annotated_tests(self, path))
    }
    fn test_importers(&self, targets: &[&str]) -> T3Result<Vec<(String, String)>> {
        Ok(GraphSnapshot::test_importers(self, targets))
    }

    fn file_languages(&self) -> T3Result<Vec<(String, String)>> {
        Ok(GraphSnapshot::file_languages(self))
    }

    fn module_dependencies(&self) -> T3Result<Vec<(String, String, u32)>> {
        Ok(GraphSnapshot::module_dependencies(self))
    }

    fn has_module_deps_table(&self) -> T3Result<bool> {
        Ok(GraphSnapshot::has_module_deps_table(self))
    }

    fn exported_symbols_by_module(&self) -> T3Result<BTreeMap<String, BTreeSet<String>>> {
        Ok(GraphSnapshot::exported_symbols_by_module(self))
    }

    fn is_stale(&self) -> bool {
        GraphSnapshot::status(self).stale
    }
}

fn legacy_score(index: usize) -> f64 {
    100.0 / (1.0 + index as f64)
}

fn legacy_search(
    graph: &RustGraph,
    rebindings: &LazyRebindings,
    query: &str,
    lang: Option<&str>,
    kind: Option<&str>,
    limit: usize,
) -> T3Result<Vec<SymbolHit>> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let scope_id = graph.storage_wt();
    let wt = scope_id.as_str();
    let lower = trimmed.to_ascii_lowercase();
    let like_pat = format!("%{lower}%");
    let lang_norm = crate::query::normalize_language(lang);
    let kind_norm = kind
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(str::to_ascii_lowercase);
    let limit_i64 = i64::try_from(limit.clamp(1, 100)).unwrap_or(20);
    let sql = format!(
        "SELECT s.id FROM cg_symbols s \
         LEFT JOIN cg_files cf ON cf.worktree_id = s.worktree_id AND cf.rel_path = s.rel_path \
         WHERE (LOWER(s.name) = ?1 OR LOWER(s.qualified_name) = ?1 \
                OR LOWER(s.name) LIKE ?2 OR LOWER(s.qualified_name) LIKE ?2 \
                OR LOWER(s.rel_path) LIKE ?2) \
           AND (?4 IS NULL OR cf.lang = ?4) \
           AND (?5 IS NULL OR s.kind = ?5) \
           AND {} \
         ORDER BY (LOWER(s.qualified_name) = ?1) DESC, (LOWER(s.name) = ?1) DESC, \
                  s.qualified_name ASC, s.id ASC \
         LIMIT ?6",
        graph.visible_scope(wt).symbol_visible("s", 3)
    );
    let mut stmt = graph.conn.prepare(&sql).map_err(sqlite_err)?;
    let ids: Vec<String> = stmt
        .query_map(
            params![lower, like_pat, wt, lang_norm, kind_norm, limit_i64],
            |r| r.get::<_, String>(0),
        )
        .map_err(sqlite_err)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_err)?;
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut hydrated = hydrate_symbols(
        &graph.conn,
        &ids,
        wt,
        graph.has_qualifier(),
        graph.has_scope_rel(),
        rebindings,
    )?;
    let mut hits = Vec::with_capacity(ids.len());
    for (idx, id) in ids.iter().enumerate() {
        if let Some(mut hit) = hydrated.remove(id) {
            hit.score = Some(legacy_score(idx));
            hits.push(hit);
        }
    }
    Ok(hits)
}

fn legacy_status(graph: &RustGraph) -> T3Result<RustGraphStatus> {
    let scope_id = graph.storage_wt();
    let wt = scope_id.as_str();
    let scope = graph.visible_scope(wt);
    let mut languages: BTreeMap<String, u32> = BTreeMap::new();
    let mut modules: BTreeSet<String> = BTreeSet::new();
    let mut file_count = 0u32;

    {
        let mut stmt = graph
            .conn
            .prepare(&format!(
                "SELECT rel_path, lang FROM cg_files WHERE {}",
                scope.file_visible("cg_files", 1, true)
            ))
            .map_err(sqlite_err)?;
        let rows = stmt
            .query_map([wt], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(sqlite_err)?;
        for row in rows {
            let (rel, lang) = row.map_err(sqlite_err)?;
            file_count = file_count.saturating_add(1);
            modules.insert(module_bucket_for_path(&rel));
            if !lang.is_empty() {
                let entry = languages.entry(lang).or_insert(0);
                *entry = entry.saturating_add(1);
            }
        }
    }

    let symbol_count: u32 = graph
        .conn
        .query_row(
            &format!(
                "SELECT COUNT(*) FROM cg_symbols WHERE {}",
                scope.symbol_visible("cg_symbols", 1)
            ),
            [wt],
            |r| r.get(0),
        )
        .map_err(sqlite_err)?;
    let edge_count: u32 = graph
        .conn
        .query_row(
            &format!(
                "SELECT COUNT(*) FROM cg_edges WHERE {}",
                scope.edge_visible("cg_edges", 1)
            ),
            [wt],
            |r| r.get(0),
        )
        .map_err(sqlite_err)?;

    let (schema_version, indexed_head, stale) = if has_table(&graph.conn, "cg_meta")? {
        let stamp = SnapshotStamp::load(&graph.conn, wt)?;
        let stale = graph.lock_busy || stamp.stale(wt);
        (stamp.schema_version, stamp.indexed_head, stale)
    } else {
        (1, String::new(), graph.lock_busy)
    };

    Ok(RustGraphStatus {
        ok: true,
        available: true,
        stale,
        schema_version,
        db_path: graph.db_path.to_string_lossy().into_owned(),
        canonical_slug: graph.canonical_slug.clone(),
        is_linked_worktree: graph.is_linked_worktree,
        worktree_id: graph.public_worktree_id.clone(),
        indexed_head,
        file_count,
        symbol_count,
        edge_count,
        module_count: u32::try_from(modules.len()).unwrap_or(u32::MAX),
        cycle_count: 0,
        languages,
    })
}

fn legacy_skeleton(
    graph: &RustGraph,
    max_modules: usize,
    max_hubs: usize,
) -> T3Result<ProjectSkeleton> {
    let scope_id = graph.storage_wt();
    let wt = scope_id.as_str();
    let scope = graph.visible_scope(wt);
    let mut modules: HashMap<String, ModuleSummary> = HashMap::new();
    let mut total_files = 0u32;
    let mut total_symbols = 0u32;

    {
        let sql = format!(
            "WITH visible AS (\
                 SELECT worktree_id, rel_path FROM cg_files WHERE {}\
             ) \
             SELECT f.rel_path, COUNT(s.rel_path) \
             FROM visible f \
             LEFT JOIN cg_symbols s ON s.worktree_id = f.worktree_id AND s.rel_path = f.rel_path \
             GROUP BY f.rel_path",
            scope.file_visible("cg_files", 1, true)
        );
        let mut stmt = graph.conn.prepare(&sql).map_err(sqlite_err)?;
        let rows = stmt
            .query_map([wt], |r| Ok((r.get::<_, String>(0)?, r.get::<_, u32>(1)?)))
            .map_err(sqlite_err)?;
        for row in rows {
            let (rel, count) = row.map_err(sqlite_err)?;
            let bucket = module_bucket_for_path(&rel);
            total_files = total_files.saturating_add(1);
            total_symbols = total_symbols.saturating_add(count);
            let entry = modules.entry(bucket.clone()).or_insert(ModuleSummary {
                module: bucket,
                file_count: 0,
                symbol_count: 0,
                incoming_deps: 0,
                outgoing_deps: 0,
            });
            entry.file_count = entry.file_count.saturating_add(1);
            entry.symbol_count = entry.symbol_count.saturating_add(count);
        }
    }

    let total_edges: u32 = graph
        .conn
        .query_row(
            &format!(
                "SELECT COUNT(*) FROM cg_edges WHERE {}",
                scope.edge_visible("cg_edges", 1)
            ),
            [wt],
            |r| r.get(0),
        )
        .map_err(sqlite_err)?;

    let mut top_modules: Vec<ModuleSummary> = modules.into_values().collect();
    top_modules.sort_by(|a, b| {
        b.symbol_count
            .cmp(&a.symbol_count)
            .then_with(|| b.incoming_deps.cmp(&a.incoming_deps))
            .then_with(|| a.module.cmp(&b.module))
    });
    top_modules.truncate(max_modules);

    let hub_sql = format!(
        "SELECT s.qualified_name, COUNT(e.id) AS fan_in \
         FROM cg_edges e \
         JOIN cg_symbols s ON s.id = e.dst_symbol_id \
         WHERE e.dst_symbol_id IS NOT NULL AND {} AND {} \
         GROUP BY s.id, s.qualified_name \
         ORDER BY fan_in DESC, s.qualified_name ASC \
         LIMIT ?2",
        scope.edge_visible("e", 1),
        scope.symbol_visible("s", 1)
    );
    let mut hub_stmt = graph.conn.prepare(&hub_sql).map_err(sqlite_err)?;
    let hub_symbols: Vec<String> = hub_stmt
        .query_map(params![wt, i64::try_from(max_hubs).unwrap_or(12)], |r| {
            r.get::<_, String>(0)
        })
        .map_err(sqlite_err)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_err)?;

    Ok(ProjectSkeleton {
        total_files,
        total_symbols,
        total_edges,
        cycle_count: 0,
        top_modules,
        hub_symbols,
    })
}

// Created inside with_adapter's read transaction and never shared across snapshots.
struct StoreContextSession<'a> {
    graph: &'a RustGraph,
    rebindings: OnceCell<LazyRebindings>,
}

impl<'a> StoreContextSession<'a> {
    fn new(graph: &'a RustGraph) -> Self {
        Self {
            graph,
            rebindings: OnceCell::new(),
        }
    }

    fn has_core_tables(&self) -> T3Result<bool> {
        Ok(self.graph.has_core_tables())
    }

    fn rebindings(&self) -> T3Result<&LazyRebindings> {
        if let Some(cached) = self.rebindings.get() {
            return Ok(cached);
        }
        let loaded = LazyRebindings::open_lazy(&self.graph.conn, &self.graph.storage_wt())?;
        Ok(self.rebindings.get_or_init(|| loaded))
    }
}

impl ContextAdapter for StoreContextSession<'_> {
    fn file_reexports(&self, path: &str) -> T3Result<bool> {
        let wt = self.graph.storage_wt();
        let sql = format!(
            "SELECT EXISTS(SELECT 1 FROM cg_edges e WHERE e.src_rel_path=?2 AND e.edge_kind='imports' AND e.dst_name GLOB 'export:*' AND {})",
            self.graph.visible_scope(&wt).edge_visible("e", 1)
        );
        self.graph
            .conn
            .query_row(&sql, params![wt, path], |r| r.get(0))
            .map_err(sqlite_err)
    }
    fn reexport_files_for(&self, target: &str, name: &str) -> T3Result<Vec<String>> {
        if !self.has_core_tables()? {
            return Ok(vec![]);
        }
        let wt = self.graph.storage_wt();
        let qual = if self.graph.has_qualifier() {
            "e.dst_qualifier"
        } else {
            "''"
        };
        let sql = format!(
            "SELECT e.src_rel_path,e.dst_name,{qual},e.dst_rel_path FROM cg_edges e WHERE e.edge_kind='imports' AND e.dst_name GLOB 'export:*' AND {}",
            self.graph.visible_scope(&wt).edge_visible("e", 1)
        );
        let mut stmt = self.graph.conn.prepare_cached(&sql).map_err(sqlite_err)?;
        let mut rows = stmt.query([wt]).map_err(sqlite_err)?;
        let mut paths = BTreeSet::new();
        while let Some(r) = rows.next().map_err(sqlite_err)? {
            if reexport_matches(
                target,
                name,
                &r.get::<_, String>(1).map_err(sqlite_err)?,
                &r.get::<_, String>(2).map_err(sqlite_err)?,
                r.get::<_, Option<String>>(3)
                    .map_err(sqlite_err)?
                    .as_deref(),
            ) {
                paths.insert(r.get(0).map_err(sqlite_err)?);
            }
        }
        Ok(paths.into_iter().collect())
    }

    fn residual_edges(&self, name: &str) -> T3Result<Vec<ResidualEdge>> {
        let g = self.graph;
        if !self.has_core_tables()? {
            return Ok(vec![]);
        }
        let wt = g.storage_wt();
        let scope = self.graph.visible_scope(&wt);
        let qualifier = if g.has_qualifier() {
            "e.dst_qualifier"
        } else {
            "''"
        };
        let marker = if g.has_scope_rel() {
            "e.dst_scope_rel"
        } else {
            "''"
        };
        let imported = if g.has_qualifier() {
            format!("(SELECT CASE WHEN count(DISTINCT coalesce(i.dst_rel_path,''))=1 THEN min(i.dst_rel_path) END
              FROM cg_edges i WHERE i.src_rel_path=e.src_rel_path AND i.edge_kind='imports'
              AND i.dst_symbol_id IS NULL AND i.dst_qualifier=coalesce(nullif(e.dst_qualifier,''),e.dst_name)
              AND {})",scope.edge_visible("i",1))
        } else {
            "NULL".into()
        };
        let sql=format!("SELECT e.src_rel_path,f.lang,s.qualified_name,e.line,e.edge_kind,e.dst_name,{qualifier},{marker},{imported}
            FROM cg_edges e JOIN cg_files f ON f.rel_path=e.src_rel_path AND {}
            LEFT JOIN cg_symbols s ON s.id=e.src_symbol_id
            WHERE e.dst_symbol_id IS NULL AND e.dst_name=?2 AND {marker} <> '@pattern' AND {marker} NOT GLOB '@variant:*' AND {marker} NOT GLOB '@field:*'
            AND (e.src_rel_path NOT GLOB '*.rs' OR {marker} NOT GLOB '@factory:*') AND {}
            AND e.edge_kind IN ('calls','call','implements','extends')",scope.file_visible("f",1,true),scope.edge_visible("e",1));
        let mut stmt = g.conn.prepare_cached(&sql).map_err(sqlite_err)?;
        stmt.query_map(params![wt, name], |r| {
            let marker: String = r.get(7)?;
            Ok(ResidualEdge {
                imported_from: r.get(8)?,
                path: r.get(0)?,
                lang: r.get(1)?,
                caller: r.get(2)?,
                line: r.get(3)?,
                kind: r.get(4)?,
                name: r.get(5)?,
                qualified: !r.get::<_, String>(6)?.is_empty(),
                method: marker == "@method",
                generic: marker == "@method:generic",
            })
        })
        .map_err(sqlite_err)?
        .collect::<rusqlite::Result<_>>()
        .map_err(sqlite_err)
    }

    fn file_fingerprints(&self, path: &str, _symbols: &[SymbolHit]) -> T3Result<FileFingerprints> {
        let mut result = HashMap::new();
        if foundation::SideRead::has_decls(self)? {
            foundation::scan_decls(self.graph, Some(("rel_path", path)), |d| {
                result.insert(d.id, (d.sig, d.body));
                true
            })?;
        }
        Ok(result)
    }
    fn batch_neighbors(
        &self,
        ids: &[String],
        incoming: bool,
        limit: usize,
    ) -> T3Result<HashMap<String, Vec<EdgeHit>>> {
        if !self.has_core_tables()? {
            return Ok(HashMap::new());
        }
        self.graph
            .neighbors(ids, incoming, limit, self.rebindings()?)
    }
    fn search(
        &self,
        query: &str,
        lang: Option<&str>,
        kind: Option<&str>,
        limit: usize,
    ) -> T3Result<Vec<SymbolHit>> {
        if !self.has_core_tables()? {
            return Ok(Vec::new());
        }
        if !self.graph.has_fts() {
            return legacy_search(self.graph, self.rebindings()?, query, lang, kind, limit);
        }
        self.graph
            .search_with_rebindings(query, lang, kind, limit, self.rebindings()?)
    }

    fn callers(&self, target: &str, depth: usize, limit: usize) -> T3Result<Vec<EdgeHit>> {
        if !self.has_core_tables()? {
            return Ok(Vec::new());
        }
        self.graph.callers_with_rebindings(
            target,
            depth.clamp(1, 4) as u32,
            limit,
            self.rebindings()?,
        )
    }

    fn callees(&self, target: &str, depth: usize, limit: usize) -> T3Result<Vec<EdgeHit>> {
        if !self.has_core_tables()? {
            return Ok(Vec::new());
        }
        self.graph.callees_with_rebindings(
            target,
            depth.clamp(1, 4) as u32,
            limit,
            self.rebindings()?,
        )
    }

    fn impact(&self, target: &str, depth: usize) -> T3Result<ImpactReport> {
        let clamped = depth.clamp(1, 4) as u32;
        if !self.has_core_tables()? {
            return Ok(ImpactReport {
                target: target.trim().to_owned(),
                max_depth: clamped,
                risk_level: "low".to_owned(),
                matched_symbols: Vec::new(),
                affected_symbols: Vec::new(),
                affected_files: Vec::new(),
                affected_modules: Vec::new(),
            });
        }
        self.graph
            .impact_with_rebindings(target, clamped, self.rebindings()?)
    }

    fn impact_bounded(
        &self,
        target: &str,
        depth: usize,
        max_edges: usize,
    ) -> T3Result<(ImpactReport, bool)> {
        let clamped = depth.clamp(1, 4) as u32;
        if !self.has_core_tables()? {
            return Ok((
                ImpactReport {
                    target: target.trim().to_owned(),
                    max_depth: clamped,
                    risk_level: "low".to_owned(),
                    matched_symbols: Vec::new(),
                    affected_symbols: Vec::new(),
                    affected_files: Vec::new(),
                    affected_modules: Vec::new(),
                },
                false,
            ));
        }
        self.graph
            .impact_bounded_with_rebindings(target, clamped, max_edges, self.rebindings()?)
    }

    fn skeleton(&self, max_modules: usize, max_hubs: usize) -> T3Result<ProjectSkeleton> {
        if !self.has_core_tables()? {
            return Ok(ProjectSkeleton::default());
        }
        if !self.graph.has_module_deps() {
            return legacy_skeleton(self.graph, max_modules, max_hubs);
        }
        RustGraph::project_skeleton(self.graph, max_modules, max_hubs)
    }

    fn cycles(&self) -> T3Result<Vec<ModuleCycle>> {
        if !self.graph.has_module_deps() {
            return Ok(Vec::new());
        }
        RustGraph::detect_cycles(self.graph)
    }

    fn status(&self) -> T3Result<RustGraphStatus> {
        if !self.has_core_tables()? {
            return Ok(RustGraphStatus {
                ok: true,
                available: false,
                stale: self.graph.lock_busy,
                schema_version: 1,
                db_path: self.graph.db_path().to_string_lossy().into_owned(),
                canonical_slug: self.graph.canonical_slug.clone(),
                is_linked_worktree: self.graph.is_linked_worktree,
                worktree_id: self.graph.public_worktree_id.clone(),
                ..RustGraphStatus::default()
            });
        }
        if !self.graph.has_module_deps() {
            return legacy_status(self.graph);
        }
        RustGraph::status(self.graph)
    }

    fn symbols_in_file(&self, rel_path: &str) -> T3Result<Vec<SymbolHit>> {
        if !self.has_core_tables()? {
            return Ok(Vec::new());
        }
        let scope_id = self.graph.storage_wt();
        let wt = scope_id.as_str();
        let sql = format!(
            "SELECT s.id FROM cg_symbols s \
             JOIN cg_files f ON f.worktree_id = s.worktree_id AND f.rel_path = s.rel_path \
             WHERE s.worktree_id IN ({}) AND s.rel_path = ?1 AND f.deleted = 0 AND {}",
            self.graph.visible_scope(wt).file_scopes(2),
            self.graph.visible_scope(wt).symbol_visible("+s", 2)
        );
        let mut stmt = self.graph.conn.prepare_cached(&sql).map_err(sqlite_err)?;
        let ids: Vec<String> = stmt
            .query_map(params![rel_path, wt], |r| r.get::<_, String>(0))
            .map_err(sqlite_err)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_err)?;
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut hydrated = hydrate_symbols(
            &self.graph.conn,
            &ids,
            wt,
            self.graph.has_qualifier(),
            self.graph.has_scope_rel(),
            self.rebindings()?,
        )?;
        let mut hits: Vec<SymbolHit> = ids.iter().filter_map(|id| hydrated.remove(id)).collect();
        sort_file_symbols(&mut hits);
        Ok(hits)
    }

    fn test_importers(&self, targets: &[&str]) -> T3Result<Vec<(String, String)>> {
        if targets.is_empty() || !self.has_core_tables()? {
            return Ok(vec![]);
        }
        let wt = self.graph.storage_wt();
        let scope = self.graph.visible_scope(&wt);
        let sql = format!(
            "SELECT DISTINCT e.src_rel_path,e.dst_rel_path FROM cg_edges e
            JOIN cg_files f ON f.rel_path=e.src_rel_path AND {}
            JOIN cg_files df ON df.rel_path=e.dst_rel_path AND {}
            WHERE {} AND e.edge_kind='imports' AND e.dst_name NOT GLOB 'export:*'
            AND e.dst_rel_path IN (SELECT value FROM json_each(?2))",
            scope.file_visible("f", 1, true),
            scope.file_visible("df", 1, true),
            scope.edge_visible("e", 1)
        );
        let paths =
            serde_json::to_string(targets).map_err(|e| t3_core::T3Error::Other(e.to_string()))?;
        let mut stmt = self.graph.conn.prepare_cached(&sql).map_err(sqlite_err)?;
        let mut rows = stmt.query(params![wt, paths]).map_err(sqlite_err)?;
        let mut hits = BTreeSet::new();
        while let Some(row) = rows.next().map_err(sqlite_err)? {
            let src: String = row.get(0).map_err(sqlite_err)?;
            if test_select::is_test_path(&src) {
                hits.insert((src, row.get(1).map_err(sqlite_err)?));
            }
        }
        Ok(hits.into_iter().collect())
    }

    fn file_languages(&self) -> T3Result<Vec<(String, String)>> {
        if !has_table(&self.graph.conn, "cg_files")? {
            return Ok(Vec::new());
        }
        let scope_id = self.graph.storage_wt();
        let wt = scope_id.as_str();
        let sql = format!(
            "SELECT rel_path, lang FROM cg_files WHERE {}",
            self.graph
                .visible_scope(wt)
                .file_visible("cg_files", 1, true)
        );
        let mut stmt = self.graph.conn.prepare(&sql).map_err(sqlite_err)?;
        let mut rows: Vec<(String, String)> = stmt
            .query_map([wt], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(sqlite_err)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_err)?;
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(rows)
    }

    fn module_dependencies(&self) -> T3Result<Vec<(String, String, u32)>> {
        if !self.graph.has_module_deps() {
            return Ok(Vec::new());
        }
        let scope_id = self.graph.storage_wt();
        let wt = scope_id.as_str();
        let mut stmt = self
            .graph
            .conn
            .prepare(
                "SELECT src_module, dst_module, edge_count \
                 FROM cg_module_deps WHERE worktree_id = ?1 \
                 ORDER BY src_module ASC, dst_module ASC",
            )
            .map_err(sqlite_err)?;
        let rows: Vec<(String, String, u32)> = stmt
            .query_map([wt], |r| {
                let count = u32::try_from(r.get::<_, i64>(2)?).unwrap_or(0);
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, count))
            })
            .map_err(sqlite_err)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_err)?;
        Ok(rows)
    }

    fn has_module_deps_table(&self) -> T3Result<bool> {
        Ok(self.graph.has_module_deps())
    }

    fn exported_symbols_by_module(&self) -> T3Result<BTreeMap<String, BTreeSet<String>>> {
        if !has_table(&self.graph.conn, "cg_files")? || !has_table(&self.graph.conn, "cg_symbols")?
        {
            return Ok(BTreeMap::new());
        }
        let scope_id = self.graph.storage_wt();
        let wt = scope_id.as_str();
        let sql = format!(
            "SELECT s.rel_path, s.qualified_name \
             FROM cg_symbols s \
             JOIN cg_files f ON f.worktree_id = s.worktree_id AND f.rel_path = s.rel_path \
             WHERE f.deleted = 0 AND s.is_exported = 1 AND {}",
            self.graph.visible_scope(wt).symbol_visible("s", 1)
        );
        let mut stmt = self.graph.conn.prepare(&sql).map_err(sqlite_err)?;
        let rows = stmt
            .query_map(params![wt], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(sqlite_err)?;
        let mut by_module: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for row in rows {
            let (rel_path, qualified_name) = row.map_err(sqlite_err)?;
            let bucket = module_bucket_for_path(&rel_path);
            by_module.entry(bucket).or_default().insert(qualified_name);
        }
        Ok(by_module)
    }

    fn is_stale(&self) -> bool {
        self.graph.lock_busy
    }
}

fn with_adapter<T>(
    view: ContextView<'_>,
    run: impl FnOnce(&dyn ContextAdapter) -> T3Result<T>,
) -> T3Result<T> {
    match view {
        ContextView::Resident(snap) => run(snap),
        ContextView::Store(store) => {
            let _snap = store.read_snapshot()?;
            run(&StoreContextSession::new(store))
        }
    }
}

/// Compiles a budget-bounded context pack for an agent prompt or explicit seed list.
pub fn context_pack(view: ContextView<'_>, req: &ContextRequestV2) -> T3Result<ContextPackV2> {
    with_adapter(view, |adapter| context_pack_impl(adapter, req))
}

/// Computes merged reverse blast radius, isomorphic siblings, and test plan for targets.
pub fn blast_radius_and_siblings(
    view: ContextView<'_>,
    req: &BlastRequest,
) -> T3Result<BlastReport> {
    with_adapter(view, |adapter| blast_impl(adapter, req))
}

/// Maps changed diff line ranges to affected symbols, siblings, cycles, and test plan.
pub fn impact_diff(view: ContextView<'_>, req: &DiffImpactRequest) -> T3Result<DiffImpactReport> {
    with_adapter(view, |adapter| impact_diff_impl(adapter, req))
}

/// Produces a compact architectural topology slice with a body-edit-invariant digest.
pub fn architecture_slice(
    view: ContextView<'_>,
    req: &ArchitectureRequest,
) -> T3Result<ArchitectureSlice> {
    with_adapter(view, |adapter| architecture_slice_impl(adapter, req))
}

fn merge_hit(hits: &mut HashMap<String, SymbolHit>, hit: SymbolHit) {
    match hits.get_mut(&hit.id) {
        Some(existing) => {
            if hit
                .score
                .unwrap_or(0.0)
                .total_cmp(&existing.score.unwrap_or(0.0))
                == std::cmp::Ordering::Greater
            {
                existing.score = hit.score;
            }
        }
        None => {
            hits.insert(hit.id.clone(), hit);
        }
    }
}

/// Collapse relative components without resolving filesystem links.
pub fn checked_rel_path(raw: &str) -> T3Result<String> {
    let s = raw.trim().replace('\\', "/");
    let mut parts = Vec::new();
    for part in s.split('/') {
        match part {
            "" | "." => (),
            ".." => {
                if parts.pop().is_none() {
                    return Err(t3_core::T3Error::PathOutsideRoot { path: raw.into() });
                }
            }
            _ => parts.push(part),
        }
    }
    Ok(parts.join("/"))
}
fn normalize_rel_path(raw: &str) -> String {
    checked_rel_path(raw).unwrap_or_else(|_| raw.to_owned())
}

fn truncate_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut n = max_bytes;
    while n > 0 && !s.is_char_boundary(n) {
        n -= 1;
    }
    s.get(..n).unwrap_or("")
}

fn same_lang_family(a: &str, b: &str) -> bool {
    let fa = LangFamily::from_storage(&a.to_ascii_lowercase());
    let fb = LangFamily::from_storage(&b.to_ascii_lowercase());
    if fa != LangFamily::Other && fb != LangFamily::Other {
        fa == fb
    } else {
        a.eq_ignore_ascii_case(b)
    }
}

fn compute_risk_level(
    has_matched: bool,
    affected_files: usize,
    affected_modules: usize,
    affected_symbols: usize,
) -> &'static str {
    if !has_matched {
        "unknown"
    } else if affected_files >= 8 || affected_modules >= 4 || affected_symbols >= 20 {
        "high"
    } else if affected_files >= 3 || affected_modules >= 2 || affected_symbols >= 6 {
        "medium"
    } else {
        "low"
    }
}

fn sync_estimated_chars(pack: &mut ContextPackV2, budget: usize) -> usize {
    for _ in 0..4 {
        let len = serde_json::to_string(pack)
            .map(|s| s.len())
            .unwrap_or_else(|_| budget.saturating_add(1));
        if pack.estimated_chars == len {
            return len;
        }
        pack.estimated_chars = len;
    }
    pack.estimated_chars
}

fn context_pack_impl(
    adapter: &dyn ContextAdapter,
    req: &ContextRequestV2,
) -> T3Result<ContextPackV2> {
    let budget = if req.budget_chars == 0 {
        6000
    } else {
        req.budget_chars
    }
    .clamp(600, 32_000);
    let max_anchors = if req.max_anchors == 0 {
        12
    } else {
        req.max_anchors
    }
    .clamp(1, 50);
    let max_call_chains = if req.max_call_chains == 0 {
        8
    } else {
        req.max_call_chains
    }
    .clamp(1, 50);
    let status = adapter.status()?;
    let freshness = if status.stale
        || adapter.is_stale()
        || (status.available && status.schema_version < crate::schema::SCHEMA_VERSION)
    {
        "stale".to_owned()
    } else {
        "fresh".to_owned()
    };

    let mut hits_by_id: HashMap<String, SymbolHit> = HashMap::new();
    let mut unmatched_set: BTreeSet<String> = BTreeSet::new();

    for sym in &req.symbols {
        let trimmed = sym.trim();
        if trimmed.is_empty() {
            continue;
        }
        let found = adapter.search(trimmed, req.lang.as_deref(), None, 20)?;
        if found.is_empty() {
            unmatched_set.insert(format!("unmatched_term:{trimmed}"));
        } else {
            for hit in found {
                merge_hit(&mut hits_by_id, hit);
            }
        }
    }

    let normalized_req_files: BTreeSet<_> = req
        .files
        .iter()
        .map(|file| checked_rel_path(file))
        .collect::<T3Result<Vec<_>>>()?
        .into_iter()
        .filter(|path| !path.is_empty())
        .collect();
    for normalized in &normalized_req_files {
        // A fuzzy search hit cannot establish coverage of an explicit path.
        let file_syms = adapter.symbols_in_file(normalized)?;
        if file_syms.is_empty() {
            unmatched_set.insert(format!("unmatched_file:{normalized}"));
        }
        for hit in file_syms {
            merge_hit(&mut hits_by_id, hit);
        }
    }

    // Preserve explicit provenance even when a prompt hit boosts the same symbol.
    let explicit_with_callers: HashSet<_> = hits_by_id
        .values()
        .filter(|hit| hit.caller_count > 0)
        .map(|hit| hit.id.clone())
        .collect();
    if let Some(query) = req.query.as_deref() {
        for token in extract_prompt_code_tokens(query) {
            for hit in adapter.search(&token, req.lang.as_deref(), None, 20)? {
                merge_hit(&mut hits_by_id, hit);
            }
        }
    }

    let mut ranked: Vec<SymbolHit> = hits_by_id.into_values().collect();
    ranked.sort_by(|a, b| {
        b.score
            .unwrap_or(0.0)
            .total_cmp(&a.score.unwrap_or(0.0))
            .then_with(|| {
                b.caller_count
                    .saturating_add(b.callee_count)
                    .cmp(&a.caller_count.saturating_add(a.callee_count))
            })
            .then_with(|| a.qualified_name.cmp(&b.qualified_name))
            .then_with(|| a.id.cmp(&b.id))
    });

    // Capture the complete file scope before applying the display window.
    let has_matched = !ranked.is_empty();
    let mut risk_files = normalized_req_files.clone();
    risk_files.extend(
        ranked
            .iter()
            .filter(|hit| !hit.rel_path.is_empty())
            .map(|hit| hit.rel_path.clone()),
    );

    // Anchors have priority (at most 50). Use IDs so same-name resolution limits
    // cannot displace a hidden explicit seed that has incoming edges.
    let mut blast_targets = ranked.iter().enumerate().filter_map(|(index, hit)| {
        (index < max_anchors || explicit_with_callers.contains(&hit.id)).then_some(hit.id.as_str())
    });
    let blast = blast_core(
        adapter,
        blast_targets.by_ref().take(MAX_CONTEXT_BLAST_TARGETS),
        2,
        req.max_siblings,
    )?;
    let explicit_blast_truncated = blast_targets.next().is_some();

    ranked.truncate(max_anchors);
    let anchors: Vec<AnchorFact> = ranked
        .into_iter()
        .map(|h| AnchorFact {
            match_line: None,
            id: h.id,
            rel_path: h.rel_path,
            qualified_name: h.qualified_name,
            kind: h.kind,
            line_start: h.line_start,
            line_end: h.line_end,
            caller_count: h.caller_count,
            callee_count: h.callee_count,
            score: h.score.unwrap_or(0.0),
        })
        .collect();

    let mut call_chains = Vec::with_capacity(anchors.len().min(max_call_chains));
    for anchor in anchors.iter().take(max_call_chains) {
        let callers = adapter.callers(&anchor.id, 2, 20)?;
        let callees = adapter.callees(&anchor.id, 2, 20)?;
        for edge in callers.iter().chain(&callees) {
            if !edge.src_rel_path.is_empty() {
                risk_files.insert(edge.src_rel_path.clone());
            }
            if let Some(path) = &edge.dst_rel_path
                && !path.is_empty()
            {
                risk_files.insert(path.clone());
            }
        }
        call_chains.push(CallChainFact {
            anchor: anchor.qualified_name.clone(),
            callers,
            callees,
        });
    }

    risk_files.extend(blast.affected_files);
    let mut risk_modules = blast.affected_modules;
    risk_modules.extend(risk_files.iter().map(|file| module_bucket_for_path(file)));
    let combined_risk = compute_risk_level(
        has_matched,
        risk_files.len(),
        risk_modules.len(),
        blast.affected_symbols.len(),
    );
    let mut primary_files = normalized_req_files;
    primary_files.extend(anchors.iter().map(|anchor| anchor.rel_path.clone()));
    let coverage_incomplete = !unmatched_set.is_empty()
        || blast.any_unmatched
        || blast.traversal_capped
        || explicit_blast_truncated;
    let required_tests = build_test_plan(
        adapter,
        &TestPlanInputs {
            matched_symbols: &blast.matched_symbols,
            primary_files: &primary_files,
            affected_files: &risk_files,
            affected_modules: &risk_modules,
            risk_level: combined_risk,
            coverage_incomplete,
            max_tests: req.max_tests,
        },
    )?;

    unmatched_set.extend(blast.unknowns);
    if explicit_blast_truncated {
        unmatched_set.insert("explicit_blast_truncated".to_owned());
    }
    let coverage = if coverage_incomplete {
        "partial"
    } else if status.symbol_count == 0 {
        "empty"
    } else {
        "ok"
    };
    let mut pack = ContextPackV2 {
        freshness,
        coverage: coverage.to_owned(),
        anchors,
        call_chains,
        affected_files: risk_files.into_iter().collect(),
        siblings: blast.siblings,
        required_tests,
        unknowns: unmatched_set.into_iter().collect(),
        truncated: false,
        estimated_chars: 0,
    };

    let mut estimated = sync_estimated_chars(&mut pack, budget);
    let mut did_truncate = false;

    if estimated > budget {
        did_truncate = true;
        for chain in &mut pack.call_chains {
            chain.callers.truncate(5);
            chain.callees.truncate(5);
        }
        estimated = sync_estimated_chars(&mut pack, budget);
    }

    if estimated > budget && !pack.siblings.is_empty() {
        did_truncate = true;
        let keep = pack.siblings.len() / 2;
        pack.siblings.truncate(keep);
        estimated = sync_estimated_chars(&mut pack, budget);
    }

    if estimated > budget && !pack.call_chains.is_empty() {
        did_truncate = true;
        let keep = pack.call_chains.len() / 2;
        pack.call_chains.truncate(keep);
        estimated = sync_estimated_chars(&mut pack, budget);
    }

    while estimated > budget && pack.anchors.len() > 1 {
        did_truncate = true;
        let keep = (pack.anchors.len() / 2).max(1);
        pack.anchors.truncate(keep);
        let retained: HashSet<&str> = pack
            .anchors
            .iter()
            .map(|a| a.qualified_name.as_str())
            .collect();
        pack.call_chains
            .retain(|c| retained.contains(c.anchor.as_str()));
        estimated = sync_estimated_chars(&mut pack, budget);
    }

    if estimated > budget && matches!(pack.required_tests, TestPlan::Targeted { .. }) {
        did_truncate = true;
        pack.required_tests = TestPlan::Module {
            modules: risk_modules.into_iter().collect(),
            reason: "budget_truncated".to_owned(),
        };
        estimated = sync_estimated_chars(&mut pack, budget);
    }

    if did_truncate || estimated > budget {
        pack.truncated = true;
        if !pack.unknowns.iter().any(|u| u == "budget_truncated") {
            pack.unknowns.push("budget_truncated".to_owned());
            pack.unknowns.sort();
            pack.unknowns.dedup();
        }
        estimated = sync_estimated_chars(&mut pack, budget);
    }

    // Hard-cap stages guaranteeing serialized length <= budget.
    if estimated > budget && (!pack.call_chains.is_empty() || !pack.siblings.is_empty()) {
        pack.call_chains.clear();
        pack.siblings.clear();
        estimated = sync_estimated_chars(&mut pack, budget);
    }

    while estimated > budget && !pack.affected_files.is_empty() {
        let keep = pack.affected_files.len() / 2;
        pack.affected_files.truncate(keep);
        estimated = sync_estimated_chars(&mut pack, budget);
    }

    if estimated > budget
        && (pack.unknowns.len() != 1
            || pack.unknowns.first().map(String::as_str) != Some("budget_truncated"))
    {
        pack.unknowns = vec!["budget_truncated".to_owned()];
        estimated = sync_estimated_chars(&mut pack, budget);
    }

    if estimated > budget && matches!(pack.required_tests, TestPlan::Targeted { .. }) {
        pack.required_tests = TestPlan::Module {
            modules: Vec::new(),
            reason: "budget_truncated".to_owned(),
        };
        estimated = sync_estimated_chars(&mut pack, budget);
    }

    if estimated > budget {
        let mut modules_empty = true;
        if let TestPlan::Module { modules, .. } = &mut pack.required_tests {
            modules_empty = modules.is_empty();
            modules.clear();
        }
        if !modules_empty {
            estimated = sync_estimated_chars(&mut pack, budget);
        }
    }

    // Shrink Module/FullRegression reason (variant preserved, never downgraded).
    // Each iteration clones the reason out, truncates, writes back, then
    // re-measures so no borrow is held across sync_estimated_chars.
    while estimated > budget {
        let current_reason: Option<String> = match &pack.required_tests {
            TestPlan::Module { reason, .. } | TestPlan::FullRegression { reason } => {
                Some(reason.clone())
            }
            TestPlan::Targeted { .. } => None,
        };
        let Some(reason) = current_reason else {
            break;
        };
        if reason.is_empty() {
            break;
        }
        let excess = estimated.saturating_sub(budget).max(1);
        let target_len = reason.len().saturating_sub(excess);
        let shrunk = truncate_utf8(&reason, target_len).to_owned();
        if shrunk.len() >= reason.len() {
            break;
        }
        match &mut pack.required_tests {
            TestPlan::Module { reason, .. } | TestPlan::FullRegression { reason } => {
                *reason = shrunk;
            }
            TestPlan::Targeted { .. } => {}
        }
        estimated = sync_estimated_chars(&mut pack, budget);
    }

    while estimated > budget && !pack.anchors.is_empty() {
        pack.anchors.pop();
        estimated = sync_estimated_chars(&mut pack, budget);
    }

    Ok(pack)
}

struct BlastCore {
    matched_symbols: Vec<SymbolHit>,
    affected_symbols: Vec<EdgeHit>,
    affected_files: BTreeSet<String>,
    affected_modules: BTreeSet<String>,
    siblings: Vec<SiblingFact>,
    unknowns: BTreeSet<String>,
    any_unmatched: bool,
    traversal_capped: bool,
}

// Callers merge their own file and coverage evidence before choosing a test plan.
fn blast_core<'a>(
    adapter: &dyn ContextAdapter,
    targets: impl IntoIterator<Item = &'a str>,
    depth: usize,
    max_siblings: usize,
) -> T3Result<BlastCore> {
    let depth = if depth == 0 { 2 } else { depth }.clamp(1, 4);
    let max_siblings = max_siblings.min(20);

    let mut matched_by_id: HashMap<String, SymbolHit> = HashMap::new();
    let mut edge_seen: HashSet<(String, String, String, u32)> = HashSet::new();
    let mut affected_symbols: Vec<EdgeHit> = Vec::new();
    let mut affected_files_set: BTreeSet<String> = BTreeSet::new();
    let mut affected_modules_set: BTreeSet<String> = BTreeSet::new();
    let mut unknowns_set: BTreeSet<String> = BTreeSet::new();
    let mut traversal_capped = false;

    for target in targets {
        let trimmed = target.trim();
        if trimmed.is_empty() {
            continue;
        }
        let (report, capped) = adapter.impact_bounded(trimmed, depth, CONTEXT_IMPACT_EDGE_LIMIT)?;
        if capped {
            traversal_capped = true;
            unknowns_set.insert(format!(
                "impact_traversal_capped:{trimmed}:>={CONTEXT_IMPACT_EDGE_LIMIT}"
            ));
        }
        if report.matched_symbols.is_empty() {
            unknowns_set.insert(format!("unmatched_target:{trimmed}"));
        }
        for sym in report.matched_symbols {
            matched_by_id.entry(sym.id.clone()).or_insert(sym);
        }
        for edge in report.affected_symbols {
            let key = (
                edge.src_symbol_id.clone(),
                edge.dst_name.clone(),
                edge.edge_kind.clone(),
                edge.line,
            );
            if edge_seen.insert(key) {
                affected_symbols.push(edge);
            }
        }
        for file in report.affected_files {
            if !file.is_empty() {
                affected_files_set.insert(file);
            }
        }
        for module in report.affected_modules {
            if !module.is_empty() {
                affected_modules_set.insert(module);
            }
        }
    }

    let mut matched_symbols: Vec<SymbolHit> = matched_by_id.into_values().collect();
    matched_symbols.sort_by(|a, b| {
        a.rel_path
            .cmp(&b.rel_path)
            .then_with(|| a.line_start.cmp(&b.line_start))
            .then_with(|| a.qualified_name.cmp(&b.qualified_name))
            .then_with(|| a.id.cmp(&b.id))
    });

    affected_symbols.sort_by(|a, b| {
        a.depth
            .cmp(&b.depth)
            .then_with(|| a.src_rel_path.cmp(&b.src_rel_path))
            .then_with(|| a.line.cmp(&b.line))
            .then_with(|| a.src_name.cmp(&b.src_name))
            .then_with(|| a.dst_name.cmp(&b.dst_name))
            .then_with(|| a.edge_kind.cmp(&b.edge_kind))
    });

    let siblings = if matched_symbols.is_empty() || max_siblings == 0 {
        Vec::new()
    } else {
        find_siblings(adapter, &matched_symbols, max_siblings)?
    };

    Ok(BlastCore {
        matched_symbols,
        affected_symbols,
        affected_files: affected_files_set,
        affected_modules: affected_modules_set,
        siblings,
        any_unmatched: !unknowns_set.is_empty(),
        unknowns: unknowns_set,
        traversal_capped,
    })
}

fn cap_affected_files(
    affected_files: BTreeSet<String>,
    priority_files: &BTreeSet<String>,
    cap: usize,
) -> (Vec<String>, bool) {
    if affected_files.len() <= cap {
        return (affected_files.into_iter().collect(), false);
    }
    let mut kept: Vec<String> = affected_files
        .iter()
        .filter(|file| priority_files.contains(*file))
        .cloned()
        .collect();
    if kept.len() > cap {
        kept.truncate(cap);
    } else {
        for file in &affected_files {
            if kept.len() >= cap {
                break;
            }
            if !priority_files.contains(file) {
                kept.push(file.clone());
            }
        }
    }
    kept.sort();
    (kept, true)
}

fn blast_impl(adapter: &dyn ContextAdapter, req: &BlastRequest) -> T3Result<BlastReport> {
    let blast = blast_core(
        adapter,
        req.targets.iter().map(String::as_str),
        req.depth,
        req.max_siblings,
    )?;
    let total_affected_symbols = blast.affected_symbols.len();
    let total_affected_files = blast.affected_files.len();
    let risk_level = compute_risk_level(
        !blast.matched_symbols.is_empty(),
        total_affected_files,
        blast.affected_modules.len(),
        total_affected_symbols,
    );
    let primary_files: BTreeSet<String> = blast
        .matched_symbols
        .iter()
        .filter(|s| !s.rel_path.is_empty())
        .map(|s| s.rel_path.clone())
        .collect();
    let coverage_incomplete = blast.any_unmatched
        || blast.traversal_capped
        || (blast.matched_symbols.is_empty() && !req.targets.is_empty());
    let test_plan = build_test_plan(
        adapter,
        &TestPlanInputs {
            matched_symbols: &blast.matched_symbols,
            primary_files: &primary_files,
            affected_files: &blast.affected_files,
            affected_modules: &blast.affected_modules,
            risk_level,
            coverage_incomplete,
            max_tests: req.max_tests,
        },
    )?;

    let mut unknowns = blast.unknowns;
    let mut affected_symbols = blast.affected_symbols;
    if affected_symbols.len() > MAX_RETURNED_AFFECTED_SYMBOLS {
        affected_symbols.truncate(MAX_RETURNED_AFFECTED_SYMBOLS);
        unknowns.insert(format!(
            "affected_symbols_truncated:{}/{total_affected_symbols}",
            affected_symbols.len()
        ));
    }
    let (affected_files, files_truncated) = cap_affected_files(
        blast.affected_files,
        &primary_files,
        MAX_RETURNED_AFFECTED_FILES,
    );
    if files_truncated {
        unknowns.insert(format!(
            "affected_files_truncated:{}/{total_affected_files}",
            affected_files.len()
        ));
    }

    Ok(BlastReport {
        targets: req.targets.clone(),
        matched_symbols: blast.matched_symbols,
        risk_level: risk_level.to_owned(),
        affected_symbols,
        affected_files,
        affected_modules: blast.affected_modules.into_iter().collect(),
        siblings: blast.siblings,
        test_plan,
        unknowns: unknowns.into_iter().collect(),
        total_affected_symbols: Some(total_affected_symbols),
        total_affected_files: Some(total_affected_files),
    })
}

fn is_type_kind(kind: &str) -> bool {
    matches!(kind, "struct" | "class" | "enum" | "trait" | "interface")
}

fn owner_prefix(qname: &str) -> Option<&str> {
    qname
        .rsplit_once("::")
        .or_else(|| qname.rsplit_once('.'))
        .map(|(prefix, _)| prefix)
}

fn parent_types_for_type(
    adapter: &dyn ContextAdapter,
    type_qname: &str,
    cache: &mut HashMap<String, BTreeSet<String>>,
) -> T3Result<BTreeSet<String>> {
    if let Some(cached) = cache.get(type_qname) {
        return Ok(cached.clone());
    }
    let mut parents = BTreeSet::new();
    for edge in adapter.callees(type_qname, 1, 50)? {
        if matches!(edge.edge_kind.as_str(), "extends" | "implements") && !edge.dst_name.is_empty()
        {
            parents.insert(edge.dst_name);
        }
    }
    cache.insert(type_qname.to_owned(), parents.clone());
    Ok(parents)
}

fn parent_types_for_symbol(
    adapter: &dyn ContextAdapter,
    sym: &SymbolHit,
    parent_cache: &mut HashMap<String, BTreeSet<String>>,
    owner_type_cache: &mut HashMap<String, Option<String>>,
) -> T3Result<BTreeSet<String>> {
    if is_type_kind(&sym.kind) {
        return parent_types_for_type(adapter, &sym.qualified_name, parent_cache);
    }
    let Some(prefix) = owner_prefix(&sym.qualified_name) else {
        return Ok(BTreeSet::new());
    };
    let resolved_owner = if let Some(cached) = owner_type_cache.get(prefix) {
        cached.clone()
    } else {
        let found = adapter
            .search(prefix, None, None, 10)?
            .into_iter()
            .find(|h| {
                is_type_kind(&h.kind)
                    && same_lang_family(&sym.lang, &h.lang)
                    && (h.qualified_name == prefix || h.name == prefix)
            })
            .map(|h| h.qualified_name);
        owner_type_cache.insert(prefix.to_owned(), found.clone());
        found
    };
    match resolved_owner {
        Some(owner_qname) => parent_types_for_type(adapter, &owner_qname, parent_cache),
        None => Ok(BTreeSet::new()),
    }
}

fn callee_names_for_symbol(
    adapter: &dyn ContextAdapter,
    qname: &str,
    cache: &mut HashMap<String, BTreeSet<String>>,
) -> T3Result<BTreeSet<String>> {
    if let Some(cached) = cache.get(qname) {
        return Ok(cached.clone());
    }
    let mut names = BTreeSet::new();
    for edge in adapter.callees(qname, 1, 50)? {
        if !edge.dst_name.is_empty() {
            names.insert(edge.dst_name);
        }
    }
    cache.insert(qname.to_owned(), names.clone());
    Ok(names)
}

fn find_siblings(
    adapter: &dyn ContextAdapter,
    seeds: &[SymbolHit],
    max_siblings: usize,
) -> T3Result<Vec<SiblingFact>> {
    let seed_ids: HashSet<&str> = seeds.iter().map(|s| s.id.as_str()).collect();
    let seed_method_names: HashSet<&str> = seeds.iter().map(|s| s.name.as_str()).collect();
    let seed_param_counts: HashSet<u32> = seeds.iter().map(|s| s.param_count).collect();

    let mut parent_cache: HashMap<String, BTreeSet<String>> = HashMap::new();
    let mut owner_type_cache: HashMap<String, Option<String>> = HashMap::new();
    let mut callee_cache: HashMap<String, BTreeSet<String>> = HashMap::new();

    let mut seed_parents: Vec<BTreeSet<String>> = Vec::with_capacity(seeds.len());
    let mut all_parents: BTreeSet<String> = BTreeSet::new();
    for seed in seeds {
        let parents =
            parent_types_for_symbol(adapter, seed, &mut parent_cache, &mut owner_type_cache)?;
        for p in &parents {
            all_parents.insert(p.clone());
        }
        seed_parents.push(parents);
    }

    let mut candidates: HashMap<String, SymbolHit> = HashMap::new();
    let mut file_syms_cache: HashMap<String, Vec<SymbolHit>> = HashMap::new();

    // (a) Heritage sibling recall: types sharing any parent + their matching methods.
    for parent in &all_parents {
        if candidates.len() >= MAX_SIBLING_CANDIDATES {
            break;
        }
        for edge in adapter.callers(parent, 1, 50)? {
            if !matches!(edge.edge_kind.as_str(), "extends" | "implements") {
                continue;
            }
            if !edge.src_rel_path.is_empty() {
                let syms = if let Some(cached) = file_syms_cache.get(&edge.src_rel_path) {
                    cached
                } else {
                    let loaded = adapter.symbols_in_file(&edge.src_rel_path)?;
                    file_syms_cache.insert(edge.src_rel_path.clone(), loaded);
                    match file_syms_cache.get(&edge.src_rel_path) {
                        Some(v) => v,
                        None => continue,
                    }
                };
                for sym in syms {
                    if seed_ids.contains(sym.id.as_str())
                        || !seeds.iter().any(|s| same_lang_family(&s.lang, &sym.lang))
                    {
                        continue;
                    }
                    let is_sib_type = is_type_kind(&sym.kind)
                        && (sym.qualified_name == edge.src_name || sym.name == edge.src_name);
                    let is_sib_member = owner_prefix(&sym.qualified_name)
                        .is_some_and(|o| o == edge.src_name)
                        && (seed_method_names.contains(sym.name.as_str())
                            || seed_param_counts.contains(&sym.param_count));
                    if is_sib_type || is_sib_member {
                        candidates
                            .entry(sym.id.clone())
                            .or_insert_with(|| sym.clone());
                        if candidates.len() >= MAX_SIBLING_CANDIDATES {
                            break;
                        }
                    }
                }
            } else if !edge.src_name.is_empty() {
                for sym in adapter.search(&edge.src_name, None, None, 10)? {
                    if !seed_ids.contains(sym.id.as_str())
                        && seeds.iter().any(|s| same_lang_family(&s.lang, &sym.lang))
                        && is_type_kind(&sym.kind)
                        && (sym.qualified_name == edge.src_name || sym.name == edge.src_name)
                    {
                        candidates.entry(sym.id.clone()).or_insert(sym);
                        if candidates.len() >= MAX_SIBLING_CANDIDATES {
                            break;
                        }
                    }
                }
            }
        }
    }

    // Cache raw results only. Each seed still has its own language and signature.
    let mut by_name = HashMap::new();
    for seed in seeds {
        if candidates.len() >= MAX_SIBLING_CANDIDATES {
            break;
        }
        let hits = match by_name.entry(seed.name.as_str()) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                e.insert(adapter.search(&seed.name, None, None, 20)?)
            }
        };
        for hit in hits.iter() {
            if seed_ids.contains(hit.id.as_str()) || !same_lang_family(&seed.lang, &hit.lang) {
                continue;
            }
            if hit.kind == seed.kind || hit.param_count == seed.param_count {
                candidates
                    .entry(hit.id.clone())
                    .or_insert_with(|| hit.clone());
                if candidates.len() >= MAX_SIBLING_CANDIDATES {
                    break;
                }
            }
        }
    }

    let mut seed_callees: Vec<BTreeSet<String>> = Vec::with_capacity(seeds.len());
    for seed in seeds {
        seed_callees.push(callee_names_for_symbol(
            adapter,
            &seed.qualified_name,
            &mut callee_cache,
        )?);
    }

    let mut scored_siblings: Vec<SiblingFact> = Vec::new();
    for cand in candidates.into_values() {
        let cand_parents =
            parent_types_for_symbol(adapter, &cand, &mut parent_cache, &mut owner_type_cache)?;
        let cand_callees =
            callee_names_for_symbol(adapter, &cand.qualified_name, &mut callee_cache)?;

        let mut best_score = 0.0f64;
        let mut best_reasons: Vec<String> = Vec::new();

        for (idx, seed) in seeds.iter().enumerate() {
            if !same_lang_family(&cand.lang, &seed.lang) {
                continue;
            }
            let mut score = 0.0f64;
            let mut reasons = Vec::new();

            // 1. Shared parent (+0.35)
            if let Some(s_parents) = seed_parents.get(idx)
                && let Some(shared_p) = cand_parents.intersection(s_parents).next()
            {
                score += 0.35;
                reasons.push(format!("shared parent {shared_p}"));
            }

            // 2. Name / signature (+0.20 same name, else +0.10 same param_count)
            if !cand.name.is_empty() && cand.name == seed.name {
                score += 0.20;
                reasons.push(format!("same method name {}", cand.name));
            } else if cand.param_count == seed.param_count {
                score += 0.10;
                reasons.push(format!("same param count {}", cand.param_count));
            }

            // 3. Callee Jaccard (+0.20 * |inter| / |union|)
            if let Some(s_callees) = seed_callees.get(idx) {
                let inter = cand_callees.intersection(s_callees).count();
                let union = cand_callees.union(s_callees).count();
                if inter > 0 && union > 0 {
                    score += 0.20 * (inter as f64 / union as f64);
                    reasons.push(format!("shared callees {inter}"));
                }
            }

            // 4. Same kind (+0.075) and span similarity (+0.075)
            if cand.kind == seed.kind {
                score += 0.075;
                reasons.push(format!("same kind {}", cand.kind));
            }
            if cand.line_span > 0 && seed.line_span > 0 {
                let max_span = cand.line_span.max(seed.line_span);
                let diff = cand.line_span.abs_diff(seed.line_span);
                if (diff as f64) / (max_span as f64) <= 0.5 {
                    score += 0.075;
                    reasons.push("similar span".to_owned());
                }
            }

            // 5. Same language family (+0.05) and same module bucket (+0.05)
            let cand_family = LangFamily::from_storage(&cand.lang);
            let seed_family = LangFamily::from_storage(&seed.lang);
            if cand_family == seed_family && cand_family != LangFamily::Other {
                score += 0.05;
                reasons.push("same language family".to_owned());
            }
            let cand_bucket = module_bucket_for_path(&cand.rel_path);
            let seed_bucket = module_bucket_for_path(&seed.rel_path);
            if cand_bucket == seed_bucket {
                score += 0.05;
                reasons.push(format!("same module {cand_bucket}"));
            }

            if score.total_cmp(&best_score) == std::cmp::Ordering::Greater {
                best_score = score;
                best_reasons = reasons;
            }
        }

        let rounded = (best_score * 1000.0).round() / 1000.0;
        if rounded >= 0.30 {
            scored_siblings.push(SiblingFact {
                qualified_name: cand.qualified_name,
                rel_path: cand.rel_path,
                score: rounded,
                reasons: best_reasons,
            });
        }
    }

    scored_siblings.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.qualified_name.cmp(&b.qualified_name))
            .then_with(|| a.rel_path.cmp(&b.rel_path))
    });
    scored_siblings.truncate(max_siblings.min(20));
    Ok(scored_siblings)
}

fn file_stem_lower(rel_path: &str) -> String {
    Path::new(rel_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default()
}

struct TestPlanInputs<'a> {
    matched_symbols: &'a [SymbolHit],
    primary_files: &'a BTreeSet<String>,
    affected_files: &'a BTreeSet<String>,
    affected_modules: &'a BTreeSet<String>,
    risk_level: &'a str,
    coverage_incomplete: bool,
    max_tests: usize,
}

fn build_test_plan(
    adapter: &dyn ContextAdapter,
    inputs: &TestPlanInputs<'_>,
) -> T3Result<TestPlan> {
    let hard_path = inputs
        .primary_files
        .union(inputs.affected_files)
        .find(|path| {
            let lower = path.to_ascii_lowercase();
            lower
                .split(['/', '.', '_', '-'])
                .any(|word| HARD_PATH_KEYWORDS.contains(&word))
        });
    if let Some(hard_path) = hard_path {
        return Ok(TestPlan::FullRegression {
            reason: format!("hard path touched: {hard_path}"),
        });
    }

    if inputs.risk_level == "high" {
        return Ok(TestPlan::FullRegression {
            reason: "high risk_level".to_owned(),
        });
    }

    if inputs.coverage_incomplete {
        return Ok(TestPlan::FullRegression {
            reason: "incomplete coverage: unmatched targets".to_owned(),
        });
    }

    if inputs.matched_symbols.is_empty() && inputs.affected_files.is_empty() {
        return Ok(TestPlan::Module {
            modules: Vec::new(),
            reason: "no_seeds".to_owned(),
        });
    }

    if inputs.max_tests == 0 {
        return Ok(TestPlan::Module {
            modules: inputs.affected_modules.iter().cloned().collect(),
            reason: "max_tests is zero".to_owned(),
        });
    }

    let mut targets: BTreeMap<(String, Option<String>), String> = BTreeMap::new();

    // (i) Module/stem-matched test files.
    let all_files = adapter.file_languages()?;
    let affected_info: Vec<(&str, String, String)> = inputs
        .affected_files
        .iter()
        .map(|f| (f.as_str(), module_bucket_for_path(f), file_stem_lower(f)))
        .collect();
    for (path, _) in &all_files {
        if !is_test_rel_path(path) {
            continue;
        }
        let test_bucket = module_bucket_for_path(path);
        let test_stem = file_stem_lower(path);
        for (aff_path, aff_bucket, aff_stem) in &affected_info {
            if *aff_path == path.as_str() {
                continue;
            }
            if test_bucket == *aff_bucket
                || (!aff_stem.is_empty()
                    && if aff_stem.len() >= 3 {
                        test_stem.contains(aff_stem)
                    } else {
                        test_stem.split(['.', '_', '-']).next() == Some(aff_stem.as_str())
                    })
            {
                targets
                    .entry((path.clone(), None))
                    .or_insert_with(|| format!("module test for {aff_path}"));
                break;
            }
        }
    }

    // (ii) Test symbols directly calling a matched target.
    for sym in inputs.matched_symbols {
        let mut callers = adapter.callers(&sym.qualified_name, 1, 50)?;
        if callers.is_empty() && sym.qualified_name != sym.name {
            callers = adapter.callers(&sym.name, 1, 50)?;
        }
        for edge in callers {
            if !edge.src_rel_path.is_empty() && is_test_rel_path(&edge.src_rel_path) {
                targets
                    .entry((edge.src_rel_path, Some(edge.src_name)))
                    .or_insert_with(|| format!("test calls {}", sym.name));
            }
        }
    }

    let cap = inputs.max_tests.clamp(1, 50);
    let tests: Vec<TestTarget> = targets
        .into_iter()
        .take(cap)
        .map(|((rel_path, qualified_name), reason)| TestTarget {
            rel_path,
            qualified_name,
            reason,
        })
        .collect();

    if !tests.is_empty() {
        Ok(TestPlan::Targeted { tests })
    } else {
        Ok(TestPlan::Module {
            modules: inputs.affected_modules.iter().cloned().collect(),
            reason: "no targeted tests found".to_owned(),
        })
    }
}

fn impact_diff_impl(
    adapter: &dyn ContextAdapter,
    req: &DiffImpactRequest,
) -> T3Result<DiffImpactReport> {
    if req.changes.is_empty() {
        return Ok(DiffImpactReport {
            changed_symbols: Vec::new(),
            affected_symbols: Vec::new(),
            affected_files: Vec::new(),
            siblings: Vec::new(),
            test_plan: TestPlan::Module {
                modules: Vec::new(),
                reason: "no changes".to_owned(),
            },
            touched_cycles: Vec::new(),
            unknowns: Vec::new(),
            risk_level: Some("low".to_owned()),
            total_affected_symbols: Some(0),
            total_affected_files: Some(0),
        });
    }

    let mut changed_by_id: HashMap<String, SymbolHit> = HashMap::new();
    let mut changed_files_set: BTreeSet<String> = BTreeSet::new();
    let mut symbol_target_ids: BTreeSet<String> = BTreeSet::new();
    let mut path_targets: BTreeSet<String> = BTreeSet::new();
    let mut unknowns_set: BTreeSet<String> = BTreeSet::new();
    let mut has_no_symbol_overlap = false;
    let mut fallback_truncated = false;
    let mut blast_targets_truncated = false;

    let mut file_symbols = HashMap::new();
    for change in &req.changes {
        let rel_path = checked_rel_path(&change.rel_path)?;
        if rel_path.is_empty() {
            continue;
        }
        changed_files_set.insert(rel_path.clone());
        if let DiffChangeKind::Renamed { from } = &change.kind {
            let norm_from = checked_rel_path(from)?;
            if !norm_from.is_empty() {
                changed_files_set.insert(norm_from);
            }
        }

        let (raw_start, raw_end) = match change.kind {
            DiffChangeKind::Deleted => (change.old_line_start, change.old_line_end),
            DiffChangeKind::Added | DiffChangeKind::Modified | DiffChangeKind::Renamed { .. } => {
                (change.new_line_start, change.new_line_end)
            }
        };
        let (r_start, r_end) = if raw_start <= raw_end {
            (raw_start, raw_end)
        } else {
            (raw_end, raw_start)
        };

        let syms = match file_symbols.entry(rel_path.clone()) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                e.insert(adapter.symbols_in_file(&rel_path)?)
            }
        };
        let overlap: Vec<SymbolHit> = syms
            .iter()
            .filter(|s| s.line_start <= r_end && s.line_end >= r_start)
            .cloned()
            .collect();

        if !overlap.is_empty() {
            for sym in overlap {
                symbol_target_ids.insert(sym.id.clone());
                changed_by_id.entry(sym.id.clone()).or_insert(sym);
            }
        } else {
            let mut fallback: Vec<SymbolHit> =
                syms.iter().filter(|s| s.is_exported).cloned().collect();
            if !fallback.is_empty() {
                unknowns_set.insert(format!("no_overlap_fallback_exported:{rel_path}"));
                fallback.sort_by(|a, b| {
                    b.caller_count
                        .cmp(&a.caller_count)
                        .then_with(|| a.line_start.cmp(&b.line_start))
                        .then_with(|| a.qualified_name.cmp(&b.qualified_name))
                        .then_with(|| a.id.cmp(&b.id))
                });
                let total = fallback.len();
                if total > MAX_FALLBACK_EXPORTED_PER_FILE {
                    fallback.truncate(MAX_FALLBACK_EXPORTED_PER_FILE);
                    unknowns_set.insert(format!(
                        "fallback_exported_truncated:{rel_path}:{}/{total}",
                        fallback.len()
                    ));
                    fallback_truncated = true;
                }
                for sym in fallback {
                    symbol_target_ids.insert(sym.id.clone());
                    changed_by_id.entry(sym.id.clone()).or_insert(sym);
                }
            } else {
                unknowns_set.insert(format!("no_symbol_overlap:{rel_path}:{r_start}-{r_end}"));
                path_targets.insert(rel_path);
                has_no_symbol_overlap = true;
            }
        }
    }

    let total_targets = symbol_target_ids.len() + path_targets.len();
    let blast_targets: Vec<String> = if total_targets > MAX_CONTEXT_BLAST_TARGETS {
        let mut ranked_ids: Vec<&SymbolHit> = symbol_target_ids
            .iter()
            .filter_map(|id| changed_by_id.get(id))
            .collect();
        ranked_ids.sort_by(|a, b| {
            b.caller_count
                .cmp(&a.caller_count)
                .then_with(|| b.is_exported.cmp(&a.is_exported))
                .then_with(|| a.rel_path.cmp(&b.rel_path))
                .then_with(|| a.line_start.cmp(&b.line_start))
                .then_with(|| a.id.cmp(&b.id))
        });
        let mut selected: Vec<String> = ranked_ids
            .into_iter()
            .take(MAX_CONTEXT_BLAST_TARGETS)
            .map(|s| s.id.clone())
            .collect();
        for path in &path_targets {
            if selected.len() >= MAX_CONTEXT_BLAST_TARGETS {
                break;
            }
            selected.push(path.clone());
        }
        unknowns_set.insert(format!(
            "blast_targets_truncated:{}/{total_targets}",
            selected.len()
        ));
        blast_targets_truncated = true;
        selected
    } else {
        symbol_target_ids.into_iter().chain(path_targets).collect()
    };

    let mut changed_symbols: Vec<SymbolHit> = changed_by_id.into_values().collect();
    changed_symbols.sort_by(|a, b| {
        a.rel_path
            .cmp(&b.rel_path)
            .then_with(|| a.line_start.cmp(&b.line_start))
            .then_with(|| a.qualified_name.cmp(&b.qualified_name))
            .then_with(|| a.id.cmp(&b.id))
    });

    let blast = blast_core(
        adapter,
        blast_targets.iter().map(String::as_str),
        req.max_depth,
        req.max_siblings,
    )?;
    unknowns_set.extend(blast.unknowns);
    let mut affected_files = blast.affected_files;
    affected_files.extend(changed_files_set.iter().cloned());
    let mut affected_modules = blast.affected_modules;
    affected_modules.extend(
        affected_files
            .iter()
            .map(|file| module_bucket_for_path(file)),
    );

    let mut matched_by_id: HashMap<String, SymbolHit> = HashMap::new();
    for sym in &changed_symbols {
        matched_by_id
            .entry(sym.id.clone())
            .or_insert_with(|| sym.clone());
    }
    for sym in blast.matched_symbols {
        matched_by_id.entry(sym.id.clone()).or_insert(sym);
    }
    let mut matched_for_plan: Vec<SymbolHit> = matched_by_id.into_values().collect();
    matched_for_plan.sort_by(|a, b| {
        a.rel_path
            .cmp(&b.rel_path)
            .then_with(|| a.line_start.cmp(&b.line_start))
            .then_with(|| a.qualified_name.cmp(&b.qualified_name))
            .then_with(|| a.id.cmp(&b.id))
    });

    let total_affected_symbols = blast.affected_symbols.len();
    let total_affected_files = affected_files.len();
    let combined_risk = compute_risk_level(
        !matched_for_plan.is_empty(),
        total_affected_files,
        affected_modules.len(),
        total_affected_symbols,
    );
    let coverage_incomplete = blast.any_unmatched
        || blast.traversal_capped
        || has_no_symbol_overlap
        || fallback_truncated
        || blast_targets_truncated;

    let test_plan = build_test_plan(
        adapter,
        &TestPlanInputs {
            matched_symbols: &matched_for_plan,
            primary_files: &changed_files_set,
            affected_files: &affected_files,
            affected_modules: &affected_modules,
            risk_level: combined_risk,
            coverage_incomplete,
            max_tests: req.max_tests,
        },
    )?;

    let mut touched_cycles: Vec<ModuleCycle> = adapter
        .cycles()?
        .into_iter()
        .filter(|c| c.modules.iter().any(|m| affected_modules.contains(m)))
        .collect();
    touched_cycles.sort_by_key(|c| c.modules.join(","));

    if changed_symbols.len() > MAX_RETURNED_CHANGED_SYMBOLS {
        let total = changed_symbols.len();
        changed_symbols.sort_by(|a, b| {
            b.is_exported
                .cmp(&a.is_exported)
                .then_with(|| b.caller_count.cmp(&a.caller_count))
                .then_with(|| a.rel_path.cmp(&b.rel_path))
                .then_with(|| a.line_start.cmp(&b.line_start))
                .then_with(|| a.qualified_name.cmp(&b.qualified_name))
                .then_with(|| a.id.cmp(&b.id))
        });
        changed_symbols.truncate(MAX_RETURNED_CHANGED_SYMBOLS);
        changed_symbols.sort_by(|a, b| {
            a.rel_path
                .cmp(&b.rel_path)
                .then_with(|| a.line_start.cmp(&b.line_start))
                .then_with(|| a.qualified_name.cmp(&b.qualified_name))
                .then_with(|| a.id.cmp(&b.id))
        });
        unknowns_set.insert(format!(
            "changed_symbols_truncated:{}/{total}",
            changed_symbols.len()
        ));
    }

    let mut affected_symbols = blast.affected_symbols;
    if affected_symbols.len() > MAX_RETURNED_AFFECTED_SYMBOLS {
        affected_symbols.truncate(MAX_RETURNED_AFFECTED_SYMBOLS);
        unknowns_set.insert(format!(
            "affected_symbols_truncated:{}/{total_affected_symbols}",
            affected_symbols.len()
        ));
    }

    let (returned_files, files_truncated) = cap_affected_files(
        affected_files,
        &changed_files_set,
        MAX_RETURNED_AFFECTED_FILES,
    );
    if files_truncated {
        unknowns_set.insert(format!(
            "affected_files_truncated:{}/{total_affected_files}",
            returned_files.len()
        ));
    }

    Ok(DiffImpactReport {
        changed_symbols,
        affected_symbols,
        affected_files: returned_files,
        siblings: blast.siblings,
        test_plan,
        touched_cycles,
        unknowns: unknowns_set.into_iter().collect(),
        risk_level: Some(combined_risk.to_owned()),
        total_affected_symbols: Some(total_affected_symbols),
        total_affected_files: Some(total_affected_files),
    })
}

fn architecture_slice_impl(
    adapter: &dyn ContextAdapter,
    req: &ArchitectureRequest,
) -> T3Result<ArchitectureSlice> {
    let max_modules = if req.max_modules == 0 {
        12
    } else {
        req.max_modules
    }
    .clamp(1, 64);
    let max_hubs = if req.max_hubs == 0 { 12 } else { req.max_hubs }.clamp(1, 64);
    let max_deps = if req.max_deps == 0 { 24 } else { req.max_deps }.clamp(1, 500);
    let max_cycles = if req.max_cycles == 0 {
        3
    } else {
        req.max_cycles
    }
    .clamp(1, 50);

    let status = adapter.status()?;
    let sk = adapter.skeleton(max_modules, max_hubs)?;
    let file_langs = adapter.file_languages()?;
    let exported_by_module = adapter.exported_symbols_by_module()?;

    let mut full_dependencies: Vec<ModuleDepFact> = adapter
        .module_dependencies()?
        .into_iter()
        .map(|(src_module, dst_module, edge_count)| ModuleDepFact {
            src_module,
            dst_module,
            edge_count,
        })
        .collect();
    full_dependencies.sort_by(|a, b| {
        a.src_module
            .cmp(&b.src_module)
            .then_with(|| a.dst_module.cmp(&b.dst_module))
    });

    // Compute window-independent digest over full project before truncation.
    let all_module_buckets: BTreeSet<String> = file_langs
        .iter()
        .map(|(rel_path, _)| module_bucket_for_path(rel_path))
        .collect();
    let mut digest_lines: Vec<String> = Vec::new();
    for m in &all_module_buckets {
        digest_lines.push(format!("m:{m}"));
    }
    for d in &full_dependencies {
        digest_lines.push(format!("d:{}->{}", d.src_module, d.dst_module));
    }
    for (module, qnames) in &exported_by_module {
        for qname in qnames {
            digest_lines.push(format!("e:{module}:{qname}"));
        }
    }
    let topology_digest = sha256_hex(digest_lines.join("\n").as_bytes());

    let modules: Vec<ModuleFact> = sk
        .top_modules
        .iter()
        .map(|m| {
            let anchors = exported_by_module
                .get(&m.module)
                .map(|set| set.iter().take(3).cloned().collect())
                .unwrap_or_default();
            ModuleFact {
                module: m.module.clone(),
                file_count: m.file_count,
                symbol_count: m.symbol_count,
                incoming_deps: m.incoming_deps,
                outgoing_deps: m.outgoing_deps,
                anchors,
            }
        })
        .collect();

    let mut hubs = Vec::new();
    for hub_name in sk.hub_symbols.into_iter().take(max_hubs) {
        let hub_qname = hub_name.split(" (").next().unwrap_or(&hub_name).trim();
        let hits = adapter.search(hub_qname, None, None, 5)?;
        if let Some(hit) = hits
            .into_iter()
            .find(|h| h.qualified_name == hub_qname || h.name == hub_qname)
        {
            hubs.push(HubFact {
                qualified_name: hit.qualified_name,
                rel_path: hit.rel_path,
                caller_count: hit.caller_count,
                callee_count: hit.callee_count,
            });
        }
    }

    let mut dependencies = full_dependencies;
    dependencies.truncate(max_deps);

    let mut cycles = adapter.cycles()?;
    cycles.sort_by_key(|c| c.modules.join(","));
    cycles.truncate(max_cycles);

    let coverage = if modules.is_empty() && status.symbol_count == 0 {
        "empty".to_owned()
    } else if !adapter.has_module_deps_table()?
        || (status.available && status.schema_version < crate::schema::SCHEMA_VERSION)
        || status.stale
        || adapter.is_stale()
    {
        "partial".to_owned()
    } else {
        "ok".to_owned()
    };

    Ok(ArchitectureSlice {
        modules,
        hubs,
        dependencies,
        cycles,
        coverage,
        topology_digest,
    })
}

// ContextRequestV2 has no kind field. Exercise the same adapters directly.
#[cfg(test)]
pub(super) fn assert_blank_kind_matches(
    ro: &RustGraph,
    snap: &GraphSnapshot,
    symbol: &str,
    lang: &str,
) -> T3Result<()> {
    let search = |view| {
        with_adapter(view, |adapter| {
            adapter.search(symbol, Some(lang), Some("   "), 5)
        })
    };
    let store = search(ContextView::Store(ro))?;
    let resident = search(ContextView::Resident(snap))?;
    assert_eq!(store.len(), 1);
    assert_eq!(resident.len(), 1);
    assert_eq!(store[0].id, resident[0].id);
    Ok(())
}

#[path = "arch_rules.rs"]
pub mod arch_rules;
mod recall;
pub use recall::{SearchMatch, search_matches};
mod inline;
pub use inline::{expand_points, match_bodies, match_windows, search_bodies};
#[path = "obligations.rs"]
pub mod obligations;
mod profile;
#[path = "test_select.rs"]
pub mod test_select;
mod v3;
pub use arch_rules::*;
pub use obligations::*;
pub use profile::*;
pub use test_select::*;
pub use v3::*;

fn default_true() -> bool {
    true
}
fn pin(view: ContextView<'_>) -> T3Result<Option<ReadSnapshot<'_>>> {
    match view {
        ContextView::Store(g) => g.read_snapshot().map(Some),
        ContextView::Resident(_) => Ok(None),
    }
}
type FileFingerprints = HashMap<String, (Option<String>, Option<String>)>;

mod review_brief;
pub use review_brief::*;

pub(crate) struct ResidualEdge {
    pub imported_from: Option<String>,
    pub path: String,
    pub lang: String,
    pub caller: Option<String>,
    pub line: u32,
    pub kind: String,
    pub name: String,
    pub qualified: bool,
    pub method: bool,
    pub generic: bool,
}
pub(crate) fn reexport_matches(
    target: &str,
    name: &str,
    export: &str,
    alias: &str,
    dest: Option<&str>,
) -> bool {
    dest == Some(target)
        || alias == name
        || export == "export:*"
        || export
            .strip_prefix("export:")
            .and_then(|s| s.strip_suffix(name))
            .is_some_and(|prefix| {
                prefix.is_empty() || prefix.ends_with("::") || prefix.ends_with('.')
            })
}

fn rust_crate_root(path: &str) -> Option<&str> {
    if path.starts_with("src/") {
        return Some("");
    }
    if let Some((root, _)) = path.split_once("/src/") {
        return Some(root);
    }
    (!path.starts_with("tests/") && !path.contains("/tests/")).then_some("")
}
impl ResidualEdge {
    fn compatible(&self, d: &SymbolHit) -> bool {
        let same = self.path == d.rel_path;
        let family = LangFamily::from_storage(&d.lang);
        let package = family == LangFamily::Go
            && Path::new(&self.path).parent() == Path::new(&d.rel_path).parent();
        let restricted = family == LangFamily::Rust
            && d.visibility == "pub_restricted"
            && rust_crate_root(&self.path)
                .is_some_and(|root| Some(root) == rust_crate_root(&d.rel_path));
        let cross_file = d.is_exported || restricted;
        same_lang_family(&self.lang, &d.lang)
            && (same || package || cross_file)
            && (self.qualified || !is_test_rel_path(&d.rel_path) || is_test_rel_path(&self.path))
            && (if self.qualified {
                self.name == d.qualified_name || (d.name == d.qualified_name && self.name != d.name)
            } else {
                self.name == d.name
            })
            && crate::query::method_compatible(
                family,
                self.method,
                self.generic,
                same,
                d.kind == "method",
                cross_file,
            )
    }
}
