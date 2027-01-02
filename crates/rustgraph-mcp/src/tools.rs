use crate::storage::{self, Database, WorkspaceStamp};
use crate::{Result, diff, format};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
use t3_core::VerifiedProjectIdentity;
use t3_rustgraph::{
    self as graph, RustGraph,
    context::{self, ChangedRange, ContextView, SearchMatch},
    resident::ResidentGraphPool,
};

// Each entry declares required arguments first, then optional ones.
const TOOLS: [(&str, &str, &[&str], &[&str]); 12] = [
    ("status", "Show index statistics", &[], &["sync", "format"]),
    (
        "skeleton",
        "Summarize modules and hubs",
        &[],
        &["max_modules", "max_hubs", "format"],
    ),
    (
        "search",
        "Search symbols or literals with Markdown previews, optional contextLines windows, and batch queries. Use withBody for at most two bodies (6 KiB total)",
        &[],
        &[
            "query",
            "queries",
            "context_lines",
            "lang",
            "kind",
            "limit",
            "with_body",
            "format",
        ],
    ),
    (
        "callers",
        "Trace incoming calls",
        &["symbol"],
        &["depth", "limit", "format"],
    ),
    (
        "callees",
        "Trace outgoing calls",
        &["symbol"],
        &["depth", "limit", "format"],
    ),
    (
        "impact",
        "Estimate affected symbols and files",
        &["symbol"],
        &["depth", "format"],
    ),
    (
        "blast_siblings",
        "Explore impact, siblings and tests",
        &["targets"],
        &["depth", "max_siblings", "max_tests", "format"],
    ),
    (
        "context_pack",
        "Build a bounded evidence pack. Up to four bodies and one caller are included by default. Set inline_snippets: false to disable. Batch additional refs in one read_evidence call. Use include_diff=true for the working tree.",
        &[],
        &[
            "query",
            "symbols",
            "files",
            "changes",
            "base_ref",
            "include_diff",
            "lang",
            "inline_snippets",
            "budget_bytes",
            "max_anchors",
            "max_evidence",
            "max_tests",
            "profile",
            "format",
        ],
    ),
    (
        "read_evidence",
        "Batch multiple refs in one call, avoid one call per range. Read live ranges (path:42 or path:L10-L40) or verified context pack references",
        &["refs"],
        &[
            "prev_stamps",
            "max_total_bytes",
            "max_bytes_per_snippet",
            "format",
        ],
    ),
    (
        "review_brief",
        "Review ranges or a working tree diff. Up to four changed source snippets are on by default. Set inline_snippets: false to disable. Batch additional refs in one read_evidence call",
        &[],
        &[
            "changes",
            "base_ref",
            "inline_snippets",
            "budget_bytes",
            "max_depth",
            "max_tests",
            "format",
        ],
    ),
    (
        "cochange_peers",
        "Find files frequently changed together",
        &["paths"],
        &["limit", "format"],
    ),
    (
        "select_tests",
        "Plan tests from changed_files, changes, base_ref or include_diff=true. Diff inputs include obligation coverage.",
        &[],
        &[
            "changed_files",
            "changes",
            "base_ref",
            "include_diff",
            "max_tests",
            "format",
        ],
    ),
];
fn schema(key: &str) -> Value {
    match key {
        "with_body" => json!({"type":"boolean","default":false}),
        "inline_snippets" => json!({"type":"boolean","default":true}),
        "sync" | "include_diff" => json!({"type":"boolean"}),
        "format" => {
            json!({"type":"string","enum":["markdown","json"],"description":"Compact Markdown saves tokens. JSON returns structured data."})
        }
        "profile" => {
            json!({"type":"string","enum":["worker","build","coding","review","explorer"],"description":"Optional role profile tailoring context sections."})
        }
        "query" | "lang" | "symbol" | "kind" | "base_ref" => json!({"type":"string","minLength":1}),
        "queries" => json!({"type":"array","items":{"type":"string","minLength":1},"maxItems":8}),
        "context_lines" => json!({"type":"integer","minimum":0,"maximum":10}),
        "targets" | "files" | "symbols" | "paths" | "changed_files" => {
            json!({"oneOf":[{"type":"string","minLength":1},{"type":"array","items":{"type":"string","minLength":1}}]})
        }
        "refs" | "changes" => {
            let description = if key == "refs" {
                r#"Use "src/lib.rs:10-40", {"path":"src/lib.rs","line":42}, or full EvidenceRef. Omit fileSha for live reads."#
            } else {
                r#"Use "src/lib.rs:10-40", {"path":"src/lib.rs","start":10,"end":40}, or full ChangedRange."#
            };
            let mut properties = json!({});
            for &(field, names) in range_keys(key == "refs") {
                let schema = match field {
                    "obligationIds" => json!({"type":"array","items":{"type":"string"}}),
                    "kind" => {
                        json!({"oneOf":[{"enum":["added","modified","deleted"]},{"type":"object","required":["renamed"],"properties":{"renamed":{"type":"object","required":["from"],"properties":{"from":{"type":"string"}}}}}]})
                    }
                    "id" | "relPath" | "fileSha" | "reason" | "stamp" => json!({"type":"string"}),
                    _ => json!({"type":"integer","minimum":0,"maximum":u32::MAX}),
                };
                for name in std::iter::once(&field).chain(names) {
                    properties[*name] = schema.clone();
                }
            }
            let item = json!({"oneOf":[{"type":"string","minLength":1},{"type":"object","minProperties":2,"properties":properties,"additionalProperties":false}]});
            json!({"description":description,"oneOf":[item,{"type":"array","items":item}]})
        }
        "prev_stamps" => json!({"type":"object","additionalProperties":{"type":"string"}}),
        _ => json!({"type":"integer","minimum":0,"maximum":u32::MAX}),
    }
}
pub fn list() -> Value {
    let tools = TOOLS
        .iter()
        .map(|(name, desc, required, optional)| {
            let mut props = json!({
                "projectRoot": {
                    "type": "string",
                    "description": "Must resolve to the bound project root"
                }
            });
            props["project_root"] = props["projectRoot"].clone();
            for &key in required.iter().chain(*optional) {
                props[key] = schema(key);
                for &alias in aliases(key) {
                    props[alias] = props[key].clone();
                }
            }
            let mut input = json!({
                "type": "object",
                "properties": props,
                "additionalProperties": false
            });
            // Current tools require at most one parameter, with interchangeable spellings.
            if *name == "search" {
                input["anyOf"] = json!([{"required": ["query"]}, {"required": ["queries"]}]);
            } else if let [key] = *required
                && !aliases(key).is_empty()
            {
                input["anyOf"] = Value::Array(
                    std::iter::once(key)
                        .chain(aliases(key))
                        .map(|k| json!({"required": [k]}))
                        .collect(),
                );
            } else {
                input["required"] = json!(required);
            }
            json!({
                "name": format!("rustgraph_{name}"),
                "description": format!("{desc}. Output: markdown (default) or json."),
                "inputSchema": input
            })
        })
        .collect::<Vec<_>>();
    json!({"tools": tools})
}
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Args {
    project_root: Option<PathBuf>,
    sync: bool,
    include_diff: bool,
    inline_snippets: Option<bool>,
    with_body: bool,
    #[serde(skip)]
    points: Vec<usize>,
    #[serde(skip)]
    search_queries: Vec<String>,
    query: String,
    queries: Vec<String>,
    context_lines: Option<u32>,
    symbol: String,
    lang: Option<String>,
    kind: Option<String>,
    limit: Option<u32>,
    depth: Option<u32>,
    max_modules: Option<u32>,
    max_hubs: Option<u32>,
    max_siblings: Option<u32>,
    max_tests: Option<u32>,
    targets: Vec<String>,
    symbols: Vec<String>,
    files: Vec<String>,
    budget_bytes: Option<u32>,
    max_anchors: Option<u32>,
    max_evidence: Option<u32>,
    profile: Option<String>,
    format: String,
    refs: Vec<graph::EvidenceRef>,
    prev_stamps: BTreeMap<String, String>,
    max_total_bytes: Option<u32>,
    max_bytes_per_snippet: Option<u32>,
    changes: Vec<ChangedRange>,
    base_ref: Option<String>,
    max_depth: Option<u32>,
    paths: Vec<String>,
    changed_files: Vec<String>,
}
pub fn validate(name: &str, value: Value) -> Result<Args> {
    parse_args(name, value).map_err(|e| hint(name, &e.to_string()).into())
}

