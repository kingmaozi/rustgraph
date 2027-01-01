use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdout, Command, Stdio},
    time::SystemTime,
};
use t3_core::{VerifiedProjectIdentity, sha256_hex};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
struct Fixture {
    dir: PathBuf,
    root: PathBuf,
    data: PathBuf,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}
impl Fixture {
    fn new(label: &str) -> Result<Self> {
        let dir = std::env::temp_dir().join(format!("rg-stdio-{label}-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let f = Self {
            root: dir.join("root"),
            data: dir.join("data"),
            dir,
        };
        fs::create_dir(&f.root)?;
        let git = |args: &[&str]| -> Result {
            let mut cmd = Command::new("git");
            for (k, _) in std::env::vars_os() {
                if k.as_encoded_bytes().starts_with(b"GIT_") {
                    cmd.env_remove(k);
                }
            }
            assert!(cmd.current_dir(&f.root).args(args).status()?.success());
            Ok(())
        };
        git(&["init", "-q"])?;
        fs::write(f.root.join("lib.rs"), "pub fn leaf() {}\n")?;
        git(&["add", "lib.rs"])?;
        fs::write(
            f.root.join("lib.rs"),
            "pub fn leaf() {}\npub fn caller() { leaf(); }\n",
        )?;
        Ok(f)
    }
    fn cmd(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustgraph"));
        cmd.arg("--root")
            .arg(&self.root)
            .args(args)
            .arg("--data-dir")
            .arg(&self.data);
        cmd
    }
    fn cli(&self, args: &[&str]) -> Result<String> {
        let out = self.cmd(args).output()?;
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(!out.stdout.is_empty());
        Ok(String::from_utf8(out.stdout)?)
    }
    fn state(&self) -> Result<(SystemTime, u64, String)> {
        let dir = t3_rustgraph::rustgraph_dir_for(
            &self.data,
            &VerifiedProjectIdentity::bind(&self.root)?,
        );
        let db = dir.join("graph.sqlite");
        for ext in ["wal", "shm", "journal"] {
            assert!(!dir.join(format!("graph.sqlite-{ext}")).exists());
        }
        let meta = fs::metadata(&db)?;
        Ok((meta.modified()?, meta.len(), sha256_hex(&fs::read(db)?)))
    }
}
struct Client(Child, BufReader<ChildStdout>);
impl Client {
    fn new(f: &Fixture, readonly: bool) -> Result<Self> {
        let mut c = f
            .cmd(if readonly {
                &["mcp", "--readonly"]
            } else {
                &["mcp"]
            })
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let stdout = c.stdout.take().ok_or("stdout")?;
        Ok(Self(c, BufReader::new(stdout)))
    }
    fn send(&mut self, line: &str) -> Result {
        writeln!(self.0.stdin.as_mut().ok_or("stdin")?, "{line}")?;
        Ok(())
    }
    fn read(&mut self) -> Result<Value> {
        let mut s = String::new();
        self.1.read_line(&mut s)?;
        Ok(serde_json::from_str(&s)?)
    }
    fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        self.send(&json!({"jsonrpc":"2.0","method":method,"params":params,"id":7}).to_string())?;
        let v = self.read()?;
        assert_eq!(v["id"], 7);
        Ok(v)
    }
    fn tool(&mut self, name: &str, args: Value) -> Result<Value> {
        self.request(
            "tools/call",
            json!({"name":format!("rustgraph_{name}"),"arguments":args}),
        )
    }
    fn call(&mut self, name: &str, args: Value) -> Result<String> {
        let v = self.tool(name, args)?;
        assert_eq!(v["result"]["isError"], false, "{name}: {v}");
        let text = v["result"]["content"][0]["text"]
            .as_str()
            .ok_or("no text")?;
        assert!(!text.is_empty());
        Ok(text.into())
    }
    fn finish(mut self) -> Result {
        drop(self.0.stdin.take());
        assert!(self.0.wait()?.success());
        Ok(())
    }
}
#[test]
fn session() -> Result {
    let f = Fixture::new("all")?;
    let mut c = Client::new(&f, false)?;
    c.send("")?;
    c.send("  \t\r")?;
    assert_eq!(
        c.request("initialize", json!({}))?["result"]["serverInfo"]["name"],
        "rustgraph"
    );
    c.send(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)?;
    assert_eq!(c.request("ping", json!({}))?["result"], json!({}));
    let list = c.request("tools/list", json!({}))?;
    let names = list["result"]["tools"]
        .as_array()
        .ok_or("tools")?
        .iter()
        .map(|v| v["name"].as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        [
            "status",
            "skeleton",
            "search",
            "callers",
            "callees",
            "impact",
            "blast_siblings",
            "context_pack",
            "read_evidence",
            "review_brief",
            "cochange_peers",
            "select_tests"
        ]
        .map(|n| format!("rustgraph_{n}"))
        .iter()
        .map(|n| Some(n.as_str()))
        .collect::<Vec<_>>()
    );
    for (msg, code) in [("{", -32700), ("{}", -32600)] {
        c.send(msg)?;
        assert_eq!(c.read()?["error"]["code"], code);
    }
    assert_eq!(c.request("unknown", json!({}))?["error"]["code"], -32601);
    assert_eq!(c.tool("search", json!({}))?["error"]["code"], -32602);
    assert!(!f.data.exists());
    for (name, a) in [
        ("status", json!({})),
        ("skeleton", json!({})),
        ("search", json!({"query":"leaf"})),
        ("callers", json!({"symbol":"leaf"})),
        ("callees", json!({"symbol":"caller"})),
        ("impact", json!({"symbol":"leaf"})),
        ("blast_siblings", json!({"targets":["leaf"]})),
        ("context_pack", json!({"symbols":["leaf"]})),
        ("review_brief", json!({})),
        ("cochange_peers", json!({"paths":["lib.rs"]})),
        ("select_tests", json!({"changed_files":["lib.rs"]})),
    ] {
        let s = c.call(name, a)?;
        if matches!(name, "callers" | "callees" | "search") {
            assert!(s.contains("leaf"), "{name}: {s}");
        }
        if matches!(name, "review_brief" | "context_pack") {
            assert!(s.contains("lib.rs"), "{s}");
        }
    }
    let pack: Value = serde_json::from_str(
        &c.call("context_pack", json!({"symbols":["leaf"],"format":"json"}))?,
    )?;
    assert!(
        pack["evidenceRefs"]
            .as_array()
            .is_some_and(|a| !a.is_empty()),
        "{pack}"
    );
    assert!(
        c.call("read_evidence", json!({"refs":pack["evidenceRefs"]}))?
            .contains("pub fn leaf")
    );
    fs::write(f.root.join("lib.rs"), "pub fn fresh_symbol() {}\n")?;
    f.cli(&["index"])?;
    assert!(
        c.call("search", json!({"query":"fresh_symbol"}))?
            .contains("fresh_symbol")
    );
    c.finish()
}
#[test]
fn cli_and_readonly() -> Result {
    let f = Fixture::new("cli")?;
    let hook = ["hook", "--prompt", "leaf"];
    assert_eq!(
        serde_json::from_str::<Value>(&f.cli(&hook)?)?,
        json!({"available":false,"stale":false,"hits":[],"skeleton":null})
    );
    let mut c = Client::new(&f, true)?;
    assert_eq!(c.tool("status", json!({}))?["result"]["isError"], true);
    c.finish()?;
    assert!(!Path::new(&f.data).exists());
    f.cli(&["index"])?;
    let before = f.state()?;
    assert_eq!(
        serde_json::from_str::<Value>(&f.cli(&hook)?)?["available"],
        true
    );
    let mut c = Client::new(&f, true)?;
    assert!(c.call("search", json!({"query":"leaf"}))?.contains("leaf"));
    assert_eq!(
        c.tool("status", json!({"sync":true}))?["result"]["isError"],
        true
    );
    c.finish()?;
    assert_eq!(before, f.state()?);
    for args in [
        &["status"][..],
        &["search", "leaf"],
        &["callers", "leaf"],
        &["callees", "caller"],
        &["impact", "leaf"],
        &["context-pack", "--symbol", "leaf"],
        &["review-brief", "--format", "json"],
        &["select-tests"],
        &["--version"],
        &["--help"],
    ] {
        f.cli(args)?;
    }
    Ok(())
}

