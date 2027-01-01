use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Command, Stdio},
};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
fn rpc(lines: &[Value]) -> Result<Vec<Value>> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_rustgraph"))
        .args(["mcp", "--readonly"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut input = child.stdin.take().ok_or("stdin")?;
    for line in lines {
        writeln!(input, "{line}")?;
    }
    drop(input);
    let out = child.wait_with_output()?;
    assert!(out.status.success());
    Ok(std::str::from_utf8(&out.stdout)?
        .lines()
        .map(serde_json::from_str)
        .collect::<serde_json::Result<_>>()?)
}
#[test]
fn oversized_ping_recovers() -> Result {
    let replies = rpc(&[
        json!({"jsonrpc":"2.0","method":"ping","id":1,"padding":"a".repeat(4*1024*1024)}),
        json!({"jsonrpc":"2.0","method":"ping","id":2}),
    ])?;
    assert_eq!(replies[0]["error"]["code"], -32600);
    assert_eq!(replies[1]["id"], 2);
    Ok(())
}
fn rejected(args: Value) -> Result {
    let replies = rpc(&[
        json!({"jsonrpc":"2.0","method":"tools/call","id":1,"params":{"name":"rustgraph_context_pack","arguments":args}}),
    ])?;
    assert_eq!(replies[0]["error"]["code"], -32602, "{replies:?}");
    Ok(())
}
#[test]
fn bounded_arguments() -> Result {
    rejected(json!({"symbols":vec!["a";257]}))?;
    rejected(json!({"query":"x".repeat(4097)}))
}
#[test]
fn reversed_range() -> Result {
    rejected(
        json!({"changes":[{"relPath":"lib.rs","kind":"modified","oldLineStart":5,"oldLineEnd":3,"newLineStart":1,"newLineEnd":2}]}),
    )
}
#[test]
fn reject_escaping_paths() -> Result {
    rejected(json!({"files":["sub/../../lib.rs"]}))
}