fn hint(name: &str, error: &str) -> String {
    let example = match name {
        "search" => json!({"query":"main"}),
        "callers" | "callees" | "impact" => json!({"symbol":"main"}),
        "blast_siblings" => json!({"targets":["main"]}),
        "read_evidence" => json!({"refs":"src/lib.rs:1"}),
        "cochange_peers" => json!({"paths":["src/lib.rs"]}),
        "select_tests" => json!({"changed_files":["src/lib.rs"]}),
        _ => json!({}),
    };
    format!(
        "{}; use rustgraph_{name} arguments like {example}",
        error.replace(['\n', '\r'], " ")
    )
}

fn aliases(key: &str) -> &'static [&'static str] {
    match key {
        "project_root" => &["projectRoot"],
        "budget_bytes" => &["budgetBytes"],
        "with_body" => &["withBody"],
        "context_lines" => &["contextLines"],
        "inline_snippets" => &["inlineSnippets"],
        "include_diff" => &["includeDiff"],
        "base_ref" => &["baseRef"],
        "max_tests" => &["maxTests"],
        "max_total_bytes" => &["maxTotalBytes", "maxBytes"],
        "max_bytes_per_snippet" => &["maxBytesPerSnippet", "maxPerSnippet"],
        "prev_stamps" => &["prevStamps"],
        "max_modules" => &["maxModules"],
        "max_hubs" => &["maxHubs"],
        "max_siblings" => &["maxSiblings"],
        "max_anchors" => &["maxAnchors"],
        "max_evidence" => &["maxEvidence"],
        "max_depth" => &["maxDepth"],
        "changed_files" => &[
            "changedFiles",
            "files",
            "paths",
            "path",
            "relPath",
            "rel_path",
            "file",
        ],
        "paths" => &["path", "relPath", "rel_path", "files", "file"],
        "symbol" => &["target", "name"],
        "targets" => &["target", "symbol", "symbols", "name"],
        "symbols" => &["symbol"],
        "files" => &["file", "path", "relPath", "rel_path"],
        _ => &[],
    }
}

fn canonicalize(fields: &mut Map<String, Value>, key: &str, aliases: &[&str]) -> Result<()> {
    if fields.get(key).is_some_and(Value::is_null) {
        fields.remove(key);
    }
    for &alias in aliases {
        if let Some(v) = fields.remove(alias).filter(|v| !v.is_null()) {
            if fields.contains_key(key) {
                return Err(format!("conflicting {key} and {alias}, supply only one").into());
            }
            fields.insert(key.into(), v);
        }
    }
    Ok(())
}

fn range_keys(evidence: bool) -> &'static [(&'static str, &'static [&'static str])] {
    if evidence {
        &[
            ("relPath", &["path", "rel_path"]),
            (
                "lineStart",
                &["startLine", "start", "line_start", "start_line", "line"],
            ),
            ("lineEnd", &["endLine", "end", "line_end", "end_line"]),
            ("fileSha", &["file_sha"]),
            ("obligationIds", &["obligation_ids"]),
            ("id", &[]),
            ("stamp", &[]),
            ("reason", &[]),
        ]
    } else {
        &[
            ("relPath", &["path", "rel_path", "file"]),
            (
                "newLineStart",
                &[
                    "startLine",
                    "lineStart",
                    "start_line",
                    "line_start",
                    "start",
                ],
            ),
            (
                "newLineEnd",
                &["endLine", "lineEnd", "end_line", "line_end", "end"],
            ),
            ("oldLineStart", &["old_line_start"]),
            ("oldLineEnd", &["old_line_end"]),
            ("kind", &[]),
        ]
    }
}

fn range(item: &mut Value, evidence: bool) -> Result<()> {
    if let Some(spec) = item.as_str() {
        let r = graph::parse_evidence_shorthand(spec)?;
        *item = if evidence {
            serde_json::to_value(r)?
        } else {
            json!({"relPath":r.rel_path,"newLineStart":r.line_start,"newLineEnd":r.line_end})
        };
        if evidence {
            return Ok(());
        }
    }
    let fields = item
        .as_object_mut()
        .ok_or("expected a range object or path:10-40")?;
    let keys = range_keys(evidence);
    for (k, names) in keys {
        canonicalize(fields, k, names)?;
    }
    if let Some(k) = fields
        .keys()
        .find(|k| !keys.iter().any(|(name, _)| name == k))
    {
        return Err(format!("unknown range field {k}").into());
    }
    let path = fields
        .get("relPath")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or("provide a non-empty path")?;
    let (start, end) = if evidence {
        ("lineStart", "lineEnd")
    } else {
        ("newLineStart", "newLineEnd")
    };
    let line = |key: &str| {
        fields
            .get(key)
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| format!("provide integer {key}"))
    };
    let first = line(start)?;
    let last = if fields.contains_key(end) {
        line(end)?
    } else {
        first
    };
    if evidence {
        if first == 0 || last < first {
            return Err("use positive, ordered line numbers".into());
        }
        let mut r = serde_json::to_value(graph::EvidenceRef::from_line_range(path, first, last))?;
        for (key, v) in std::mem::take(fields) {
            if key != "relPath" {
                r[key] = v;
            }
        }
        *item = r;
    } else {
        let old_start = if fields.contains_key("oldLineStart") {
            line("oldLineStart")?
        } else {
            first
        };
        let old_end = if fields.contains_key("oldLineEnd") {
            line("oldLineEnd")?
        } else {
            last
        };
        for (a, b) in [(first, last), (old_start, old_end)] {
            if b != 0 && (a == 0 || b < a) {
                return Err("invalid change line range".into());
            }
        }
        fields.entry(end).or_insert(json!(last));
        fields.entry("oldLineStart").or_insert(json!(first));
        fields.entry("oldLineEnd").or_insert(json!(last));
        fields.entry("kind").or_insert(json!("modified"));
    }
    Ok(())
}

