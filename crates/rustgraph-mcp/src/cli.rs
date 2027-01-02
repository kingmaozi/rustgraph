use crate::{Result, Session, serve, tools};
use serde_json::json;
use std::{env, path::PathBuf};
use t3_core::VerifiedProjectIdentity;
use t3_rustgraph::{RustGraph, context::ContextView, hook_recall_readonly};

const HELP: &str = "rustgraph [--readonly] [--root DIR] [--data-dir DIR] COMMAND
  mcp [--readonly]
  index | status [--format json|markdown] | hook [--prompt TEXT]
  skeleton [--max-modules N] [--max-hubs N] [--format markdown|json]
  search QUERY... [--context N] [--with-body] [--lang LANG] [--kind KIND] [--limit N] [--format markdown|json]
  callers SYMBOL | callees SYMBOL [--depth N] [--limit N] [--format markdown|json]
  impact SYMBOL [--depth N] [--format markdown|json]
  blast-siblings --target T... [--depth N] [--max-siblings N] [--max-tests N] [--format markdown|json]
  cochange-peers --path P... [--limit N] [--format markdown|json]
  context-pack [--profile worker|build|coding|review|explorer] [--snippets | --no-snippets] [--diff] [--base REF] [--changes-json JSON] [--query Q] [--symbol S]... [--file F]... [--budget N] [--format markdown|json]
  review-brief [--snippets | --no-snippets] [--base REF] [--changes-json JSON] [--budget N] [--format markdown|json]
  select-tests [--diff] [--base REF] [--changes-json JSON] [--file F]... [--max-tests N] [--format markdown|json]
  read-evidence <REF>... [--ref REF]... [--max-bytes N] [--max-per-snippet N] [--format markdown|json]
    REF: path:42 or path:L10-L40. Please batch multiple refs in one call.
    Up to four context bodies and a caller are on by default. Disable with --no-snippets or enable with --snippets (alias --with-evidence).
  --version, -V | --help, -h";

