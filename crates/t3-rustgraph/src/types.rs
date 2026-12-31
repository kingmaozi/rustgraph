//! Public serializable data transfer objects for `t3-rustgraph`.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

/// Language family grouping storage identifiers that resolve interchangeably.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LangFamily {
    Rust,
    JsTs,
    Python,
    Go,
    Sql,
    Shell,
    Swift,
    CCpp,
    PowerShell,
    Jvm,
    Zig,
    Other,
}

impl LangFamily {
    /// Maps a canonical lowercase storage language identifier to its [`LangFamily`].
    #[must_use]
    pub fn from_storage(lang: &str) -> Self {
        match lang {
            "rust" => Self::Rust,
            "typescript" | "tsx" | "javascript" => Self::JsTs,
            "python" => Self::Python,
            "go" => Self::Go,
            "sql" => Self::Sql,
            "shell" => Self::Shell,
            "swift" => Self::Swift,
            "c" | "cpp" | "objc" => Self::CCpp,
            "powershell" => Self::PowerShell,
            "java" | "kotlin" => Self::Jvm,
            "zig" => Self::Zig,
            _ => Self::Other,
        }
    }

    /// Returns all canonical storage language identifiers belonging to this family.
    #[must_use]
    pub const fn storage_names(self) -> &'static [&'static str] {
        match self {
            Self::Rust => &["rust"],
            Self::JsTs => &["typescript", "tsx", "javascript"],
            Self::Python => &["python"],
            Self::Go => &["go"],
            Self::Sql => &["sql"],
            Self::Shell => &["shell"],
            Self::Swift => &["swift"],
            Self::CCpp => &["c", "cpp", "objc"],
            Self::PowerShell => &["powershell"],
            Self::Jvm => &["java", "kotlin"],
            Self::Zig => &["zig"],
            Self::Other => &[],
        }
    }
}

/// Supported source languages indexed by Tree-sitter (plus deterministic SQL DDL).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    Rust,
    TypeScript,
    Tsx,
    JavaScript,
    Python,
    Go,
    Sql,
    Shell,
    Swift,
    C,
    Cpp,
    PowerShell,
    Java,
    Kotlin,
    ObjC,
    Zig,
}

impl Language {
    /// Canonical lowercase storage identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::TypeScript => "typescript",
            Self::Tsx => "tsx",
            Self::JavaScript => "javascript",
            Self::Python => "python",
            Self::Go => "go",
            Self::Sql => "sql",
            Self::Shell => "shell",
            Self::Swift => "swift",
            Self::C => "c",
            Self::Cpp => "cpp",
            Self::PowerShell => "powershell",
            Self::Java => "java",
            Self::Kotlin => "kotlin",
            Self::ObjC => "objc",
            Self::Zig => "zig",
        }
    }

    /// Parses a stored or caller-supplied language name.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "rust" | "rs" => Some(Self::Rust),
            "typescript" | "ts" | "type_script" | "mts" | "cts" => Some(Self::TypeScript),
            "tsx" => Some(Self::Tsx),
            "javascript" | "js" | "jsx" | "mjs" | "cjs" | "java_script" => Some(Self::JavaScript),
            "python" | "py" => Some(Self::Python),
            "go" | "golang" => Some(Self::Go),
            "sql" => Some(Self::Sql),
            "sh" | "bash" | "zsh" | "shell" => Some(Self::Shell),
            "swift" => Some(Self::Swift),
            "c" | "h" => Some(Self::C),
            "cpp" | "cc" | "cxx" | "hpp" | "hh" | "hxx" | "c++" => Some(Self::Cpp),
            "ps1" | "psm1" | "psd1" | "powershell" | "pwsh" | "power_shell" => {
                Some(Self::PowerShell)
            }
            "java" => Some(Self::Java),
            "kt" | "kts" | "kotlin" => Some(Self::Kotlin),
            "m" | "mm" | "objc" | "obj_c" | "objective-c" | "objcpp" | "objective-c++" => {
                Some(Self::ObjC)
            }
            "zig" => Some(Self::Zig),

            _ => None,
        }
    }

    /// Detects language from a file extension (without leading dot).
    #[must_use]
    pub fn from_extension(ext: &str) -> Option<Self> {
        match ext.to_ascii_lowercase().as_str() {
            "rs" => Some(Self::Rust),
            "ts" | "mts" | "cts" => Some(Self::TypeScript),
            "tsx" => Some(Self::Tsx),
            "js" | "jsx" | "mjs" | "cjs" => Some(Self::JavaScript),
            "py" => Some(Self::Python),
            "go" => Some(Self::Go),
            "sql" => Some(Self::Sql),
            "sh" | "bash" | "zsh" => Some(Self::Shell),
            "swift" => Some(Self::Swift),
            "c" | "h" => Some(Self::C),
            "cpp" | "cc" | "cxx" | "hpp" | "hh" | "hxx" => Some(Self::Cpp),
            "ps1" | "psm1" | "psd1" => Some(Self::PowerShell),
            "java" => Some(Self::Java),
            "kt" | "kts" => Some(Self::Kotlin),
            "m" | "mm" => Some(Self::ObjC),
            "zig" => Some(Self::Zig),

            _ => None,
        }
    }

    /// Returns the [`LangFamily`] for this language.
    #[must_use]
    pub const fn family(self) -> LangFamily {
        match self {
            Self::Rust => LangFamily::Rust,
            Self::TypeScript | Self::Tsx | Self::JavaScript => LangFamily::JsTs,
            Self::Python => LangFamily::Python,
            Self::Go => LangFamily::Go,
            Self::Sql => LangFamily::Sql,
            Self::Shell => LangFamily::Shell,
            Self::Swift => LangFamily::Swift,
            Self::C | Self::Cpp | Self::ObjC => LangFamily::CCpp,
            Self::PowerShell => LangFamily::PowerShell,
            Self::Java | Self::Kotlin => LangFamily::Jvm,
            Self::Zig => LangFamily::Zig,
        }
    }
}