fn check_size(value: &Value) -> Result<()> {
    match value {
        Value::String(s) if s.len() > 4096 => return Err("argument exceeds 4096 bytes".into()),
        Value::Array(items) => {
            if items.len() > 256 {
                return Err("argument exceeds 256 entries".into());
            }
            for v in items {
                check_size(v)?;
            }
        }
        Value::Object(fields) => {
            for v in fields.values() {
                check_size(v)?;
            }
        }
        _ => {}
    }
    Ok(())
}
fn parse_args(name: &str, mut value: Value) -> Result<Args> {
    check_size(&value)?;
    let mut points = Vec::new();
    let (_, _, required, optional) = TOOLS.iter().find(|t| t.0 == name).ok_or("unknown tool")?;
    let fields = value.as_object_mut().ok_or("arguments must be an object")?;
    for &key in required
        .iter()
        .chain(*optional)
        .chain(["project_root"].iter())
    {
        canonicalize(fields, key, aliases(key))?;
        if let Some(v) = fields.get_mut(key) {
            if matches!(key, "refs" | "changes") {
                if !v.is_array() {
                    *v = Value::Array(vec![v.take()]);
                }
                if let Value::Array(items) = v {
                    for (i, item) in items.iter_mut().enumerate() {
                        if key == "refs"
                            && (item
                                .as_str()
                                .and_then(|s| s.rsplit_once(':'))
                                .is_some_and(|(_, lines)| !lines.contains('-'))
                                || item.as_object().is_some_and(|m| {
                                    !["lineEnd", "endLine", "end", "line_end", "end_line"]
                                        .iter()
                                        .any(|k| m.contains_key(*k))
                                }))
                        {
                            points.push(i);
                        }
                        range(item, key == "refs")?;
                    }
                }
            } else if matches!(
                key,
                "targets" | "files" | "symbols" | "paths" | "changed_files"
            ) && v.is_string()
            {
                *v = Value::Array(vec![v.take()]);
            }
        }
    }
    for key in *required {
        if !fields.contains_key(*key) {
            return Err(format!("missing {key}").into());
        }
    }
    for (k, v) in fields {
        if !(k == "project_root"
            || required.contains(&k.as_str())
            || optional.contains(&k.as_str()))
            || v.is_null()
            || v.as_str().is_some_and(|s| s.trim().is_empty())
            || (k != "queries"
                && v.as_array().is_some_and(|arr| {
                    arr.iter()
                        .any(|s| s.as_str().is_some_and(|s| s.trim().is_empty()))
                }))
        {
            return Err(format!("invalid argument {k}").into());
        }
    }
    let mut a: Args = serde_json::from_value(value)?;
    a.points = points;
    for path in a
        .files
        .iter_mut()
        .chain(&mut a.paths)
        .chain(&mut a.changed_files)
    {
        *path = graph::context::checked_rel_path(path)?;
    }
    for c in &mut a.changes {
        c.rel_path = graph::context::checked_rel_path(&c.rel_path)?;
        if let graph::context::DiffChangeKind::Renamed { from } = &mut c.kind {
            *from = graph::context::checked_rel_path(from)?;
        }
    }
    if !matches!(a.format.as_str(), "" | "json" | "markdown")
        || a.base_ref
            .as_deref()
            .is_some_and(|s| !diff::validate_base(s))
    {
        return Err("invalid format or base_ref".into());
    }
    if let Some(ref p) = a.profile
        && graph::ContextProfile::parse(p).is_none()
    {
        return Err(format!(
            "invalid profile '{p}'; expected one of: worker, build, coding, review, explorer"
        )
        .into());
    }
    if name == "search" && a.queries.is_empty() && a.query.trim().is_empty() {
        return Err("provide query or queries".into());
    }
    if name == "select_tests"
        && a.changed_files.is_empty()
        && a.changes.is_empty()
        && a.base_ref.is_none()
        && !a.include_diff
    {
        return Err("provide changed_files, changes, base_ref or include_diff=true".into());
    }
    Ok(a)
}

pub struct Session {
    root: PathBuf,
    data: PathBuf,
    readonly: bool,
    identity: Option<VerifiedProjectIdentity>,
    reader: Option<RustGraph>,
    database: Option<Database>,
    workspace: Option<WorkspaceStamp>,
    pool: ResidentGraphPool,
    stamp_limit: usize,
    cli_stdout_compat: bool,
    last_stderr_note: Option<&'static str>,
}
fn encode(v: impl Serialize) -> Result<String> {
    Ok(serde_json::to_string(&v)?)
}
fn render<T: Serialize + ?Sized>(
    markdown: bool,
    formatter: fn(&T) -> String,
    value: &T,
) -> Result<String> {
    if markdown {
        Ok(formatter(value))
    } else {
        encode(value)
    }
}
fn size(n: Option<u32>, default: usize) -> usize {
    n.map_or(default, |n| n as usize)
}
const MAX_WINDOW_BODY_BYTES: usize = 599;
const MAX_TOTAL_WINDOW_CHARGE_BYTES: usize = 2400;
const AUTO_SINGLE_WINDOW_BODY_BYTES: usize = 400;
const AUTO_MULTI_WINDOW_BODY_BYTES: usize = 260;
const AUTO_MAX_TOTAL_WINDOW_CHARGE_BYTES: usize = 1200;
const CALLER_WINDOWS_TOTAL_BUDGET: usize = 1800;
const SHARED_BODY_JSON_BUDGET: usize = 6144 - 22;
const MIN_BODY_BUDGET_BYTES: usize = 64;
const WINDOWED_MARKDOWN_BUDGET_BYTES: usize = graph::format::DEFAULT_TOOL_MARKDOWN_BUDGET_BYTES - 1;
const HEADING_PREFIX: &str = "### Query: ";
const MIN_SECTION_BODY_BYTES: usize = "No symbols found.".len();

fn resolve_search_queries(
    query: &str,
    queries: &[String],
) -> std::result::Result<Vec<String>, &'static str> {
    let src: Vec<String> = if !queries.is_empty() {
        queries.to_vec()
    } else if !query.trim().is_empty() {
        vec![query.to_owned()]
    } else {
        return Err("provide query or queries");
    };
    if src.len() > 8 {
        return Err("search accepts at most 8 queries");
    }
    let mut out = Vec::with_capacity(src.len());
    for q in src {
        if q.trim().is_empty() {
            return Err("queries must be non-empty strings");
        }
        if !out.contains(&q) {
            out.push(q);
        }
    }
    Ok(out)
}

fn window_plan(
    hits: &[SearchMatch],
    ctx: Option<u32>,
    with_body: bool,
) -> Option<(u32, Vec<Option<u32>>)> {
    match ctx {
        Some(0) => None,
        Some(n) => Some((
            n,
            hits.iter()
                .map(|h| Some(h.match_line.unwrap_or(h.symbol.line_start)))
                .collect(),
        )),
        None if with_body => None,
        None if hits.len() == 1 => {
            let centers: Vec<Option<u32>> = hits.iter().map(|h| h.match_line).collect();
            centers.iter().any(Option::is_some).then_some((5, centers))
        }
        None if (2..=4).contains(&hits.len()) => {
            let centers: Vec<Option<u32>> = hits.iter().map(|h| h.match_line).collect();
            centers.iter().any(Option::is_some).then_some((2, centers))
        }
        None => None,
    }
}

type SearchWindowAllocations = Vec<Vec<Option<String>>>;

