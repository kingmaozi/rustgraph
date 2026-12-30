#![forbid(unsafe_code)]
fn main() -> std::process::ExitCode {
    match rustgraph_mcp::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("rustgraph: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}