#[test]
fn readonly_timings() -> Result {
    use std::time::Instant;
    use t3_rustgraph::{RustGraph, context::ContextView, hook_recall_readonly};
    let f = Fixture::new("timing")?;
    f.cli(&["index"])?;
    let prior = f.state()?;
    let mut times = Vec::new();
    let mut bindings = Vec::new();
    for _ in 0..100 {
        let start = Instant::now();
        let id = VerifiedProjectIdentity::bind(&f.root)?;
        bindings.push(start.elapsed());
        let graph = RustGraph::open_readonly_offline(&f.data, &id)?.ok_or("missing graph")?;
        let result = hook_recall_readonly(ContextView::Store(&graph), Some("leaf"), 8, 6, 8)?;
        assert!(result.skeleton.total_symbols >= 2);
        drop(graph);
        times.push(start.elapsed());
    }
    assert_eq!(prior, f.state()?);
    times.sort();
    bindings.sort();
    eprintln!(
        "bind p50/p95 {:?}/{:?}, hook p50/p95 {:?}/{:?}",
        bindings[49], bindings[94], times[49], times[94]
    );
    Ok(())
}

#[test]
fn live_edits() -> Result {
    let f = Fixture::new("edit")?;
    let mut c = Client::new(&f, false)?;
    c.call("status", json!({}))?;
    fs::write(f.root.join("lib.rs"), "pub fn updated_leaf() {}\n")?;
    fs::write(f.root.join("more.rs"), "pub fn added_symbol() {}\n")?;
    assert!(c.call("review_brief", json!({}))?.contains("updated_leaf"));
    let pack: Value = serde_json::from_str(&c.call(
        "context_pack",
        json!({"format":"json","symbols":["updated_leaf"]}),
    )?)?;
    let snippets = c.call("read_evidence", json!({"refs":pack["evidenceRefs"]}))?;
    assert!(snippets.contains("[ok]") && snippets.contains("pub fn updated_leaf"));
    assert!(
        c.call("search", json!({"query":"added_symbol"}))?
            .contains("added_symbol")
    );
    fs::write(f.root.join("more.rs"), "pub fn later_edit() {}\n")?;
    assert!(
        c.call("search", json!({"query":"later_edit"}))?
            .contains("later_edit")
    );
    c.finish()
}
#[test]
fn switch_reader() -> Result {
    let f = Fixture::new("switch")?;
    f.cli(&["index"])?;
    fs::rename(f.data.join("rustgraph"), f.data.join("codegraph"))?;
    let mut c = Client::new(&f, true)?;
    assert!(c.call("search", json!({"query":"leaf"}))?.contains("leaf"));
    for name in ["new_symbol", "replaced_symbol"] {
        fs::write(f.root.join("lib.rs"), format!("pub fn {name}() {{}}\n"))?;
        if name == "replaced_symbol" {
            fs::rename(f.data.join("rustgraph"), f.data.join("old"))?;
        }
        f.cli(&["index"])?;
        assert!(c.call("search", json!({"query":name}))?.contains(name));
    }
    c.finish()
}
#[test]
fn wal_rejected() -> Result {
    let f = Fixture::new("wal")?;
    f.cli(&["index"])?;
    let db = t3_rustgraph::rustgraph_dir_for(&f.data, &VerifiedProjectIdentity::bind(&f.root)?)
        .join("graph.sqlite");
    let output = Command::new("sqlite3")
        .arg(&db)
        .arg("PRAGMA journal_mode=WAL;")
        .output()?;
    assert_eq!(String::from_utf8(output.stdout)?.trim(), "wal");
    let before = f.state()?;
    let hook = f.cmd(&["hook"]).output()?;
    let mut c = Client::new(&f, true)?;
    let status = c.tool("status", json!({}))?;
    c.finish()?;
    assert_eq!(before, f.state()?);
    assert!(!hook.status.success() && String::from_utf8_lossy(&hook.stderr).contains("WAL"));
    assert_eq!(status["result"]["isError"], true);
    assert!(status.to_string().contains("WAL"));
    Ok(())
}
#[test]
fn staged_only() -> Result {
    let f = Fixture::new("staged")?;
    fs::write(f.root.join("lib.rs"), "pub fn leaf() {}\n")?;
    assert!(f.cli(&["review-brief"])?.contains("lib.rs"));
    let plan: Value = serde_json::from_str(&f.cli(&["select-tests", "--format", "json"])?)?;
    assert_eq!(plan["modules"], json!(["root"]));
    let mut c = Client::new(&f, false)?;
    assert!(c.call("review_brief", json!({}))?.contains("lib.rs"));
    c.finish()
}
#[test]
fn pure_deletion_hunk_does_not_wildcard_file_or_swallow_obligations() -> Result {
    let f = Fixture::new("pure-del")?;
    let git = |args: &[&str]| -> Result {
        let mut cmd = Command::new("git");
        for (k, _) in std::env::vars_os() {
            if k.as_encoded_bytes().starts_with(b"GIT_") {
                cmd.env_remove(k);
            }
        }
        assert!(cmd.current_dir(&f.root).args(args).status()?.success());
        Ok(())
    };
    fs::write(f.root.join("api.rs"), "pub fn target() {}\n")?;
    fs::write(
        f.root.join("caller.rs"),
        "// line 1\n// line 2\npub fn untouched() {}\npub fn call_target() { target(); }\n",
    )?;
    git(&["add", "."])?;
    git(&[
        "-c",
        "user.email=test@example.invalid",
        "-c",
        "user.name=Test",
        "commit",
        "-q",
        "-m",
        "base",
    ])?;
    // Modify api.rs and make ONLY a pure line deletion hunk in caller.rs (touching no symbols).
    fs::write(
        f.root.join("api.rs"),
        "pub fn target(v: u32) -> u32 { v }\n",
    )?;
    fs::write(
        f.root.join("caller.rs"),
        "pub fn untouched() {}\npub fn call_target() { target(); }\n",
    )?;
    let brief: Value = serde_json::from_str(&f.cli(&["review-brief", "--format", "json"])?)?;
    let changed = brief["changedSymbols"].as_array().ok_or("changedSymbols")?;
    assert!(
        changed.iter().any(|s| s["relPath"] == "api.rs"),
        "expected api.rs in changedSymbols: {brief}"
    );
    assert!(
        !changed.iter().any(|s| s["relPath"] == "caller.rs"),
        "pure deletion hunk must not wildcard caller.rs symbols: {brief}"
    );
    let obligations = brief["unresolvedObligations"]
        .as_array()
        .ok_or("unresolvedObligations")?;
    assert!(
        obligations.iter().any(|o| o["targetPath"] == "caller.rs"),
        "pure deletion hunk must not swallow caller.rs obligation: {brief}"
    );
    Ok(())
}