/// Structural symbol categories extracted from AST / SQL DDL.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SymbolKind {
    Function,
    Method,
    Struct,
    Class,
    Enum,
    Trait,
    Interface,
    TypeAlias,
    Module,
    Constant,
    Table,
    Trigger,
    View,
    Field,
}

impl SymbolKind {
    /// Canonical lowercase storage identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Function => "function",
            Self::Method => "method",
            Self::Struct => "struct",
            Self::Class => "class",
            Self::Enum => "enum",
            Self::Trait => "trait",
            Self::Interface => "interface",
            Self::TypeAlias => "type_alias",
            Self::Module => "module",
            Self::Constant => "constant",
            Self::Table => "table",
            Self::Trigger => "trigger",
            Self::View => "view",
            Self::Field => "field",
        }
    }
}

/// Directed structural relationship kinds stored in `cg_edges`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeKind {
    Calls,
    Imports,
    Implements,
    Extends,
    Contains,
    References,
    TypeRef,
    RouteHandler,
    RpcDispatch,
    SqlTable,
}

impl EdgeKind {
    /// Canonical lowercase storage identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Calls => "calls",
            Self::Imports => "imports",
            Self::Implements => "implements",
            Self::Extends => "extends",
            Self::Contains => "contains",
            Self::References => "references",
            Self::TypeRef => "type_ref",
            Self::RouteHandler => "route_handler",
            Self::RpcDispatch => "rpc_dispatch",
            Self::SqlTable => "sql_table",
        }
    }
}

/// Indexed code symbol returned by search and graph traversal APIs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SymbolHit {
    pub id: String,
    pub rel_path: String,
    pub lang: String,
    pub name: String,
    pub qualified_name: String,
    pub kind: String,
    pub signature: String,
    pub line_start: u32,
    pub line_end: u32,
    pub line_span: u32,
    pub param_count: u32,
    pub visibility: String,
    pub is_exported: bool,
    pub caller_count: u32,
    pub callee_count: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score: Option<f64>,
}

/// Directed graph edge returned by callers/callees/impact queries.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EdgeHit {
    pub depth: u32,
    pub edge_kind: String,
    pub src_symbol_id: String,
    pub src_name: String,
    pub src_rel_path: String,
    pub dst_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dst_symbol_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dst_rel_path: Option<String>,
    pub line: u32,
    pub confidence: f64,
}

/// Multi-hop blast-radius analysis for a target symbol or file path.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImpactReport {
    pub target: String,
    pub max_depth: u32,
    pub risk_level: String,
    pub matched_symbols: Vec<SymbolHit>,
    pub affected_symbols: Vec<EdgeHit>,
    pub affected_files: Vec<String>,
    pub affected_modules: Vec<String>,
}

/// Strongly connected component of size >= 2 in `cg_module_deps`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleCycle {
    pub modules: Vec<String>,
    pub size: usize,
}

