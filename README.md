# RustGraph

[简体中文](README.zh-CN.md)

Single-binary, 100% safe Rust code graph engine and MCP server for fast symbol search, call tracing, impact analysis, and bounded agent context packs. Zero network, zero telemetry, strict Git worktree overlay isolation.

## Highlights

- One binary, `rustgraph`: CLI plus a 12-tool stdio MCP Server, built with `#![forbid(unsafe_code)]` in the server and core crates; 11 of 12 tools support compact `format: "markdown"` (up to `-82.0%` byte/token reduction on `rustgraph_read_evidence`, `-57.43%` combined across the 8 graph tools).
- 15 languages via Tree-sitter (Rust, TypeScript/TSX, JavaScript, Python, Go, SQL, Shell, Swift, C, C++, PowerShell, Java, Kotlin, Objective-C, Zig) with deterministic SQL DDL extraction (8 optional language-feature combinations, default `lang-all`), Wave 2 4-language cross-file call resolution (`100.0%` recall and `0` false positives on the 44-case Rust/TS/Python/Go fixture), and safe stdlib noise pruning.
- Fast by measurement (Release build): `3.47 ms` P50 MCP cold start, `0.07–0.23 ms` resident CSR hot queries (flat string arena + `u32` indexes), and `0.20–0.24 ms` in-process readonly hook open with zero writes (budget `< 5 ms`).
- Bounded, diff-aware agent context: `review_brief` (hard-capped at `<= 4 KB`) automatically loads in-memory baselines via single-process `git cat-file --batch` for true `SignatureChanged` / `Deleted` / `Renamed` detection with zero comment-only false positives; `context_pack_v3` uses zero-allocation budget fitting (`-78.2% ~ -83.1%` prompt tokens); `select_minimal_tests` combines 3-hop reverse call traversal with test import affinity.
- On-disk SQLite storage (`schema_version = 3`): `STRICT` tables (12 auxiliary tables clustered with `WITHOUT ROWID`), `DELETE` journal, `auto_vacuum = INCREMENTAL`, and a zero-write readonly VFS (`t3_strict_ro`) with fail-closed WAL header protection; linked worktrees overlay the base scope without cross-worktree leakage.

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
rustgraph --root /path/to/repo search handle_request --limit 10 --format markdown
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
| `rustgraph_skeleton` | — | `max_modules`, `max_hubs`, `format` | Modules and hubs summary |
| `rustgraph_search` | `query` | `lang`, `kind`, `limit`, `format` | Find symbols by name |
| `rustgraph_callers` | `symbol` | `depth`, `limit`, `format` | Trace incoming calls |
| `rustgraph_callees` | `symbol` | `depth`, `limit`, `format` | Trace outgoing calls |
| `rustgraph_impact` | `symbol` | `depth`, `format` | Affected symbols and files |
| `rustgraph_blast_siblings` | `targets` | `depth`, `max_siblings`, `max_tests`, `format` | Impact, siblings, and tests |
| `rustgraph_context_pack` | — | `query`, `symbols`, `files`, `lang`, `budget_bytes`, `max_anchors`, `max_evidence`, `max_tests`, `format` | Bounded evidence pack |
| `rustgraph_read_evidence` | `refs` | `prev_stamps`, `max_total_bytes`, `max_bytes_per_snippet`, `format` | Read evidence snippets |
| `rustgraph_review_brief` | — | `changes`, `base_ref`, `budget_bytes`, `max_depth`, `max_tests`, `format` | Brief for a diff or ranges |
| `rustgraph_cochange_peers` | `paths` | `limit`, `format` | Frequently co-changed files |
| `rustgraph_select_tests` | `changed_files` | `max_tests`, `format` | Minimal test plan |

11 of 12 tools accept `format` (`markdown` or `json`): `rustgraph_context_pack` and `rustgraph_review_brief` default to `markdown`, while the other 9 (`rustgraph_skeleton`, `rustgraph_search`, `rustgraph_callers`, `rustgraph_callees`, `rustgraph_impact`, `rustgraph_blast_siblings`, `rustgraph_read_evidence`, `rustgraph_cochange_peers`, `rustgraph_select_tests`) default to `json` for backward compatibility. Lists (`targets`, `symbols`, `files`, `paths`, `changed_files`) take string arrays; `refs` takes evidence references returned by `rustgraph_context_pack`.

## CLI reference