#[test]
fn compact_formats_and_cli() -> Result {
    let f = Fixture::new("formats")?;
    let mut client = Client::new(&f, false)?;
    let list = client.request("tools/list", json!({}))?;
    for (name, mut args, marker, cli) in [
        (
            "skeleton",
            json!({}),
            "# Skeleton ·",
            &["skeleton", "--max-modules", "2", "--max-hubs", "1"][..],
        ),
        (
            "search",
            json!({"query":"leaf"}),
            "- lib.rs:1-1",
            &["search", "leaf"],
        ),
        (
            "callers",
            json!({"symbol":"leaf"}),
            "caller -> leaf",
            &["callers", "leaf"],
        ),
        (
            "callees",
            json!({"symbol":"caller"}),
            "caller -> leaf",
            &["callees", "caller"],
        ),
        (
            "impact",
            json!({"symbol":"leaf"}),
            "# Impact · leaf",
            &["impact", "leaf"],
        ),
        (
            "blast_siblings",
            json!({"targets":["leaf","caller"]}),
            "targets: leaf, caller",
            &[
                "blast-siblings",
                "--target",
                "leaf",
                "--target",
                "caller",
                "--max-siblings",
                "2",
            ],
        ),
        (
            "cochange_peers",
            json!({"paths":["lib.rs","a.rs"]}),
            "No co-change peers found.",
            &["cochange-peers", "--path", "lib.rs", "--path", "a.rs"],
        ),
        (
            "select_tests",
            json!({"changed_files":["lib.rs"]}),
            "# Test Plan · mode:",
            &["select-tests", "--file", "lib.rs"],
        ),
    ] {
        let tool = list["result"]["tools"]
            .as_array()
            .ok_or("tools")?
            .iter()
            .find(|v| v["name"] == format!("rustgraph_{name}"))
            .ok_or("missing tool")?;
        assert_eq!(
            tool["inputSchema"]["properties"]["format"]["enum"],
            json!(["markdown", "json"])
        );
        let default = client.call(name, args.clone())?;
        assert!(default.contains(marker));
        args["format"] = json!("json");
        let _: Value = serde_json::from_str(&client.call(name, args.clone())?)?;
        args["format"] = json!("markdown");
        let md = client.call(name, args.clone())?;
        assert_eq!(default, md);
        assert!(f.cli(cli)?.contains(marker));
        assert!(md.contains(marker), "{name}: {md}");
        args["format"] = json!("html");
        assert_eq!(client.tool(name, args)?["error"]["code"], -32602);
        let output = f.cli(&[cli, &["--format", "markdown"]].concat())?;
        assert!(output.contains(marker), "{name}: {output}");
    }
    client.finish()
}

