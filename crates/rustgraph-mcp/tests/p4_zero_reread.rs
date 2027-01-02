use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdout, Command, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use t3_core::{VerifiedProjectIdentity, sha256_hex};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Fixture {
    dir: PathBuf,
    root: PathBuf,
    data: PathBuf,
    worktrees: Vec<PathBuf>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for wt in &self.worktrees {
            let wt_str = wt.to_string_lossy().into_owned();
            let _ = Command::new("git")
                .current_dir(&self.root)
                .args(["worktree", "remove", "--force", &wt_str])
                .output();
        }
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl Fixture {
    fn new(label: &str) -> Result<Self> {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "rg-mcp-p4-{label}-{}-{id}-{nanos}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let root = dir.join("root");
        let data = dir.join("data");
        fs::create_dir_all(&root)?;
        for i in 0..6 {
            fs::write(
                root.join(format!("mod_{i}.rs")),
                format!("pub fn base_helper_{i}(v: i32) -> i32 {{ v + {i} }}\n"),
            )?;
        }
        fs::write(
            root.join("lib.rs"),
            "pub fn initial_entry() -> i32 {\n    base_helper_0(1)\n}\n",
        )?;
        let f = Self {
            dir,
            root,
            data,
            worktrees: Vec::new(),
        };
        f.git(&["init", "-q"])?;
        f.git(&["add", "."])?;
        f.git(&[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-qm",
            "init",
        ])?;
        Ok(f)
    }

    fn git(&self, args: &[&str]) -> Result {
        let mut cmd = Command::new("git");
        for (k, _) in std::env::vars_os() {
            if k.as_encoded_bytes().starts_with(b"GIT_") {
                cmd.env_remove(k);
            }
        }
        let out = cmd.current_dir(&self.root).args(args).output()?;
        if !out.status.success() {
            return Err(format!(
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&out.stderr)
            )
            .into());
        }
        Ok(())
    }

    fn add_worktree(&mut self, name: &str) -> Result<PathBuf> {
        let wt = self.dir.join(name);
        let wt_str = wt.to_string_lossy().into_owned();
        self.git(&["worktree", "add", "-q", "-b", name, &wt_str])?;
        self.worktrees.push(wt.clone());
        Ok(wt)
    }

    fn csr_bin(&self, root: &Path) -> Result<PathBuf> {
        let id = VerifiedProjectIdentity::bind(root)?;
        Ok(t3_rustgraph::rustgraph_dir_for(&self.data, &id).join("graph.csr.bin"))
    }
}

fn verify_csr_bin(path: &Path) -> Result<Vec<u8>> {
    assert!(
        path.is_file(),
        "expected graph.csr.bin at {}",
        path.display()
    );
    let bytes = fs::read(path)?;
    assert!(bytes.starts_with(b"RGCSR\x02\0\0"));
    assert!(bytes.len() > 64);
    let (body, hash) = bytes.split_at(bytes.len() - 64);
    assert_eq!(sha256_hex(body).as_bytes(), hash);
    Ok(bytes)
}

struct Client(Child, BufReader<ChildStdout>);

impl Client {
    fn spawn(root: &Path, data: &Path, readonly: bool) -> Result<Self> {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustgraph"));
        cmd.arg("--root")
            .arg(root)
            .arg("--data-dir")
            .arg(data)
            .arg("mcp");
        if readonly {
            cmd.arg("--readonly");
        }
        let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
        let stdout = child.stdout.take().ok_or("missing stdout")?;
        Ok(Self(child, BufReader::new(stdout)))
    }

