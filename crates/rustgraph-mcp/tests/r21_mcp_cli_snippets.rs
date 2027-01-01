use std::process::Command;
#[test]
fn snippets_help() -> Result<(), Box<dyn std::error::Error>> {
    let help = String::from_utf8(
        Command::new(env!("CARGO_BIN_EXE_rustgraph"))
            .arg("--help")
            .output()?
            .stdout,
    )?;
    assert!(
        help.contains("--snippets") && help.contains("--with-evidence") && help.contains("batch")
    );
    Ok(())
}

#[test]
fn snippets_cli_and_mcp() -> Result<(), Box<dyn std::error::Error>> {
    use serde_json::{Value, json};
    use std::{fs, io::Write, process::Stdio};
    let dir = std::env::temp_dir().join(format!("rg-snippets-{}", std::process::id()));
    let root = dir.join("src");
    fs::create_dir_all(&root)?;
    fs::write(
        root.join("lib.rs"),
        "pub fn compute() { let label = \"示例\"; }\n",
    )?;
    let cmd = || {
        let mut c = Command::new(env!("CARGO_BIN_EXE_rustgraph"));
        c.arg("--root")
            .arg(&root)
            .arg("--data-dir")
            .arg(dir.join("db"));
        c
    };
    let changes=json!([{"kind":"modified","relPath":"lib.rs","oldLineStart":1,"oldLineEnd":1,"newLineStart":1,"newLineEnd":1}]).to_string();
    for args in [
        ["context-pack", "--symbol", "compute", "--snippets"],
        [
            "review-brief",
            "--changes-json",
            &changes,
            "--with-evidence",
        ],
    ] {
        let out = cmd().args(args).args(["--format", "json"]).output()?;
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let v: Value = serde_json::from_slice(&out.stdout)?;
        assert!(
            v["inlineSnippets"][0]["content"]
                .as_str()
                .is_some_and(|s| s.contains("示例")),
            "{v}"
        );
    }
    for args in [
        ["context-pack", "--symbol", "compute"],
        ["review-brief", "--changes-json", &changes],
    ] {
        for enabled in [true, false] {
            let mut cli = cmd();
            cli.args(args).args(["--format", "json"]);
            if !enabled {
                cli.arg("--no-snippets");
            }
            let out = cli.output()?;
            assert!(out.status.success());
            let v: Value = serde_json::from_slice(&out.stdout)?;
            assert_eq!(v.get("inlineSnippets").is_some(), enabled, "{v}");
        }
    }
    let mut child = cmd()
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut input = child.stdin.take().ok_or("missing stdin")?;
    writeln!(
        input,
        "{}",
        json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}})
    )?;
    let calls = [
        (
            "context_pack",
            json!({"symbols":["compute"],"format":"json"}),
        ),
        (
            "review_brief",
            json!({"changes":serde_json::from_str::<Value>(&changes)?,"format":"json"}),
        ),
    ];
    for (name, mut args) in calls {
        for enabled in [true, false] {
            if !enabled {
                args["inline_snippets"] = false.into();
            }
            writeln!(
                input,
                "{}",
                json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":format!("rustgraph_{name}"),"arguments":args}})
            )?;
        }
    }
    drop(input);
    let out = child.wait_with_output()?;
    fs::remove_dir_all(&dir)?;
    let raw = String::from_utf8(out.stdout)?;
    let mut lines = raw.lines();
    let v: Value = serde_json::from_str(lines.next().ok_or("schema")?)?;
    for enabled in [true, false, true, false] {
        let response: Value = serde_json::from_str(lines.next().ok_or("response")?)?;
        let pack: Value = serde_json::from_str(
            response["result"]["content"][0]["text"]
                .as_str()
                .ok_or("content")?,
        )?;
        assert_eq!(pack.get("inlineSnippets").is_some(), enabled, "{pack}");
        if enabled {
            assert!((1..=3).contains(&pack["inlineSnippets"].as_array().ok_or("snippets")?.len()));
        }
    }
    let tools = v["result"]["tools"].as_array().ok_or("tool list")?;
    assert_eq!(tools.len(), 12);
    for name in ["rustgraph_context_pack", "rustgraph_review_brief"] {
        let tool = tools.iter().find(|t| t["name"] == name).ok_or("tool")?;
        assert_eq!(
            tool["inputSchema"]["properties"]["inline_snippets"]["type"],
            "boolean"
        );
    }
    Ok(())
}

#[test]
fn single_ref_hint_only_in_markdown() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("rg-tip-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("root"))?;
    std::fs::write(dir.join("root/lib.rs"), "fn first(){}\nfn second(){}")?;
    let run = |args: &[&str]| -> Result<String, Box<dyn std::error::Error>> {
        let out = Command::new(env!("CARGO_BIN_EXE_rustgraph"))
            .arg("--root")
            .arg(dir.join("root"))
            .arg("--data-dir")
            .arg(dir.join("data"))
            .args(["read-evidence", "lib.rs:1"])
            .args(args)
            .output()?;
        assert!(out.status.success());
        Ok(String::from_utf8(out.stdout)?)
    };
    let tip = "_Tip: batch multiple refs in ONE call";
    let single = run(&[])?;
    let batch = run(&["lib.rs:2"])?;
    let raw = run(&["--format", "json"])?;
    let tight = run(&["--max-bytes", "45"])?;
    std::fs::remove_dir_all(dir)?;
    assert!(single.contains(tip));
    assert!(!batch.contains(tip) && !raw.contains(tip) && !tight.contains(tip));
    assert!(tight.trim_end().len() <= 45);
    Ok(())
}
