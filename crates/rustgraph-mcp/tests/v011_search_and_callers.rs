use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Output, Stdio},
};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

const PREVIEW_HINT: &str = "_Preview-only (enclosing guards/branches omitted): verify with read-evidence or --context N before claiming a bug or absence._";

struct Repo(PathBuf);
impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl Repo {
    fn new(name: &str) -> Result<Self> {
        let path = std::env::temp_dir().join(format!(
            "v011-search-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .subsec_nanos()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(path.join("src"))?;
        Ok(Self(path))
    }
    fn write(&self, name: &str, text: &str) -> Result {
        let path = self.0.join("src").join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, text)?;
        Ok(())
    }
    fn command(&self) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_rustgraph"));
        c.arg("--root")
            .arg(self.0.join("src"))
            .arg("--data-dir")
            .arg(self.0.join("db"));
        c
    }
    fn run(&self, args: &[&str]) -> Result<Output> {
        Ok(self.command().args(args).output()?)
    }
    fn cli(&self, args: &[&str]) -> Result<(String, String)> {
        let out = self.run(args)?;
        assert!(
            out.status.success(),
            "args={args:?} stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
        Ok((
            String::from_utf8(out.stdout)?,
            String::from_utf8(out.stderr)?,
        ))
    }
    fn mcp(&self, name: &str, args: Value) -> Result<String> {
        let request = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": format!("rustgraph_{name}"), "arguments": args }
        });
        let mut child = self
            .command()
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        writeln!(child.stdin.take().ok_or("stdin")?, "{request}")?;
        let out = child.wait_with_output()?;
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let reply: Value = serde_json::from_slice(&out.stdout)?;
        assert_ne!(reply["result"]["isError"], true, "{reply}");
        Ok(reply["result"]["content"][0]["text"]
            .as_str()
            .ok_or("content")?
            .to_owned())
    }
}

fn window_blocks(md: &str) -> Vec<usize> {
    let mut blocks = Vec::new();
    let mut cur = 0usize;
    for line in md.lines() {
        let digits: usize = line.chars().take_while(char::is_ascii_digit).count();
        let numbered =
            digits > 0 && (line[digits..].starts_with('|') || line[digits..].starts_with("|>"));
        if numbered {
            cur += line.len() + 1;
        } else if cur > 0 {
            blocks.push(cur - 1);
            cur = 0;
        }
    }
    if cur > 0 {
        blocks.push(cur - 1);
    }
    blocks
}

fn window_charge(md: &str) -> usize {
    window_blocks(md).iter().map(|b| b + 1).sum()
}

fn padded_fn(name: &str, token: &str) -> String {
    let mut s = format!("pub fn {name}() {{\n");
    for i in 0..5 {
        s.push_str(&format!("    let before_{i} = \"{}\";\n", "a".repeat(70)));
    }
    s.push_str(&format!("    warn(\"{token}\");\n"));
    for i in 0..5 {
        s.push_str(&format!("    let after_{i} = \"{}\";\n", "b".repeat(70)));
    }
    s.push_str("}\n");
    s
}

