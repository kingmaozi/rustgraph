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
    context::{self, ChangedRange, ContextView},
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
        "Search symbols or literals with one-line Markdown previews. Use withBody for at most two bodies (6 KiB total)",
        &["query"],
        &["lang", "kind", "limit", "with_body", "format"],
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
        "query" | "lang" | "symbol" | "kind" | "base_ref" => json!({"type":"string","minLength":1}),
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
    let tools = TOOLS.iter().map(|(name,desc,required,optional)|{
        let mut props=json!({"projectRoot":{"type":"string","description":"Must resolve to the bound project root"}});
        props["project_root"]=props["projectRoot"].clone();
        for &key in required.iter().chain(*optional){
            props[key]=schema(key);
            for &alias in aliases(key){props[alias]=props[key].clone();}
        }
        let mut input=json!({"type":"object","properties":props,"additionalProperties":false});
        // Current tools require at most one parameter, with interchangeable spellings.
        if let [key]=*required && !aliases(key).is_empty(){
            input["anyOf"]=Value::Array(std::iter::once(key).chain(aliases(key)).map(|k|json!({"required":[k]})).collect());
        }else{input["required"]=json!(required);}
        json!({
            "name":format!("rustgraph_{name}"),
            "description":format!("{desc}. Output: markdown (default) or json."),
            "inputSchema":input
        })
    }).collect::<Vec<_>>();
    json!({"tools":tools})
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
    query: String,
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
            || v.as_array().is_some_and(|arr| {
                arr.iter()
                    .any(|s| s.as_str().is_some_and(|s| s.trim().is_empty()))
            })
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
        }
    }
    #[cfg(test)]
    pub(crate) fn with_stamp_limit(mut self, limit: usize) -> Self {
        self.stamp_limit = limit;
        self
    }
    pub fn call(&mut self, name: &str, mut a: Args) -> Result<String> {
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
            self.pool = ResidentGraphPool::default();
        }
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
            self.workspace = WorkspaceStamp::capture_around(root, self.stamp_limit, || {
                let (_, report) = RustGraph::open_or_sync(&self.data, id)?;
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
                let lang = a.lang.as_deref();
                let kind = a.kind.as_deref();
                let hits = context::search_matches(view, &a.query, lang, kind, limit)?;
                if !a.with_body {
                    return render(markdown, format::search, &hits);
                }
                let snippets = context::match_bodies(view, &hits, &a.query)?;
                if !markdown {
                    return encode(json!({"hits":hits,"inlineSnippets":snippets}));
                }
                let mut text = graph::format::format_body_index_markdown(
                    &hits,
                    graph::format::DEFAULT_TOOL_MARKDOWN_BUDGET_BYTES,
                );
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
                Ok(text)
            }
            "callers" => render(
                markdown,
                format::callers,
                &match view {
                    ContextView::Resident(g) => g.callers(&a.symbol, depth as usize, limit),
                    ContextView::Store(g) => g.callers(&a.symbol, depth, limit)?,
                },
            ),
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
    let pack = context::tool_context_pack(view, &req)?;
    if a.format == "json" {
        encode(pack)
    } else {
        Ok(graph::format_context_pack_v3(&pack, req.budget_bytes))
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