/// Group of non-trivial functions sharing identical normalized `body_hash`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateWheelGroup {
    pub body_hash: String,
    pub line_span: u32,
    pub locations: Vec<String>,
}

/// Inclusive thresholds for structural health reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BloatThresholds {
    pub file_lines: u32,
    pub func_lines: u32,
    pub param_count: u32,
}
impl BloatThresholds {
    pub const DEFAULT: Self = Self {
        file_lines: crate::query::BLOAT_FILE_LINES,
        func_lines: crate::query::BLOAT_FUNC_LINES,
        param_count: crate::query::BLOAT_PARAM_COUNT,
    };
}
impl Default for BloatThresholds {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Oversized source file detected by deterministic bloat check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OversizedFileSignal {
    pub rel_path: String,
    pub line_count: u32,
    pub size_bytes: u64,
}

/// Oversized or high-parameter function/method detected by deterministic bloat check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OversizedSymbolSignal {
    pub qualified_name: String,
    pub rel_path: String,
    pub line_start: u32,
    pub line_span: u32,
    pub param_count: u32,
}

/// Deterministic structural bloat and anti-blowup metrics.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BloatReport {
    pub oversized_files: Vec<OversizedFileSignal>,
    pub oversized_functions: Vec<OversizedSymbolSignal>,
    pub high_param_functions: Vec<OversizedSymbolSignal>,
    pub duplicate_wheels: Vec<DuplicateWheelGroup>,
    pub module_cycles: Vec<ModuleCycle>,
}

/// High-level module summary used in compact skeleton briefings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleSummary {
    pub module: String,
    pub file_count: u32,
    pub symbol_count: u32,
    pub incoming_deps: u32,
    pub outgoing_deps: u32,
}

/// Compact architectural overview for hooks, MCP `initialize`, and `context-pack`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSkeleton {
    pub total_files: u32,
    pub total_symbols: u32,
    pub total_edges: u32,
    pub cycle_count: usize,
    pub top_modules: Vec<ModuleSummary>,
    pub hub_symbols: Vec<String>,
}

/// Result of one incremental or full synchronization pass.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncReport {
    pub skipped_lock_busy: bool,
    pub is_worktree_overlay: bool,
    pub indexed_files: usize,
    pub deleted_files: usize,
    pub unchanged_files: usize,
    pub elapsed_ms: u64,
}

/// Compatibility alias for the diagnostic summary.
pub type CodeGraphStatus = RustGraphStatus;

/// Diagnostic summary returned by status queries and CLI status commands.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RustGraphStatus {
    pub ok: bool,
    pub available: bool,
    pub stale: bool,
    pub schema_version: u32,
    pub db_path: String,
    pub canonical_slug: String,
    pub is_linked_worktree: bool,
    pub worktree_id: String,
    pub indexed_head: String,
    pub file_count: u32,
    pub symbol_count: u32,
    pub edge_count: u32,
    pub module_count: u32,
    pub cycle_count: usize,
    pub languages: BTreeMap<String, u32>,
}

fn clean_and_accept_token(piece: &str, from_backtick: bool) -> Option<String> {
    let trimmed = piece.trim_matches(|c: char| matches!(c, '.' | '/' | '-' | ':'));
    if trimmed.is_empty() || trimmed.len() > 80 {
        return None;
    }
    let basename = trimmed.rsplit('/').next().unwrap_or(trimmed);
    let stem = basename.split('.').next().unwrap_or(basename);
    if stem.len() < 2 || stem.len() > 80 {
        return None;
    }
    if !stem
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return None;
    }
    let has_alpha = stem.chars().any(|c| c.is_ascii_alphabetic());
    if !has_alpha {
        return None;
    }
    let has_underscore = stem.contains('_');
    let is_camel = stem.chars().any(|c| c.is_ascii_lowercase())
        && stem.chars().any(|c| c.is_ascii_uppercase());
    let is_all_caps_acronym = stem.len() >= 2
        && stem.chars().any(|c| c.is_ascii_uppercase())
        && stem
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
    let backtick_plain_ident = from_backtick
        && !piece.contains('.')
        && !piece.contains('/')
        && stem.len() >= 2
        && stem.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');

    if has_underscore || is_camel || is_all_caps_acronym || backtick_plain_ident {
        Some(stem.to_owned())
    } else {
        None
    }
}