#[test]
fn review_from_git_objects() -> Result {
    let f = Fixture::new("base-files")?;
    fs::write(f.root.join("caller.rs"), "fn caller(){leaf();}")?;
    let mut cmd = Command::new("git");
    for (k, _) in std::env::vars_os() {
        if k.as_encoded_bytes().starts_with(b"GIT_") {
            cmd.env_remove(k);
        }
    }
    let tree = cmd.current_dir(&f.root).arg("write-tree").output()?;
    assert!(tree.status.success());
    let base = String::from_utf8(tree.stdout)?;
    for (src, kind) in [
        ("pub fn leaf(x:i32) {}\n", "signature_changed"),
        ("", "deleted"),
        ("// note\npub fn leaf() {}\n", ""),
    ] {
        fs::write(f.root.join("lib.rs"), src)?;
        let mut c = Client::new(&f, false)?;
        let v: Value = serde_json::from_str(&c.call(
            "review_brief",
            json!({"format":"json","base_ref":base.trim()}),
        )?)?;
        c.finish()?;
        let cli: Value = serde_json::from_str(&f.cli(&[
            "review-brief",
            "--base",
            base.trim(),
            "--format",
            "json",
        ])?)?;
        assert_eq!(cli, v);
        assert_eq!(v["baselineDegraded"], false, "{v}");
        if kind.is_empty() {
            assert_eq!(v["changedSymbols"], json!([]));
        } else {
            assert_eq!(v["changedSymbols"][0]["changeType"], kind);
            assert_eq!(v["riskLevel"], "high");
            assert_eq!(v["unresolvedObligations"][0]["priority"], "critical");
            assert_eq!(v["unmodifiedCallers"][0]["relPath"], "caller.rs");
        }
    }
    Ok(())
}

