use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Output, Stdio},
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
        let path = std::env::temp_dir().join(format!("r29-search-{name}-{}", std::process::id()));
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
    fn cli(&self, args: &[&str]) -> Result<String> {
        let out = self.run(args)?;
        assert!(
            out.status.success(),
            "args={args:?} stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
        Ok(String::from_utf8(out.stdout)?)
    }
    fn mcp_raw(&self, request: Value) -> Result<Value> {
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
        Ok(serde_json::from_slice(&out.stdout)?)
    }
    fn mcp(&self, name: &str, args: Value) -> Result<String> {
        let reply = self.mcp_raw(json!({
            "jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":format!("rustgraph_{name}"),"arguments":args}
        }))?;
        assert_ne!(reply["result"]["isError"], true, "{reply}");
        Ok(reply["result"]["content"][0]["text"]
            .as_str()
            .ok_or("content")?
            .to_owned())
    }
    fn mcp_call(&self, name: &str, args: Value) -> Result<Value> {
        self.mcp_raw(json!({
            "jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":format!("rustgraph_{name}"),"arguments":args}
        }))
    }
}

fn base_repo(name: &str) -> Result<Repo> {
    let r = Repo::new(name)?;
    r.write(
        "a.rs",
        "pub fn alpha() {\n    let x = 1;\n    step();\n    step();\n    step();\n    step();\n    warn(\"NEEDLE_ONE\");\n    finish_alpha();\n}\n",
    )?;
    r.write("b.rs", "pub fn beta() {\n    warn(\"NEEDLE_TWO\");\n}\n")?;
    Ok(r)
}

/// Contiguous block of `N| code` / `N|> code` lines directly after a row.
fn window_block_bytes(md: &str) -> usize {
    let mut best = 0usize;
    let mut cur = 0usize;
    for line in md.lines() {
        let digits: usize = line.chars().take_while(char::is_ascii_digit).count();
        let numbered =
            digits > 0 && (line[digits..].starts_with('|') || line[digits..].starts_with("|>"));
        if numbered {
            cur += line.len() + 1;
            best = best.max(cur);
        } else {
            cur = 0;
        }
    }
    best.saturating_sub(1)
}

#[test]
fn auto_window_exact_range_and_center() -> Result {
    let r = base_repo("auto")?;
    let md = r.cli(&["search", "NEEDLE_ONE"])?;
    assert!(md.contains("match"), "{md}");
    assert!(md.contains("7|>     warn(\"NEEDLE_ONE\");"), "{md}");
    assert!(md.contains("2|     let x = 1;"), "{md}");
    assert!(md.contains("3|     step();"), "{md}");
    assert!(md.contains("9| }"), "{md}");
    assert!(
        !md.lines().any(|l| l.starts_with("1|")),
        "line 1 is outside ±5 of line 7: {md}"
    );
    assert!(window_block_bytes(&md) <= 600, "{md}");
    assert!(md.len() <= 12288, "{}", md.len());
    Ok(())
}

#[test]
fn many_results_and_pure_definitions_get_no_auto_window() -> Result {
    let r = base_repo("many")?;
    for i in 0..5 {
        r.write(
            &format!("m{i}.rs"),
            &format!("pub fn many_{i}() {{\n    warn(\"NEEDLE_MANY\");\n}}\n"),
        )?;
    }
    let md = r.cli(&["search", "NEEDLE_MANY"])?;
    assert!(!md.contains("|>"), "5 hits must not grow: {md}");
    assert_eq!(md.lines().count(), 5, "{md}");
    let def = r.cli(&["search", "alpha"])?;
    assert!(!def.contains("|>"), "pure definition must not grow: {def}");
    Ok(())
}

#[test]
fn context_switches_force_match_or_definition_windows() -> Result {
    let r = base_repo("switch")?;
    let off = r.cli(&["search", "NEEDLE_ONE", "--context", "0"])?;
    assert!(!off.contains("|>"), "{off}");
    let forced = r.cli(&["search", "alpha", "--context", "2"])?;
    assert!(forced.contains("1|> pub fn alpha() {"), "{forced}");
    assert!(forced.contains("3|     step();"), "{forced}");
    assert!(
        !forced.lines().any(|l| l.starts_with("4|")),
        "±2 around line 1 must stop at 3: {forced}"
    );
    let wide = r.cli(&["search", "NEEDLE_ONE", "--context", "1"])?;
    assert!(wide.contains("7|>"), "{wide}");
    assert!(
        !wide.lines().any(|l| l.starts_with("5|")),
        "±1 around line 7 must start at 6: {wide}"
    );
    for bad in [["11"], ["x"], ["-1"]] {
        let out = r.run(&["search", "alpha", "--context", bad[0]])?;
        assert!(!out.status.success(), "context {bad:?} must be rejected");
    }
    Ok(())
}

