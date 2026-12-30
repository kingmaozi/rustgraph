use crate::storage::{self, Database, WorkspaceStamp};
use crate::{Result, diff};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::PathBuf};
use t3_core::VerifiedProjectIdentity;
use t3_rustgraph::{
    self as graph, RustGraph,
    context::{self, ChangedRange, ContextView},
    resident::ResidentGraphPool,
};

// Each entry declares required arguments first, then optional ones.
const TOOLS: [(&str, &str, &[&str], &[&str]); 12] = [
    ("status", "Show index statistics", &[], &["sync"]),
    (
        "skeleton",
        "Summarize modules and hubs",
        &[],
        &["max_modules", "max_hubs"],
    ),
    (
        "search",
        "Find symbols by name",
        &["query"],
        &["lang", "kind", "limit"],
    ),
    (
        "callers",
        "Trace incoming calls",
        &["symbol"],
        &["depth", "limit"],
    ),
    (
        "callees",
        "Trace outgoing calls",
        &["symbol"],
        &["depth", "limit"],
    ),
    (
        "impact",
        "Estimate affected symbols and files",
        &["symbol"],
        &["depth"],
    ),
    (
        "blast_siblings",
        "Explore impact, siblings and tests",
        &["targets"],
        &["depth", "max_siblings", "max_tests"],
    ),
    (
        "context_pack",
        "Build a bounded evidence pack",
        &[],
        &[
            "query",
            "symbols",
            "files",
            "lang",
            "budget_bytes",
            "max_anchors",
            "max_evidence",
            "max_tests",
            "format",
        ],
    ),
    (
        "read_evidence",
        "Read snippets from context pack evidence references",
        &["refs"],
        &["prev_stamps", "max_total_bytes", "max_bytes_per_snippet"],
    ),
    (
        "review_brief",
        "Review supplied ranges or the working tree diff",
        &[],
        &[
            "changes",
            "base_ref",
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
        &["limit"],
    ),
    (
        "select_tests",
        "Plan tests for changed files",
        &["changed_files"],
        &["max_tests"],
    ),
];
fn schema(key: &str) -> Value {
    match key {
        "sync" => json!({"type":"boolean"}),
        "format" => json!({"type":"string","enum":["markdown","json"]}),
        "query" | "lang" | "symbol" | "kind" | "base_ref" => json!({"type":"string","minLength":1}),
        "targets" | "files" | "symbols" | "paths" | "changed_files" => {
            json!({"type":"array","items":{"type":"string","minLength":1}})
        }
        "refs" => json!({
            "type":"array","items":{
                "type":"object",
                "required":["id","relPath","fileSha","lineStart","lineEnd","reason","obligationIds","stamp"],
                "properties":{
                    "id":{"type":"string"},"relPath":{"type":"string"},"fileSha":{"type":"string"},
                    "lineStart":{"type":"integer"},"lineEnd":{"type":"integer"},
                    "reason":{"type":"string"},"obligationIds":{"type":"array","items":{"type":"string"}},
                    "stamp":{"type":"string"}
                }
            }
        }),
        "changes" => json!({
            "type":"array","items":{
                "type":"object",
                "required":["relPath","oldLineStart","oldLineEnd","newLineStart","newLineEnd","kind"],
                "properties":{
                    "relPath":{"type":"string"},
                    "oldLineStart":{"type":"integer"},"oldLineEnd":{"type":"integer"},
                    "newLineStart":{"type":"integer"},"newLineEnd":{"type":"integer"},
                    "kind":{"oneOf":[
                        {"enum":["added","deleted","modified"]},
                        {"type":"object","required":["renamed"],"properties":{
                            "renamed":{"type":"object","required":["from"],"properties":{"from":{"type":"string"}}}
                        }}
                    ]}
                }
            }
        }),
        "prev_stamps" => json!({"type":"object","additionalProperties":{"type":"string"}}),
        _ => json!({"type":"integer","minimum":0,"maximum":u32::MAX}),
    }
}
pub fn list() -> Value {
    let tools = TOOLS.iter().map(|(name,desc,required,optional)|{
        let mut props=json!({});
        for key in required.iter().chain(*optional){
            props[*key]=schema(key);
        }
        json!({
            "name":format!("rustgraph_{name}"),
            "description":desc,
            "inputSchema":{
                "type":"object","properties":props,"required":required,"additionalProperties":false
            }
        })
    }).collect::<Vec<_>>();
    json!({"tools":tools})
}
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Args {
    sync: bool,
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
pub fn validate(name: &str, mut value: Value) -> Result<Args> {
    let (_, _, required, optional) = TOOLS.iter().find(|t| t.0 == name).ok_or("unknown tool")?;
    let fields = value.as_object_mut().ok_or("arguments must be an object")?;
    fields.retain(|k, v| !v.is_null() || !optional.contains(&k.as_str()));
    for key in *required {
        if !fields.contains_key(*key) {
            return Err(format!("missing {key}").into());
        }
    }
    for (k, v) in fields {
        if !(required.contains(&k.as_str()) || optional.contains(&k.as_str()))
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
    let a: Args = serde_json::from_value(value)?;
    if !matches!(a.format.as_str(), "" | "json" | "markdown")
        || a.base_ref
            .as_deref()
            .is_some_and(|s| !diff::validate_base(s))
    {
        return Err("invalid format or base_ref".into());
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
}
fn encode(v: impl Serialize) -> Result<String> {
    Ok(serde_json::to_string(&v)?)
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
            pool: ResidentGraphPool::default(),
        }
    }
    pub fn call(&mut self, name: &str, mut a: Args) -> Result<String> {
        if self.identity.is_none() {
            self.identity = Some(VerifiedProjectIdentity::bind(&self.root)?);
        }
        let id = self.identity.as_ref().ok_or("missing identity")?;
        id.verify_unchanged()?;
        if self.readonly && a.sync {
            return Err("sync disabled in readonly mode".into());
        }
        let root = id.canonical_root();
        if name == "review_brief" && a.changes.is_empty() {
            a.changes = diff::changes(root, a.base_ref.as_deref())?;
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
            let (_, report) = RustGraph::open_or_sync(&self.data, id)?;
            self.workspace = if report.skipped_lock_busy {
                None
            } else {
                Some(WorkspaceStamp::capture(root)?)
            };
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
        match name {
            "status" => encode(match view {
                ContextView::Resident(g) => g.status(),
                ContextView::Store(g) => g.status()?,
            }),
            "skeleton" => {
                let modules = size(a.max_modules, 12);
                let hubs = size(a.max_hubs, 10);
                encode(match view {
                    ContextView::Resident(g) => g.project_skeleton(modules, hubs),
                    ContextView::Store(g) => g.project_skeleton(modules, hubs)?,
                })
            }
            "search" => {
                let lang = a.lang.as_deref();
                let kind = a.kind.as_deref();
                encode(match view {
                    ContextView::Resident(g) => g.search(&a.query, lang, kind, limit),
                    ContextView::Store(g) => g.search(&a.query, lang, kind, limit)?,
                })
            }
            "callers" => encode(match view {
                ContextView::Resident(g) => g.callers(&a.symbol, depth as usize, limit),
                ContextView::Store(g) => g.callers(&a.symbol, depth, limit)?,
            }),
            "callees" => encode(match view {
                ContextView::Resident(g) => g.callees(&a.symbol, depth as usize, limit),
                ContextView::Store(g) => g.callees(&a.symbol, depth, limit)?,
            }),
            "impact" => encode(match view {
                ContextView::Resident(g) => g.impact(&a.symbol, depth as usize),
                ContextView::Store(g) => g.impact(&a.symbol, depth)?,
            }),
            "blast_siblings" => encode(context::blast_radius_and_siblings(
                view,
                &context::BlastRequest {
                    targets: a.targets,
                    depth: depth as usize,
                    max_siblings: size(a.max_siblings, 5),
                    max_tests: tests,
                },
            )?),
            "context_pack" => pack(view, a),
            "read_evidence" => encode(graph::read_evidence_fair(
                id.canonical_root(),
                &a.refs,
                &a.prev_stamps,
                size(a.max_total_bytes, 32768),
                size(a.max_bytes_per_snippet, 4096),
            )?),
            "review_brief" => review(view, a),
            "cochange_peers" => encode(graph::cochange_peers(view, &a.paths, limit)?),
            "select_tests" => encode(graph::select_minimal_tests(
                view,
                &[],
                &a.changed_files,
                None,
                tests,
            )?),
            _ => Err("unknown tool".into()),
        }
    }
}
fn pack(view: ContextView<'_>, a: Args) -> Result<String> {
    let d = graph::ContextRequestV3::default();
    let req = graph::ContextRequestV3 {
        query: (!a.query.is_empty()).then_some(a.query),
        symbols: a.symbols,
        files: a.files,
        lang: a.lang,
        budget_bytes: size(a.budget_bytes, d.budget_bytes),
        max_anchors: size(a.max_anchors, d.max_anchors),
        max_evidence: size(a.max_evidence, d.max_evidence),
        max_tests: size(a.max_tests, d.max_tests),
        ..d
    };
    let pack = graph::context_pack_v3(view, &req)?;
    if a.format == "json" {
        encode(pack)
    } else {
        Ok(graph::format_context_pack_v3(&pack, req.budget_bytes))
    }
}
fn review(view: ContextView<'_>, a: Args) -> Result<String> {
    let changes = a.changes;
    let d = graph::ReviewBriefRequest::default();
    let req = graph::ReviewBriefRequest {
        changes,
        budget_bytes: size(a.budget_bytes, d.budget_bytes),
        max_depth: a.max_depth.unwrap_or(d.max_depth),
        max_tests: size(a.max_tests, d.max_tests),
        ..d
    };
    let brief = graph::review_brief(view, None, &req)?;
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
            ("status", json!({}), "symbolCount"),
            ("skeleton", json!({}), "totalSymbols"),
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
}