#[test]
fn git_removed_and_moved_imports() -> Result {
    for rename in [false, true] {
        let f = Fixture::new(if rename { "mv-import" } else { "rm-import" })?;
        let git = |args: &[&str]| -> Result<String> {
            let mut cmd = Command::new("git");
            for (k, _) in std::env::vars_os() {
                if k.as_encoded_bytes().starts_with(b"GIT_") {
                    cmd.env_remove(k);
                }
            }
            let out = cmd.current_dir(&f.root).args(args).output()?;
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            Ok(String::from_utf8(out.stdout)?)
        };
        fs::write(f.root.join("api.rs"), "pub fn legacy_api(){}\n")?;
        fs::write(
            f.root.join("direct.rs"),
            "use crate::api::legacy_api; fn direct(){legacy_api();}",
        )?;
        fs::write(
            f.root.join("qualified.rs"),
            "use crate::api; fn qualified(){api::legacy_api();}",
        )?;
        git(&["add", "."])?;
        let tree = git(&["write-tree"])?;
        if rename {
            git(&["mv", "api.rs", "api_v2.rs"])?;
        } else {
            git(&["rm", "-f", "api.rs"])?;
        }
        let v: Value = serde_json::from_str(&f.cli(&[
            "review-brief",
            "--format",
            "json",
            "--base",
            tree.trim(),
        ])?)?;
        assert_eq!(
            v["changedSymbols"][0]["changeType"],
            if rename { "renamed" } else { "deleted" },
            "{v}"
        );
        assert_eq!(
            v["unmodifiedCallers"].as_array().ok_or("callers")?.len(),
            2,
            "{v}"
        );
    }
    Ok(())
}