#[test]
fn default_auto_window_tightened_for_two_and_four_hits_while_explicit_preserved() -> Result {
    let r = Repo::new("tight-auto")?;
    for i in 0..2 {
        r.write(
            &format!("t{i}.rs"),
            &padded_fn(&format!("two_{i}"), "TWO_HIT_NEEDLE"),
        )?;
    }
    let (two_md, two_err) = r.cli(&["search", "TWO_HIT_NEEDLE"])?;
    assert!(two_md.contains("7|>"), "{two_md}");
    assert!(
        !two_md
            .lines()
            .any(|l| l.starts_with("4|") || l.starts_with("10|")),
        "2-hit auto window must be ±2 around line 7: {two_md}"
    );
    let two_blocks = window_blocks(&two_md);
    assert_eq!(two_blocks.len(), 2, "{two_md}");
    assert!(
        two_blocks.iter().all(|&b| b <= 260),
        "2-hit auto block cap <= 260B: {two_blocks:?}\n{two_md}"
    );
    assert!(
        window_charge(&two_md) <= 1200,
        "2-hit charge {} > 1200",
        window_charge(&two_md)
    );
    assert!(!two_md.contains(PREVIEW_HINT) && !two_err.contains(PREVIEW_HINT));

    let (explicit_md, _) = r.cli(&["search", "TWO_HIT_NEEDLE", "--context", "5"])?;
    assert!(
        explicit_md.lines().any(|l| l.starts_with("2|"))
            && explicit_md.lines().any(|l| l.starts_with("12|")),
        "explicit --context 5 must keep ±5 radius: {explicit_md}"
    );
    assert!(
        window_charge(&explicit_md) <= 2400,
        "explicit charge {} > 2400",
        window_charge(&explicit_md)
    );

    let r4 = Repo::new("tight-four")?;
    for i in 0..4 {
        r4.write(
            &format!("f{i}.rs"),
            &padded_fn(&format!("four_{i}"), "FOUR_HIT_NEEDLE"),
        )?;
    }
    let (four_md, _) = r4.cli(&["search", "FOUR_HIT_NEEDLE"])?;
    let four_blocks = window_blocks(&four_md);
    assert_eq!(four_blocks.len(), 4, "{four_md}");
    assert!(
        four_blocks.iter().all(|&b| b <= 260),
        "4-hit auto block cap <= 260B: {four_blocks:?}"
    );
    assert!(
        window_charge(&four_md) <= 1200,
        "4-hit charge {} > 1200",
        window_charge(&four_md)
    );

    let raw = r4.mcp(
        "search",
        json!({"query": "FOUR_HIT_NEEDLE", "format": "json"}),
    )?;
    assert!(!raw.contains(PREVIEW_HINT));
    let arr: Value = serde_json::from_str(&raw)?;
    assert_eq!(arr.as_array().ok_or("array")?.len(), 4);
    Ok(())
}

#[test]
fn preview_only_hint_emitted_in_all_unwindowed_markdown_paths() -> Result {
    let r = Repo::new("preview-hint")?;
    for i in 0..6 {
        r.write(
            &format!("m{i}.rs"),
            &format!("pub fn many_{i}() {{\n    warn(\"MANY_HINT_TOKEN\");\n}}\n"),
        )?;
    }
    r.write(
        "solo.rs",
        "pub fn solo_fn() {\n    warn(\"SOLO_HINT_TOKEN\");\n}\n",
    )?;

    // MCP >4 hits with no contextLines: hint in returned markdown
    let mcp_many = r.mcp("search", json!({"query": "MANY_HINT_TOKEN"}))?;
    assert!(!mcp_many.contains("|>"), "{mcp_many}");
    assert!(
        mcp_many.contains(PREVIEW_HINT),
        "MCP >4 hits must include preview-only hint: {mcp_many}"
    );

    // MCP contextLines: 0: hint in returned markdown
    let mcp_ctx0 = r.mcp(
        "search",
        json!({"query": "SOLO_HINT_TOKEN", "contextLines": 0}),
    )?;
    assert!(
        mcp_ctx0.contains(PREVIEW_HINT),
        "MCP contextLines:0 must include preview-only hint: {mcp_ctx0}"
    );

    // CLI --context 0: hint in stdout
    let (cli_ctx0, _) = r.cli(&["search", "SOLO_HINT_TOKEN", "--context", "0"])?;
    assert!(
        cli_ctx0.contains(PREVIEW_HINT),
        "CLI --context 0 must include preview-only hint in stdout: {cli_ctx0}"
    );

    // CLI multi-query with unexpanded hits: hint in stdout
    let (cli_multi, _) = r.cli(&["search", "MANY_HINT_TOKEN", "NO_SUCH_TOKEN_XYZ"])?;
    assert!(
        cli_multi.contains(PREVIEW_HINT),
        "CLI multi-query unexpanded must include preview-only hint in stdout: {cli_multi}"
    );

    // CLI single query >4 hits with default ctx: stdout stays 6 lines, hint goes to stderr
    let (cli_many_out, cli_many_err) = r.cli(&["search", "MANY_HINT_TOKEN"])?;
    assert_eq!(cli_many_out.lines().count(), 6, "{cli_many_out}");
    assert!(
        !cli_many_out.contains(PREVIEW_HINT),
        "stdout must stay clean for single-query default CLI: {cli_many_out}"
    );
    assert!(
        cli_many_err.contains(PREVIEW_HINT),
        "CLI single-query >4 hits must emit preview-only hint on stderr: {cli_many_err}"
    );

    // Auto-windowed single hit: no hint
    let (cli_solo, cli_solo_err) = r.cli(&["search", "SOLO_HINT_TOKEN"])?;
    assert!(cli_solo.contains("|>"), "{cli_solo}");
    assert!(!cli_solo.contains(PREVIEW_HINT) && !cli_solo_err.contains(PREVIEW_HINT));

    // Zero hits: no hint
    let (cli_zero, cli_zero_err) = r.cli(&["search", "ABSOLUTELY_MISSING_TOKEN"])?;
    assert!(!cli_zero.contains(PREVIEW_HINT) && !cli_zero_err.contains(PREVIEW_HINT));

    // JSON mode: no hint
    let json_many = r.mcp(
        "search",
        json!({"query": "MANY_HINT_TOKEN", "format": "json"}),
    )?;
    assert!(!json_many.contains(PREVIEW_HINT));
    Ok(())
}

