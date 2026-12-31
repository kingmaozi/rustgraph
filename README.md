# RustGraph

[简体中文](README.zh-CN.md)

Single-binary, 100% safe Rust code graph engine and MCP server for fast symbol search, call tracing, impact analysis, and bounded agent context packs. Zero network, zero telemetry, strict Git worktree overlay isolation.

## Highlights

- **Huge token savings (`-78%` to `-99.7%`)**: Replaces blind full-file and full-diff reading with graph-ranked, bounded context packs (`context_pack`, `blast_siblings`, `impact_diff`, `review_brief <= 4 KB`) and compact `format: "markdown"` across 11 of 12 MCP tools (`rustgraph_read_evidence` `-82.0%` / `5.6×`, 8 graph tools combined `-57.43%` / `2.35×`).
- **Minimal binary, disk, and RAM footprint**: Single `~30 MiB` Rust binary for all 15 languages (`~10 MiB` for core 6 languages via `t3-rustgraph` feature trimming) — `7×–11×` smaller than Node/Python/daemon alternatives with zero Node.js, Python, Docker, or local LLM/embedding runtime. `31–50 MiB` SQLite index on 550–600-file repos (`3.5×–7.3×` smaller), `11.0–12.6 MiB` resident CSR snapshot, `74–114 MiB` cold-index peak RSS (`~143–149 MiB` persistent MCP RSS — `14×–27×` less RAM), and a hard `90 MiB` multi-repo LRU pool guardrail.
- **Fast indexing, sub-millisecond hot queries, `< 5 ms` hooks**: `0.93 s` cold index on a 598-file monorepo (`16.5×` faster than `colbymchenry/codegraph`, `284×` faster than `CodeGraphContext`), `31–66 ms` single-file incremental sync, `5–13 ms` no-op sync; `4.63–36.2 µs` in-process CSR queries (`0.26–0.30 ms` persistent MCP P50, `3.47 ms` P50 MCP cold start) and `0.20–0.24 ms` P50 zero-write readonly hook open.
- **High-precision 15-language analysis & diff-aware bug catching**: Tree-sitter extraction for 15 languages (Rust, TypeScript/TSX, JavaScript, Python, Go, SQL, Shell, Swift, C, C++, PowerShell, Java, Kotlin, Objective-C, Zig) plus deterministic SQL DDL (8 optional feature combinations, default `lang-all`). `0.8837` raw / `0.9548` `--lang` F1 (`97.94%` recall) on the 35-task 6-language gold benchmark; `100.0%` recall / `0` false positives on the 44-case 4-language Wave 2 cross-file call fixture; automatic `git cat-file --batch` baseline diffing in `review_brief` with `0` comment-only false positives; 3-hop reverse-call + import-affinity `select_minimal_tests`.
- **100% safe Rust & strict Git worktree isolation**: `#![forbid(unsafe_code)]` in `rustgraph-mcp` and `t3-core`; `STRICT` SQLite (`schema_version = 3`, 12 `WITHOUT ROWID` auxiliary tables, `DELETE` journal with zero `-wal`/`-shm` residue, `auto_vacuum = INCREMENTAL`); zero-write readonly VFS (`t3_strict_ro`) with fail-closed WAL header protection; linked worktrees overlay the base scope without cross-worktree leakage.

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

## Measured Impact, Benchmarks & Footprint

All measurements below come from Release builds on Apple Silicon (macOS) in isolated temporary directories, recorded in [docs/BENCHMARK_VS_CODEGRAPH.md](docs/BENCHMARK_VS_CODEGRAPH.md) and [CHANGELOG.md](CHANGELOG.md). Latency tiers (in-process CSR, persistent MCP stdio, and fresh CLI subprocess) are reported separately so comparisons stay apples-to-apples.

### 1. Token & Context Savings (vs. Blind File / Diff Reading)

Measured on a real **553-file multi-language monorepo** (~13.9k symbols / ~89.9k edges) comparing exact on-disk character counts of full files / full diffs against RustGraph's bounded responses (token savings estimated at `3.5–4.0` chars/token):

