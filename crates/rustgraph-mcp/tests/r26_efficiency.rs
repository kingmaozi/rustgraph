use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Repo(PathBuf);
impl Drop for Repo {
    fn drop(&mut self) {
        if let Err(e) = fs::remove_dir_all(&self.0) {
            eprintln!("{e}");
        }
    }
}
impl Repo {
    fn new(name: &str) -> Result<Self> {
        let path = std::env::temp_dir().join(format!("efficiency-{name}-{}", std::process::id()));
        fs::create_dir(&path)?;
        fs::create_dir(path.join("src"))?;
        Ok(Self(path))
    }
    fn write(&self, name: &str, text: &str) -> Result {
        let path = self.0.join("src").join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        Ok(fs::write(path, text)?)
    }
    fn command(&self) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_rustgraph"));
        c.arg("--root")
            .arg(self.0.join("src"))
            .arg("--data-dir")
            .arg(self.0.join("db"));
        c
    }
    fn cli(&self, args: &[&str]) -> Result<String> {
        let out = self.command().args(args).output()?;
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        Ok(String::from_utf8(out.stdout)?)
    }
    fn mcp(&self, name: &str, args: Value) -> Result<String> {
        let mut child = self
            .command()
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        writeln!(
            child.stdin.take().ok_or("stdin")?,
            "{}",
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":format!("rustgraph_{name}"),"arguments":args}})
        )?;
        let out = child.wait_with_output()?;
        assert!(out.status.success());
        let reply: Value = serde_json::from_slice(&out.stdout)?;
        assert_ne!(reply["result"]["isError"], true, "{reply}");
        Ok(reply["result"]["content"][0]["text"]
            .as_str()
            .ok_or("content")?
            .to_owned())
    }
}
#[test]
fn evidence_ranges_and_overrides() -> Result {
    let r = Repo::new("read")?;
    let src = (1..=300)
        .map(|i| format!("// source line {i:03} with enough bytes to need paging\n"))
        .collect::<String>();
    r.write("long.rs", &src)?;
    let range = "long.rs:1-300";
    let md = r.cli(&["read-evidence", range])?;
    let numbered = (1..=300)
        .map(|i| format!("{i}| // source line {i:03} with enough bytes to need paging"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(md.contains(&numbered));
    let short: Value = serde_json::from_str(&r.cli(&[
        "read-evidence",
        range,
        "--max-per-snippet",
        "2048",
        "--format",
        "json",
    ])?)?;
    assert_eq!(short["totalBytes"], 2048);
    for (options, total) in [
        (json!({"refs":[range,range,range]}), 32768),
        (json!({"refs":range,"maxPerSnippet":2048}), 2048),
        (json!({"refs":range,"maxPerSnippet":0}), 0),
        (json!({"refs":range,"maxBytes":1024}), 1024),
    ] {
        let mut args = options;
        args["format"] = json!("json");
        let reply: Value = serde_json::from_str(&r.mcp("read_evidence", args)?)?;
        assert_eq!(reply["totalBytes"], total);
        if total == 32768 {
            assert_eq!(reply["snippets"][0]["content"], src.trim_end());
        }
    }
    Ok(())
}
#[test]
fn review_reserves_changed_functions_and_alerts() -> Result {
    assert_eq!(
        t3_rustgraph::ReviewBriefRequest::default().budget_bytes,
        4096
    );
    let r = Repo::new("review")?;
    let gen_src = |file: &str, before: bool| -> String {
        let mut src = String::new();
        for i in 0..12 {
            src += &format!(
                "pub fn save_{file}_{i}() {{\n{}{}    finish_{file}_{i}();\n}}\n",
                if !before && i == 0 {
                    "    validate();\n"
                } else {
                    ""
                },
                "    step_with_some_context();\n".repeat(if before { 27 } else { 28 })
            );
        }
        if before {
            src += "#[derive(Deserialize)]\npub struct Config {\n pub old: usize,\n}\n";
        } else {
            src += "#[derive(Deserialize)]\npub struct Config {\n pub required: usize,\n}\n";
        }
        src
    };
    let mut users = String::new();
    for file in ["alpha", "beta", "gamma"] {
        for i in 0..12 {
            users += &format!("fn user_{file}_{i}(){{save_{file}_{i}();}}\n");
        }
        r.write(&format!("{file}.rs"), &gen_src(file, true))?;
    }
    r.write("users.rs", &users)?;
    let git = |args: &[&str]| -> Result {
        let out = Command::new("git")
            .current_dir(r.0.join("src"))
            .args(args)
            .output()?;
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        Ok(())
    };
    git(&["init", "-q"])?;
    git(&["add", "."])?;
    git(&[
        "-c",
        "user.name=Fixture",
        "-c",
        "user.email=fixture@example.invalid",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-qm",
        "base",
    ])?;
    let mut changes = vec![];
    for file in ["alpha", "beta", "gamma"] {
        let src = gen_src(file, false);
        r.write(&format!("{file}.rs"), &src)?;
        changes.push(
            json!({"path":format!("{file}.rs"),"start":1,"end":src.lines().count(),"kind":"modified"}),
        );
    }
    let md = r.cli(&[
        "review-brief",
        "--base",
        "HEAD",
        "--changes-json",
        &serde_json::to_string(&changes)?,
    ])?;
    let via = r.mcp(
        "review_brief",
        json!({"changes":changes,"format":"markdown","baseRef":"HEAD"}),
    )?;
    for text in [md, via] {
        assert!(text.len() <= 12289);
        let evidence = text
            .split_once("## Evidence Snippets")
            .ok_or("missing evidence")?
            .1;
        assert_eq!(evidence.matches("pub fn save_").count(), 4, "{text}");
        assert_eq!(evidence.matches("finish_").count(), 4);
        assert_eq!(evidence.matches("changed L").count(), 4);
        for file in ["alpha", "beta", "gamma"] {
            assert!((1..=2).contains(&evidence.matches(&format!("### {file}.rs:")).count()));
        }
        for label in [
            "## Which callers need updates?",
            "## Which obligations remain?",
            "Schema compatibility",
            "Write-path validation coverage",
        ] {
            assert!(text.contains(label), "{label}: {text}");
        }
    }
    let raw = r.mcp(
        "review_brief",
        json!({"changes":changes,"format":"json","baseRef":"HEAD"}),
    )?;
    assert!((6145..=12288).contains(&raw.len()), "{}", raw.len());
    // Missing baseline (new file, no git base): the schema hint must not fire,
    // while changed-function evidence still renders.
    let nobase = Repo::new("review-nobase")?;
    let src = format!(
        "pub fn save_alpha_0() {{\n{}    finish_alpha_0();\n}}\n#[derive(Deserialize)]\npub struct Config {{\n pub required: usize,\n}}\n",
        "    step_with_some_context();\n".repeat(28)
    );
    nobase.write("alpha.rs", &src)?;
    let added = json!([{"path":"alpha.rs","start":1,"end":src.lines().count(),"kind":"added"}]);
    let md = nobase.cli(&[
        "review-brief",
        "--changes-json",
        &serde_json::to_string(&added)?,
    ])?;
    assert!(md.contains("pub fn save_alpha_0"), "{md}");
    assert!(!md.contains("Schema compatibility"), "{md}");
    Ok(())
}
#[test]
fn previews_and_unique_bounded_bodies() -> Result {
    let r = Repo::new("search")?;
    for i in 0..20 {
        r.write(&format!("p{i}.rs"),&format!("pub fn find_{i}() {{\n    warn(    \"BAD_STATE\", \"{}\");\n    warn(\"BAD_STATE\");\n{}    finish_{i}();\n}}\n","值".repeat(60),"    step();\n".repeat(12)))?;
    }
    let md = r.cli(&["search", "BAD_STATE"])?;
    assert!(md.len() <= 2500);
    assert_eq!(md.lines().count(), 20);
    for line in md.lines() {
        let preview = line.split_once(" — ").ok_or("preview")?.1;
        assert!(
            line.contains(":L1-L17")
                && preview.starts_with("warn( \"BAD_STATE\"")
                && preview.len() <= 100,
            "{line}"
        );
    }
    assert!(r.cli(&["search", "find_1"])?.contains(" — pub fn find_1("));
    let bodies = r.cli(&["search", "BAD_STATE", "--with-body"])?;
    assert_eq!(bodies.matches("finish_").count(), 2);
    assert_eq!(bodies.matches(":L2,L3").count(), 20);
    let report: Value = serde_json::from_str(&r.mcp(
        "search",
        json!({"query":"BAD_STATE","withBody":true,"format":"json"}),
    )?)?;
    let snippets = report["inlineSnippets"].as_array().ok_or("bodies")?;
    assert_eq!(snippets.len(), 2);
    assert_ne!(snippets[0]["relPath"], snippets[1]["relPath"]);
    assert_eq!(report["hits"][0]["matchLines"], json!([2, 3]));
    Ok(())
}
#[test]
fn large_search_bodies_share_the_cap() -> Result {
    let r = Repo::new("large")?;
    for i in 0..3 {
        r.write(
            &format!("b{i}.rs"),
            &format!(
                "fn heavy_{i}() {{\n{}}}\n",
                format!("    step(\"{}\");\n", "界".repeat(32)).repeat(65)
            ),
        )?;
    }
    let raw = r.cli(&["search", "heavy", "--with-body", "--format", "json"])?;
    let report: Value = serde_json::from_str(&raw)?;
    let bodies = report["inlineSnippets"].as_array().ok_or("snippets")?;
    assert_eq!(bodies.len(), 2);
    let mut bytes = 0;
    for b in bodies {
        let s = b["content"].as_str().ok_or("content")?;
        assert!(s.lines().count() <= 70);
        bytes += s.len();
    }
    assert!(bytes <= 6144, "{bytes}");
    Ok(())
}
#[test]
fn search_exact_definition_and_test_only_bodies() -> Result {
    let r = Repo::new("exactdef")?;
    r.write(
        "z.py",
        "class Service:\n    def process(self):\n        return 42\n",
    )?;
    r.write("a.rs", "// Service.process\nfn a() {}\n")?;
    r.write("b.rs", "// Service.process\nfn b() {}\n")?;
    let report: Value = serde_json::from_str(&r.mcp(
        "search",
        json!({"query": "Service.process", "withBody": true, "format": "json"}),
    )?)?;
    assert_eq!(report["hits"][0]["relPath"], "z.py", "{report}");
    let snippets = report["inlineSnippets"].as_array().ok_or("snippets")?;
    assert_eq!(snippets.len(), 2, "{report}");
    assert_eq!(snippets[0]["relPath"], "z.py", "{report}");
    let body = snippets[0]["content"].as_str().ok_or("content")?;
    assert!(
        body.contains("def process") && body.contains("return 42"),
        "{body}"
    );

    let r = Repo::new("testonly")?;
    r.write(
        "tests/only.rs",
        "#[test]\nfn sole_target() { finish_sole(); }\n",
    )?;
    let report: Value = serde_json::from_str(&r.mcp(
        "search",
        json!({"query": "sole_target", "withBody": true, "format": "json"}),
    )?)?;
    let snippets = report["inlineSnippets"].as_array().ok_or("snippets")?;
    assert_eq!(snippets.len(), 1, "{report}");
    assert_eq!(snippets[0]["relPath"], "tests/only.rs", "{report}");
    let body = snippets[0]["content"].as_str().ok_or("content")?;
    assert!(
        body.contains("fn sole_target") && body.contains("finish_sole()"),
        "{body}"
    );
    Ok(())
}
#[test]
fn review_long_line_keeps_callers_obligations_and_hints() -> Result {
    let r = Repo::new("longline")?;
    r.write(
        "ops.rs",
        &format!(
            "pub fn save_data() {{ validate(); /*{}*/ }}\npub fn save_peer() {{}}\npub fn write_peer() {{}}\npub fn persist_peer() {{}}\n",
            "0".repeat(11500)
        ),
    )?;
    r.write("users.rs", "pub fn caller() { save_data(); }\n")?;
    let raw = r.cli(&[
        "review-brief",
        "--changes-json",
        "[\"ops.rs:1-1\"]",
        "--format",
        "json",
        "--budget",
        "12288",
    ])?;
    let brief: Value = serde_json::from_str(&raw)?;
    assert!((8193..=12288).contains(&raw.len()), "{}", raw.len());
    let snippets = brief["inlineSnippets"].as_array().ok_or("snippets")?;
    assert_eq!(snippets.len(), 1, "{brief}");
    assert!(
        snippets[0]["content"]
            .as_str()
            .ok_or("content")?
            .starts_with("pub fn save_data()"),
        "{brief}"
    );
    let hints = brief["auditHints"].as_array().ok_or("hints")?;
    assert!(
        hints.iter().any(|h| h
            .as_str()
            .is_some_and(|h| h.contains("Write-path validation coverage"))),
        "{brief}"
    );
    let callers = brief["unmodifiedCallers"].as_array().ok_or("callers")?;
    assert!(
        callers
            .iter()
            .any(|c| c["symbol"] == "caller" && c["targetSymbol"] == "save_data"),
        "{brief}"
    );
    assert!(
        !brief["unresolvedObligations"]
            .as_array()
            .ok_or("obligations")?
            .is_empty(),
        "{brief}"
    );
    Ok(())
}
#[test]
fn format_small_budget_keeps_title_and_metadata() -> Result {
    use t3_rustgraph::{
        ArchViolation, EvidenceSnippet, ObligationKind, ReviewBrief, ReviewBriefOmitted,
        ReviewCallerHit, ReviewChangedSymbol, ReviewObligationHit, SymbolChangeKind,
        format_review_brief,
    };
    let content = format!(
        "pub fn save_data() {{\n{}    finish();\n}}\n",
        "    step();\n".repeat(600)
    );
    assert!(content.len() > 6144);
    let mut brief = ReviewBrief {
        cross_crate_callees: vec![],
        risk_level: "high".into(),
        baseline_degraded: false,
        changed_symbols: vec![ReviewChangedSymbol {
            rel_path: "src/lib.rs".into(),
            qualified_name: "save_data".into(),
            kind: "function".into(),
            change_type: SymbolChangeKind::SignatureChanged,
            line: 1,
            is_exported: true,
        }],
        unmodified_callers: vec![ReviewCallerHit {
            rel_path: "src/user.rs".into(),
            symbol: "caller".into(),
            line: 3,
            target_symbol: "save_data".into(),
            depth: 1,
            edge_kind: "calls".into(),
        }],
        blast_siblings: vec![],
        missed_cochange_peers: vec![],
        unresolved_obligations: vec![ReviewObligationHit {
            priority: "critical".into(),
            kind: ObligationKind::CallerUpdate,
            target_path: "src/user.rs".into(),
            target_symbol: Some("caller".into()),
            line: 3,
            source_symbol: "save_data".into(),
            contract_key: None,
            reason: "update caller for new signature".into(),
        }],
        incremental_arch_alerts: vec![ArchViolation {
            rule: "public_api_guard".into(),
            severity: "error".into(),
            rel_path: Some("src/lib.rs".into()),
            symbol: Some("save_data".into()),
            module: None,
            message: "breaking export".into(),
        }],
        suggested_tests: vec![],
        estimated_bytes: 0,
        truncated: false,
        omitted_counts: ReviewBriefOmitted::default(),
    };
    brief.audit_hints = vec![
        "Write-path validation coverage — src/lib.rs:1 save_data has no direct validate() call."
            .into(),
    ];
    brief.inline_snippets = vec![EvidenceSnippet {
        id: "src/lib.rs:save_data:1".into(),
        rel_path: "src/lib.rs".into(),
        line_start: 1,
        line_end: 602,
        stamp: "x:1-602".into(),
        status: "ok".into(),
        content: Some(content),
        current_file_sha: None,
    }];
    for budget in [2048, 4096] {
        let md = format_review_brief(&brief, budget);
        assert!(md.len() <= budget, "{budget}: {}", md.len());
        assert!(md.starts_with("# Review · high"), "{budget}: {md}");
        for label in [
            "## Which boundaries broke?",
            "public_api_guard",
            "## Breaking exports",
            "## Which callers need updates?",
            "## Which obligations remain?",
        ] {
            assert!(md.contains(label), "{budget} {label}: {md}");
        }
    }
    let md = format_review_brief(&brief, 4096);
    assert!(md.contains("## Evidence Snippets"), "{md}");
    let md = format_review_brief(&brief, 12_288);
    assert!(
        md.contains("Write-path validation coverage")
            && md.contains("pub fn save_data()")
            && md.contains("finish();"),
        "{md}"
    );
    Ok(())
}