    fn call_json(&mut self, name: &str, mut args: Value) -> Result<Value> {
        if let Some(obj) = args.as_object_mut() {
            obj.insert("format".into(), json!("json"));
        }
        let req = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": format!("rustgraph_{name}"),
                "arguments": args,
            }
        });
        writeln!(self.0.stdin.as_mut().ok_or("missing stdin")?, "{req}")?;
        let mut line = String::new();
        self.1.read_line(&mut line)?;
        let resp: Value = serde_json::from_str(&line)?;
        assert_eq!(resp["result"]["isError"], false, "{name}: {resp}");
        let text = resp["result"]["content"][0]["text"]
            .as_str()
            .ok_or("missing tool text")?;
        Ok(serde_json::from_str(text)?)
    }

    fn finish(mut self) -> Result {
        drop(self.0.stdin.take());
        assert!(self.0.wait()?.success());
        Ok(())
    }
}

#[test]
fn resident_mcp_edit_to_search_updates_immediately_and_publishes_disk_cache() -> Result {
    let mut f = Fixture::new("e2e")?;
    let mut server = Client::spawn(&f.root, &f.data, false)?;

    let hits = server.call_json("search", json!({"query": "initial_entry"}))?;
    assert!(
        hits.as_array()
            .ok_or("hits array")?
            .iter()
            .any(|h| h["name"] == "initial_entry")
    );
    let csr_path = f.csr_bin(&f.root)?;
    let csr_v1 = verify_csr_bin(&csr_path)?;

    // Edit file (1 changed, 6 unchanged -> incremental threshold) and immediately query.
    fs::write(
        f.root.join("lib.rs"),
        "pub fn live_edited_target() -> i32 {\n    base_helper_2(9)\n}\npub fn live_caller() -> i32 {\n    live_edited_target()\n}\n",
    )?;
    let updated = server.call_json("search", json!({"query": "live_edited_target"}))?;
    assert!(
        updated
            .as_array()
            .ok_or("updated array")?
            .iter()
            .any(|h| h["name"] == "live_edited_target")
    );
    let old_hits = server.call_json("search", json!({"query": "initial_entry"}))?;
    assert!(old_hits.as_array().ok_or("old array")?.is_empty());

    // graph.csr.bin must be atomically updated on disk so a cold readonly MCP sees it with 0 writes.
    let csr_v2 = verify_csr_bin(&csr_path)?;
    assert_ne!(csr_v1, csr_v2);

    let mut ro_client = Client::spawn(&f.root, &f.data, true)?;
    let ro_hits = ro_client.call_json("search", json!({"query": "live_edited_target"}))?;
    assert!(
        ro_hits
            .as_array()
            .ok_or("ro array")?
            .iter()
            .any(|h| h["name"] == "live_edited_target")
    );
    ro_client.finish()?;

    // Removing graph.csr.bin must not affect the already-warm resident MCP server.
    fs::remove_file(&csr_path)?;
    assert!(!csr_path.exists());
    let callers = server.call_json("callers", json!({"symbol": "live_edited_target"}))?;
    assert!(
        callers
            .as_array()
            .ok_or("callers array")?
            .iter()
            .any(|e| e["srcName"] == "live_caller")
    );
    assert!(!csr_path.exists());
    server.finish()?;

    // Linked worktree end-to-end edit -> search via resident MCP server.
    let wt = f.add_worktree("wt-mcp-p4")?;
    let mut wt_server = Client::spawn(&wt, &f.data, false)?;
    let wt_initial = wt_server.call_json("search", json!({"query": "base_helper_0"}))?;
    assert_eq!(wt_initial[0]["name"], "base_helper_0");

    fs::write(
        wt.join("overlay_new.rs"),
        "pub fn overlay_fresh_symbol() -> i32 {\n    base_helper_3(7)\n}\n",
    )?;
    let wt_after = wt_server.call_json("search", json!({"query": "overlay_fresh_symbol"}))?;
    assert!(
        wt_after
            .as_array()
            .ok_or("wt after")?
            .iter()
            .any(|h| h["name"] == "overlay_fresh_symbol")
    );
    let wt_csr = f.csr_bin(&wt)?;
    verify_csr_bin(&wt_csr)?;
    wt_server.finish()
}