#[test]
fn compact_evidence() -> Result {
    let f = Fixture::new("compact")?;
    let src = "pub fn sample() { /* ``` */ }";
    fs::write(f.root.join("sample.rs"), src)?;
    let mut c = Client::new(&f, false)?;
    let list = c.request("tools/list", json!({}))?;
    let tool = list["result"]["tools"]
        .as_array()
        .ok_or("tools")?
        .iter()
        .find(|v| v["name"] == "rustgraph_read_evidence")
        .ok_or("evidence")?;
    assert_eq!(
        tool["inputSchema"]["properties"]["format"]["enum"],
        json!(["markdown", "json"])
    );
    let sha = sha256_hex(src.as_bytes());
    let stamp = format!("{sha}:1-1");
    let reference = |id: &str, path: &str, hash: &str| json!({"id":id,"relPath":path,"fileSha":hash,"lineStart":1,"lineEnd":1,"reason":"anchor","obligationIds":[],"stamp":stamp});
    let mut args = json!({"refs":[reference("a","sample.rs",&sha),reference("b","sample.rs",&sha),reference("c","sample.rs","old"),reference("d","absent.rs",&sha),reference("e","sample.rs",&sha)],"prev_stamps":{"b":stamp},"max_total_bytes":src.len()});
    let default = c.call("read_evidence", args.clone())?;
    args["format"] = json!("json");
    let raw = c.call("read_evidence", args.clone())?;
    let _: Value = serde_json::from_str(&raw)?;
    args["format"] = json!("markdown");
    let md = c.call("read_evidence", args.clone())?;
    assert_eq!(md, default);
    assert_eq!(
        md,
        format!(
            "### sample.rs:L1-L1 [ok]\n````\n1| {src}\n````\n### sample.rs:L1-L1 [unchanged]\n### sample.rs:L1-L1 [stale]\n### absent.rs:L1-L1 [missing]\n### sample.rs:L1-L1 [truncated]\n[truncated]"
        )
    );
    println!("evidence JSON {}B Markdown {}B", raw.len(), md.len());
    assert!(md.len() * 3 < raw.len());
    assert_eq!(
        c.call("read_evidence", json!({"refs":[],"format":"markdown"}))?,
        "No evidence snippets."
    );
    args["format"] = json!("xml");
    assert_eq!(c.tool("read_evidence", args)?["error"]["code"], -32602);
    c.finish()
}