fn default_dir() -> PathBuf {
    let var = |name: &str| {
        env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    var("RUSTGRAPH_DATA_DIR")
        .or_else(|| var("XDG_CACHE_HOME").map(|p| p.join("rustgraph")))
        .or_else(|| var("HOME").map(|p| p.join(".cache/rustgraph")))
        .unwrap_or_else(|| env::temp_dir().join("rustgraph-cache"))
}
pub fn run() -> Result<()> {
    let mut args = env::args().skip(1);
    let mut root = PathBuf::from(".");
    let mut data = None;
    let mut readonly = false;
    let mut command = String::new();
    let mut params = json!({});
    let mut prompt = None;
    let mut targets = Vec::new();
    let mut paths = Vec::new();
    let mut files = Vec::new();
    let mut symbols = Vec::new();
    let mut refs = Vec::new();
    let mut search_words = Vec::new();
    let mut positional = None;
    while let Some(arg) = args.next() {
        let mut next = || {
            args.next()
                .ok_or_else(|| format!("missing value for {arg}"))
        };
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{HELP}");
                return Ok(());
            }
            "-V" | "--version" => {
                println!("rustgraph {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--root" => root = next()?.into(),
            "--data-dir" => data = Some(PathBuf::from(next()?)),
            "--with-body" => params["with_body"] = true.into(),
            "--readonly" => readonly = true,
            "--prompt" => prompt = Some(next()?),
            "--symbol" => symbols.push(next()?),
            "--target" => targets.push(next()?),
            "--path" => paths.push(next()?),
            "--ref" => refs.push(next()?),
            "--file" => files.push(next()?),
            "--no-snippets" => params["inline_snippets"] = false.into(),
            "--snippets" | "--with-evidence" => params["inline_snippets"] = true.into(),
            "--diff" => params["include_diff"] = true.into(),
            "--base" => params["base_ref"] = next()?.into(),
            "--changes-json" => params["changes"] = serde_json::from_str(&next()?)?,
            "--query" | "--lang" | "--kind" | "--format" | "--profile" => {
                params[&arg[2..]] = next()?.into();
            }
            "--depth" | "--limit" | "--budget" | "--max-tests" | "--max-modules" | "--max-hubs"
            | "--max-siblings" | "--max-bytes" | "--max-per-snippet" | "--context" => {
                let key = match arg.as_str() {
                    "--context" => "context_lines",
                    "--max-bytes" => "max_total_bytes",
                    "--max-per-snippet" => "max_bytes_per_snippet",
                    "--budget" => "budget_bytes",
                    "--max-modules" => "max_modules",
                    "--max-hubs" => "max_hubs",
                    "--max-siblings" => "max_siblings",
                    "--max-tests" => "max_tests",
                    _ => &arg[2..],
                };
                params[key] = next()?.parse::<u32>()?.into();
            }
            _ if arg.starts_with('-') => return Err(format!("unknown option {arg}").into()),
            _ if command.is_empty() => command = arg.replace('-', "_"),
            _ if command == "read_evidence" => refs.push(arg),
            _ if command == "search" => search_words.push(arg),
            _ if positional.is_none() => positional = Some(arg),
            _ => return Err("too many arguments".into()),
        }
    }
    if command.is_empty() {
        return Err(HELP.into());
    }
    if readonly && command == "index"
        || prompt.is_some() && command != "hook"
        || params.get("profile").is_some() && command != "context_pack"
    {
        return Err("invalid command options".into());
    }
    if !refs.is_empty() {
        params["refs"] = json!(refs);
    }
    if !search_words.is_empty() {
        params["queries"] = json!(search_words);
    }
    if command == "status" && params.get("format").is_none() {
        params["format"] = "json".into();
    }
    if !targets.is_empty() {
        params["targets"] = json!(targets);
    }
    if !paths.is_empty() {
        params["paths"] = json!(paths);
    }
    if !symbols.is_empty() {
        params["symbols"] = json!(symbols);
    }
    if !files.is_empty() {
        params[if command == "select_tests" {
            "changed_files"
        } else {
            "files"
        }] = json!(files);
    }
    if let Some(word) = positional {
        let key = match command.as_str() {
            "callers" | "callees" | "impact" => "symbol",
            _ => return Err("unexpected positional argument".into()),
        };
        params[key] = word.into();
    }
    let data = data.unwrap_or_else(default_dir);
    if matches!(command.as_str(), "index" | "hook" | "mcp") && params != json!({}) {
        return Err("unexpected command options".into());
    }
    match command.as_str() {
        "mcp" => return serve(Session::new(root, data, readonly)),
        "index" => {
            let (_, report) =
                RustGraph::open_or_sync(&data, &VerifiedProjectIdentity::bind(root)?)?;
            println!("{}", serde_json::to_string(&report)?);
        }
        "hook" => {
            let id = VerifiedProjectIdentity::bind(root)?;
            let payload = match crate::storage::readonly(&data, &id)?.0 {
                Some(graph) => {
                    let mut v = serde_json::to_value(hook_recall_readonly(
                        ContextView::Store(&graph),
                        prompt.as_deref(),
                        8,
                        6,
                        8,
                    )?)?;
                    v["available"] = true.into();
                    v
                }
                None => json!({"available":false,"stale":false,"hits":[],"skeleton":null}),
            };
            println!("{payload}");
        }
        name => {
            if name == "select_tests"
                && params.get("changed_files").is_none()
                && params.get("changes").is_none()
            {
                params["include_diff"] = true.into();
            }
            let args = tools::validate(name, params)?;
            let mut session = Session::new(root, data, readonly).with_cli_stdout_compat(true);
            println!("{}", session.call(name, args)?);
            if let Some(note) = session.take_stderr_note() {
                eprintln!("{note}");
            }
        }
    }
    Ok(())
}
