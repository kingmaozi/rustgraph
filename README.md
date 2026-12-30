# RustGraph

[简体中文](README.zh-CN.md)

Single-binary, 100% safe Rust code graph engine and MCP server for fast symbol search, call tracing, impact analysis, and bounded agent context packs. Zero network, zero telemetry, strict Git worktree overlay isolation.

## Highlights

- One binary, `rustgraph`: CLI plus a 12-tool stdio MCP Server, built with `#![forbid(unsafe_code)]` in the server and core crates.
- 15 languages via Tree-sitter (Rust, TypeScript/TSX, JavaScript, Python, Go, SQL, Shell, Swift, C, C++, PowerShell, Java, Kotlin, Objective-C, Zig) with deterministic SQL DDL extraction; 8 optional language-feature combinations, default `lang-all`.
- Fast by measurement (Release build): 3.72 ms P50 MCP cold start, 0.07-0.23 ms resident CSR hot queries, 0.244 ms in-process readonly hook open with zero writes (budget < 5 ms).
- Bounded context for agents: `review_brief` hard-capped at <= 4 KB; `context_pack_v3` cuts prompt tokens by 78.2% ~ 83.1% through signal ordering and tight budget fitting.
- On-disk SQLite storage with `STRICT` tables, `DELETE` journal, `auto_vacuum = INCREMENTAL`, and a zero-write readonly VFS; linked worktrees overlay the base scope without cross-worktree leakage.

## Install and build

Requires the Rust `1.100.1` toolchain pinned in `rust-toolchain.toml`.

```bash
cargo install --git https://github.com/kingmaozi/rustgraph rustgraph-mcp
```

Or build from source:

```bash
git clone https://github.com/kingmaozi/rustgraph.git
cd rustgraph
cargo build --release -p rustgraph-mcp
./target/release/rustgraph --version
```

## Quick start

Index a repository, then query it from the CLI:

```bash
rustgraph --root /path/to/repo index
rustgraph --root /path/to/repo status
rustgraph --root /path/to/repo search handle_request --limit 10
```

Data directory resolution, in order: `--data-dir` flag, then `RUSTGRAPH_DATA_DIR` env var, then `$XDG_CACHE_HOME/rustgraph`, then `$HOME/.cache/rustgraph`. Start the MCP server with `rustgraph mcp --root /path/to/repo` (add `--readonly` to serve queries without triggering sync).

## MCP client configuration

### Claude Code

```bash
claude mcp add rustgraph -- rustgraph mcp --root /path/to/repo
```

Project-scoped `.mcp.json`:

```json
{
  "mcpServers": {
    "rustgraph": {
      "command": "rustgraph",
      "args": ["mcp", "--root", "/path/to/repo"]
    }
  }
}
```

### Codex CLI

Add to `~/.codex/config.toml`:

```toml
[mcp_servers.rustgraph]
command = "rustgraph"
args = ["mcp", "--root", "/path/to/repo"]
```

### Cursor

Project-scoped `.cursor/mcp.json`:

```json
{
  "mcpServers": {
    "rustgraph": {
      "command": "rustgraph",
      "args": ["mcp", "--root", "/path/to/repo"]
    }
  }
}
```

### Generic MCP client

Any stdio MCP client can use the same shape; set `RUSTGRAPH_DATA_DIR` in `env` to pin the on-disk data directory:

```json
{
  "mcpServers": {
    "rustgraph": {
      "command": "rustgraph",
      "args": ["mcp", "--root", "/path/to/repo"],
      "env": { "RUSTGRAPH_DATA_DIR": "/path/to/rustgraph-data" }
    }
  }
}
```

## MCP tools

The server exposes 12 `rustgraph_*` tools over stdio JSON-RPC (`initialize`, `tools/list`, `tools/call`):