fn allocate_search_windows(
    view: ContextView<'_>,
    per_hits: &[Vec<SearchMatch>],
    queries: &[String],
    ctx: Option<u32>,
    with_body: bool,
) -> Result<(Vec<bool>, SearchWindowAllocations)> {
    let mut plans = Vec::with_capacity(per_hits.len());
    let mut has_plan = Vec::with_capacity(per_hits.len());
    let mut allocated = Vec::with_capacity(per_hits.len());
    let mut eligible = Vec::with_capacity(per_hits.len());
    let mut divisor = 0usize;
    let mut max_ordinals = 0usize;
    for hits in per_hits {
        let plan = window_plan(hits, ctx, with_body);
        has_plan.push(plan.is_some());
        allocated.push(vec![None; hits.len()]);
        let ordinals: Vec<usize> = match &plan {
            Some((_, centers)) => centers
                .iter()
                .enumerate()
                .filter_map(|(idx, c)| c.map(|_| idx))
                .collect(),
            None => Vec::new(),
        };
        if !ordinals.is_empty() {
            divisor += 1;
            max_ordinals = max_ordinals.max(ordinals.len());
        }
        eligible.push(ordinals);
        plans.push(plan);
    }
    if divisor == 0 {
        return Ok((has_plan, allocated));
    }
    let auto_mode = ctx.is_none() && !with_body;
    let total_budget = if auto_mode {
        AUTO_MAX_TOTAL_WINDOW_CHARGE_BYTES
    } else {
        MAX_TOTAL_WINDOW_CHARGE_BYTES
    };
    let body_cap_for = |hits_len: usize| {
        if !auto_mode {
            MAX_WINDOW_BODY_BYTES
        } else if hits_len == 1 {
            AUTO_SINGLE_WINDOW_BODY_BYTES
        } else {
            AUTO_MULTI_WINDOW_BODY_BYTES
        }
    };
    let mut remaining = total_budget;
    if divisor == 1 {
        for qi in 0..queries.len() {
            if !eligible[qi].is_empty()
                && let Some((radius, centers)) = &plans[qi]
            {
                let cap = body_cap_for(per_hits[qi].len());
                allocated[qi] = context::match_windows(
                    view,
                    &per_hits[qi],
                    centers,
                    *radius,
                    &queries[qi],
                    cap,
                    remaining,
                )?;
                break;
            }
        }
        return Ok((has_plan, allocated));
    }
    let share = total_budget / divisor;
    for round in 0..max_ordinals {
        if remaining <= 1 {
            break;
        }
        for qi in 0..queries.len() {
            if remaining <= 1 {
                break;
            }
            let Some(&hit_idx) = eligible[qi].get(round) else {
                continue;
            };
            let Some((radius, centers)) = &plans[qi] else {
                continue;
            };
            let per_cap = body_cap_for(per_hits[qi].len());
            let round_cap = if round == 0 {
                per_cap.min(share.saturating_sub(1))
            } else {
                per_cap
            };
            if round_cap == 0 {
                continue;
            }
            let round_budget = if round == 0 {
                share.min(remaining)
            } else {
                remaining
            };
            if round_budget <= 1 {
                continue;
            }
            let mut single_center = vec![None; per_hits[qi].len()];
            single_center[hit_idx] = centers[hit_idx];
            let mut got = context::match_windows(
                view,
                &per_hits[qi],
                &single_center,
                *radius,
                &queries[qi],
                round_cap,
                round_budget,
            )?;
            if let Some(Some(block)) = got.get_mut(hit_idx).map(Option::take) {
                remaining = remaining.saturating_sub(block.len() + 1);
                allocated[qi][hit_idx] = Some(block);
            }
        }
    }
    Ok((has_plan, allocated))
}

fn shared_body_buckets(
    view: ContextView<'_>,
    per_hits: &[Vec<SearchMatch>],
    queries: &[String],
) -> Result<Vec<Vec<graph::EvidenceSnippet>>> {
    let mut buckets = vec![Vec::new(); queries.len()];
    let mut count = 0usize;
    let mut remaining = SHARED_BODY_JSON_BUDGET;
    let mut seen = BTreeSet::new();
    for ((idx, hits), query) in per_hits.iter().enumerate().zip(queries) {
        if count >= 2 || remaining < MIN_BODY_BUDGET_BYTES {
            break;
        }
        if hits.is_empty() {
            continue;
        }
        for snippet in context::match_bodies(view, hits, query)? {
            if count >= 2 {
                break;
            }
            let charge = serde_json::to_string(&snippet)?.len() + 1;
            if charge > remaining {
                continue;
            }
            let key = (
                snippet.rel_path.clone(),
                snippet.line_start,
                snippet.line_end,
            );
            if !seen.insert(key) {
                continue;
            }
            remaining -= charge;
            count += 1;
            buckets[idx].push(snippet);
        }
    }
    Ok(buckets)
}

fn sanitize_heading_char(c: char) -> char {
    if matches!(c, '\n' | '\r') { ' ' } else { c }
}

fn format_query_heading(query: &str, section_cap: usize) -> String {
    let single_line: String = query.chars().map(sanitize_heading_char).collect();
    let max_heading = section_cap.saturating_sub(1 + MIN_SECTION_BODY_BYTES);
    let max_query = max_heading.saturating_sub(HEADING_PREFIX.len());
    let cut = single_line.floor_char_boundary(max_query.min(single_line.len()));
    format!("{HEADING_PREFIX}{}", &single_line[..cut])
}

fn render_search_markdown_body(
    hits: &[SearchMatch],
    with_body: bool,
    windowed: bool,
    windows: &[Option<String>],
    snippets: Vec<graph::EvidenceSnippet>,
    slice_budget: Option<usize>,
) -> String {
    let default_budget = if windowed {
        WINDOWED_MARKDOWN_BUDGET_BYTES
    } else {
        graph::format::DEFAULT_TOOL_MARKDOWN_BUDGET_BYTES
    };
    let budget = slice_budget.unwrap_or(default_budget);
    if !with_body {
        if windowed {
            return graph::format::format_matches_markdown_with_windows(hits, budget, windows);
        }
        if slice_budget.is_none() {
            return format::search(hits);
        }
        return graph::format::format_matches_markdown(hits, budget);
    }
    let render_list = |limit: usize| {
        if windowed {
            graph::format::format_body_index_markdown_with_windows(hits, limit, windows)
        } else {
            graph::format::format_body_index_markdown(hits, limit)
        }
    };
    if slice_budget.is_none() {
        let mut text = render_list(budget);
        if !snippets.is_empty() {
            text.push('\n');
            text.push_str(&graph::format_read_evidence_markdown(
                &graph::ReadEvidenceReport {
                    snippets,
                    ..Default::default()
                },
                0,
            ));
        }
        if windowed {
            text = graph::format::truncate_markdown(text, budget);
        }
        return text;
    }
    let block = if snippets.is_empty() {
        String::new()
    } else {
        let report = graph::ReadEvidenceReport {
            snippets,
            ..Default::default()
        };
        format!("\n{}", graph::format_read_evidence_markdown(&report, 0))
    };
    let full_list = render_list(budget);
    let first_row_len = full_list.find('\n').map_or(full_list.len(), |i| i + 1);
    let min_list = budget.min(512).max(first_row_len.min(budget));
    let reserve = block.len().min(budget.saturating_sub(min_list));
    let list_budget = budget.saturating_sub(reserve);
    let mut text = if list_budget == budget {
        full_list
    } else {
        render_list(list_budget)
    };
    if reserve >= block.len() {
        text.push_str(&block);
    } else if reserve > 0 {
        let cut = graph::format::truncate_markdown(block, reserve);
        let is_heading = |line: &str| {
            let ok = line.ends_with("[ok]");
            let rest = line.ends_with("[truncated]") || line.ends_with("[missing]");
            line.starts_with("### ") && (ok || rest)
        };
        let mut lines: Vec<&str> = cut.split('\n').collect();
        let omission = if let Some(last) = lines.last().copied() {
            if last.starts_with("... (+") && last.ends_with(" more omitted)") {
                lines.pop()
            } else {
                None
            }
        } else {
            None
        };
        let mut dropped = 0usize;
        loop {
            if lines.last().copied().is_some_and(is_heading) {
                lines.pop();
                dropped += 1;
                continue;
            }
            let prev = lines.len().saturating_sub(2);
            let reason_tail = lines.last().is_some_and(|l| l.starts_with("[L"));
            let heading_prev = lines.get(prev).copied().is_some_and(is_heading);
            if omission.is_some() && lines.len() >= 2 && reason_tail && heading_prev {
                lines.pop();
                lines.pop();
                dropped += 2;
                continue;
            }
            break;
        }
        if dropped == 0 {
            text.push_str(&cut);
        } else {
            let has_body = lines.iter().any(|l| !l.is_empty());
            if has_body {
                text.push_str(&lines.join("\n"));
            }
            let tail = omission.filter(|_| has_body || !text.ends_with(" more omitted)"));
            if let Some(om) = tail {
                let count = om
                    .strip_prefix("... (+")
                    .and_then(|s| s.strip_suffix(" more omitted)"))
                    .and_then(|s| s.parse::<usize>().ok());
                let updated = match count {
                    Some(n) => {
                        let total = n.saturating_add(dropped);
                        format!("\n... (+{total} more omitted)")
                    }
                    None => format!("\n{om}"),
                };
                if updated.len() <= budget.saturating_sub(text.len()) {
                    text.push_str(&updated);
                }
            }
        }
    }
    if slice_budget.is_some() || windowed {
        text = graph::format::truncate_markdown(text, budget);
    }
    text
}