#[test]
fn long_hit_line_stays_centered_and_bounded() -> Result {
    let r = base_repo("long")?;
    let filler = "x".repeat(400);
    r.write(
        "c.rs",
        &format!(
            "pub fn gamma() {{\n    let s = \"{filler}CENTER_NEEDLE{filler}\";\n    use_it();\n}}\n"
        ),
    )?;
    let md = r.cli(&["search", "CENTER_NEEDLE"])?;
    assert!(md.contains("CENTER_NEEDLE"), "{md}");
    let hit_line = md
        .lines()
        .find(|l| l.contains("|>"))
        .ok_or("hit window line")?;
    assert!(hit_line.contains("CENTER_NEEDLE"), "centered: {hit_line}");
    assert!(window_block_bytes(&md) <= 600, "window over 600B: {md}");
    assert!(md.len() <= 12288, "{}", md.len());
    Ok(())
}

#[test]
fn cli_multi_dedup_limit_and_help() -> Result {
    let r = base_repo("multi")?;
    for level in [&["--help"][..], &["search", "--help"][..]] {
        let help = r.cli(level)?;
        assert!(
            help.contains("search QUERY... [--context N]"),
            "level {level:?} help must spell the search line: {help}"
        );
    }
    let md = r.cli(&["search", "NEEDLE_ONE", "NEEDLE_ONE", "alpha"])?;
    assert_eq!(md.matches("### Query: NEEDLE_ONE").count(), 1, "{md}");
    assert_eq!(md.matches("### Query: alpha").count(), 1, "{md}");
    assert!(
        md.find("### Query: NEEDLE_ONE").ok_or("first")?
            < md.find("### Query: alpha").ok_or("second")?,
        "order preserved: {md}"
    );
    assert!(md.contains("7|>"), "per-query auto window: {md}");
    assert!(md.len() <= 12288, "{}", md.len());
    let nine: Vec<String> = (0..9).map(|i| format!("word{i}")).collect();
    let mut args: Vec<&str> = vec!["search"];
    args.extend(nine.iter().map(String::as_str));
    let out = r.run(&args)?;
    assert!(!out.status.success(), "9 queries must be rejected");
    Ok(())
}

#[test]
fn mcp_schema_batch_fallback_and_json() -> Result {
    let r = base_repo("mcp")?;
    let list = r.mcp_raw(json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}))?;
    let tools = list["result"]["tools"].as_array().ok_or("tools")?;
    assert_eq!(tools.len(), 12, "still 12 tools");
    let search = tools
        .iter()
        .find(|t| t["name"] == "rustgraph_search")
        .ok_or("search tool")?;
    let props = &search["inputSchema"]["properties"];
    assert!(props.get("queries").is_some(), "queries schema: {props}");
    assert!(
        props.get("contextLines").is_some(),
        "contextLines schema: {props}"
    );
    assert!(props.get("query").is_some(), "query retained: {props}");

    let batch = r.mcp("search", json!({"queries":["NEEDLE_ONE","alpha"]}))?;
    assert_eq!(batch.matches("### Query: NEEDLE_ONE").count(), 1, "{batch}");
    assert_eq!(batch.matches("### Query: alpha").count(), 1, "{batch}");

    let fallback = r.mcp("search", json!({"queries":[],"query":"NEEDLE_ONE"}))?;
    assert!(
        fallback.contains("7|>"),
        "empty queries falls back: {fallback}"
    );
    assert!(!fallback.contains("### Query:"), "single query: {fallback}");

    let forced = r.mcp("search", json!({"query":"alpha","contextLines":2}))?;
    assert!(forced.contains("1|> pub fn alpha() {"), "{forced}");

    for bad in [
        json!({"queries":["a","b","c","d","e","f","g","h","i"]}),
        json!({"query":"alpha","contextLines":11}),
        json!({"queries":[""]}),
    ] {
        let reply = r.mcp_call("search", bad)?;
        assert_eq!(reply["result"]["isError"], true, "must reject: {reply}");
    }

    let single: Value =
        serde_json::from_str(&r.mcp("search", json!({"query":"NEEDLE_ONE","format":"json"}))?)?;
    let merged: Value = serde_json::from_str(&r.mcp(
        "search",
        json!({"queries":["NEEDLE_ONE","beta"],"format":"json"}),
    )?)?;
    let beta: Value =
        serde_json::from_str(&r.mcp("search", json!({"query":"beta","format":"json"}))?)?;
    let mut expect = single.as_array().ok_or("single array")?.clone();
    expect.extend(beta.as_array().ok_or("beta array")?.iter().cloned());
    assert_eq!(merged, Value::Array(expect), "flat merged JSON in order");
    for hit in merged.as_array().ok_or("merged")? {
        let obj = hit.as_object().ok_or("hit object")?;
        assert!(
            !obj.contains_key("window") && !obj.contains_key("contextLines"),
            "no new JSON fields: {obj:?}"
        );
    }
    let bodied: Value = serde_json::from_str(&r.mcp(
        "search",
        json!({"query":"NEEDLE_ONE","withBody":true,"format":"json"}),
    )?)?;
    assert_eq!(
        bodied
            .as_object()
            .ok_or("bodied")?
            .keys()
            .collect::<Vec<_>>(),
        ["hits", "inlineSnippets"],
        "withBody JSON shape unchanged: {bodied}"
    );
    Ok(())
}

