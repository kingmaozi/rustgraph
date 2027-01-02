<p align="center">
  <img src="assets/logo.svg" alt="RustGraph MCP Logo" width="108" height="108" />
</p>

# RustGraph

[![CI](https://github.com/kingmaozi/rustgraph/actions/workflows/ci.yml/badge.svg)](https://github.com/kingmaozi/rustgraph/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Release](https://img.shields.io/badge/Release-v0.12.0-brightgreen.svg)](https://github.com/kingmaozi/rustgraph/releases/tag/v0.12.0)
![Rust: 100% Safe](https://img.shields.io/badge/Rust-100%25%20Safe-orange.svg)
![15 Languages](https://img.shields.io/badge/Languages-15-informational.svg)
![Zero Network](https://img.shields.io/badge/Network-Zero%20%2F%20Local--Only-success.svg)

**English** | [简体中文](README.zh-CN.md) | [日本語](README.ja.md) | [한국어](README.ko.md) | [Español](README.es.md)

Stop letting AI coding agents burn through your quota by firing blind `grep` storms and reading dozens of whole source files on large repos. RustGraph is a single-binary, 100% safe Rust local code graph engine and MCP server — 15 languages, zero network, zero telemetry, strict Git worktree isolation, and **5-role adaptive context profiles (`--profile worker|build|coding|review|explorer`)** with Rust `1.101.0` Clippy compatibility.

<p align="center"><img src="assets/benchmark-overview-en.png" alt="RustGraph v0.11.0 benchmark overview: -49.2% total tokens, -24.0% faster fixes, 88.9% deep review precision, 24/24 first-try passes, and 20.3x faster symbol search" width="100%" /></p>

## Why RustGraph?

| Dimension | Without Graph (Blind `grep` / Full-File Reads) | With RustGraph v0.12.0 |
|---|---|---|
| **Bug-Fix Token Burn & Rate Limits** | Reads whole files blindly (`12.80M` total tokens, `228` blind native read/search calls), burning quotas and hitting rate limits | **`-49.2%`** total tokens (`6.51M`), **`-36.1%`** uncached input tokens (`0.73M`), **`-82.5%`** fewer blind native read/search calls (`40` calls), plus **`-43.4%`** on 48-run bug-hunting |
| **End-to-End Speed & First-Try Fixes** | Slow multi-turn file flipping (`1,035 s` cumulative) that easily misses indirect callers | **`-24.0%` faster** (`787 s`, still **`-19.0%`** incl. cold index) + **`24/24` first-try fixes** (`140/140` offline regression tests pass) + **`-43.2%`** audit P95 tail latency (`260.9 s → 148.3 s`) |
| **Cross-File Callers, Blast Radius & Diff Review** | Raw `grep` misses cross-file call chains, re-exports, and linked Git worktree isolation | **`26.4 ms`** symbol search, **`6.6 ms`** linked-worktree readonly hook (`< 10 ms`, `0` writes; `0.20–0.24 ms` in-process), **`88.9%`** deep multi-file review precision (`+18.9pp`, `1 FP` vs `3 FP` plain under hybrid guard verification) |
| **Footprint, Languages & Privacy** | Heavy Node/Python/Docker/local-LLM daemons (`209–336 MB` dist, `2–3 GB` RAM) | Single **`~30 MiB`** safe Rust binary (`~10 MiB` core 6 langs), **`46.6 MiB`** MCP peak RAM, **`25.2 ms`** cold MCP first query, 15 languages, zero network & zero telemetry |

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
| `rustgraph_context_pack` | — | `query`, `symbols`, `files`, `changes`, `base_ref`, `include_diff`, `inline_snippets`, `lang`, `budget_bytes`, `max_anchors`, `max_evidence`, `max_tests`, `profile`, `format` | Bounded evidence pack (diff-aware; optional `profile` for `worker\|build\|coding\|review\|explorer`, omitted = byte-identical default; up to 4 bodies + 1 caller inline by default, `inline_snippets:false` disables) |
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
  context-pack [--profile worker|build|coding|review|explorer] [--snippets | --no-snippets] [--diff] [--base REF] [--changes-json JSON] [--query Q] [--symbol S]... [--file F]... [--budget N] [--format markdown|json]
  review-brief [--snippets | --no-snippets] [--base REF] [--changes-json JSON] [--budget N] [--format markdown|json]
  select-tests [--diff] [--base REF] [--changes-json JSON] [--file F]... [--max-tests N] [--format markdown|json]
  read-evidence <REF>... [--ref REF]... [--max-bytes N] [--max-per-snippet N] [--format markdown|json]
  --version, -V | --help, -h
```

Common examples:

```bash
rustgraph --root /path/to/repo search parse_config handle_request --context 5 --format markdown
rustgraph context-pack --diff --budget 4096 --format markdown
rustgraph context-pack --profile explorer --query "open_or_sync" --budget 8000 --format markdown
rustgraph review-brief --base main --format markdown
rustgraph select-tests --diff --max-tests 10 --format markdown
rustgraph read-evidence src/lib.rs:10-40 src/main.rs:1-20 --format markdown
RUSTGRAPH_RESIDENT_BUDGET_MB=128 rustgraph --root /path/to/repo mcp --readonly
```

## Measured Benchmarks & 13-Release Evolution

All measurements come from **Apple Silicon (macOS) Release builds** in isolated temporary directories with **zero slow-sample filtering**. Latency tiers — **in-process resident CSR** (`µs`), **persistent stdio MCP** (`ms`), and **fresh cold CLI subprocess** (`ms`) — are always reported separately and never mixed.

### 1. Real-Repository 5-Role AI Workflow Paired Benchmarks (v0.12.0 vs. No Graph)

Evaluated across **real-repository paired runs spanning all 5 role profiles** (`worker` bug fixing, `review` deep diff review, `explorer` cross-module root-cause analysis, `coding` redline fixes, and `build` multi-file feature builds):

| Metric / Role | No Graph Baseline | With RustGraph v0.12.0 | Net Impact |
|---|---:|---:|---|
| **`worker` — Bug-fix pass rate (24 paired runs)** | Baseline (no graph) | **`24/24`** (`140/140` offline regression tests pass) | Verified first-try fixes |
| **`worker` — Bug-fix total & uncached tokens (24 runs)** | `12.80M` total / `1.14M` uncached | **`6.51M`** total / **`0.73M`** uncached | **`-49.2%`** total, **`-36.1%`** uncached, **`-82.5%`** blind native calls (`228 → 40`) |
| **`worker` — Bug-fix cumulative wall time (24 runs)** | `1,035 s` | **`787 s`** | **`-24.0%`** (**`-19.0%`** incl. cold index) |
| **Bug hunting & audit (48 strict runs)** | `57.56M` / P95 `260.9 s` | **`32.56M`** / P95 **`148.3 s`** | **`-43.4%`** tokens, uncached **`-21.1%`**, wall **`-11.1%`** / **`-43.2%`** P95 tail |
| **`review` — Deep multi-file code review (12 hybrid runs)** | `70.0%` (`7 TP / 3 FP`), `21/56` exact lines, `32.81M` tokens | **`88.9%`** (`8 TP / 1 FP`), **`23/56`** exact lines, **`30.90M`** tokens | **`+18.9pp`** precision, FP **`3 → 1`**, tokens **`-5.8%`** |
| **`explorer` — Read-only root-cause exploration (36 runs / 9 tasks)** | `88.9%` pass (`4` FP) | **`91.7%`** (`33/36`), **`95.7%`** prec. (`3` FP), **`108/108`** exact lines | **`+2.8pp`** vs no-graph (`+5.6pp` vs `v0.11.0`), **`-30.8%`** tokens (`-46.0%` primary), **`-9.2%`** wall incl. cold (`-18.0%` vs `v0.11.0`, `-26.8%` primary), CLI calls **`-46.5%`** |
| **`coding` — High-risk redline fixes (24 runs / 4 tasks)** | Baseline (no graph) | **`100%`** first-try behavioral pass (`69/69` tests) | **`+3.8%` to `+4.1%`** faster incl. cold (`+13.0%` primary); **`+5.7%`** total & **`+5.6%`** uncached savings on primary harnesses (up to **`+41.5%`** / **`+34.5%`** on 4-crate tasks) |
| **`build` — Large multi-file feature builds (24 runs / 6 tasks)** | `625/740` micro subtests, `71.4%` all-harness macro | **`100%`** compile (`24/24`), **`625/740`** micro (`+1.2pp` vs `v0.11.0`), **`5W / 15T / 4L`** | **`+10.4%`** token savings, **`+18.6%`** faster incl. cold (**`1.23×`**), **`+1.4pp`** active-harness macro (`70.1%` all-harness `-1.4pp` from 1 retired outlier) |

> **Transparent trade-off disclosure:** Under strict no-native-readback mode, deep multi-file review yields `50.0%` precision (`6 TP / 6 FP`) vs. **`88.9%` (`8 TP / 1 FP`)** under recommended hybrid guard verification. For `coding`, narrow 2-file tasks where target symbols are already named incur modest overhead compared to multi-crate tasks. For `build`, active harnesses gain `+1.4pp` macro pass rate (`5W / 15T / 4L`), while the all-harness macro average (`70.1%` vs `71.4%`, `-1.4pp`) reflects a single retired harness outlier. All raw samples are retained with zero slow-value filtering.

### 2. 13-Release Same-Host Engine Evolution (v0.1.0 → v0.12.0)

Same-host benchmark on a **771-file Rust+TS real repository** with zero slow-sample filtering:

| Workload (771-File Rust+TS) | v0.1.0 | v0.12.0 | Net Gain |
|---|---:|---:|---|
| **Single-term symbol search** | `536.2 ms` | **`26.4 ms`** | **`20.3×`** |
| **Cold MCP first query** | `415.9 ms` | **`26.5 ms`** (`25.2 ms` baseline) | **`15.7×`** (**`15.3×+`**) |
| **4-term batch search** | `1,890 ms` | **`170.6 ms`** | **`11.1×`** |
| **Linked worktree mixed hook** | `38.6 ms` | **`6.5 ms`** | **`5.9×`** (**`9.6×`** vs. `v0.9.0` `62.3 ms`, `< 8 ms · 0 writes`) |
| **Resident MCP peak RAM (RSS)** | `106.5 MiB` | **`47.0 MiB`** (`46.6 MiB` baseline) | **`-56%`** (**`2.3×`**) |
| **Extracted symbol coverage** | `18,897` | **`29,043`** | **`+53.7%`** |
| **Strict read-only zero-write safety** | — / verified | **`100%` (`0` writes)** | **`0` sidecars** |

> **Honest trade-off disclosure:** Compared with `v0.1.0` (which had no binary CSR sidecar and extracted fewer symbol/edge dimensions), cold indexing and single-file incremental builds carry explicit disk/build-time trade-offs. `v0.12.0` leaves the `v0.11.0` single-file incremental indexer path (`290.1 ms` baseline) untouched, preserves byte-identical default `context-pack` output (`10/10` MD & `10/10` JSON), and adds 5-role `--profile` options plus Rust `1.101.0` Clippy compatibility.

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

### 4. v0.12.0 vs. v0.11.0 Same-Host Engine Zero-Regression A/B (7/7 PASS)

Same-host serial alternating A/B (`v0.11.0` vs. `v0.12.0`) over anonymized corpora (`Small-Rust`, `Large-RustTS`, and `Corpus503`; all `schema_version = 3`, zero slow-sample filtering):

| Workload | v0.11.0 | v0.12.0 | Net Impact / Guard |
|---|---:|---:|---|
| Default-profile byte parity (10q @ `8000 B`) | `10/10` MD, `10/10` JSON | `10/10` MD, `10/10` JSON | `10/10` MD & `10/10` JSON byte-identical (`0 B` diff) |
| `Corpus503` `8000 B` `context_pack_v3 → read_evidence` (10q) | `10/10` (`4/4 [ok]`) | `10/10` (`4/4 [ok]`) | `>=4 refs`, `4/4 [ok]`; cold `1,902.7 → 1,886.7 ms` |
| `Large-RustTS` `hook-mixed` (n=20) | P50 `6.48` / P95 `6.97 ms` | P50 `6.51` / P95 `6.99 ms` | `< 8 ms`; `20/20` real hits, `0/20` hallucinations |
| `Corpus503` `search` & `hook` miss (n=20) | `70.60 ms` / `5.88 ms` | `60.60 ms` / `5.73 ms` | `-14.2%` search / `-2.6%` hook; `0/20` false hits |
| `Large-RustTS` cold `index` (`771f / 29,043s`) | `5,586.4 ms` (`99.97 MiB`) | `5,513.2 ms` (`99.96 MiB`) | `-1.3%` cold index (`v0.11.0` `290.1 ms` incr. path untouched) |
| Cold-start RO MCP first query (n=7) | P50 `27.04 ms` (`46.81 MiB`) | P50 `26.47 ms` (`46.98 MiB`) | `-2.1%` latency; `12` tools + `profile` enum |
| `--profile` budget (`4–10 KB`) & `--no-snippets` (`8000 B`) | `0` profiles | `5/5` `<= budget_bytes`; `0` `\|>` leaks (`coding`/`explorer`) | `5` profiles (`4000–10240 B`); `4/4` `--no-snippets` checks (`8000 B`) |
| `--readonly` full-tree SHA-256 zero-write | `100%` PASS (`0` writes) | `100%` PASS (`0` writes) | `100%` PASS (`0` sidecars) |
| Workspace tests & Rust toolchains | `706+` tests | `729/729` tests (`0` skipped) | `0` Clippy warnings on Rust `1.100.1` & `1.101.0` |

Disclosures: (1) Omitting `--profile` / `profile` produces byte-identical `v0.11.0` Markdown and JSON output. (2) All 5-role empirical numbers retain raw samples with zero slow-value filtering, disclosing both active/primary-harness and all-harness boundaries. (3) `schema_version = 3`, `t3-rustgraph` `0.1.0` ABI, 12 MCP tools, `0` new `unsafe`, and zero-write readonly guarantees remain unbroken.

<details>
<summary>Reproducible in-repo regression test fixtures (16 suites)</summary>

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
- [crates/t3-rustgraph/tests/v011_pack_budget.rs](crates/t3-rustgraph/tests/v011_pack_budget.rs) — Compact-budget `evidence_refs` preservation for `context_pack_v3 → read_evidence`
- [crates/t3-rustgraph/tests/v011_review_brief.rs](crates/t3-rustgraph/tests/v011_review_brief.rs) — Diff legend, 3-step verification checklist, and slimmer `review-brief` payloads
- [crates/t3-rustgraph/tests/v011_compound_recall.rs](crates/t3-rustgraph/tests/v011_compound_recall.rs) — Indexed sub-token intersection cross-field recall and zero-hallucination guard
- [crates/rustgraph-mcp/tests/v011_search_and_callers.rs](crates/rustgraph-mcp/tests/v011_search_and_callers.rs) — Compact `search` auto-window truncation notices and 1-hop `|>` caller guard windows
- [crates/t3-rustgraph/tests/v012_role_profiles.rs](crates/t3-rustgraph/tests/v012_role_profiles.rs) — 5-role `ContextProfile` formatting, budget compliance, default-profile parity, and `--no-snippets` guards
- [crates/rustgraph-mcp/tests/v012_role_profiles.rs](crates/rustgraph-mcp/tests/v012_role_profiles.rs) — CLI `context-pack --profile` and MCP `rustgraph_context_pack.profile` end-to-end contract tests

</details>

## Engineering Boundaries: Tree-sitter vs. LSP

RustGraph is a **static Tree-sitter AST + import/receiver/type-fact heuristic resolver — not a full compiler or LSP server**. On its own 3-crate Rust codebase (74 indexed files), static `calls` resolution is **`55.18%`** (`4,716 / 8,547`; full-graph resolution `64.54%` → `67.89%`). By design, RustGraph leaves external crates, dynamic dispatch, and macro expansions unresolved rather than guessing by bare tail name and fabricating false callers.

| What RustGraph Solves | What RustGraph Deliberately Does Not Guess (Defer to Compiler / LSP) |
|---|---|
| Millisecond cross-language indexing across 15 languages with zero build step or workspace warm-up | Full type inference across third-party crates, external packages, or complex generic/trait solver bounds |
| Strict Git linked-worktree overlay isolation & `< 10 ms` (`6.6 ms`) zero-write readonly hooks | Procedural/declarative macro expansion and compile-time code generation |
| Import, re-export, alias, and receiver-guided call/impact graphs, bounded agent context packs, diff-aware `review_brief` (`12 KiB` default), and targeted test hints | Dynamic dispatch / runtime reflection targets, bare tail-name guessing across unrelated modules, or replacing `cargo check` / `tsc` / `go vet` / LSP for compile-time correctness |

## Documentation & License

- [CHANGELOG.md](CHANGELOG.md) — release notes, per-version measured comparisons, and schema notes.
- [docs/RELEASE_POLICY.md](docs/RELEASE_POLICY.md) — release gates and version contract.
- [LICENSE](LICENSE) — MIT License.