```text
rustgraph [--root DIR] [--data-dir DIR] COMMAND
  mcp [--readonly]
  index | status | hook [--prompt TEXT]
  skeleton [--max-modules N] [--max-hubs N] [--format markdown|json]
  search QUERY [--lang LANG] [--kind KIND] [--limit N] [--format markdown|json]
  callers SYMBOL | callees SYMBOL [--depth N] [--limit N] [--format markdown|json]
  impact SYMBOL [--depth N] [--format markdown|json]
  blast-siblings --target T... [--depth N] [--max-siblings N] [--max-tests N] [--format markdown|json]
  cochange-peers --path P... [--limit N] [--format markdown|json]
  context-pack [--query Q] [--symbol S]... [--file F]... [--budget N] [--format markdown|json]
  review-brief [--base REF] [--changes-json JSON] [--budget N] [--format markdown|json]
  select-tests [--base REF] [--file F]... [--max-tests N] [--format markdown|json]
  --version, -V | --help, -h
```

Examples:

```bash
rustgraph --root /path/to/repo hook --prompt "fix login timeout"
rustgraph skeleton --max-modules 12 --format markdown
rustgraph search parse_config --lang rust --limit 10 --format markdown
rustgraph callers handle_request --depth 2 --format markdown
rustgraph callees handle_request --depth 2 --format markdown
rustgraph impact handle_request --depth 2 --format markdown
rustgraph blast-siblings --target handle_request --depth 2 --format markdown
rustgraph cochange-peers --path src/lib.rs --limit 10 --format markdown
rustgraph context-pack --symbol handle_request --budget 4096 --format markdown
rustgraph review-brief --base main --format markdown
rustgraph select-tests --base main --max-tests 10 --format markdown
rustgraph --root /path/to/repo mcp --readonly
```

## Performance

Release-build measurements on Apple Silicon (macOS). Cold start means the first MCP response in a fresh stdio process; hot queries run against the resident CSR snapshot in a persistent process; the hook figure is an in-process readonly open.

| Path | Result | Notes |
|---|---|---|
| MCP cold start | 3.47 ms P50 | First response, fresh stdio process |
| Resident CSR hot queries | 0.07–0.23 ms | Flat string arena + `u32` CSR (P50 faster by 7.1%–21.1%) |
| Hook readonly open | 0.20–0.24 ms | Single-syscall `O_NOFOLLOW_ANY`, zero writes; budget < 5 ms |
| `review_brief` | <= 4 KB | Prompt tokens -82.4%; auto `git cat-file --batch` baseline (0 comment FP); hot -54.2% |
| `context_pack_v3` | P50 -20.9% | Prompt tokens -78.2% ~ -83.1%; zero-alloc `ByteCounter` budget fit |
| Compact Markdown mode | up to -82.0% bytes | 11/12 MCP tools (`read_evidence` -82.0%, 8 graph tools -57.43%) |
| Call resolution & test select | 100.0% recall / 0 FP | 44-case 4-language fixture; 3-hop reverse call + import affinity |

Full methodology, raw tables, and prune/filter figures (database -34.7% after prune, bundle noise cleared 100%) live in [docs/BENCHMARK_VS_CODEGRAPH.md](docs/BENCHMARK_VS_CODEGRAPH.md).

## Workspace and storage

- `crates/t3-core` — pure-safe primitives (`SafePathGuard`, `FlockGuard`, `VerifiedProjectIdentity`, `WorktreeContext`, `ro_vfs`, `sha256_hex`, `T3Error` / `T3Result`); zero `unsafe`.
- `crates/t3-rustgraph` — the code graph engine: Tree-sitter extraction, SQLite store, query and context APIs.
- `crates/rustgraph-mcp` — the `rustgraph` binary: CLI plus stdio MCP Server.

Storage uses `STRICT` SQLite tables (`WITHOUT ROWID` on 12 auxiliary tables) with a `DELETE` journal, incremental vacuum, compact worktree slots in `cg_worktrees`, and FTS5 full-text search. Direct SQLite readers should follow the slot-resolution, `WITHOUT ROWID`, and `rowid` join guidance in [CHANGELOG.md](CHANGELOG.md).

## Documentation

- [docs/BENCHMARK_VS_CODEGRAPH.md](docs/BENCHMARK_VS_CODEGRAPH.md) — benchmark methodology and measured results.
- [docs/VECTOR_HYBRID_ANALYSIS.md](docs/VECTOR_HYBRID_ANALYSIS.md) — optional semantic-vector analysis (off by default).
- [docs/T3_HUB_INTEGRATION.md](docs/T3_HUB_INTEGRATION.md) — host embedding contract and storage paths.
- [CHANGELOG.md](CHANGELOG.md) — release notes and schema notes.

## License

Released under the MIT License. See [LICENSE](LICENSE).