/// Byte length of every contiguous numbered window block, in order.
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

/// Total window charge when each block also pays its leading newline.
fn window_charge(md: &str) -> usize {
    window_blocks(md).iter().map(|b| b + 1).sum()
}

fn long_fn(name: &str, token: &str) -> String {
    let filler = format!("    let s = \"{}\";\n", "y".repeat(80));
    format!(
        "pub fn {name}() {{\n{filler}{filler}{filler}{filler}    warn(\"{token}\");\n    use_it();\n{filler}{filler}{filler}{filler}{filler}}}\n"
    )
}

#[test]
fn r1_single_four_windows_charge_includes_leading_newlines() -> Result {
    let r = Repo::new("r1single")?;
    for i in 0..4 {
        r.write(
            &format!("s{i}.rs"),
            &long_fn(&format!("solo_{i}"), "SOLE_TOKEN"),
        )?;
    }
    let md = r.cli(&["search", "SOLE_TOKEN"])?;
    let off = r.cli(&["search", "SOLE_TOKEN", "--context", "0"])?;
    assert_eq!(
        md.lines().filter(|l| l.starts_with("- ")).count(),
        4,
        "{md}"
    );
    let blocks = window_blocks(&md);
    assert_eq!(blocks.len(), 4, "one window per hit: {md}");
    assert!(blocks.iter().all(|b| *b <= 599), "body cap 599: {blocks:?}");
    assert!(
        window_charge(&md) <= 2400,
        "charge incl leading newlines {} > 2400",
        window_charge(&md)
    );
    assert!(
        md.len().saturating_sub(off.len()) <= 2400,
        "added {}B over context0",
        md.len().saturating_sub(off.len())
    );
    Ok(())
}

#[test]
fn r1_multi_context5_windows_share_one_budget() -> Result {
    let r = Repo::new("r1multi8")?;
    let mut args: Vec<&str> = vec!["search"];
    let mut words = Vec::new();
    for i in 0..8 {
        words.push(format!("MULTI_{i}"));
        r.write(
            &format!("w{i}.rs"),
            &long_fn(&format!("multi_{i}"), &format!("MULTI_{i}")),
        )?;
    }
    args.extend(words.iter().map(String::as_str));
    args.extend(["--context", "5"]);
    let md = r.cli(&args)?;
    for w in &words {
        assert_eq!(
            md.matches(&format!("### Query: {w}")).count(),
            1,
            "{w}: {md}"
        );
    }
    for section in md.split("### Query:").skip(1) {
        assert!(
            section.contains("|>"),
            "each word keeps a window: {section}"
        );
    }
    let blocks = window_blocks(&md);
    assert!(blocks.iter().all(|b| *b <= 599), "body cap 599: {blocks:?}");
    assert!(
        window_charge(&md) <= 2400,
        "whole-request charge {} > 2400",
        window_charge(&md)
    );
    assert!(md.len() <= 12288, "stdout incl CLI newline: {}", md.len());
    Ok(())
}