fn render_callers(
    view: ContextView<'_>,
    hits: &[graph::EdgeHit],
    markdown: bool,
) -> Result<String> {
    if !markdown {
        return encode(hits);
    }
    let base = format::callers(hits);
    let total_budget = graph::format::DEFAULT_TOOL_MARKDOWN_BUDGET_BYTES;
    let room = total_budget.saturating_sub(base.len());
    let win_budget = CALLER_WINDOWS_TOTAL_BUDGET.min(room);
    let row_windows = context::caller_guard_windows(view, hits, win_budget)?;
    if row_windows.is_empty() {
        return Ok(base);
    }
    let mut out = String::with_capacity(base.len() + win_budget);
    for (idx, line) in base.split('\n').enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        out.push_str(line);
        for ((src, dst, path), win) in &row_windows {
            let prefix = format!("- d1 {src} -> {dst} @ {path}:");
            if line.starts_with(&prefix) {
                out.push('\n');
                out.push_str(win);
                break;
            }
        }
    }
    Ok(graph::format::truncate_markdown(out, total_budget))
}

fn run_search(
    view: ContextView<'_>,
    mut a: Args,
    limit: usize,
    markdown: bool,
    cli_stdout_compat: bool,
) -> Result<(String, Option<&'static str>)> {
    let queries = std::mem::take(&mut a.search_queries);
    let lang = a.lang.as_deref();
    let kind = a.kind.as_deref();
    let mut per = Vec::with_capacity(queries.len());
    for q in &queries {
        per.push(context::search_matches(view, q, lang, kind, limit)?);
    }
    if !markdown {
        if a.with_body {
            if queries.len() == 1 {
                let hits = per.pop().unwrap_or_default();
                let snippets = context::match_bodies(view, &hits, &queries[0])?;
                return Ok((
                    encode(json!({"hits":hits,"inlineSnippets":snippets}))?,
                    None,
                ));
            }
            let buckets = shared_body_buckets(view, &per, &queries)?;
            let hits: Vec<SearchMatch> = per.into_iter().flatten().collect();
            let snippets: Vec<_> = buckets.into_iter().flatten().collect();
            return Ok((
                encode(json!({"hits":hits,"inlineSnippets":snippets}))?,
                None,
            ));
        }
        if queries.len() == 1 {
            let hits = per.pop().unwrap_or_default();
            return Ok((encode(&hits)?, None));
        }
        let merged: Vec<SearchMatch> = per.into_iter().flatten().collect();
        return Ok((encode(&merged)?, None));
    }
    let explicit_win = a.context_lines.is_some_and(|n| n > 0);
    let (has_plan, allocated) =
        allocate_search_windows(view, &per, &queries, a.context_lines, a.with_body)?;
    let any_hits = per.iter().any(|hits| !hits.is_empty());
    let any_window = allocated
        .iter()
        .flatten()
        .any(|w| w.as_ref().is_some_and(|s| !s.is_empty()));
    let needs_preview_hint = !a.with_body && any_hits && !any_window;
    let hint_to_stderr =
        needs_preview_hint && cli_stdout_compat && queries.len() == 1 && a.context_lines.is_none();
    let inline_hint = needs_preview_hint && !hint_to_stderr;
    let stderr_note = hint_to_stderr.then_some(graph::format::PREVIEW_ONLY_HINT);
    if queries.len() == 1 {
        let windowed = explicit_win || has_plan.first().copied().unwrap_or(false);
        let snippets = if a.with_body {
            context::match_bodies(view, &per[0], &queries[0])?
        } else {
            Vec::new()
        };
        let mut body = render_search_markdown_body(
            &per[0],
            a.with_body,
            windowed,
            &allocated[0],
            snippets,
            None,
        );
        if inline_hint {
            let cap = if windowed {
                WINDOWED_MARKDOWN_BUDGET_BYTES
            } else {
                graph::format::DEFAULT_TOOL_MARKDOWN_BUDGET_BYTES
            };
            if body.len() + 1 + graph::format::PREVIEW_ONLY_HINT.len() <= cap {
                body.push('\n');
                body.push_str(graph::format::PREVIEW_ONLY_HINT);
            }
        }
        return Ok((body, stderr_note));
    }
    let mut buckets = if a.with_body {
        shared_body_buckets(view, &per, &queries)?
    } else {
        vec![Vec::new(); queries.len()]
    };
    let n = queries.len();
    let hint_reserve = if inline_hint {
        1 + graph::format::PREVIEW_ONLY_HINT.len()
    } else {
        0
    };
    let usable = WINDOWED_MARKDOWN_BUDGET_BYTES.saturating_sub(hint_reserve);
    let section_cap = usable.saturating_sub(n - 1) / n;
    let mut sections = Vec::with_capacity(n);
    for i in 0..n {
        let heading = format_query_heading(&queries[i], section_cap);
        let body_budget = section_cap.saturating_sub(heading.len() + 1).max(1);
        let windowed = explicit_win || has_plan[i];
        let snippets = std::mem::take(&mut buckets[i]);
        let body = render_search_markdown_body(
            &per[i],
            a.with_body,
            windowed,
            &allocated[i],
            snippets,
            Some(body_budget),
        );
        sections.push(format!("{heading}\n{body}"));
    }
    let mut joined = graph::format::truncate_markdown(sections.join("\n"), usable);
    if inline_hint {
        joined.push('\n');
        joined.push_str(graph::format::PREVIEW_ONLY_HINT);
    }
    Ok((joined, stderr_note))
}