| Tool | Required | Optional | Purpose |
|---|---|---|---|
| `rustgraph_status` | — | `sync` | Index statistics |
| `rustgraph_skeleton` | — | `max_modules`, `max_hubs` | Modules and hubs summary |
| `rustgraph_search` | `query` | `lang`, `kind`, `limit` | Find symbols by name |
| `rustgraph_callers` | `symbol` | `depth`, `limit` | Trace incoming calls |
| `rustgraph_callees` | `symbol` | `depth`, `limit` | Trace outgoing calls |
| `rustgraph_impact` | `symbol` | `depth` | Affected symbols and files |
| `rustgraph_blast_siblings` | `targets` | `depth`, `max_siblings`, `max_tests` | Impact, siblings, and tests |
| `rustgraph_context_pack` | — | `query`, `symbols`, `files`, `lang`, `budget_bytes`, `max_anchors`, `max_evidence`, `max_tests`, `format` | Bounded evidence pack |
| `rustgraph_read_evidence` | `refs` | `prev_stamps`, `max_total_bytes`, `max_bytes_per_snippet` | Read evidence snippets |
| `rustgraph_review_brief` | — | `changes`, `base_ref`, `budget_bytes`, `max_depth`, `max_tests`, `format` | Brief for a diff or ranges |
| `rustgraph_cochange_peers` | `paths` | `limit` | Frequently co-changed files |
| `rustgraph_select_tests` | `changed_files` | `max_tests` | Minimal test plan |

`format` accepts `markdown` or `json` where present. Lists (`targets`, `symbols`, `files`, `paths`, `changed_files`) take string arrays; `refs` takes evidence references returned by `rustgraph_context_pack`.

## CLI reference

```text
rustgraph [--root DIR] [--data-dir DIR] COMMAND
  mcp [--readonly]
  index | status | hook [--prompt TEXT]
  search QUERY [--lang LANG] [--kind KIND] [--limit N]
  callers SYMBOL | callees SYMBOL [--depth N] [--limit N]
  impact SYMBOL [--depth N]
  context-pack [--query Q] [--symbol S]... [--file F]... [--budget N] [--format markdown|json]
  review-brief [--base REF] [--changes-json JSON] [--budget N] [--format markdown|json]
  select-tests [--base REF] [--file F]... [--max-tests N]
  --version, -V | --help, -h
```

Examples:

```bash
rustgraph --root /path/to/repo hook --prompt "fix login timeout"
rustgraph search parse_config --lang rust --limit 10
rustgraph callers handle_request --depth 2
rustgraph callees handle_request --depth 2
rustgraph impact handle_request --depth 2
rustgraph context-pack --symbol handle_request --budget 4096 --format markdown
rustgraph review-brief --base main --format markdown
rustgraph select-tests --base main --max-tests 10
rustgraph --root /path/to/repo mcp --readonly
```

## Performance

Release-build measurements on Apple Silicon (macOS). Cold start means the first MCP response in a fresh stdio process; hot queries run against the resident CSR snapshot in a persistent process; the hook figure is an in-process readonly open.

| Path | Result | Notes |
|---|---|---|
| MCP cold start | 3.72 ms P50 / 4.24 ms P95 | First response, fresh process |
| Resident CSR hot queries | 0.07-0.23 ms | Persistent process |
| Hook readonly open | 0.244 ms | Zero writes; budget < 5 ms |
| `review_brief` | <= 4 KB | Prompt tokens -82.4% |
| `context_pack_v3` | — | Prompt tokens -78.2% ~ -83.1% |

Full methodology, raw tables, and prune/filter figures (database -34.7% after prune, bundle noise cleared 100%) live in [docs/BENCHMARK_VS_CODEGRAPH.md](docs/BENCHMARK_VS_CODEGRAPH.md).

## Workspace and storage

- `crates/t3-core` — pure-safe primitives (`SafePathGuard`, `FlockGuard`, `VerifiedProjectIdentity`, `WorktreeContext`, `ro_vfs`, `sha256_hex`, `T3Error` / `T3Result`); zero `unsafe`.
- `crates/t3-rustgraph` — the code graph engine: Tree-sitter extraction, SQLite store, query and context APIs.
- `crates/rustgraph-mcp` — the `rustgraph` binary: CLI plus stdio MCP Server.

Storage uses `STRICT` SQLite tables with a `DELETE` journal, incremental vacuum, compact worktree slots in `cg_worktrees`, and FTS5 full-text search. Direct SQLite readers should follow the slot-resolution and `rowid` join guidance in [CHANGELOG.md](CHANGELOG.md).

## Documentation

- [docs/BENCHMARK_VS_CODEGRAPH.md](docs/BENCHMARK_VS_CODEGRAPH.md) — benchmark methodology and measured results.
- [docs/VECTOR_HYBRID_ANALYSIS.md](docs/VECTOR_HYBRID_ANALYSIS.md) — optional semantic-vector analysis (off by default).
- [docs/T3_HUB_INTEGRATION.md](docs/T3_HUB_INTEGRATION.md) — host embedding contract and storage paths.
- [CHANGELOG.md](CHANGELOG.md) — release notes and schema notes.

## License

Released under the MIT License. See [LICENSE](LICENSE).