#[test]
fn r1_multi_five_windows_all_shown_when_they_fit() -> Result {
    let r = Repo::new("r1five")?;
    for (file, name, token) in [
        ("f0.rs", "five_a", "FIVE_ONE"),
        ("f1.rs", "five_b", "FIVE_ONE"),
        ("f2.rs", "five_c", "FIVE_TWO"),
        ("f3.rs", "five_d", "FIVE_THREE"),
        ("f4.rs", "five_e", "FIVE_FOUR"),
    ] {
        r.write(
            file,
            &format!("pub fn {name}() {{\n    warn(\"{token}\");\n}}\n"),
        )?;
    }
    let md = r.cli(&["search", "FIVE_ONE", "FIVE_TWO", "FIVE_THREE", "FIVE_FOUR"])?;
    assert_eq!(
        md.lines().filter(|l| l.contains("|>")).count(),
        5,
        "all five fitting windows shown: {md}"
    );
    assert!(window_charge(&md) <= 2400, "{}", window_charge(&md));
    Ok(())
}

fn body_repo(name: &str) -> Result<Repo> {
    let r = Repo::new(name)?;
    for i in 0..8 {
        let filler = "    step();\n".repeat(30);
        r.write(
            &format!("b{i}.rs"),
            &format!("pub fn body_{i}() {{\n    step(\"BODYMARK_{i}\");\n{filler}}}\n"),
        )?;
    }
    Ok(r)
}

#[test]
fn r1_multi_with_body_json_shares_two_bodies_and_6kib() -> Result {
    let r = body_repo("r1bodies")?;
    let queries: Vec<String> = (0..8).map(|i| format!("BODYMARK_{i}")).collect();
    let report: Value = serde_json::from_str(&r.mcp(
        "search",
        json!({"queries":&queries,"withBody":true,"format":"json"}),
    )?)?;
    let hits = report["hits"].as_array().ok_or("hits")?;
    let files: std::collections::HashSet<&str> =
        hits.iter().filter_map(|h| h["relPath"].as_str()).collect();
    for i in 0..8 {
        assert!(
            files.contains(format!("b{i}.rs").as_str()),
            "hits for b{i}.rs: {report}"
        );
    }
    let snippets = report["inlineSnippets"].as_array().ok_or("snippets")?;
    assert!(snippets.len() <= 2, "shared body cap: {}", snippets.len());
    let bytes = serde_json::to_string(snippets)?.len();
    assert!(bytes <= 6144, "shared 6KiB cap: {bytes}");
    Ok(())
}

#[test]
fn r1_multi_with_body_markdown_shares_two_bodies() -> Result {
    let r = body_repo("r1bodymd")?;
    let words: Vec<String> = (0..8).map(|i| format!("BODYMARK_{i}")).collect();
    let mut args: Vec<&str> = vec!["search"];
    args.extend(words.iter().map(String::as_str));
    args.push("--with-body");
    let md = r.cli(&args)?;
    for w in &words {
        assert_eq!(
            md.matches(&format!("### Query: {w}")).count(),
            1,
            "{w}: {md}"
        );
    }
    assert!(
        md.matches("[ok]").count() <= 2,
        "shared bodies in markdown: {}",
        md.matches("[ok]").count()
    );
    assert!(md.len() <= 12288, "stdout {}B", md.len());
    Ok(())
}

#[test]
fn r1_long_headings_keep_every_section() -> Result {
    let r = base_repo("r1longhead")?;
    let words: Vec<String> = ["a", "b", "c"]
        .iter()
        .map(|suffix| format!("{}{suffix}", "0".repeat(4093)))
        .collect();
    let md = r.cli(&[
        "search",
        words[0].as_str(),
        words[1].as_str(),
        words[2].as_str(),
    ])?;
    assert!(
        md.len() <= 12288,
        "stdout incl trailing newline: {}",
        md.len()
    );
    assert_eq!(md.matches("### Query:").count(), 3, "{md}");
    assert_eq!(md.matches("### Query: 0000").count(), 3, "{md}");
    assert_eq!(md.matches("No symbols found.").count(), 3, "{md}");
    for line in md.lines().filter(|l| l.starts_with("### Query:")) {
        assert!(!line.contains('\r'), "single-line heading: {line}");
    }
    let words2: Vec<String> = ["a", "b", "c"]
        .iter()
        .enumerate()
        .map(|(i, suffix)| format!("{}{suffix}", "0".repeat(4065 + usize::from(i == 2))))
        .collect();
    let md2 = r.cli(&[
        "search",
        words2[0].as_str(),
        words2[1].as_str(),
        words2[2].as_str(),
    ])?;
    assert!(md2.len() <= 12288, "stdout {}", md2.len());
    assert_eq!(md2.matches("### Query:").count(), 3, "{md2}");
    assert_eq!(md2.matches("No symbols found.").count(), 3, "{md2}");
    let text = r.mcp("search", json!({"queries":&words}))?;
    assert!(text.len() <= 12288, "mcp text {}", text.len());
    assert_eq!(text.matches("### Query:").count(), 3, "{text}");
    assert_eq!(text.matches("No symbols found.").count(), 3, "{text}");
    Ok(())
}