impl Session {
    pub fn new(root: PathBuf, data: PathBuf, readonly: bool) -> Self {
        Self {
            root,
            data,
            readonly,
            identity: None,
            reader: None,
            database: None,
            workspace: None,
            stamp_limit: storage::DEFAULT_STAT_LIMIT,
            pool: ResidentGraphPool::default(),
            cli_stdout_compat: false,
            last_stderr_note: None,
        }
    }
    pub(crate) fn with_cli_stdout_compat(mut self, enabled: bool) -> Self {
        self.cli_stdout_compat = enabled;
        self
    }
    pub(crate) fn take_stderr_note(&mut self) -> Option<&'static str> {
        self.last_stderr_note.take()
    }
    #[cfg(test)]
    pub(crate) fn with_stamp_limit(mut self, limit: usize) -> Self {
        self.stamp_limit = limit;
        self
    }
    pub fn call(&mut self, name: &str, mut a: Args) -> Result<String> {
        self.last_stderr_note = None;
        if name == "search" {
            a.search_queries =
                resolve_search_queries(&a.query, &a.queries).map_err(|e| hint(name, e))?;
            if a.context_lines.is_some_and(|n| n > 10) {
                return Err(hint(name, "contextLines must be between 0 and 10").into());
            }
        }
        if self.identity.is_none() {
            self.identity = Some(VerifiedProjectIdentity::bind(&self.root)?);
        }
        let id = self.identity.as_ref().ok_or("missing identity")?;
        id.verify_unchanged()?;
        if let Some(path) = &a.project_root
            && std::fs::canonicalize(path).as_deref().ok() != Some(id.canonical_root())
        {
            return Err(hint(
                name,
                "projectRoot must exist and resolve to the bound project root",
            )
            .into());
        }
        if self.readonly && a.sync {
            return Err("sync disabled in readonly mode".into());
        }
        let root = id.canonical_root();
        let auto_diff = a.changes.is_empty()
            && (name == "review_brief"
                || (matches!(name, "context_pack" | "select_tests")
                    && (a.include_diff || a.base_ref.is_some())));
        if auto_diff {
            a.changes = match diff::changes(root, a.base_ref.as_deref()) {
                Err(_)
                    if name == "review_brief"
                        && a.base_ref
                            .as_deref()
                            .is_some_and(|base| diff::missing_parent(root, base)) =>
                {
                    let hint = "No parent commit available for this diff (root commit or shallow clone). Try context-pack --query <term> or search --with-body <term>.";
                    return if a.format == "json" {
                        encode(json!({"hint":hint}))
                    } else {
                        Ok(hint.into())
                    };
                }
                result => result?,
            };
        }
        let current = storage::probe(&self.data, id)?;
        if self.database.is_some() && self.database != current {
            self.reader = None;
            self.database = None;
            self.pool = ResidentGraphPool::new(self.pool.stats().max_bytes);
        }
        let mut published_snapshot = None;
        if !self.readonly
            && (self.reader.is_none()
                || a.sync
                || self
                    .workspace
                    .as_ref()
                    .is_none_or(|s| s.dirty(root, &a.changes)))
        {
            self.reader = None;
            self.workspace = None;
            let data = &self.data;
            let pool = &self.pool;
            self.workspace = WorkspaceStamp::capture_around(root, self.stamp_limit, || {
                let (writer, report, snap) = RustGraph::open_or_sync_with_pool(data, id, pool)?;
                drop(writer);
                if !report.skipped_lock_busy {
                    published_snapshot = snap;
                }
                Ok(!report.skipped_lock_busy)
            })?;
        }
        if self.reader.is_none() {
            (self.reader, self.database) = storage::readonly(&self.data, id)?;
        }
        let reader = self
            .reader
            .as_ref()
            .ok_or("index unavailable, run rustgraph index")?;
        if let Some(snap) = published_snapshot {
            let _ = self.pool.insert_verified(reader, snap)?;
        }
        let snapshot = self.pool.load_or_refresh(reader)?;
        let view = snapshot
            .as_deref()
            .map_or(ContextView::Store(reader), ContextView::Resident);
        let limit = size(a.limit, 20);
        let depth = a.depth.unwrap_or(2);
        let tests = size(a.max_tests, 10);
        let markdown = a.format != "json";
        match name {
            "status" => render(
                markdown,
                format::status,
                &match view {
                    ContextView::Resident(g) => g.status(),
                    ContextView::Store(g) => g.status()?,
                },
            ),
            "skeleton" => {
                let modules = size(a.max_modules, 12);
                let hubs = size(a.max_hubs, 10);
                render(
                    markdown,
                    format::skeleton,
                    &match view {
                        ContextView::Resident(g) => g.project_skeleton(modules, hubs),
                        ContextView::Store(g) => g.project_skeleton(modules, hubs)?,
                    },
                )
            }
            "search" => {
                let (out, note) = run_search(view, a, limit, markdown, self.cli_stdout_compat)?;
                self.last_stderr_note = note;
                Ok(out)
            }
            "callers" => {
                let hits = match view {
                    ContextView::Resident(g) => g.callers(&a.symbol, depth as usize, limit),
                    ContextView::Store(g) => g.callers(&a.symbol, depth, limit)?,
                };
                render_callers(view, &hits, markdown)
            }
            "callees" => render(
                markdown,
                format::callees,
                &match view {
                    ContextView::Resident(g) => g.callees(&a.symbol, depth as usize, limit),
                    ContextView::Store(g) => g.callees(&a.symbol, depth, limit)?,
                },
            ),
            "impact" => render(
                markdown,
                format::impact,
                &match view {
                    ContextView::Resident(g) => g.impact(&a.symbol, depth as usize),
                    ContextView::Store(g) => g.impact(&a.symbol, depth)?,
                },
            ),
            "blast_siblings" => render(
                markdown,
                format::blast,
                &context::blast_radius_and_siblings(
                    view,
                    &context::BlastRequest {
                        targets: a.targets,
                        depth: depth as usize,
                        max_siblings: size(a.max_siblings, 5),
                        max_tests: tests,
                    },
                )?,
            ),
            "context_pack" => pack(view, a, root, auto_diff),
            "read_evidence" => {
                // Core uses zero as a fair-share sentinel. At the tool boundary
                // an explicit zero per snippet means no source bytes.
                let budget = if a.max_bytes_per_snippet == Some(0) {
                    0
                } else {
                    size(a.max_total_bytes, 32_768)
                };
                context::expand_points(view, &mut a.refs, &a.points)?;
                let report = graph::read_evidence_fair(
                    id.canonical_root(),
                    &a.refs,
                    &a.prev_stamps,
                    budget,
                    size(a.max_bytes_per_snippet, 16_384),
                )?;
                if markdown {
                    Ok(format::evidence(&report, budget))
                } else {
                    encode(report)
                }
            }
            "review_brief" => review(view, a, root, auto_diff),
            "cochange_peers" => render(
                markdown,
                format::peers,
                &graph::cochange_peers(view, &a.paths, limit)?,
            ),
            "select_tests" => render(
                markdown,
                format::tests,
                &select_tests(view, a, root, tests)?,
            ),
            _ => Err("unknown tool".into()),
        }
    }
}
fn load_base_files(root: &Path, a: &Args, requested: bool) -> Result<BTreeMap<String, String>> {
    if a.changes.is_empty() || !requested {
        return Ok(BTreeMap::new());
    }
    match diff::base_files(root, a.base_ref.as_deref(), &a.changes) {
        Err(_) if a.base_ref.is_none() => Ok(BTreeMap::new()),
        result => result,
    }
}

fn select_tests(
    view: ContextView<'_>,
    a: Args,
    root: &Path,
    tests: usize,
) -> Result<graph::ObligationTestPlan> {
    if a.changes.is_empty() {
        return Ok(graph::select_minimal_tests(
            view,
            &[],
            &a.changed_files,
            None,
            tests,
        )?);
    }
    let base_files = load_base_files(root, &a, true)?;
    let mut paths = BTreeSet::new();
    let mut add = |path: &str| {
        let normalized = path
            .trim()
            .replace('\\', "/")
            .split('/')
            .filter(|p| !p.is_empty())
            .skip_while(|p| *p == ".")
            .collect::<Vec<_>>()
            .join("/");
        paths.insert(normalized);
    };
    for path in &a.changed_files {
        add(path);
    }
    for c in &a.changes {
        add(&c.rel_path);
        if let context::DiffChangeKind::Renamed { from } = &c.kind {
            add(from);
        }
    }
    let report = graph::impact_between(
        None,
        view,
        &graph::ImpactBetweenRequest {
            changes: a.changes,
            base_files,
            max_tests: 0,
            ..Default::default()
        },
    )?;
    let merged_changed_files: Vec<_> = paths.into_iter().collect();
    Ok(graph::select_minimal_tests(
        view,
        &report.obligations,
        &merged_changed_files,
        None,
        tests,
    )?)
}

