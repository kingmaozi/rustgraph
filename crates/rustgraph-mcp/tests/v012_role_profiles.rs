use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdout, Command, Output, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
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

fn git(dir: &Path, args: &[&str]) -> Result {
    let mut cmd = Command::new("git");
    for (k, _) in std::env::vars_os() {
        if k.as_encoded_bytes().starts_with(b"GIT_") {
            cmd.env_remove(k);
        }
    }
    let out = cmd
        .current_dir(dir)
        .args([
            "-c",
            "user.name=fixture",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()?;
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(())
}

impl Fixture {
    fn new(label: &str) -> Result<Self> {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "v012-mcp-profile-{label}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        let root = dir.join("repo");
        let data = dir.join("data");
        fs::create_dir_all(&root)?;
        fs::create_dir_all(&data)?;
        let f = Self { dir, root, data };
        f.write(
            "src/common/util.rs",
            "pub fn check_limit(v: i64) -> bool { v > 0 }\n",
        )?;
        f.write(
            "src/core/pay.rs",
            "use crate::common::util::check_limit;\n\
             pub fn execute_payment(v: i64, ok: bool) -> i64 {\n\
                 if !ok { return 0; }\n\
                 if !check_limit(v) { return -1; }\n\
                 v\n\
             }\n",
        )?;
        f.write(
            "src/core/refund.rs",
            "use crate::common::util::check_limit;\n\
             pub fn execute_refund(v: i64, ok: bool) -> i64 {\n\
                 if !ok { return 0; }\n\
                 if !check_limit(v) { return -1; }\n\
                 v\n\
             }\n",
        )?;
        f.write(
            "src/core/caller.rs",
            "use crate::core::pay::execute_payment;\n\
             pub fn handle_pay(v: i64, ok: bool) -> i64 {\n\
                 if v > 5000 { return -2; }\n\
                 execute_payment(v, ok)\n\
             }\n",
        )?;
        f.write(
            "tests/pay_test.rs",
            "use crate::core::pay::execute_payment;\n\
             #[test]\n\
             fn test_execute_payment() {\n\
                 assert_eq!(execute_payment(10, true), 10);\n\
             }\n",
        )?;
        git(&f.root, &["init", "-q"])?;
        git(&f.root, &["add", "-A"])?;
        git(&f.root, &["commit", "-qm", "init"])?;
        Ok(f)
    }

    fn write(&self, rel: &str, body: &str) -> Result {
        let p = self.root.join(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(p, body)?;
        Ok(())
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_rustgraph"));
        c.arg("--root")
            .arg(&self.root)
            .arg("--data-dir")
            .arg(&self.data)
            .args(args);
        c
    }

    fn run(&self, args: &[&str]) -> Result<Output> {
        Ok(self.cmd(args).output()?)
    }

    fn db_sha_and_no_sidecars(&self) -> Result<String> {
        let id = VerifiedProjectIdentity::bind(&self.root)?;
        let dir = t3_rustgraph::rustgraph_dir_for(&self.data, &id);
        for ext in ["wal", "shm", "journal"] {
            assert!(!dir.join(format!("graph.sqlite-{ext}")).exists());
        }
        Ok(sha256_hex(&fs::read(dir.join("graph.sqlite"))?))
    }
}

struct Client {
    child: Child,
    stdout: BufReader<ChildStdout>,
}

impl Client {
    fn new(f: &Fixture, readonly: bool) -> Result<Self> {
        let args: &[&str] = if readonly {
            &["mcp", "--readonly"]
        } else {
            &["mcp"]
        };
        let mut child = f
            .cmd(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let stdout = child.stdout.take().ok_or("missing stdout")?;
        Ok(Self {
            child,
            stdout: BufReader::new(stdout),
        })
    }

    fn rpc(&mut self, id: u64, method: &str, params: Value) -> Result<Value> {
        let req = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
        writeln!(self.child.stdin.as_mut().ok_or("stdin")?, "{req}")?;
        self.child.stdin.as_mut().ok_or("stdin")?.flush()?;
        let mut line = String::new();
        self.stdout.read_line(&mut line)?;
        Ok(serde_json::from_str(&line)?)
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.stdin.take();
        let _ = self.child.wait();
    }
}

#[test]
fn mcp_tools_list_count_12_and_profile_schema_enum() -> Result {
    let f = Fixture::new("schema")?;
    assert!(f.run(&["index"])?.status.success());
    let mut client = Client::new(&f, true)?;
    let resp = client.rpc(1, "tools/list", json!({}))?;
    let tools = resp["result"]["tools"].as_array().ok_or("tools array")?;
    assert_eq!(tools.len(), 12, "tool count must remain strictly 12");
    let cp = tools
        .iter()
        .find(|t| t["name"] == "rustgraph_context_pack")
        .ok_or("rustgraph_context_pack missing")?;
    let profile_schema = &cp["inputSchema"]["properties"]["profile"];
    assert_eq!(profile_schema["type"], "string");
    assert_eq!(
        profile_schema["enum"],
        json!(["worker", "build", "coding", "review", "explorer"])
    );
    Ok(())
}

#[test]
fn mcp_context_pack_profiles_end_to_end_and_invalid_minus_32602() -> Result {
    let f = Fixture::new("mcp-e2e")?;
    assert!(f.run(&["index"])?.status.success());
    let before = f.db_sha_and_no_sidecars()?;

    let mut client = Client::new(&f, true)?;
    let base_json_reply = client.rpc(
        1,
        "tools/call",
        json!({"name":"rustgraph_context_pack","arguments":{"query":"execute_payment","format":"json"}}),
    )?;
    assert_ne!(base_json_reply["result"]["isError"], true);
    let base_json: Value = serde_json::from_str(
        base_json_reply["result"]["content"][0]["text"]
            .as_str()
            .ok_or("text")?,
    )?;
    assert!(base_json.get("profile").is_none());

    for (id, (name, heading, hint)) in [
        ("worker", "## Anchors", "_Worker profile:"),
        (
            "build",
            "## Build Wiring & Reference Files",
            "_Build profile:",
        ),
        (
            "coding",
            "## Redline Invariants & Blast Map",
            "_Coding profile:",
        ),
        ("review", "## Anchors", "_Review profile:"),
        (
            "explorer",
            "## Architecture Slice & Call Chain",
            "_Explorer profile:",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let md_reply = client.rpc(
            id as u64 + 2,
            "tools/call",
            json!({"name":"rustgraph_context_pack","arguments":{"query":"execute_payment","profile":name}}),
        )?;
        assert_ne!(md_reply["result"]["isError"], true, "{md_reply}");
        let md = md_reply["result"]["content"][0]["text"]
            .as_str()
            .ok_or("md text")?;
        assert!(md.contains(heading), "{name}: {md}");
        assert!(md.contains(hint), "{name}: {md}");

        let json_reply = client.rpc(
            id as u64 + 20,
            "tools/call",
            json!({"name":"rustgraph_context_pack","arguments":{"query":"execute_payment","profile":name,"format":"json"}}),
        )?;
        assert_ne!(json_reply["result"]["isError"], true, "{json_reply}");
        let val: Value = serde_json::from_str(
            json_reply["result"]["content"][0]["text"]
                .as_str()
                .ok_or("text")?,
        )?;
        assert_eq!(val["profile"], name);
        assert_eq!(val["anchors"], base_json["anchors"]);
    }

    let err_reply = client.rpc(
        99,
        "tools/call",
        json!({"name":"rustgraph_context_pack","arguments":{"query":"execute_payment","profile":"invalid_role"}}),
    )?;
    assert_eq!(err_reply["error"]["code"], -32602, "{err_reply}");

    // Verify inline_snippets=false suppresses guard windows (|>) and Evidence Snippets
    // while keeping profile headings and caller relations; inline_snippets=true restores |>.
    for (id_base, (name, heading, caller_marker)) in [
        (
            "coding",
            "## Redline Invariants & Blast Map",
            "src/core/caller.rs:L",
        ),
        (
            "explorer",
            "## Architecture Slice & Call Chain",
            "caller src/core/caller.rs:L",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let off_reply = client.rpc(
            id_base as u64 + 100,
            "tools/call",
            json!({"name":"rustgraph_context_pack","arguments":{"query":"execute_payment","profile":name,"inline_snippets":false}}),
        )?;
        assert_ne!(off_reply["result"]["isError"], true, "{off_reply}");
        let off_md = off_reply["result"]["content"][0]["text"]
            .as_str()
            .ok_or("off md text")?;
        assert!(off_md.contains(heading), "{name} off: {off_md}");
        assert!(off_md.contains(caller_marker), "{name} off: {off_md}");
        assert!(
            !off_md.contains("## Evidence Snippets"),
            "{name} off leaked Evidence Snippets: {off_md}"
        );
        assert!(
            !off_md.contains("|>"),
            "{name} off leaked guard window: {off_md}"
        );

        let on_reply = client.rpc(
            id_base as u64 + 110,
            "tools/call",
            json!({"name":"rustgraph_context_pack","arguments":{"query":"execute_payment","profile":name,"inline_snippets":true}}),
        )?;
        assert_ne!(on_reply["result"]["isError"], true, "{on_reply}");
        let on_md = on_reply["result"]["content"][0]["text"]
            .as_str()
            .ok_or("on md text")?;
        assert!(on_md.contains(heading), "{name} on: {on_md}");
        assert!(on_md.contains(caller_marker), "{name} on: {on_md}");
        assert!(
            on_md.contains("|>"),
            "{name} on expected guard window: {on_md}"
        );
    }

    let after = f.db_sha_and_no_sidecars()?;
    assert_eq!(before, after, "readonly MCP mutated graph.sqlite");
    Ok(())
}

#[test]
fn cli_profile_help_execution_errors_and_readonly() -> Result {
    let f = Fixture::new("cli")?;
    assert!(f.run(&["index"])?.status.success());
    let before = f.db_sha_and_no_sidecars()?;

    let help = f.run(&["--help"])?;
    assert!(help.status.success());
    let help_text = String::from_utf8(help.stdout)?;
    assert!(
        help_text.contains("[--profile worker|build|coding|review|explorer]"),
        "{help_text}"
    );

    for (profile_arg, heading, caller_marker) in [
        (
            "CODING",
            "## Redline Invariants & Blast Map",
            "src/core/caller.rs:L",
        ),
        (
            "explorer",
            "## Architecture Slice & Call Chain",
            "caller src/core/caller.rs:L",
        ),
    ] {
        let on_out = f.run(&[
            "--readonly",
            "context-pack",
            "--query",
            "execute_payment",
            "--profile",
            profile_arg,
            "--snippets",
        ])?;
        assert!(
            on_out.status.success(),
            "{}",
            String::from_utf8_lossy(&on_out.stderr)
        );
        let on_md = String::from_utf8(on_out.stdout)?;
        assert!(on_md.contains(heading), "{on_md}");
        assert!(on_md.contains(caller_marker), "{on_md}");
        assert!(
            on_md.contains("|>"),
            "{profile_arg} --snippets expected guard window: {on_md}"
        );

        let default_out = f.run(&[
            "--readonly",
            "context-pack",
            "--query",
            "execute_payment",
            "--profile",
            profile_arg,
        ])?;
        assert!(default_out.status.success());
        let default_md = String::from_utf8(default_out.stdout)?;
        assert!(
            default_md.contains("|>"),
            "{profile_arg} default expected guard window: {default_md}"
        );

        let off_out = f.run(&[
            "--readonly",
            "context-pack",
            "--query",
            "execute_payment",
            "--profile",
            profile_arg,
            "--no-snippets",
        ])?;
        assert!(off_out.status.success());
        let off_md = String::from_utf8(off_out.stdout)?;
        assert!(off_md.contains(heading), "{off_md}");
        assert!(off_md.contains(caller_marker), "{off_md}");
        assert!(
            !off_md.contains("## Evidence Snippets"),
            "{profile_arg} --no-snippets leaked Evidence Snippets: {off_md}"
        );
        assert!(
            !off_md.contains("|>"),
            "{profile_arg} --no-snippets leaked guard window: {off_md}"
        );
    }

    let json_out = f.run(&[
        "--readonly",
        "context-pack",
        "--query",
        "execute_payment",
        "--profile",
        "explorer",
        "--format",
        "json",
    ])?;
    assert!(json_out.status.success());
    let val: Value = serde_json::from_slice(&json_out.stdout)?;
    assert_eq!(val["profile"], "explorer");

    let bad_val = f.run(&[
        "--readonly",
        "context-pack",
        "--query",
        "execute_payment",
        "--profile",
        "bogus",
    ])?;
    assert!(!bad_val.status.success());

    let bad_cmd = f.run(&[
        "--readonly",
        "search",
        "execute_payment",
        "--profile",
        "build",
    ])?;
    assert!(!bad_cmd.status.success());

    let after = f.db_sha_and_no_sidecars()?;
    assert_eq!(before, after, "readonly CLI mutated graph.sqlite");
    Ok(())
}