#[test]
fn r1_raw_query_limit_applies_before_dedup() -> Result {
    let r = base_repo("r1raw")?;
    let nine: Vec<&str> = vec!["alpha"; 9];
    let mut args: Vec<&str> = vec!["search"];
    args.extend(&nine);
    let out = r.run(&args)?;
    assert!(
        !out.status.success(),
        "9 raw identical CLI words must be rejected"
    );
    let eight: Vec<&str> = vec!["alpha"; 8];
    let mut args: Vec<&str> = vec!["search"];
    args.extend(&eight);
    let md = r.cli(&args)?;
    assert!(
        !md.contains("### Query:"),
        "8 identical dedup to single: {md}"
    );
    let reply = r.mcp_call("search", json!({"queries": vec!["alpha"; 9]}))?;
    assert_eq!(
        reply["result"]["isError"], true,
        "9 raw MCP queries: {reply}"
    );
    let ok = r.mcp("search", json!({"queries": vec!["alpha"; 8]}))?;
    assert!(
        !ok.contains("### Query:"),
        "8 identical dedup to single: {ok}"
    );
    let fallback = r.mcp("search", json!({"queries":[],"query":"NEEDLE_ONE"}))?;
    assert!(
        fallback.contains("7|>"),
        "empty queries still falls back: {fallback}"
    );
    Ok(())
}

#[test]
fn release_multi_with_body_keeps_short_bodies_after_long_list() -> Result {
    let r = Repo::new("relfix")?;
    for i in 0..18 {
        r.write(
            &format!("deeply/nested/module/path/file_name_number_{i:02}.rs"),
            &format!("pub fn hit_{i}() {{\n    warn(\"MANY_FIRST\");\n}}\n"),
        )?;
    }
    let mut words: Vec<String> = vec!["MANY_FIRST".to_string()];
    for i in 0..7 {
        r.write(
            &format!("other_{i}.rs"),
            &format!("pub fn other_{i}() {{\n    warn(\"OTHER_{i}\");\n}}\n"),
        )?;
        words.push(format!("OTHER_{i}"));
    }
    let mut args: Vec<&str> = vec!["search"];
    args.extend(words.iter().map(String::as_str));
    args.push("--with-body");
    let md = r.cli(&args)?;
    assert!(
        md.len() <= 12288,
        "strict stdout incl newline: {}",
        md.len()
    );
    for w in &words {
        assert_eq!(
            md.matches(&format!("### Query: {w}")).count(),
            1,
            "{w}: {md}"
        );
    }
    let first = md
        .split("### Query: MANY_FIRST")
        .nth(1)
        .ok_or("first section")?
        .split("### Query:")
        .next()
        .ok_or("first section end")?;
    assert!(
        first.lines().filter(|l| l.starts_with("- ")).count() >= 1,
        "list keeps at least one readable row: {first}"
    );
    assert_eq!(
        first.matches("[ok]").count(),
        2,
        "both short bodies: {first}"
    );
    assert_eq!(
        first.matches("1| pub fn hit_").count(),
        2,
        "both bodies show real numbered code: {first}"
    );
    let lines: Vec<&str> = first.lines().collect();
    for (idx, line) in lines.iter().enumerate() {
        if line.starts_with("### ") && line.contains("[ok]") {
            let has_code = lines[idx..].iter().skip(1).take(8).any(|l| {
                let d: usize = l.chars().take_while(char::is_ascii_digit).count();
                d > 0 && l[d..].starts_with('|')
            });
            assert!(has_code, "snippet heading must be followed by code: {line}");
        }
    }
    assert_eq!(md.matches("[ok]").count(), 2, "shared cap: {md}");
    Ok(())
}