/// Extracts candidate code identifiers from a free-form natural language prompt
/// (backticked tokens, CamelCase, snake_case, or acronyms) for `<5ms` hook lookup.
#[must_use]
pub fn extract_prompt_code_tokens(prompt: &str) -> Vec<String> {
    const MAX_TOKENS: usize = 8;
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut free_text = String::with_capacity(prompt.len());
    let mut rest = prompt;

    while let Some(open) = rest.find('`') {
        free_text.push_str(&rest[..open]);
        let after_open = &rest[open + 1..];
        let Some(close) = after_open.find('`') else {
            free_text.push('`');
            free_text.push_str(after_open);
            rest = "";
            break;
        };
        let segment = &after_open[..close];
        free_text.push(' ');
        for word in segment.split_whitespace() {
            let lowered = word.to_ascii_lowercase();
            if lowered.starts_with("http://") || lowered.starts_with("https://") {
                continue;
            }
            for piece in word.split(':') {
                if let Some(tok) = clean_and_accept_token(piece, true)
                    && seen.insert(tok.to_ascii_lowercase())
                {
                    out.push(tok);
                    if out.len() >= MAX_TOKENS {
                        return out;
                    }
                }
            }
        }
        rest = &after_open[close + 1..];
    }
    free_text.push_str(rest);

    for raw in free_text
        .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/')))
    {
        if let Some(tok) = clean_and_accept_token(raw, false)
            && seen.insert(tok.to_ascii_lowercase())
        {
            out.push(tok);
            if out.len() >= MAX_TOKENS {
                break;
            }
        }
    }

    out
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AnchorDriftState {
    Unchanged,
    BodyChanged,
    SignatureChanged,
    RenamedCandidate,
    Deleted,
    FilePresent,
    Ambiguous,
    Unknown,
    Stale,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct AnchorProbe {
    pub rel_path: String,
    pub symbol: Option<String>,
    pub prev_file_sha: Option<String>,
    pub prev_sig_fp: Option<String>,
    pub prev_body_fp: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AnchorCheckResult {
    pub rel_path: String,
    pub symbol: Option<String>,
    pub state: AnchorDriftState,
    pub current_rel_path: Option<String>,
    pub current_symbol: Option<String>,
    pub current_file_sha: Option<String>,
    pub current_sig_fp: Option<String>,
    pub current_body_fp: Option<String>,
    pub line_start: Option<u32>,
    pub blast_caller_count: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub struct ContractSiteHit {
    pub rel_path: String,
    pub line: u32,
    pub start_byte: u32,
    pub end_byte: u32,
    pub owner_symbol_id: String,
    pub owner_qualified_name: String,
    pub contract_key: String,
    pub role: String,
    pub evidence_kind: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MultiSeedRequest {
    pub targets: Vec<String>,
    pub incoming: bool,
    pub max_depth: u32,
    /// Unique nodes, including seeds. Defaults to 2048 and is capped at 16384.
    #[serde(default = "default_max_nodes")]
    pub max_nodes: usize,
    pub include_contract_peers: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SeedPathEdge {
    pub seed_index: u8,
    pub depth: u32,
    pub edge: EdgeHit,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MultiSeedNode {
    pub symbol_id: String,
    pub qualified_name: String,
    pub rel_path: String,
    pub seed_mask: u64,
    pub min_depth: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MultiSeedTraversal {
    pub seeds: Vec<SymbolHit>,
    pub nodes: Vec<MultiSeedNode>,
    pub evidence_edges: Vec<SeedPathEdge>,
    pub contract_peers: Vec<ContractSiteHit>,
    pub truncated_seed_mask: u64,
    pub seeds_truncated: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HookSymbolHit {
    pub id: String,
    pub kind: String,
    pub qualified_name: String,
    pub rel_path: String,
    pub line_start: u32,
    pub caller_count: u32,
    pub signature: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HookRecallPayload {
    pub skeleton: ProjectSkeleton,
    pub hits: Vec<HookSymbolHit>,
    pub stale: bool,
}
const fn default_max_nodes() -> usize {
    2048
}
impl Default for MultiSeedRequest {
    fn default() -> Self {
        Self {
            targets: Vec::new(),
            incoming: true,
            max_depth: 2,
            max_nodes: default_max_nodes(),
            include_contract_peers: false,
        }
    }
}

/// Advisory historical coupling, independent of static graph edges.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoChangeHit {
    pub rel_path: String,
    pub peer_path: String,
    pub co_commits: u32,
    pub weight: f64,
}