| Workflow Scenario | Traditional Full-File / Diff Baseline | RustGraph Bounded Output | Reduction | Est. Tokens Saved / Call |
|---|---:|---:|---:|---:|
| Core feature localization (`context_pack` vs. 42 files) | 2,051,520 chars | **6,046 chars** | **-99.71%** | **~511k–584k** |
| Pre-edit blast radius & siblings (`blast_siblings` vs. 15 files) | 477,208 chars | **7,829 chars** | **-98.36%** | **~117k–134k** |
| Large 47-file PR impact (`impact_diff` vs. diff + 47 files) | 5,418,714 chars | **41,798 chars** | **-99.23%** | **~1.34M–1.54M** |
| Repo architecture onboarding (`architecture_slice`) | 184,256 chars | **5,900 chars** | **-96.80%** | **~45k–51k** |

On a smaller **29-file Rust repo** (~890 symbols / ~6.5k edges), the same primitives reduce context by **`-99.42%`** (`context_pack`), **`-99.18%`** (`blast_siblings`), **`-91.53%`** (`impact_diff`), and **`-42.98%`** (`architecture_slice`).

**Protocol & format compression (over JSON baselines):**

- `review_brief`: hard-capped at **`<= 4 KB`**, cutting prompt tokens by **`-82.4%` (`5.7×`)** while speeding up hot runs by `-54.2%` (`2.19×`) via single-invocation Git diff.
- `context_pack_v3`: signal ranking + zero-allocation `ByteCounter` tight budget fitting cuts prompt tokens by **`-78.2%` to `-83.1%`** (vs. uncompressed v2 / JSON) and lowers P50 latency by `-20.9%`.
- Compact `format: "markdown"` across **11/12 MCP & CLI tools**: `rustgraph_read_evidence` shrinks bytes by **`-82.0%` (`5.6×`)**; the 8 graph tools combined shrink bytes by **`-57.43%` (`2.35×`)**.
- `read_evidence_fair`: fair multi-file slicing increases slice coverage by **`9×`** within the same byte budget.

### 2. Disk Space, RAM & Binary Footprint

| Resource | RustGraph (Measured) | Comparison / Guardrail |
|---|---|---|
| **Binary size (all 15 languages, `lang-all`)** | **`~30 MiB`** (`29.97–30.13 MiB`) | **`7×–11×` smaller** than `CodeGraphContext` (`209.3 MB`), `colbymchenry/codegraph` (`297.9 MB`), `codebase-memory-mcp` (`336.3 MB`); zero Node/Python/Docker/LLM runtime |
| **Binary size (core 6 languages)** | **`~10 MiB`** (`10.16 MiB`) | `t3-rustgraph` with `--no-default-features` (Rust, TS/TSX, JS, Python, Go, SQL; 8 optional feature combinations) |
| **Disk index (`graph.sqlite`, ~30-file repo)** | **`1.5–3.5 MiB`** (`1.47–3.47 MiB`) | Measured on 29–33 file repos (423–892 symbols / 3.5k–6.5k edges) |
| **Disk index (`graph.sqlite`, 436–598 files)** | **`31–50 MiB`** (`~63 KB/file`, `~2.95 KB/symbol`) | 598-file repo: **`35.4 MB`** vs. `colbym` `124.5 MB` (**`3.5×`**), `codebase-memory-mcp` `208.5 MB` (**`5.9×`**), `CodeGraphContext` `256.9 MB` (**`7.3×`**); `DELETE` journal leaves **zero `-wal`/`-shm` files** |
| **Resident CSR RAM (`managed_bytes`)** | **`11.0–12.6 MiB`** (550–598-file repos) | Pure-safe flat string arena (`Intern`) + `u32` indexes (`-5.0%` vs. boxed strings); `12%–14%` of the `90 MiB` budget |
| **Multi-repo LRU memory guardrail** | **`77.9 MiB <= 90 MiB`** cap | 3 × 1,000-file repos (3,000 files / 180,000 symbols total) auto-evicted under the default `90 MiB` pool; resident `search` P95 stays `1.46 µs` |
| **Whole-process peak OS RSS** | **`74–114 MiB`** cold index · **`~143–149 MiB`** persistent MCP | **`14×–19×` less RAM** than `colbym` (`2,099 MB`), **`21×–27×` less** than `CodeGraphContext` (`3,061 MB`) |

