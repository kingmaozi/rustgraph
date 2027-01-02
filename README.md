<p align="center">
  <img src="assets/logo.svg" alt="RustGraph MCP Logo" width="108" height="108" />
</p>

# RustGraph

[![CI](https://github.com/kingmaozi/rustgraph/actions/workflows/ci.yml/badge.svg)](https://github.com/kingmaozi/rustgraph/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Release](https://img.shields.io/badge/Release-v0.10.0-brightgreen.svg)](https://github.com/kingmaozi/rustgraph/releases/tag/v0.10.0)
![Rust: 100% Safe](https://img.shields.io/badge/Rust-100%25%20Safe-orange.svg)
![15 Languages](https://img.shields.io/badge/Languages-15-informational.svg)
![Zero Network](https://img.shields.io/badge/Network-Zero%20%2F%20Local--Only-success.svg)

**English** | [简体中文](README.zh-CN.md) | [日本語](README.ja.md) | [한국어](README.ko.md) | [Español](README.es.md)

Stop letting AI coding agents burn through your quota by firing blind `grep` storms and reading dozens of whole source files on large repos. RustGraph is a single-binary, 100% safe Rust local code graph engine and MCP server — 15 languages, zero network, zero telemetry, and strict Git worktree isolation.

<p align="center"><img src="assets/benchmark-overview-en.png" alt="RustGraph v0.10.0 benchmark overview: -46.3% total tokens, -21.6% faster fixes, 24/24 first-try passes, and 20.3x faster symbol search" width="100%" /></p>

## Why RustGraph?

| Dimension | Without Graph (Blind `grep` / Full-File Reads) | With RustGraph v0.10.0 |
|---|---|---|
| **Bug-Fix Token Burn & Rate Limits** | Reads whole files blindly (`12.80M` total tokens, `228` blind native read/search calls), burning quotas and hitting rate limits | **`-46.3%`** total tokens (`6.88M`), **`-35.8%`** uncached input tokens, and **`-84.2%`** fewer blind reads/greps (`36` calls) |
| **End-to-End Speed & First-Try Fixes** | Slow multi-turn file flipping (`1,035 s` cumulative) that easily misses indirect callers | **`-21.6%` faster** (`812 s`, still **`-16.0%`** incl. cold index) + **`24/24` first-try fixes** (`140/140` offline regression tests pass) |
| **Cross-File Callers, Blast Radius & Diff Review** | Raw `grep` misses cross-file call chains, re-exports, and linked Git worktree isolation | **`26.4 ms`** symbol search, **`< 5 ms`** zero-write readonly hook (`0.20–0.24 ms` in-process), exact callers/siblings & diff-aware `review_brief` |
| **Footprint, Languages & Privacy** | Heavy Node/Python/Docker/local-LLM daemons (`209–336 MB` dist, `2–3 GB` RAM) | Single **`~30 MiB`** safe Rust binary (`~10 MiB` core 6 langs), **`46.7 MiB`** MCP RSS, 15 languages, zero network & zero telemetry |

## Quick Install & 1-Line MCP Setup

### Install

Download prebuilt `macOS arm64` / `Linux x86_64` binaries from [GitHub Releases](https://github.com/kingmaozi/rustgraph/releases) and verify checksums against `SHA256SUMS.txt`.

Or install via Cargo (requires the Rust `1.100.1` toolchain pinned in `rust-toolchain.toml`):

```bash
cargo install --git https://github.com/kingmaozi/rustgraph rustgraph-mcp
```

Or build directly from source:

```bash
git clone https://github.com/kingmaozi/rustgraph.git
cd rustgraph
cargo build --release -p rustgraph-mcp
./target/release/rustgraph --version
```

### 1-Line MCP Client Setup

#### Claude Code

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

#### Codex CLI

Add to `~/.codex/config.toml`:

```toml
[mcp_servers.rustgraph]
command = "rustgraph"
args = ["mcp", "--root", "/path/to/repo"]
```

#### Cursor

Add to project-scoped `.cursor/mcp.json`:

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

#### Google Antigravity (AGY)

Add to `~/.gemini/config/mcp_config.json` (or open **Plugins → Installed → MCP Servers → Copy Config File Path** in Antigravity App):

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

Run `/mcp` in the Antigravity CLI to verify or reload the mounted server.

#### Muse Code

Register with one command (writes globally to `~/.config/muse/settings.json`; pass `--project` for `<repo>/.mcp.json`):

```bash
# User-global (~/.config/muse/settings.json)
muse mcp add rustgraph -- rustgraph mcp --root /path/to/repo

# Project-scoped (<repo>/.mcp.json)
muse mcp add rustgraph --project -- rustgraph mcp --root /path/to/repo
```

#### Generic Stdio MCP Client

Any stdio MCP client uses the same schema; set `RUSTGRAPH_DATA_DIR` in `env` to pin the index directory:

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

### Try It on Your Own Repo in 10 Seconds

Don't take README numbers on faith — run these 3 commands on any repo you own to check real wall-clock index speed, database size, and diff-aware output:

```bash
time rustgraph --root /path/to/your-repo index
rustgraph --root /path/to/your-repo status
rustgraph --root /path/to/your-repo review-brief --base HEAD --format markdown
```

Data directory resolution order: `--data-dir` flag → `RUSTGRAPH_DATA_DIR` env var → `$XDG_CACHE_HOME/rustgraph` → `$HOME/.cache/rustgraph`. Add `--readonly` to `rustgraph mcp --root /path/to/repo --readonly` to serve queries without triggering sync writes.

## Architecture at a Glance

```mermaid
flowchart LR
    S["15 Languages (Tree-sitter + SQL DDL)"]
    DB["STRICT SQLite (schema_version=3) + graph.csr.bin"]
    RO["Zero-Write VFS (t3_strict_ro) & Git Worktree Overlay"]
    OUT["12 MCP Tools & CLI (Compact Markdown Default)"]
    S --> DB
    DB --> RO
    RO --> OUT
```

RustGraph is organized as a focused 3-crate Cargo workspace:

- `crates/t3-core` — pure-safe primitives (`#![forbid(unsafe_code)]`): `SafePathGuard`, `FlockGuard`, `VerifiedProjectIdentity`, `WorktreeContext`, `ro_vfs`, `sha256_hex`, `T3Error` / `T3Result`.
- `crates/t3-rustgraph` — the 15-language static code graph engine: Tree-sitter extraction (Rust, TypeScript/TSX, JavaScript, Python, Go, SQL, Shell, Swift, C, C++, PowerShell, Java, Kotlin, Objective-C, Zig), deterministic SQL DDL parsing, `STRICT` SQLite store, binary CSR cache, ranking, and bounded context builders.
- `crates/rustgraph-mcp` — the single `rustgraph` binary (`#![forbid(unsafe_code)]`): CLI and stdio JSON-RPC MCP server.

Storage uses `STRICT` SQLite (`schema_version = 3`, 12 `WITHOUT ROWID` auxiliary tables, `DELETE` journal with zero `-wal`/`-shm` residue, `auto_vacuum = INCREMENTAL`) plus a disposable generation-bound binary CSR sidecar (`graph.csr.bin`, pure-safe checked decode; SQLite remains authoritative). Multi-repo resident memory is tuned via `RUSTGRAPH_RESIDENT_BUDGET_MB` (default `64 MiB`, clamped `16..=512 MiB` managed pool bytes, not a hard process-RSS cap).

## 12 MCP Tools & CLI Reference

### MCP Tools

All 12 `rustgraph_*` tools are exposed over stdio JSON-RPC (`initialize`, `tools/list`, `tools/call`):

| Tool | Required | Optional | Purpose |
|---|---|---|---|
| `rustgraph_status` | — | `sync`, `format` | Index statistics |
| `rustgraph_skeleton` | — | `max_modules`, `max_hubs`, `format` | Modules and hubs summary |
| `rustgraph_search` | `query` or `queries` (max 8) | `lang`, `kind`, `limit`, `context_lines` (`0..10`), `with_body`, `format` | Find symbols/literals; batch up to 8 queries on one snapshot, auto ±5-line windows for low-fanout hits |
| `rustgraph_callers` | `symbol` | `depth`, `limit`, `format` | Trace incoming calls |
| `rustgraph_callees` | `symbol` | `depth`, `limit`, `format` | Trace outgoing calls |
| `rustgraph_impact` | `symbol` | `depth`, `format` | Affected symbols and files |
| `rustgraph_blast_siblings` | `targets` | `depth`, `max_siblings`, `max_tests`, `format` | Impact, siblings, and tests |
| `rustgraph_context_pack` | — | `query`, `symbols`, `files`, `changes`, `base_ref`, `include_diff`, `inline_snippets`, `lang`, `budget_bytes`, `max_anchors`, `max_evidence`, `max_tests`, `format` | Bounded evidence pack (diff-aware; up to 4 bodies + 1 caller inline by default, set `inline_snippets:false` to disable) |
| `rustgraph_read_evidence` | `refs` | `prev_stamps`, `max_total_bytes` (default `32768`), `max_bytes_per_snippet` (default `16384`), `format` | Read evidence snippets; batch multiple refs in one call |
| `rustgraph_review_brief` | — | `changes`, `base_ref`, `budget_bytes` (default `12288`; use `4096` for `<= 4 KB`), `inline_snippets`, `max_depth`, `max_tests`, `format` | Brief for a diff or ranges, with `-old/+new` hunks and Top-K callers/guards at ±6 lines |
| `rustgraph_cochange_peers` | `paths` | `limit`, `format` | Frequently co-changed files |
| `rustgraph_select_tests` | At least one of: `changed_files`, `changes`, `base_ref`, `include_diff=true` | `max_tests`, `format` (plus any additional diff/file inputs) | Minimal test plan (diff inputs include obligation coverage) |

All 12 MCP tools default to **compact Markdown** (cutting combined payload **`-55.07%`** vs. JSON across 11 query tools; pass `"format": "json"` for structured JSON, while CLI `status`/`index`/`hook` keep default JSON for script compatibility). List arguments accept single strings or arrays with forgiving parameter aliases (`relPath`/`path`, `files`/`paths`, `target`, short-form `changes[]`). `refs` supports `"path:42"` / `"path:L10-L40"` shorthand and live range reads without `fileSha`, while any out-of-workspace `projectRoot` is rejected `100%` of the time.

### CLI Reference

```text
rustgraph [--readonly] [--root DIR] [--data-dir DIR] COMMAND
  mcp [--readonly]
  index | status [--format json|markdown] | hook [--prompt TEXT]
  skeleton [--max-modules N] [--max-hubs N] [--format markdown|json]
  search QUERY... [--context N] [--with-body] [--lang LANG] [--kind KIND] [--limit N] [--format markdown|json]
  callers SYMBOL | callees SYMBOL [--depth N] [--limit N] [--format markdown|json]
  impact SYMBOL [--depth N] [--format markdown|json]
  blast-siblings --target T... [--depth N] [--max-siblings N] [--max-tests N] [--format markdown|json]
  cochange-peers --path P... [--limit N] [--format markdown|json]
  context-pack [--snippets | --no-snippets] [--diff] [--base REF] [--changes-json JSON] [--query Q] [--symbol S]... [--file F]... [--budget N] [--format markdown|json]
  review-brief [--snippets | --no-snippets] [--base REF] [--changes-json JSON] [--budget N] [--format markdown|json]
  select-tests [--diff] [--base REF] [--changes-json JSON] [--file F]... [--max-tests N] [--format markdown|json]
  read-evidence <REF>... [--ref REF]... [--max-bytes N] [--max-per-snippet N] [--format markdown|json]
  --version, -V | --help, -h
```

Common examples:

```bash
rustgraph --root /path/to/repo search parse_config handle_request --context 5 --format markdown
rustgraph context-pack --diff --budget 4096 --format markdown
rustgraph review-brief --base main --format markdown
rustgraph select-tests --diff --max-tests 10 --format markdown
rustgraph read-evidence src/lib.rs:10-40 src/main.rs:1-20 --format markdown
RUSTGRAPH_RESIDENT_BUDGET_MB=128 rustgraph --root /path/to/repo mcp --readonly
```

## Measured Benchmarks & 11-Release Evolution

All measurements come from **Apple Silicon (macOS) Release builds** in isolated temporary directories with **zero slow-sample filtering**. Latency tiers — **in-process resident CSR** (`µs`), **persistent stdio MCP** (`ms`), and **fresh cold CLI subprocess** (`ms`) — are always reported separately and never mixed.

### 1. Real-Repository AI Bug-Fixing & Audit Paired Benchmark (v0.10.0 vs. No Graph)

Evaluated across **72 paired real-repository runs across 4 coding agents** (24 bug-fixing runs: 6 real bugs × 4 agents + 48 investigation/audit runs):

| Metric | No Graph Baseline | With RustGraph v0.10.0 | Net Impact |
|---|---:|---:|---|
| **Bug-fix first-try pass rate (24 paired runs)** | Baseline (no graph) | **`24/24`** (`140/140` offline regression tests pass) | Verified first-try fixes |
| **Bug-fix total tokens (24 runs)** | `12.80M` | **`6.88M`** | **`-46.3%`** |
| **Bug-fix uncached input tokens (24 runs)** | `1.14M` | **`0.73M`** | **`-35.8%`** |
| **Bug-fix cumulative wall time (24 runs)** | `1,035 s` | **`812 s`** | **`-21.6%`** (**`-16.0%`** incl. cold index) |
| **Blind native file-read / grep calls (24 runs)** | `228` | **`36`** | **`-84.2%`** |
| **Combined 72 paired runs (24 fix + 48 audit)** | `56/72` pass | **`57/72` pass** | Total tokens **`-33.1%`**, wall time **`-11.3%`** |
| **Complex multi-file audit P95 tail latency** | Baseline P95 | Reduced tail | **`-30.0%`** P95 tail latency |

> **Honest trade-off disclosure:** In strictly read-only multi-file blind reviews, relying solely on compressed graph summaries without calling `read_evidence` to inspect full control-flow guards can introduce false positives. For complex audits, always pair graph navigation with targeted `read_evidence` readbacks.

### 2. 11-Release Same-Host Engine Evolution (v0.1.0 → v0.10.0)

Same-host benchmark on a **771-file Rust+TS real repository** with zero slow-sample filtering:

| Workload (771-File Rust+TS) | v0.1.0 | v0.10.0 | Net Gain |
|---|---:|---:|---|
| **Single-term symbol search** | `536.2 ms` | **`26.4 ms`** | **`20.3×`** |
| **Cold MCP first query** | `415.9 ms` | **`27.3 ms`** | **`15.3×`** |
| **4-term batch search** | `1,890 ms` | **`170.6 ms`** | **`11.1×`** |
| **Linked worktree mixed hook** | `38.6 ms` | **`9.98 ms`** | **`3.9×`** (**`6.2×`** vs. `v0.9.0`) |
| **Resident MCP peak RAM (RSS)** | `106.5 MiB` | **`46.7 MiB`** | **`-56%`** (**`2.3×`**) |
| **Extracted symbol coverage** | `18,897` | **`29,043`** | **`+53.7%`** |
| **Strict read-only zero-write safety** | — / verified | **`26/26` zero writes** | **`100%`** read-only safe |

> **Honest trade-off disclosure:** Compared with `v0.1.0` (which had no binary CSR sidecar and extracted fewer symbol/edge dimensions), cold indexing and single-file incremental builds carry explicit disk/build-time trade-offs. Even so, `v0.10.0` cold indexing is **`1.39×–2.00×`** faster than `v0.7.0`, and single-file incremental sync is **`-34.8%`** faster than `v0.9.0`.

### 3. Head-to-Head vs. Mainstream CodeGraph Tools (Apples-to-Apples)

Measured on the same **598-file multi-language monorepo** (521 indexed files / ~12.5k symbols / ~78.7k edges) and the **35-task 6-language gold benchmark**:

| Metric | **RustGraph** | `colbymchenry/codegraph 1.6.7` | `codebase-memory-mcp 0.13.0` | `CodeGraphContext 0.6.16` |
|---|---:|---:|---:|---:|
| **Cold index time** | **`0.93 s`** (`16.5×` / `3.5×` / `284×` faster) | `15.31 s` | `3.29 s` | `263.8 s` |
| **Single-file incremental** | **`31–66 ms`**¹ | `726 ms` | `3,532 ms` | `242.4 s` |
| **No-op sync** | **`5–13 ms`** (report / wall) | `371 ms` | `701 ms` | `235.1 s` |
| **Index size on disk** | **`35.4 MB`** | `124.5 MB` (`3.5×`) | `208.5 MB` (`5.9×`) | `256.9 MB` (`7.3×`) |
| **Peak OS RSS** | **`112.3 MB`** (resident CSR `11.0 MiB`; persistent MCP `~143–149 MiB`) | `2,099 MB` | `5.8 MB`³ | `3,061 MB` |
| **Distribution size** | **`~30 MiB`** (15 langs) / **`~10 MiB`** (6 langs) | `297.9 MB` | `336.3 MB` | `209.3 MB` |
| **`search` P50** (in-process CSR / MCP / cold CLI)² | **`4.63 µs`** / **`0.30 ms`** / **`9.5 ms`** | `141 ms` | `710 ms` | `615 ms` |
| **`callers` P50** (in-process CSR / MCP / cold CLI)² | **`23.7 µs`** / **`0.26 ms`** / **`18.9 ms`** | `147 ms` | `1,415 ms` | `614 ms` |
| **`impact` P50** (in-process CSR / MCP / cold CLI)² | **`36.2 µs`** / **`0.27 ms`** / **`22.0 ms`** | `155 ms` | `703 ms` | `1,843 ms` |
| **Hook RO open / MCP cold start** | **`0.20–0.24 ms`** RO (zero writes) / **`3.47 ms`** MCP P50 | — | — | — |
| **35-task 6-lang gold F1** | **`0.8837`** raw / **`0.9548`** (`--lang`, `97.94%` R) | `0.5281` | `0.4904` | `0.2987` |

1. `31.1 ms` on a local function-body edit; `58 ms` report / `66.0 ms` wall in the 15-language run (`69.9 ms` adding an isolated function).
2. Three latency tiers are strictly separated: **in-process CSR** = resident table lookup inside an already-loaded process (**not** cold CLI startup); **MCP** = persistent stdio MCP end-to-end P50; **cold CLI** = fresh OS subprocess wall-time P50 (same launch model as external CLI tools).
3. `codebase-memory-mcp` runs a background daemon; `/usr/bin/time -l` measures only the CLI launcher and excludes the daemon's RSS.

### 4. v0.10.0 vs. v0.9.0 Same-Host Three-Version A/B

Same-host serial alternating three-version A/B (`v0.7.0` / `v0.9.0` / `v0.10.0`) over anonymized corpora (`Small-Rust`, `Large-RustTS` with linked worktree `P1a-wt`, `Large-Polyglot`, `Corpus503`; all `schema_version = 3`, zero slow-sample filtering):

| Workload | v0.9.0 | v0.10.0 | Net Improvement |
|---|---:|---:|---|
| `hook-mixed` (`Large-RustTS` linked wt, n=25) | P50 `59.475` / P95 `61.215 ms` | P50 `7.678` / P95 `8.294 ms` | `-87.1%` / `7.75×` (`5.97×` vs `v0.7.0`); byte-identical |
| `impact(depth=3)` Store RO (CSR deleted, n=10) | `hot_sym_1` `293.258 / 300.908`; `hot_sym_2` `296.123 / 310.531 ms` | `238.711 / 247.721`; `239.475 / 251.941 ms` | P95 `-17.68%` / `-18.87%` (P50 `-18.60%` / `-19.13%`); byte-identical |
| Single-file incremental `index` P50 (n=10) | RustTS `419.909`; Polyglot `320.135`; `P1a-wt` `627.568`; Small `153.188 ms` | `276.969`; `212.560`; `453.425`; `139.002 ms` | `-34.0%` / `-33.6%` / `-27.8%` / `-9.3%` |
| P4 persistent MCP `edit → search` (n=12) | Comment `427.558` (P95 `440.965`); `pub fn` `1,370.574 ms` | `258.347` (P95 `264.692`); `1,297.670 ms` | Comment `-39.6%`; added `pub fn` `-5.3%` |
| Four-term batch search P50 (n=10) | RustTS `220.658`; Small `37.547`; Polyglot `140.308 ms` | `181.807`; `34.917`; `132.558 ms` | `-17.6%` (`9.49×` vs `v0.7.0`) / `-7.0%` / `-5.5%`; 4/4 hit |
| Cold index P50 (n=3) | RustTS `3,628.271`; Polyglot `1,389.292`; Small `370.552 ms` | `3,514.593`; `1,378.895`; `373.920 ms` | `-3.1%` (`-30.7%` vs `v0.7.0`) / `-0.75%` / `+0.91%` (disclosed) |
| Cold RO MCP first query + RSS (n=10) | `Large-RustTS` `25.333 ms` (RSS `46.375 MiB`) | `24.962 ms` (RSS `46.516 MiB` / max `48.578 MiB`) | `-1.46%` (`<= 35 ms`, zero regression) |
| `hook-bare` wall clock (n=25) | Small `5.669`; RustTS `5.969 ms` | Small `5.464` (P95 `6.085`); RustTS `5.843 ms` (P95 `6.604 ms`) | `P95(bare)-P95(ver)` = `0.737 ms` / `1.346 ms` |
| Redlines & equivalence guards | `Corpus503` 8 KB chain `40/40` | `706/706` tests; `13/13` contract; L2a `0` edge diff; `Store == Resident` `0`; `40/40`; RO `34/34` | `0` semantic diffs across 4 groups; `0` writes |

Disclosures: (1) Three `.t3/goals.json` long-term targets (`220 / 180 / 250 ms`) currently measure `277.0 / 212.6 / 258.3 ms`. (2) CLI `hook-bare` wall clock (`5.46–5.84 ms`) includes `~4.3–4.8 ms` macOS process spawn/teardown overhead (Rust `main` `~1.02 ms`, no OS constant subtracted). (3) Linked worktree `P1a-wt` shows a `1-ULP` IEEE-754 `f64` summation-order delta in `cg_pagerank` (`1.355e-20`) with `0` diff in `fan_in` and `community_id`.

<details>
<summary>Reproducible in-repo regression test fixtures (10 suites)</summary>

- [crates/t3-rustgraph/tests/r7_hook_and_resolver_wave2.rs](crates/t3-rustgraph/tests/r7_hook_and_resolver_wave2.rs) — Wave 2 4-language 44-case cross-file call & worktree hook fixture
- [crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs) — `git mv` whole-file renames, `public_api_guard`, and diff obligations
- [crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs](crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs) — Safe Node/Python stdlib pruning and Rust workspace alias/variant precision
- [crates/t3-rustgraph/tests/r14_result_alias_and_split_impl_precision.rs](crates/t3-rustgraph/tests/r14_result_alias_and_split_impl_precision.rs) — Custom `Result`/`Option` wrapper aliases and split-`impl` receivers
- [crates/t3-rustgraph/tests/r15_cross_crate_audit_and_signatures.rs](crates/t3-rustgraph/tests/r15_cross_crate_audit_and_signatures.rs) — Cross-crate callee signatures and `.rmeta`/`build.rs` static audits
- [crates/t3-rustgraph/tests/r16_worktree_dedup_and_edge_slim.rs](crates/t3-rustgraph/tests/r16_worktree_dedup_and_edge_slim.rs) — Multi-worktree dedup (`cg_wt_shares`) and `cg_edges` slimming
- [crates/t3-rustgraph/tests/r17_typeref_rpc_sql_precision.rs](crates/t3-rustgraph/tests/r17_typeref_rpc_sql_precision.rs) — `type_ref`, `rpc_dispatch`, and inline SQL DDL precision
- [crates/t3-rustgraph/tests/r18_resident_health_and_inc_speedup.rs](crates/t3-rustgraph/tests/r18_resident_health_and_inc_speedup.rs) — Same-generation health caching, worktree incremental speedup, and production-first callers
- [crates/t3-rustgraph/tests/r19_core_markdown_and_ergonomics.rs](crates/t3-rustgraph/tests/r19_core_markdown_and_ergonomics.rs) — Compact Markdown formatters, live `read_evidence`, forgiving aliases, and `review_brief`
- [crates/t3-rustgraph/tests/r20_fields_valuerefs_select_tests.rs](crates/t3-rustgraph/tests/r20_fields_valuerefs_select_tests.rs) — 4-language field indexing, value refs, multi-line call sites, `select_tests`, and `1/N` co-change decay

</details>

## Engineering Boundaries: Tree-sitter vs. LSP

RustGraph is a **static Tree-sitter AST + import/receiver/type-fact heuristic resolver — not a full compiler or LSP server**. On its own 3-crate Rust codebase (74 indexed files), static `calls` resolution is **`55.18%`** (`4,716 / 8,547`; full-graph resolution `64.54%` → `67.89%`). By design, RustGraph leaves external crates, dynamic dispatch, and macro expansions unresolved rather than guessing by bare tail name and fabricating false callers.

| What RustGraph Solves | What RustGraph Deliberately Does Not Guess (Defer to Compiler / LSP) |
|---|---|
| Millisecond cross-language indexing across 15 languages with zero build step or workspace warm-up | Full type inference across third-party crates, external packages, or complex generic/trait solver bounds |
| Strict Git linked-worktree overlay isolation & `< 5 ms` zero-write readonly hooks | Procedural/declarative macro expansion and compile-time code generation |
| Import, re-export, alias, and receiver-guided call/impact graphs, bounded agent context packs, diff-aware `review_brief` (`12 KiB` default), and targeted test hints | Dynamic dispatch / runtime reflection targets, bare tail-name guessing across unrelated modules, or replacing `cargo check` / `tsc` / `go vet` / LSP for compile-time correctness |

## Documentation & License

- [CHANGELOG.md](CHANGELOG.md) — release notes, per-version measured comparisons, and schema notes.
- [docs/RELEASE_POLICY.md](docs/RELEASE_POLICY.md) — release gates and version contract.
- [LICENSE](LICENSE) — MIT License.
