use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
};
struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn default_and_explicit_review_budgets() -> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(
        t3_rustgraph::context::ReviewBriefRequest::default().budget_bytes,
        4096
    );
    let dir = Temp(std::env::temp_dir().join(format!("rg23-cli-{}", std::process::id())));
    let root = dir.0.join("repo");
    fs::create_dir_all(&root)?;
    let make = |n| {
        (0..80)
            .map(|i| format!("pub fn apply_policy_{i}()->usize{{{n}}}\n"))
            .collect::<String>()
    };
    fs::write(root.join("lib.rs"), make(1))?;
    fs::write(
        root.join("users.rs"),
        (0..80)
            .map(|i| format!("fn consumer_{i}(){{apply_policy_{i}();}}\n"))
            .collect::<String>(),
    )?;
    for args in [
        vec!["init", "-q"],
        vec!["add", "."],
        vec![
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "commit.gpgSign=false",
            "commit",
            "-qm",
            "base",
        ],
    ] {
        assert!(
            Command::new("git")
                .current_dir(&root)
                .args(args)
                .status()?
                .success()
        );
    }
    fs::write(root.join("lib.rs"), make(2))?;
    let cmd = || {
        let mut c = Command::new(env!("CARGO_BIN_EXE_rustgraph"));
        c.arg("--root")
            .arg(&root)
            .arg("--data-dir")
            .arg(dir.0.join("db"));
        c
    };
    for args in [
        vec!["review-brief"],
        vec!["review-brief", "--budget", "12000", "--snippets"],
        vec!["context-pack", "--query", "apply_policy_0"],
    ] {
        let out = cmd().args(args).output()?;
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let md = String::from_utf8(out.stdout)?;
        assert!(
            md.contains("## Evidence Snippets") && md.contains("```\n1| pub fn apply_policy_"),
            "{md}"
        );
    }
    let mut child = cmd()
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut input = child.stdin.take().ok_or("stdin")?;
    let budgets = [None, Some(6144), Some(4096), Some(12000)];
    for (id, limit) in budgets.iter().enumerate() {
        let mut args = json!({"format":"json"});
        if let Some(n) = limit {
            args["budget_bytes"] = json!(n);
        }
        writeln!(
            input,
            "{}",
            json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":"rustgraph_review_brief","arguments":args}})
        )?;
    }
    drop(input);
    let out = child.wait_with_output()?;
    assert!(out.status.success());
    let mut reports = Vec::new();
    for line in String::from_utf8(out.stdout)?.lines() {
        let reply: Value = serde_json::from_str(line)?;
        let raw = reply["result"]["content"][0]["text"]
            .as_str()
            .ok_or("content")?;
        let brief: Value = serde_json::from_str(raw)?;
        assert!(
            brief["inlineSnippets"][0]["content"]
                .as_str()
                .is_some_and(|s| s.contains("pub fn apply_policy_")),
            "{brief}"
        );
        reports.push(brief);
    }
    assert_eq!(reports.len(), 4);
    assert_eq!(reports[0], reports[1]);
    for (i, b) in reports.iter().enumerate() {
        let size = b["estimatedBytes"].as_u64().ok_or("bytes")?;
        assert!(size <= budgets[i].unwrap_or(6144));
        if i == 0 {
            assert!(size > 4096);
        }
        if i == 3 {
            assert!(size > 8192);
        }
    }
    Ok(())
}