**On-disk storage slimming mechanisms (`schema_version = 3`):**

- Dual-layer bundle/generated-output filtering + `.rustgraphignore` clears **`100%`** of bundle noise before indexing.
- `PRAGMA auto_vacuum = INCREMENTAL` + `prune` reclaims **`-34.7%`** of database size after cleanup.
- Compact worktree slots (`cg_worktrees`: `w1`, `w2`, …) + external-content FTS5 (`content='cg_symbols'`) + contentless-delete FTS5 (`content='', contentless_delete=1`) avoid duplicating symbol text across scopes.
- 12 auxiliary `STRICT` tables clustered with `WITHOUT ROWID` + partial `idx_cg_symbols_body_hash` (`WHERE body_hash <> ''`) cut DB size by **`-6.9%` to `-8.0%`** (and `Impact` P95 by `-20%`).
- Safe multi-language stdlib noise pruning cuts multi-language fixture total edges by **`-59.21%`** and DB size by **`-13.76%`**, while lifting self-repo `calls` resolution rate from `47.51% -> 54.67%` with `0` regressions on resolved edges.

### 3. Head-to-Head vs. Mainstream CodeGraph Tools

Measured on the same **598-file multi-language monorepo** snapshot (521 indexed source files / ~12.5k symbols / ~78.7k edges) and the **35-task 6-language gold benchmark** in isolated directories on Apple Silicon (macOS):

| Metric | **RustGraph** | `colbymchenry/codegraph 1.6.7` | `codebase-memory-mcp 0.13.0` | `CodeGraphContext 0.6.16` |
|---|---:|---:|---:|---:|
| **Cold index time** | **`0.93 s`** (`16.5×` / `3.5×` / `284×` faster) | `15.31 s` | `3.29 s` | `263.8 s` |
| **Single-file incremental** | **`31–66 ms`**¹ | `726 ms` | `3,532 ms` | `242.4 s` |
| **No-op sync** | **`5–13 ms`** (report / wall) | `371 ms` | `701 ms` | `235.1 s` |
| **`search` P50** (CSR / MCP / CLI)² | **`4.63 µs` / `0.30 ms` / `9.5 ms`** | `141 ms` | `710 ms` | `615 ms` |
| **`callers` P50** (CSR / MCP / CLI)² | **`23.7 µs` / `0.26 ms` / `18.9 ms`** | `147 ms` | `1,415 ms` | `614 ms` |
| **`impact` P50** (CSR / MCP / CLI)² | **`36.2 µs` / `0.27 ms` / `22.0 ms`** | `155 ms` | `703 ms` | `1,843 ms` |
| **Hook RO open / MCP cold start** | **`0.20–0.24 ms`** RO (zero writes) / **`3.47 ms`** MCP P50 | — | — | — |
| **Index size on disk** | **`35.4 MB`** | `124.5 MB` (`3.5×`) | `208.5 MB` (`5.9×`) | `256.9 MB` (`7.3×`) |
| **Peak OS RSS** | **`112.3 MB`** (CSR `11.0 MiB`; persistent MCP `~143–149 MiB`) | `2,099 MB` | `5.8 MB`³ | `3,061 MB` |
| **Distribution size** | **`~30 MiB`** (15 langs) / **`~10 MiB`** (6 langs) | `297.9 MB` | `336.3 MB` | `209.3 MB` |
| **35-task 6-lang gold F1** | **`0.8837`** raw / **`0.9548`** (`--lang`, `97.94%` R) | `0.5281` | `0.4904` | `0.2987` |

