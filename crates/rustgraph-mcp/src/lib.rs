#![forbid(unsafe_code)]
mod cli;
mod diff;
mod format;
mod storage;
mod tools;
pub use cli::run;
use serde_json::{Value, json};
use std::io::{self, BufRead, Write};
use tools::Session;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}
fn reply(session: &mut Session, line: &[u8]) -> Option<Value> {
    let Ok(req) = serde_json::from_slice::<Value>(line) else {
        return Some(error(&Value::Null, -32700, "Parse error"));
    };
    let method = req.get("method").and_then(Value::as_str);
    let id = &req["id"];
    if req["jsonrpc"] != "2.0"
        || method.is_none()
        || !(id.is_string() || id.is_number() || id.is_null())
    {
        return Some(error(&Value::Null, -32600, "Invalid Request"));
    }
    req.get("id")?;
    let params = &req["params"];
    if req.get("params").is_some() && !params.is_object() {
        return Some(error(id, -32602, "Invalid params"));
    }
    let result = match method? {
        "initialize" => {
            json!({"protocolVersion":params["protocolVersion"].as_str().unwrap_or("2024-11-05"),"capabilities":{"tools":{}},"serverInfo":{"name":"rustgraph","version":env!("CARGO_PKG_VERSION")}})
        }
        "notifications/initialized" => return None,
        "ping" => json!({}),
        "tools/list" => tools::list(),
        "tools/call" => {
            let Some(name) = params["name"]
                .as_str()
                .and_then(|n| n.strip_prefix("rustgraph_"))
            else {
                return Some(error(id, -32602, "Invalid tool name"));
            };
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let args = match tools::validate(name, args) {
                Ok(a) => a,
                Err(e) => return Some(error(id, -32602, &e.to_string())),
            };
            let (failed, text) = match session.call(name, args) {
                Ok(s) => (false, s),
                Err(e) => (true, e.to_string()),
            };
            json!({"content":[{"type":"text","text":text}],"isError":failed})
        }
        _ => return Some(error(id, -32601, "Method not found")),
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}

fn serve(mut session: Session) -> Result<()> {
    let mut out = io::stdout().lock();
    for line in io::stdin().lock().split(b'\n') {
        let line = line?;
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        if let Some(response) = reply(&mut session, &line) {
            let text = serde_json::to_string(&response)
                .unwrap_or_else(|_| error(&response["id"], -32603, "Internal error").to_string());
            writeln!(out, "{text}")?;
            out.flush()?;
        }
    }
    Ok(())
}