fn pack(view: ContextView<'_>, a: Args, root: &Path, auto_diff: bool) -> Result<String> {
    let base_files = load_base_files(
        root,
        &a,
        auto_diff || a.include_diff || a.base_ref.is_some(),
    )?;
    let d = graph::ContextRequestV3::default();
    let req = graph::ContextRequestV3 {
        inline_snippets: a.inline_snippets.unwrap_or(true),
        changes: a.changes,
        base_files,
        query: (!a.query.is_empty()).then_some(a.query),
        symbols: a.symbols,
        files: a.files,
        lang: a.lang,
        budget_bytes: size(
            a.budget_bytes,
            if a.inline_snippets.unwrap_or(true) {
                10240
            } else {
                d.budget_bytes
            },
        ),
        max_anchors: size(a.max_anchors, d.max_anchors),
        max_evidence: size(a.max_evidence, d.max_evidence),
        max_tests: size(a.max_tests, d.max_tests),
        ..d
    };
    let profile = a.profile.as_deref().and_then(graph::ContextProfile::parse);
    let pack = context::tool_context_pack(view, &req)?;
    if a.format == "json" {
        match profile {
            None => encode(pack),
            Some(p) => {
                let mut value = serde_json::to_value(&pack)?;
                if let Some(obj) = value.as_object_mut() {
                    obj.insert("profile".into(), Value::String(p.as_str().into()));
                }
                encode(value)
            }
        }
    } else {
        Ok(graph::format_context_pack_v3_with_profile_snippets(
            view,
            &pack,
            req.budget_bytes,
            profile,
            req.inline_snippets,
        )?)
    }
}
fn review(view: ContextView<'_>, a: Args, root: &Path, auto_diff: bool) -> Result<String> {
    let base_files = load_base_files(
        root,
        &a,
        auto_diff || a.include_diff || a.base_ref.is_some(),
    )?;
    let changes = a.changes;
    let d = graph::ReviewBriefRequest::default();
    let inline_snippets = a.inline_snippets.unwrap_or(true);
    let req = graph::ReviewBriefRequest {
        inline_snippets,
        base_files,
        changes,
        budget_bytes: size(
            a.budget_bytes,
            if inline_snippets {
                12_288
            } else {
                d.budget_bytes
            },
        ),
        max_depth: a.max_depth.unwrap_or(d.max_depth),
        max_tests: size(a.max_tests, d.max_tests),
        ..d
    };
    // Preserve the compact single-file JSON summary. Extra default space
    // belongs to source and alerts; explicit budgets control the entire brief.
    let brief = if a.format == "json"
        && inline_snippets
        && a.budget_bytes.is_none()
        && req
            .changes
            .windows(2)
            .all(|p| p[0].rel_path == p[1].rel_path)
    {
        context::compact_review_brief(view, &req)?
    } else {
        graph::review_brief(view, None, &req)?
    };
    if a.format == "json" {
        encode(brief)
    } else {
        Ok(graph::format_review_brief(&brief, req.budget_bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nullable_options_only() -> Result<()> {
        validate("search", json!({"query":"leaf","lang":null,"limit":null}))?;
        validate(
            "context_pack",
            json!({"query":null,"symbols":null,"format":null}),
        )?;
        for bad in [
            json!({"query":null}),
            json!({"query":" "}),
            json!({"query":"leaf","unknown":null}),
        ] {
            assert!(validate("search", bad).is_err());
        }
        Ok(())
    }

    #[test]
    fn zero_budget_uses_store() -> Result<()> {
        use std::fs;
        let dir = std::env::temp_dir().join(format!("rg-store-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let result = store_queries(&dir);
        fs::remove_dir_all(dir)?;
        result
    }
    fn store_queries(dir: &std::path::Path) -> Result<()> {
        let root = dir.join("src");
        std::fs::create_dir(&root)?;
        std::fs::write(
            root.join("lib.rs"),
            "pub fn leaf() {}\npub fn caller() { leaf(); }\n",
        )?;
        let mut session = Session::new(root, dir.join("data"), false);
        session.pool = ResidentGraphPool::new(0);
        for (name, args, expected) in [
            ("status", json!({}), "# Status"),
            ("skeleton", json!({}), "# Skeleton"),
            ("search", json!({"query":"leaf"}), "leaf"),
            ("callers", json!({"symbol":"leaf"}), "caller"),
            ("callees", json!({"symbol":"caller"}), "leaf"),
            ("impact", json!({"symbol":"leaf"}), "leaf"),
            ("context_pack", json!({"symbols":["leaf"]}), "lib.rs"),
        ] {
            let text = session.call(name, validate(name, args)?)?;
            assert!(text.contains(expected), "{name}: {text}");
        }
        Ok(())
    }
    #[test]
    fn over_limit_refreshes_git_and_plain_workspaces() -> Result<()> {
        for git in [false, true] {
            let dir = std::env::temp_dir().join(format!("rg-stamp-{git}-{}", std::process::id()));
            std::fs::create_dir(&dir)?;
            let result = refresh_sequence(&dir, git);
            std::fs::remove_dir_all(dir)?;
            result?;
        }
        Ok(())
    }

    fn refresh_sequence(dir: &std::path::Path, git: bool) -> Result<()> {
        use std::fs;
        let root = dir.join("repo");
        fs::create_dir(&root)?;
        for i in 0..4 {
            fs::write(
                root.join(format!("file{i}.rs")),
                format!("pub fn original{i}() {{}}"),
            )?;
        }
        if git {
            for i in 0..32 {
                fs::create_dir(root.join(format!("empty{i}")))?;
            }
            for args in [
                &["init", "-q"][..],
                &["add", "."],
                &[
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.invalid",
                    "commit",
                    "-qm",
                    "init",
                ],
            ] {
                assert!(diff::git(&root).args(args).status()?.success());
            }
        }
        let mut session = Session::new(root.clone(), dir.join("data"), false).with_stamp_limit(2);
        let search = |session: &mut Session, query: &str| -> Result<bool> {
            let output = session.call(
                "search",
                validate("search", json!({"query":query,"format":"json"}))?,
            )?;
            let hits: Vec<graph::SymbolHit> = serde_json::from_str(&output)?;
            Ok(hits.iter().any(|h| h.name == query))
        };
        assert!(search(&mut session, "original0")?);
        for (file, symbol, delete) in [
            ("file0.rs", "modified", false),
            ("file0.rs", "modified_again", false),
            ("new file.rs", "added", false),
            ("new file.rs", "added_again", false),
            ("file1.rs", "original1", true),
            ("new file.rs", "added_again", true),
        ] {
            let snapshot = session.workspace.as_ref().ok_or("no snapshot")?;
            assert!(!snapshot.dirty(&root, &[]));
            if delete {
                fs::remove_file(root.join(file))?;
            } else {
                fs::write(root.join(file), format!("pub fn {symbol}() {{}}"))?;
            }
            assert!(snapshot.dirty(&root, &[]), "{git} {file} {symbol}");
            assert_eq!(search(&mut session, symbol)?, !delete);
        }
        if git {
            let nested = root.join("nested");
            fs::create_dir(&nested)?;
            let source = nested.join("child.rs");
            let ignore = nested.join(".gitignore");
            fs::write(&source, "pub fn nested_first() {}")?;
            assert!(search(&mut session, "nested_first")?);
            fs::write(&source, "pub fn nested_second() {}")?;
            assert!(search(&mut session, "nested_second")?);
            for (rule, visible) in [("child.rs\n", false), ("# visible\n", true)] {
                fs::write(&ignore, rule)?;
                assert!(
                    session
                        .workspace
                        .as_ref()
                        .ok_or("snapshot")?
                        .dirty(&root, &[])
                );
                assert_eq!(search(&mut session, "nested_second")?, visible);
                assert!(session.workspace.as_ref().ok_or("snapshot")?.watch_count() <= 12);
            }
            fs::remove_dir_all(nested)?;
            assert!(!search(&mut session, "nested_second")?);
        }
        Ok(())
    }

    #[test]
    fn depth_overflow_is_dirty() -> Result<()> {
        let root = std::env::temp_dir().join(format!("rg-depth-{}", std::process::id()));
        let deep = root.join("d/".repeat(17));
        std::fs::create_dir_all(&deep)?;
        let dirty = WorkspaceStamp::capture(&root)?.dirty(&root, &[]);
        std::fs::remove_dir_all(root)?;
        assert!(dirty);
        Ok(())
    }
}
#[cfg(test)]
mod r19 {
    use super::*;
    #[test]
    fn aliases() -> Result<()> {
        for (tool, keys) in [
            ("cochange_peers", "path relPath rel_path files file paths"),
            (
                "select_tests",
                "files paths path relPath rel_path file changedFiles changed_files",
            ),
            ("blast_siblings", "target symbol symbols name targets"),
            (
                "context_pack",
                "symbol symbols file path relPath rel_path files",
            ),
            ("impact", "target name"),
            ("callers", "target name"),
            ("callees", "target name"),
        ] {
            for k in keys.split_whitespace() {
                validate(tool, json!({(k):"a"}))?;
            }
        }
        validate("skeleton", json!({"maxModules":1,"maxHubs":2}))?;
        validate(
            "blast_siblings",
            json!({"target":"f","maxSiblings":1,"maxTests":1}),
        )?;
        validate(
            "context_pack",
            json!({"includeDiff":true,"baseRef":"HEAD","budgetBytes":2048,"maxAnchors":2,"maxEvidence":1}),
        )?;
        validate("review_brief", json!({"maxDepth":1}))?;
        for start in [
            "lineStart",
            "startLine",
            "start",
            "line_start",
            "start_line",
            "line",
        ] {
            for end in ["lineEnd", "endLine", "end", "line_end", "end_line"] {
                let a = validate(
                    "read_evidence",
                    json!({"refs":{"path":"a",(start):1,(end):2,"file_sha":"sha","obligation_ids":["x"]},"prevStamps":{},"maxTotalBytes":100,"maxBytesPerSnippet":30}),
                )?;
                assert_eq!(a.refs[0].line_end, 2);
                assert_eq!(a.refs[0].file_sha, "sha");
            }
        }
        for tool in ["context_pack", "review_brief", "select_tests"] {
            let a = validate(
                tool,
                json!({"changes":["a:1-3",{"file":"a","start":1,"end":3},{"rel_path":"a","lineStart":1,"lineEnd":3,"old_line_start":1,"old_line_end":3}]}),
            )?;
            assert_eq!(a.changes[0], a.changes[1]);
            assert_eq!(a.changes[1], a.changes[2]);
            assert_eq!(a.changes[0].old_line_end, 3);
        }
        validate("impact", json!({"symbol":null,"name":"foo"}))?;
        for bad in [
            json!({"symbol":"a","target":"b"}),
            json!({"symbol":"a","unknown":null}),
            json!({"symbol":"a","depth":-1}),
        ] {
            let err = validate("impact", bad)
                .err()
                .ok_or("must reject")?
                .to_string();
            assert!(
                err.contains(r#"{"symbol":"#) && err.lines().count() == 1,
                "{err}"
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod p4_zero_reread_unit {
    use super::*;
    use std::fs;
    use t3_rustgraph::resident::CacheOutcome;

    struct TempDir(PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn verify_csr_bin_digest(path: &Path) -> Result<Vec<u8>> {
        let bytes = fs::read(path)?;
        assert!(bytes.starts_with(b"RGCSR\x02\0\0"));
        assert!(bytes.len() > 64);
        let (body, digest) = bytes.split_at(bytes.len() - 64);
        assert_eq!(t3_core::sha256_hex(body).as_bytes(), digest);
        Ok(bytes)
    }

    #[test]
    fn edit_then_search_hits_warm_without_rereading_csr_bin() -> Result<()> {
        let dir = TempDir(
            std::env::temp_dir().join(format!("rg-p4-session-handoff-{}", std::process::id())),
        );
        let _ = fs::remove_dir_all(&dir.0);
        let root = dir.0.join("repo");
        let data = dir.0.join("data");
        fs::create_dir_all(&root)?;
        for i in 0..6 {
            fs::write(
                root.join(format!("mod_{i}.rs")),
                format!("pub fn untouched_{i}() -> usize {{ {i} }}\n"),
            )?;
        }
        fs::write(
            root.join("active.rs"),
            "pub fn before_edit() -> usize { untouched_0() }\n",
        )?;

        let mut session = Session::new(root.clone(), data.clone(), false);
        let first_out = session.call(
            "search",
            validate("search", json!({"query": "before_edit", "format": "json"}))?,
        )?;
        let first_hits: Vec<graph::SymbolHit> = serde_json::from_str(&first_out)?;
        assert!(first_hits.iter().any(|h| h.name == "before_edit"));
        assert_eq!(session.pool.stats().misses, 0);
        assert_eq!(session.pool.stats().hits, 1);
        assert!(session.pool.stats().used_bytes > 0);

        let id = VerifiedProjectIdentity::bind(&root)?;
        let csr_path = graph::rustgraph_dir_for(&data, &id).join("graph.csr.bin");
        let v1_bytes = verify_csr_bin_digest(&csr_path)?;

        // Sparse edit (1 file modified, 6 unchanged): must atomically publish graph.csr.bin
        // AND hand off the in-memory GraphSnapshot directly into session.pool with 0 misses.
        fs::write(
            root.join("active.rs"),
            "pub fn after_edit_symbol() -> usize { untouched_1() }\n",
        )?;
        let second_out = session.call(
            "search",
            validate(
                "search",
                json!({"query": "after_edit_symbol", "format": "json"}),
            )?,
        )?;
        let second_hits: Vec<graph::SymbolHit> = serde_json::from_str(&second_out)?;
        assert!(second_hits.iter().any(|h| h.name == "after_edit_symbol"));
        assert_eq!(session.pool.stats().misses, 0);
        assert_eq!(session.pool.stats().hits, 2);

        let v2_bytes = verify_csr_bin_digest(&csr_path)?;
        assert_ne!(v1_bytes, v2_bytes);

        // Hard proof of zero disk reread: remove graph.csr.bin and verify pool is Warm.
        fs::remove_file(&csr_path)?;
        assert!(!csr_path.exists());
        let reader = session.reader.as_ref().ok_or("missing session reader")?;
        let (snap, outcome) = session.pool.load_or_refresh_detailed(reader)?;
        assert_eq!(outcome, CacheOutcome::Warm);
        let snap = snap.ok_or("expected warm snapshot")?;
        assert_eq!(
            snap.search("after_edit_symbol", None, None, 5),
            reader.search("after_edit_symbol", None, None, 5)?
        );
        assert!(!csr_path.exists());

        // Tiny pool budget preserves max_bytes and still publishes disk cache.
        session.pool = ResidentGraphPool::new(1024);
        fs::write(
            root.join("active.rs"),
            "pub fn tiny_budget_symbol() -> usize { untouched_2() }\n",
        )?;
        let third_out = session.call(
            "search",
            validate(
                "search",
                json!({"query": "tiny_budget_symbol", "format": "json"}),
            )?,
        )?;
        let third_hits: Vec<graph::SymbolHit> = serde_json::from_str(&third_out)?;
        assert!(third_hits.iter().any(|h| h.name == "tiny_budget_symbol"));
        assert_eq!(session.pool.stats().used_bytes, 0);
        assert_eq!(session.pool.stats().max_bytes, 1024);
        verify_csr_bin_digest(&csr_path)?;
        Ok(())
    }
}