1. `31.1 ms` on a local function-body edit; `58 ms` report / `66.0 ms` wall in the 15-language Phase 1.6 run (`69.9 ms` for adding a new isolated function). On the 400-file fixture, R9 also cut cold index time by `-11.0%` and CSR build time by `-12.2%`.
2. Three latency tiers are listed separately without mixing: **CSR** = in-process resident CSR P50 on the 598-file snapshot (`callees` depth 2 is `0.79 µs`; standalone `rustgraph-mcp` hot CSR queries run in `0.07–0.23 ms`, `7.1%–21.1%` faster with flat arena + `u32` CSR); **MCP** = persistent stdio MCP end-to-end P50 on the 553-file multi-language monorepo; **CLI** = fresh OS subprocess wall-time P50 on the 598-file snapshot (same cold-process invocation model as the external tools).
3. `codebase-memory-mcp` uses a background daemon; `/usr/bin/time -l` measures only the CLI launcher process and excludes the daemon's RSS.

### 4. Accuracy, Bug-Catching & Worktree Safety

- **35-task 6-language gold benchmark (Go / TS / SQL / JS / Rust / Python)**: **`F1 = 0.8837`** raw (`29/35` perfect) and **`F1 = 0.9548`** with `--lang` (`97.94%` recall, **`30/35` perfect**, common 32 non-SQL tasks **`0.9655`**) — **`+35.6` to `+58.5` percentage points** ahead of `colbymchenry/codegraph` (`0.5281`), `codebase-memory-mcp` (`0.4904`), and `CodeGraphContext` (`0.2987`).
- **Wave 2 4-language cross-file call resolution**: On the 44-case high-difficulty Rust / TypeScript / Python / Go fixture (arbitrary workspaces, `pub use` re-exports, `#[path]`, `await`/`Promise<T>`, `tsconfig` paths, typed/union Python annotations, Go multi-value `:=` & same-package cross-file calls with cross-package isolation), recall rose from **`54.5% -> 100.0%`** and false positives dropped from **`6 -> 0`**.
- **Diff-aware `review_brief` bug catching**: Automatically loads in-memory baselines via single-process `git cat-file --batch` (up to 64 files, graceful non-git/unborn fallback) for true `SignatureChanged` / `Deleted` / `Renamed` detection and residual caller/contract-consumer recall — **`100%` recall** on 3 high-frequency escaped-bug classes, **`0` false positives** on comment/whitespace-only edits, and **`0%` leakage** of pre-existing noise.
- **Minimal test selection (`select_minimal_tests`)**: Combines 3-hop reverse call traversal (`direct_call > transitive_call > profile_coverage > test_import > module_or_stem`) with test-file import affinity to narrow test runs accurately.
- **Strict Git worktree isolation & zero-write safety**: Linked worktrees overlay the base scope via compact slots (`cg_worktrees`) with strict per-worktree deletion tombstones and zero cross-worktree/cross-project leakage; readonly hooks use `t3_strict_ro` (real SQLite `SHARED` locks, never `immutable=1`), macOS single-syscall `O_NOFOLLOW_ANY`, and a fail-closed 20-byte WAL header guard (`0.205 ms` P50 / `0.389 ms` P95 for `open_readonly_offline + project_skeleton`, well under the `< 5 ms` budget).
- **Honest scope boundary (structural vs. conceptual queries)**: Lexical/structural FTS5 achieves `100%` file-level Hit@5 on symbol/identifier queries, while purely conceptual cross-language queries are outside pure FTS5 by design; optional semantic-vector architecture remains strictly opt-in and off by default (see [docs/VECTOR_HYBRID_ANALYSIS.md](docs/VECTOR_HYBRID_ANALYSIS.md)).

Full methodology, per-phase evolution, and raw measurement tables live in [docs/BENCHMARK_VS_CODEGRAPH.md](docs/BENCHMARK_VS_CODEGRAPH.md).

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