#[test]
fn callers_markdown_shows_guard_window_when_le_8_and_stays_compact_over_8() -> Result {
    let r = Repo::new("callers-guard")?;
    r.write(
        "lib.rs",
        "pub fn target_op(v: i32) -> i32 {\n    v + 1\n}\npub fn wide_op(v: i32) -> i32 {\n    v * 2\n}\n",
    )?;
    r.write(
        "guard_a.rs",
        "use crate::target_op;\npub fn caller_a(allowed: bool, opt: Option<i32>) -> Option<i32> {\n    if !allowed { return None; }\n    let x = opt?;\n    let out = target_op(x);\n    Some(out)\n}\n",
    )?;
    r.write(
        "guard_b.rs",
        "use crate::target_op;\npub fn caller_b(state: u8, v: i32) -> Result<i32, &'static str> {\n    match state {\n        0 => return Err(\"blocked\"),\n        _ => Ok(target_op(v)),\n    }\n}\n",
    )?;
    for i in 0..9 {
        r.write(
            &format!("w{i}.rs"),
            &format!(
                "use crate::wide_op;\npub fn wide_caller_{i}(allowed: bool, v: i32) -> Option<i32> {{\n    if !allowed {{ return None; }}\n    Some(wide_op(v))\n}}\n"
            ),
        )?;
    }

    let (md, _) = r.cli(&["callers", "target_op", "--depth", "1", "--limit", "10"])?;
    assert!(
        md.contains("|>"),
        "expected call-site guard window markers for <=8 callers:\n{md}"
    );
    assert!(
        md.contains("if !allowed { return None; }"),
        "expected early-return guard in callers markdown:\n{md}"
    );
    assert!(
        md.contains("match state {"),
        "expected match guard in callers markdown:\n{md}"
    );
    assert!(
        window_charge(&md) <= 1800,
        "caller guard window total charge {} > 1800:\n{md}",
        window_charge(&md)
    );

    // JSON callers output must remain unchanged
    let raw = r.mcp("callers", json!({"symbol": "target_op", "format": "json"}))?;
    assert!(!raw.contains("|>"), "{raw}");
    let hits: Value = serde_json::from_str(&raw)?;
    for h in hits.as_array().ok_or("callers array")? {
        let obj = h.as_object().ok_or("edge object")?;
        assert!(!obj.contains_key("window") && !obj.contains_key("guard"));
    }

    // >8 deduplicated callers must stay compact with no guard windows
    let (wide_md, _) = r.cli(&["callers", "wide_op", "--depth", "1", "--limit", "20"])?;
    assert!(
        !wide_md.contains("|>"),
        ">8 callers must stay compact without guard windows:\n{wide_md}"
    );
    assert!(wide_md.lines().filter(|l| l.starts_with("- ")).count() == 9);
    Ok(())
}