#[test]
fn diff_inputs_and_validation() -> Result {
    let f = Fixture::new("diff-inputs")?;
    let mut c = Client::new(&f, false)?;
    for bad in [
        json!({}),
        json!({"changed_files":[]}),
        json!({"changes":[]}),
        json!({"include_diff":false}),
    ] {
        assert_eq!(c.tool("select_tests", bad)?["error"]["code"], -32602);
    }
    let legacy: Value = serde_json::from_str(&c.call(
        "select_tests",
        json!({"changed_files":["lib.rs"],"format":"json"}),
    )?)?;
    assert_eq!(legacy["coveredObligationIds"], json!([]));
    let ranges = json!([{"relPath":"lib.rs","oldLineStart":1,"oldLineEnd":0,"newLineStart":2,"newLineEnd":2,"kind":"added"}]);
    for args in [
        json!({"changes":ranges,"format":"json"}),
        json!({"include_diff":true,"format":"json"}),
    ] {
        let pack: Value = serde_json::from_str(&c.call("context_pack", args)?)?;
        assert!(
            pack["anchors"]
                .as_array()
                .ok_or("anchors")?
                .iter()
                .any(|a| a["qualifiedName"] == "caller")
        );
    }
    assert!(
        f.cli(&["context-pack", "--changes-json", &ranges.to_string()])?
            .contains("caller")
    );
    assert!(f.cli(&["context-pack", "--diff"])?.contains("caller"));
    c.finish()
}

#[test]
fn diff_obligation_tests_and_pack() -> Result {
    let f = Fixture::new("diff-plan")?;
    let git = |args: &[&str]| -> Result<String> {
        let mut cmd = Command::new("git");
        for (k, _) in std::env::vars_os() {
            if k.as_encoded_bytes().starts_with(b"GIT_") {
                cmd.env_remove(k);
            }
        }
        let out = cmd.current_dir(&f.root).args(args).output()?;
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        Ok(String::from_utf8(out.stdout)?.trim().into())
    };
    fs::create_dir(f.root.join("tests"))?;
    let moved = format!("{}pub fn moved(){{}}\n", "// header\n".repeat(10));
    for (path, src) in [
        ("dead.rs", "pub fn lost(){}"),
        (
            "caller.rs",
            "use crate::dead::lost; pub fn invoke(){lost();}",
        ),
        (
            "tests/invoke.rs",
            "use crate::caller::invoke; fn test_invoke(){invoke();}",
        ),
        ("old.rs", moved.as_str()),
        (
            "importer.rs",
            "use crate::old::moved; pub fn run_move(){moved();}",
        ),
        (
            "tests/importer.rs",
            "use crate::importer::run_move; fn check_move(){run_move();}",
        ),
        ("routes.ts", "app.get('/orders', orders);"),
        ("client.ts", "export function client(){fetch('/orders');}"),
        (
            "client.test.ts",
            "import {client} from './client'; function check(){client();}",
        ),
    ] {
        fs::write(f.root.join(path), src)?;
    }
    git(&["add", "."])?;
    let base = git(&["write-tree"])?;
    git(&["mv", "old.rs", "new.rs"])?;
    git(&["rm", "-q", "-f", "dead.rs", "routes.ts"])?;
    let mut c = Client::new(&f, false)?;
    for edit in [false, true] {
        if edit {
            fs::write(
                f.root.join("new.rs"),
                moved.replacen("header", "updated", 1),
            )?;
        }
        let cli: Value = serde_json::from_str(&f.cli(&[
            "select-tests",
            "--base",
            &base,
            "--format",
            "json",
        ])?)?;
        let plan: Value = serde_json::from_str(
            &c.call("select_tests", json!({"base_ref":base,"format":"json"}))?,
        )?;
        assert_eq!(plan, cli);
        assert_eq!(
            plan["coveredObligationIds"]
                .as_array()
                .ok_or("covered")?
                .len(),
            3,
            "{plan}"
        );
        assert_eq!(plan["uncoveredObligationIds"], json!([]));
        for p in ["tests/invoke.rs", "tests/importer.rs", "client.test.ts"] {
            assert!(
                plan["selectedTests"]
                    .as_array()
                    .ok_or("tests")?
                    .iter()
                    .any(|t| t["relPath"] == p),
                "{plan}"
            );
        }
        let pack: Value = serde_json::from_str(
            &c.call("context_pack", json!({"base_ref":base,"format":"json"}))?,
        )?;
        assert_eq!(pack["anchors"][0]["qualifiedName"], "moved");
        assert_eq!(
            pack["unresolvedObligations"]
                .as_array()
                .ok_or("obligations")?
                .len(),
            3
        );
        let md = c.call("context_pack", json!({"base_ref":base,"format":"markdown"}))?;
        assert!(
            md.contains("new.rs:L11") && md.contains("client.ts") && md.contains("caller.rs"),
            "{md}"
        );
        assert_eq!(f.cli(&["context-pack", "--base", &base])?.trim(), md.trim());
    }
    let limited: Value = serde_json::from_str(&c.call(
        "select_tests",
        json!({"base_ref":base,"max_tests":1,"format":"json"}),
    )?)?;
    assert_eq!(
        limited["coveredObligationIds"]
            .as_array()
            .ok_or("covered")?
            .len(),
        1
    );
    assert_eq!(
        limited["uncoveredObligationIds"]
            .as_array()
            .ok_or("uncovered")?
            .len(),
        2
    );
    let changes = json!([{"relPath":"dead.rs","oldLineStart":1,"oldLineEnd":1,"newLineStart":1,"newLineEnd":0,"kind":"deleted"}]);
    let plan: Value = serde_json::from_str(&f.cli(&[
        "select-tests",
        "--format",
        "json",
        "--base",
        &base,
        "--changes-json",
        &changes.to_string(),
    ])?)?;
    assert_eq!(
        plan["coveredObligationIds"]
            .as_array()
            .ok_or("covered")?
            .len(),
        1
    );
    assert!(
        c.call(
            "context_pack",
            json!({"base_ref":base,"changes":changes,"format":"markdown"})
        )?
        .contains("caller.rs")
    );
    c.finish()
}
#[test]
fn r19_live_and_root() -> Result {
    let f = Fixture::new("r19")?;
    let _: Value = serde_json::from_str(&f.cli(&["status"])?)?;
    assert!(
        f.cli(&["status", "--format", "markdown"])?
            .contains("# Status")
    );
    let md = f.cli(&[
        "read-evidence",
        "lib.rs:1",
        "lib.rs:L2",
        "--ref",
        "lib.rs:L1-2",
        "--max-bytes",
        "150",
        "--max-per-snippet",
        "48",
    ])?;
    assert_eq!(md.matches("[ok]").count(), 3);
    let cli: Value =
        serde_json::from_str(&f.cli(&["read-evidence", "lib.rs:1", "--format", "json"])?)?;
    assert_eq!(cli["snippets"][0]["status"], "ok");
    let mut c = Client::new(&f, false)?;
    assert!(
        c.call("status", json!({"projectRoot":f.root}))?
            .contains("# Status")
    );
    let _: Value =
        serde_json::from_str(&c.call("status", json!({"format":"json","project_root":f.root}))?)?;
    for path in [f.dir.clone(), f.root.join("absent")] {
        assert_eq!(
            c.tool("status", json!({"projectRoot":path}))?["result"]["isError"],
            true
        );
    }
    for r in [
        json!("lib.rs:L1-L2"),
        json!({"path":"lib.rs","line":1}),
        json!({"rel_path":"lib.rs","start_line":1,"end_line":2}),
    ] {
        assert!(
            c.call("read_evidence", json!({"refs":r}))?
                .contains("fn leaf")
        );
    }
    c.finish()
}
