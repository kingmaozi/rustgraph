<p align="center">
  <img src="assets/logo.svg" alt="RustGraph MCP Logo" width="112" height="112" />
</p>

# RustGraph

[![CI](https://github.com/kingmaozi/rustgraph/actions/workflows/ci.yml/badge.svg)](https://github.com/kingmaozi/rustgraph/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Release](https://img.shields.io/badge/Release-v0.10.0-brightgreen.svg)](https://github.com/kingmaozi/rustgraph/releases/tag/v0.10.0)
![Rust: 100% Safe](https://img.shields.io/badge/Rust-100%25%20Safe-orange.svg)
![15 Languages](https://img.shields.io/badge/Languages-15-informational.svg)
![Zero Network](https://img.shields.io/badge/Network-Zero%20%2F%20Local--Only-success.svg)

**English** | [简体中文](README.zh-CN.md) | [日本語](README.ja.md) | [한국어](README.ko.md) | [Español](README.es.md)

Single-binary, 100% safe Rust code graph engine and MCP server for fast symbol search, call tracing, impact analysis, targeted test selection, and bounded agent context packs. Zero network, zero telemetry, strict Git worktree overlay isolation.

## Highlights

- **v0.10.0: L1 lazy rebindings, CSR/PageRank speedups, P4 zero-reread handoff, L2a lazy resolve index, and public engineering charter**: `hook-mixed` drops `59.48 -> 7.68 ms` (`-87.1%` / `7.75×` vs `v0.9.0`), `impact(depth=3)` Store RO P95 drops `-17.7% / -18.9%`, single-file incremental drops `-34.0% / -33.6% / -27.8% / -9.3%`, P4 persistent MCP comment `edit → search` drops `427.6 -> 258.3 ms` (`-39.6%`), and four-term batch search drops `-17.6%` (`Large-RustTS`). Adds public `.t3/` charter, skills, and G2 full-suffix scan; honestly discloses 3 `.t3/goals.json` target remainders (`277.0 / 212.6 / 258.3 ms` vs `220 / 180 / 250 ms`) and `hook-bare` macOS spawn/teardown floor (`~4.3–4.8 ms`). Full table in section 5.

- **v0.9.0: plain-INSERT symbol writes, JS/TS impossible-hit scan skips, and front-loaded parse scheduling**: `cg_symbols` rows try plain `INSERT` first and fall back to `INSERT OR REPLACE` only on a unique conflict (indexes/FK retained; controlled symbol-write loop `825.1 -> 119.8 ms`). Three-repo cold `index` P50 vs v0.8.1: Large-RustTS `-25.44%` (`4746.014 -> 3538.747 ms`, P95 `-34.43%`), Large-Polyglot `-16.18%` (`1622.075 -> 1359.704 ms`), Small-Rust `-9.04%` (`350.873 -> 319.167 ms`). Linked-worktree bare hook `25.056 -> 5.267 ms` (`4.76×`, `-78.98%`) but still above `5 ms`; Large-RustTS single-file incremental regresses `+0.716 ms` (`+0.16%`, disclosed). Full table in [CHANGELOG.md](CHANGELOG.md) (v0.9.0 section).

- **v0.8.1: tight-budget evidence chain restored, single-ASCII miss scan removed**: Multi-identifier exact anchors are dealt round-robin in identifier order and `fit()` now preserves evidence refs under compact budgets, restoring the `context_pack_v3 -> read_evidence` chain at `8,000 B`. A single ASCII identifier resolves via exact SQL, FTS5 and split-token FTS5 and then skips the full scan on a miss, so hits reachable only by infix, comment-only or cross-field substrings may be lost (non-ASCII, multi-word and path queries keep hybrid recall). Measured trade-offs are disclosed in [CHANGELOG.md](CHANGELOG.md) (v0.8.1 section).

- **v0.8.0 (R21–R29): faster cold index, binary CSR snapshot cache, literal/body evidence and batch search**: Cold `index` P50 `-43.8%` on a 79-file Rust repo (`602.38 -> 338.24 ms`) and `-41.3%` on a 455-file polyglot repo (`3036.1 -> 1783.0 ms`); a 645-file Rust+TS linked worktree is disclosed honestly at P50 `+3.3%` time / P95 `-14.8%` time with no strict single-change attribution. One batch search (up to 8 queries on one shared snapshot) replaces four process launches: four-term P50 `1690.7 -> 307.77 ms` (`5.49×`, Mean `1671.90 -> 306.48 ms`) on the large repo. Default `context-pack`/`review-brief` now inline up to four bodies (disable with `--no-snippets` / `"inline_snippets": false`; `review-brief` default budget `12 KiB`, pass `--budget 4096` for `<= 4 KB`), `read-evidence` defaults to `16 KiB`/snippet and `32 KiB` total, `search --context 0..10` adds ±N-line windows (auto ±5 for 1–4 low-fanout hits, `--context 0` disables), and Markdown evidence is numbered per line (`{n}|`). The resident snapshot gains a disposable, generation-bound binary CSR sidecar (`graph.csr.bin`, pure-safe checked decode; SQLite remains authoritative and is the fallback on any mismatch — only in-snapshot string-pool/`u32` record lookups are zero-copy, not the file decode). `RUSTGRAPH_RESIDENT_BUDGET_MB` tunes the managed resident pool (default `64 MiB`, clamped `16..=512 MiB`; managed bytes, not a process-RSS hard limit).

- **Fast indexing & strict latency tiers (apples-to-apples)**: `0.93 s` cold index on a 598-file monorepo vs. `15.31 s` (`colbymchenry/codegraph`), `3.29 s` (`codebase-memory-mcp`), and `263.8 s` (`CodeGraphContext`); `31–66 ms` single-file incremental sync vs. `726–3,532 ms` (`242.4 s` for `CodeGraphContext`); `5–13 ms` no-op sync. Latency is reported strictly by tier: **`4.63–36.2 µs` for in-process resident CSR lookups (not cold CLI processes)**, `0.26–0.30 ms` persistent stdio MCP P50, `9.5–22.0 ms` fresh CLI subprocess P50 (cold-process apples-to-apples), `3.47 ms` MCP cold start P50, and `0.20–0.24 ms` P50 zero-write readonly hook open.
- **Minimal binary, disk, and RAM footprint (apples-to-apples)**: Single `~30 MiB` Rust binary for all 15 languages (`~10 MiB` for core 6 languages via `t3-rustgraph` feature trimming) vs. `209–336 MB` for Node/Python/daemon alternatives (`7×–11×` smaller, zero Node.js, Python, Docker, or local LLM/embedding runtime). On the same 598-file repo, the SQLite index is `35.4 MB` (`31–50 MiB` across 436–598-file repos) vs. `124.5–256.9 MB` (`3.5×–7.3×` smaller), and peak cold-index RSS is `112.3 MB` (`74–114 MiB` range; resident CSR snapshot `11.0–12.6 MiB` with R13 `PackedIndex` cutting `build_resident_snapshot` by `-25.3% ~ -41.8%` and managed resident RAM by `-11.55% ~ -15.08%`, persistent MCP `~143–149 MiB`) vs. `2,099–3,061 MB` (`14×–27×` less RAM), backed by a hard `64 MiB` default multi-repo LRU pool guardrail (managed pool bytes, not process RSS; configurable via `RUSTGRAPH_RESIDENT_BUDGET_MB` in `16..=512 MiB`).
- **Bounded agent context & format compression (vs. blind full-file / full-diff reading)**: Compresses blind full-file and full-diff reads by `-78%` to `-99.7%` (e.g., `-99.71%` **vs. an agent blindly reading 42 full source files**, not compared against manual `ripgrep`), using graph-ranked bounded packs (`context_pack`, `blast_siblings`, `impact_diff`, `review_brief` (`12 KiB` default)) and **v0.6.0 (R19 `345a38f`) default compact Markdown across all 12 MCP tools** (`-55.07%` combined payload & estimated tokens across 11 query tools in dual-repo direct Release A/B vs `v0.5.0`: `-56.2%` on self-repo / `-48.7%` on 400-file `poly400`, `99.86%` semantic retention; pass `"format": "json"` for structured JSON; CLI `status`/`index`/`hook` keep default JSON for script compatibility), zero-friction live `read_evidence` (omitting `fileSha`, `"path:start-end"` shorthand, plus `rustgraph read-evidence` CLI), forgiving MCP aliases (`0/10 -> 10/10` acceptance while rejecting out-of-workspace `projectRoot` `100%`), and zero-degradation `review_brief` (`12 KiB` default) priority truncation + duplicate `ContractConsumerUpdate` aggregation (`×13 refs`, preserving `100%` P0 breaking APIs & unmodified local direct callers even at `2 KB`). Single diff-aware `context_pack(include_diff=true)` cuts another `-63.7%` bytes and `-52.4%` P50 latency over 3-tool chains, smoothing token spikes and tool-call bursts.
- **15-language static analysis, candid self-repo resolution rate & reproducible fixtures**: Tree-sitter extraction for 15 languages (Rust, TypeScript/TSX, JavaScript, Python, Go, SQL, Shell, Swift, C, C++, PowerShell, Java, Kotlin, Objective-C, Zig) plus deterministic SQL DDL (8 optional feature combinations, default `lang-all`). On `RustGraph`'s own 3-crate Rust repository (v0.4.0, R17 `5d72341`, direct Release A/B), static `calls` resolution is **`55.18%`** (74 indexed files, fixed `5d72341` snapshot; direct Release A/B `54.94% -> 55.18%`, `4,716 / 8,547`) with safe Rust/JS/TS/Python/Go stdlib pruning; `0.8837` raw / `0.9548` `--lang` F1 (`97.94%` recall) on the 35-task 6-language gold benchmark. On public in-repo controlled regression fixtures: `100.0%` recall / `0` FP on Wave 2 44-case cross-file calls ([r7_hook_and_resolver_wave2.rs](crates/t3-rustgraph/tests/r7_hook_and_resolver_wave2.rs)), `git cat-file --batch` in-memory baselines with `public_api_guard` (`0% -> 100%`) and `git mv` whole-file renames (`0% -> 100%`) plus `0` comment-only FP ([r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs)), safe Node/Python stdlib pruning & Rust workspace alias/enum-variant precision ([r12_stdlib_and_workspace_precision.rs](crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs)), and obligation-aware 3-hop `select_minimal_tests` (`0% -> 100%` fixture recall). In v0.4.0 direct Release A/B on the real self-repo (fixed `5d72341` snapshot, 74 indexed files), `type_ref` reaches `87.69%` (`62.30% -> 87.69%`), `sql_table` reaches `89.70%` (inline `CREATE TABLE/VIEW` DDL, `0` fake symbols), and full-graph resolution reaches `64.54%` (`52.80% -> 64.54%`). Separately, on the controlled cross-language regression fixture ([r17_typeref_rpc_sql_precision.rs](crates/t3-rustgraph/tests/r17_typeref_rpc_sql_precision.rs)), 2–3 segment `rpc_dispatch` actions bind `7/7` (`100%`, `0` self-loops, `0` FP).
  - R14 custom `Result`/`Option` wrapper-alias & split-`impl` receiver precision fixture: [r14_result_alias_and_split_impl_precision.rs](crates/t3-rustgraph/tests/r14_result_alias_and_split_impl_precision.rs)
  - R15 cross-crate signature & `.rmeta`/`build.rs` static-audit fixture: [r15_cross_crate_audit_and_signatures.rs](crates/t3-rustgraph/tests/r15_cross_crate_audit_and_signatures.rs)
  - R16 multi-worktree dedup & `cg_edges` slimming fixture: [r16_worktree_dedup_and_edge_slim.rs](crates/t3-rustgraph/tests/r16_worktree_dedup_and_edge_slim.rs)
  - R17 `type_ref`/`rpc_dispatch`/inline-SQL precision fixture: [r17_typeref_rpc_sql_precision.rs](crates/t3-rustgraph/tests/r17_typeref_rpc_sql_precision.rs)
  - R18 lazy health caching, linked-worktree incremental speedup & cross-crate alias / production-first callers fixture: [r18_resident_health_and_inc_speedup.rs](crates/t3-rustgraph/tests/r18_resident_health_and_inc_speedup.rs)
  - R19 core compact Markdown formatters, live `read_evidence`, forgiving MCP args & zero-degradation `review_brief` fixture: [r19_core_markdown_and_ergonomics.rs](crates/t3-rustgraph/tests/r19_core_markdown_and_ergonomics.rs)
  - R20 4-language struct/interface/enum field indexing, guard-field tracking, Rust/JS/ESM value refs & multi-line call sites, upgraded `select_tests` & `1/N` `cochange_peers` decay fixture: [r20_fields_valuerefs_select_tests.rs](crates/t3-rustgraph/tests/r20_fields_valuerefs_select_tests.rs)
- **100% safe Rust & strict Git worktree isolation**: `#![forbid(unsafe_code)]` in `rustgraph-mcp` and `t3-core`; `STRICT` SQLite (`schema_version = 3`, 12 `WITHOUT ROWID` auxiliary tables, `DELETE` journal with zero `-wal`/`-shm` residue, `auto_vacuum = INCREMENTAL`); zero-write readonly VFS (`t3_strict_ro`) with fail-closed WAL header protection; linked worktrees overlay the base scope without cross-worktree leakage. v0.4.0 multi-worktree dedup (R16 `e474aba`) shrinks 4-worktree DBs by `-51.1% ~ -53.0%` (`cg_edges` `-58.3% ~ -78.9%`, `0` freelist pages, `wt4` Resident snapshot `-37.5%`) via `cg_wt_shares` + immutable `s<N>` slots with `Store == Resident` parity; R14 (`0d7a18c`) resolves custom `Result`/`Option` wrapper aliases and split-`impl` receivers, and R15 (`1c5b159`) adds cross-crate single-line callee signatures (`0% -> 100%` in `context_pack_v3` & `review_brief` (`12 KiB` default)) plus `.rmeta` fanout / `build.rs` static audits. Direct Release A/B on a 400-file multi-language 4-worktree overlay (N=20 alternating, `v0.3.0` vs `v0.4.0`) shrinks `graph.sqlite` `-21.54%` (`10.14 -> 7.95 MiB`, `cg_symbols -43.68%`, `cg_files -44.20%`, `0` coverage drop with `+133` edges/view) while hot queries stay within noise (abs Mean delta `<= 2.02%`; trade-off: `wt3` incremental index `+41.6%` P50). Building on that deduplicated layout, **v0.5.0 (R18 `029958d`, direct Release A/B vs `v0.4.0`)** accelerates `wt3` single-file incremental sync across all active `s1`-shared scenarios (`cg_wt_shares = 1,080`, 417 files/view) by **`-22.72%` to `-34.97%`** (`AS1 124.04 -> 80.66 ms` / `1.54×`, `AS2 -25.63%`, `AS3a -28.15%`, `AS3b -22.72%`, `freelist_count = 0`, `0` coverage drop), speeds same-generation health queries on `large_1200` (1,200 files / 997 `module_deps`) by **`268.10×`** (`bloat_signals` `1,083.7 -> 4.042 µs`) and **`136.30×`** (`detect_cycles` `522.6 -> 3.834 µs`; Resident hot `0.542 / 0.125 µs`, `Store == Resident`, strict zero-write; candid trade-offs: first cold call `430 / 385 µs`, `managed_bytes +0.29%–0.36%`, tiny 4-edge floor `1.90×`), and lifts `callers("review_brief", 1, 15)` production recall **`0% -> 100%`** (`tools.rs:557` Rank #1; self-repo `calls +4` / `ALL +8` to `64.56%`, cold index P50 `-3.21%` with 1 P95 outlier `519.96 ms`, RO hook `60/60` zero-write).

## Engineering Boundaries: Tree-sitter vs. LSP (What It Solves / What It Deliberately Does Not Guess)

**RustGraph is a static Tree-sitter AST + import/receiver/type-fact heuristic resolver — not a full compiler or Language Server Protocol (LSP) engine (`rust-analyzer`, `tsc`, `gopls`).** Being explicit about this boundary is deliberate:

- **Real-repository static resolution rate first (`55.18%`)**: On `RustGraph`'s own 3-crate Rust codebase (v0.4.0, R17 `5d72341` measured; direct Release A/B), static resolution of `calls` edges is **`55.18%`** (74 indexed files, `4,716 / 8,547`; R12 `91772e6` had measured `54.86%` = `4,082 / 7,441`). The remaining `~45%` comes from external third-party crates, dynamic dispatch / trait objects, macro expansions, or unannotated closures. **Design principle: RustGraph would rather leave an edge unresolved than guess by bare tail name and fabricate false callers.** In R12 (`91772e6`), safe Node (`node:*` / built-ins) and Python stdlib call-noise pruning also strictly preserves shadowed local bindings, relative imports, and wildcard namespaces, while Rust workspace aliases and enum tuple variants refuse lexical fallback when type/import evidence is absent. In v0.4.0 (R17 `5d72341`), full-graph resolution rises to `64.54%` (`52.80% -> 64.54%`, `+11.74 pp`) with CLI readonly `hook` parity (N=30 P50 `3.66 ms -> 3.77 ms`, strict zero-write; in-process RO Hook P50 `58.9 µs` / P95 `68.7 µs`) and a candid cold-index trade-off (N=10 P50 `296.15 ms -> 363.54 ms`, `+22.8%`, for the extra composite-edge unpacking).
- **Controlled regression fixtures vs. arbitrary production codebases**: Every `100.0%` recall or `0` false-positive figure in this README is measured on **public, in-repo reproducible controlled regression fixtures**, never a claim of universal `100%` recall or absolute `0` false positives across arbitrary real-world repositories:
  - Wave 2 4-language 44-case cross-file call fixture: [r7_hook_and_resolver_wave2.rs](crates/t3-rustgraph/tests/r7_hook_and_resolver_wave2.rs)
  - R11 `git mv` whole-file rename & `public_api_guard` fixture: [r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs)
  - R12 Node/Python stdlib safe pruning & Rust workspace alias/variant precision fixture: [r12_stdlib_and_workspace_precision.rs](crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs)
- **Complementary to compilers and LSPs**:

| What RustGraph Solves | What RustGraph Deliberately Does Not Guess (Defer to Compiler / LSP) |
|---|---|
| Millisecond cross-language indexing across 15 languages with zero build step or workspace warm-up | Full type inference across third-party crates, external packages, or complex generic/trait solver bounds |
| Strict Git linked-worktree overlay isolation & `< 5 ms` zero-write readonly hooks | Procedural/declarative macro expansion and compile-time code generation |
| Import, re-export, alias, and receiver-guided call/impact graphs, bounded agent context packs, diff-aware `review_brief` (`12 KiB` default), and targeted test hints | Dynamic dispatch / runtime reflection targets, bare tail-name guessing across unrelated modules, or replacing `cargo check` / `tsc` / `go vet` / LSP for compile-time correctness |

Use RustGraph for fast cross-language/worktree structural graphs, dependency impact, and bounded context; always rely on `cargo check` / `tsc` / `go vet` / your LSP as the authoritative compiler and type checker.

## End-to-End Project Lifecycle Impact

Real-world AI coding is not a single symbol search — it is a continuous 5-stage loop from exploring an unfamiliar repo to shipping verified changes. RustGraph runs locally as a single zero-network binary across every stage:

```mermaid
flowchart LR
    RG["Local rustgraph Binary (Zero Network · Zero Telemetry)"]
    S1["1. Explore · skeleton & context_pack (-99.71% vs. 42 files)"]
    S2["2. Extract · context_pack_v3 & read_evidence (-82.0% vs. JSON)"]
    S3["3. Code · blast_siblings & cross-file calls (44-case fixture 100%)"]
    S4["4. Test & Build · select_minimal_tests (R11 fixture 0% → 100%)"]
    S5["5. Review & Ship · review_brief ≤ 12 KiB default & API guard"]
    RG --> S1
    S1 --> S2
    S2 --> S3
    S3 --> S4
    S4 --> S5
    S5 -.-> S1
```

### Protecting AI Coding Quotas & Reducing Rate-Limit / Account Flag Risk

On medium-to-large repositories, an AI coding agent without a structural code graph typically falls back to blind reading: pulling **15–42 full files** and multi-megabyte diffs (**`500K–5.4M` chars** in a single turn) while firing rapid bursts of `grep` and `read_file` tool calls. That traffic pattern quickly burns through 5-hour or daily subscription quotas, repeatedly triggers provider **TPM / RPM rate limits**, and increases the risk that abnormally high-frequency, high-volume automated request spikes get flagged or restricted by subscription abuse-detection systems.

RustGraph addresses this **engineering root cause** cleanly on your own machine — **100% local, zero network, zero telemetry**:

- Compresses blind full-file and full-diff reading by **`-78%` to `-99.7%`** (e.g., `-99.71%` relative to an agent blindly reading 42 full source files, not relative to manual `ripgrep`), keeping each turn inside tight, graph-ranked byte budgets.
- Collapses 3+ chained graph/diff tool calls into a single diff-aware `context_pack(include_diff=true)` (**`-63.7%`** fewer bytes and **`-52.4%`** lower P50 latency vs. a 3-tool chain).
- Flattens token spikes and tool-call storms at the source so intensive AI coding workflows stay sustainably inside healthy, low-consumption, low-risk quota bands.

### 5-Stage Project Lifecycle Comparison (Measured)

| Stage | RustGraph Primitives | Measured Improvement Across Real Workflows & Public Fixtures |
|---|---|---|
| **1. Explore** | `skeleton` + `context_pack` | Core feature localization on a 553-file repo drops from **`2,051K → 6.0K` chars** (**`-99.71%`** vs. an agent blindly reading 42 full source files, not manual `ripgrep`, saving `~511k–584k` tokens/call); repo architecture onboarding drops **`-96.80%`**; 6-language 35-task gold benchmark F1 reaches **`0.9548`** (`--lang`, **`97.94%`** recall; raw **`0.8837`**); bundle/minified noise **`100%`** cleared. |
| **2. Extract** | `context_pack_v3` + `read_evidence` | `context_pack_v3` cuts another **`-78.2%` to `-83.1%`** vs. v2/JSON; v0.6.0 (R19 `345a38f`) switches all 12 MCP tools to default compact Markdown (**`-55.07%`** combined payload & estimated tokens across 11 query tools in dual-repo direct Release A/B, **`99.86%`** semantic retention; `read_evidence` `-82.0%` / `5.6×` vs JSON, live `"path:start-end"` shorthand without `fileSha`, `read_evidence_fair` **`9×`** multi-file slice coverage); single diff-aware `context_pack(include_diff=true)` cuts **`-63.7%`** bytes and **`-52.4%`** P50 latency vs. a 3-tool chain. v0.8.0: batch `search` (up to 8 queries, one snapshot), `read_evidence` defaults `16 KiB`/`32 KiB`, numbered `{n}\|` evidence. v0.8.1: tight-budget exact anchors/refs restored (`0/40 -> 40/40` valid rounds, `160/160` readbacks); a single-ASCII miss skips the full scan via exact SQL/FTS5/split-token FTS5 (infix/comment/cross-field-only hits may be lost). v0.9.0: plain-INSERT symbol writes (`825.1 -> 119.8 ms` controlled), JS/TS impossible-hit scan skips and front-loaded parse scheduling cut Large-RustTS cold P50 by `-25.44%` (linked bare hook `25.056 -> 5.267 ms`, still above `5 ms`). v0.10.0: L1 lazy rebindings, L2 CSR/PageRank + P4 zero-reread handoff, and L2a lazy resolve index cut `hook-mixed` `-87.1%` (`7.75×`), single-file incremental `-34.0% / -33.6% / -27.8% / -9.3%`, and P4 comment `edit → search` `-39.6%`. |
| **3. Code** | `blast_siblings` + cross-file call & rename graph | Pre-edit blast radius & isomorphic sibling discovery saves **`-98.36%`** chars (vs. blindly reading 15 full files); on RustGraph's own 3-crate Rust repo, static `calls` resolution is **`55.18%`** (74 indexed files, v0.4.0 R17 `5d72341` direct Release A/B `54.94% -> 55.18%`, `4,716 / 8,547`) because unresolved external/dynamic/macro edges are never guessed. On public controlled regression fixtures, Wave 2 4-language 44-case cross-file call recall rises **`54.5% → 100.0%`** (FP **`6 → 0`**, [r7_hook_and_resolver_wave2.rs](crates/t3-rustgraph/tests/r7_hook_and_resolver_wave2.rs)), `git mv` multi-line module renames reach **`0% → 100%`** ([r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs)), and R12 verifies safe Node/Python stdlib pruning plus Rust alias/variant precision ([r12_stdlib_and_workspace_precision.rs](crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs)). R17 direct Release A/B on the real self-repo (74 indexed files) additionally lifts `type_ref` to `87.69%`, `sql_table` to `89.70%` with inline `CREATE TABLE/VIEW` DDL (`0` fake symbols), and full-graph resolution to `64.54%`. Separately, the controlled cross-language fixture ([r17_typeref_rpc_sql_precision.rs](crates/t3-rustgraph/tests/r17_typeref_rpc_sql_precision.rs)) binds 2–3 segment `rpc_dispatch` actions `7/7` (`100%`, `0` self-loops, `0` FP). v0.5.0 (R18 `029958d`, [r18_resident_health_and_inc_speedup.rs](crates/t3-rustgraph/tests/r18_resident_health_and_inc_speedup.rs)) further resolves Rust cross-crate `{self as alias}` / `::` re-exports (`calls +4` / `ALL +8`, `64.51% -> 64.56%`) and orders `callers()` production-first per depth (`callers("review_brief", 1, 15)` production recall `0% -> 100%`, `tools.rs:557` Rank #1). v0.7.0 (R20 `c5b69c0`, [r20_fields_valuerefs_select_tests.rs](crates/t3-rustgraph/tests/r20_fields_valuerefs_select_tests.rs)) adds 4-language struct/interface/enum field indexing (`0/6 -> 6/6`, cross-crate guard field `0 -> 1`, `0 FP` short-name guard), Rust/JS/ESM non-call value refs & static `await import('./x')` (`1/13 -> 13/13`, `0 FP`), and complete multi-line `callers` (`1/3 -> 3/3`, compact `:14,15,16`), lifting self-repo resolved edges `64.36% -> 67.89%` (`+1,700` resolved edges; candid trade-off: cold index P50 `+41.42%`, DB `+13.47%`). v0.8.0: literal hits resolve inside bodies via AST, production-first ordering, cross-file diversity. |
| **4. Test & Build** | `select_minimal_tests` + R11 diff obligations | Combines 3-hop reverse call traversal + test import affinity + R11 real diff `impact_between` obligations (deleted callers, renamed importers, cross-language `routes.ts -> client.ts -> client.test.ts` contract consumers), lifting controlled R11 diff-obligation fixture coverage and targeted test recall from **`0% → 100%`**. v0.7.0 (R20 `c5b69c0`, [r20_fields_valuerefs_select_tests.rs](crates/t3-rustgraph/tests/r20_fields_valuerefs_select_tests.rs)) further expands `select_tests` across intra-file `#[cfg(test)]`, cross-crate integration, JS/TS, and co-change contract suites (`1/4 -> 4/4` Rust with `0` unannotated helper FP; `1/6 -> 6/6` JS/TS with `0 FP`). Running hit tests during edits catches broken links and build regressions early before full-suite sign-off — continuously verified on RustGraph's zero-trust CI (**`706/706`** nextest + `3×` workspace test soak with `0` flake, `clippy -D warnings`, `cargo deny`, and all 3 GitHub Actions CI jobs on `ubuntu-latest`, `macos-latest`, and `cargo-deny` green). |
| **5. Review & Ship** | `review_brief` + `public_api_guard` + readonly hook | Budgeted to **`12 KiB` by default** (`--budget 4096` restores `<= 4 KB`) (`-82.4%` / `5.7×` vs. uncapped brief, measured at the former `<= 4 KB` cap; v0.8.0 defaults to 12 KiB), upgraded in v0.6.0 (R19 `345a38f`) with zero-degradation priority truncation & duplicate `ContractConsumerUpdate` aggregation (`×N refs`, preserving **`100%`** P0 breaking APIs & unmodified local direct callers at both `2 KB` and `4 KB`) and in v0.7.0 (R20 `c5b69c0`) with field-signature risk escalation (`medium -> high` + `public_api_guard`) plus `cochange_peers` smooth `1/N` decay up to `150` files (`50`-file real feature commits recalled, `160`-file bulk migrations `0` noise); single-process `git cat-file --batch` in-memory baseline delivers **`100%`** recall on 3 escaped-bug regression fixture classes + `base_files` `public_api_guard` breaking-export fixture recall **`0% → 100%`** (even with `0` internal callers) + **`0%`** pre-existing noise leakage + **`0`** false positives on comment-only edits ([r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs)); strict Git linked-worktree overlay isolation + **`0.20–0.24 ms`** zero-write readonly hook. v0.8.0: `-old/+new` diff hunks, Top-K callers/guards ±6 lines, `12 KiB` default budget (`--budget 4096` for `<= 4 KB`). |

## Install and build

Download prebuilt `macOS arm64` / `Linux x86_64` binaries directly from [GitHub Releases](https://github.com/kingmaozi/rustgraph/releases) and verify checksums against `SHA256SUMS.txt`.

Or install from source (requires the Rust `1.100.1` toolchain pinned in `rust-toolchain.toml`):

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
rustgraph --root /path/to/repo search parse_config handle_request --context 5 --format markdown
```

Data directory resolution, in order: `--data-dir` flag, then `RUSTGRAPH_DATA_DIR` env var, then `$XDG_CACHE_HOME/rustgraph`, then `$HOME/.cache/rustgraph`. Start the MCP server with `rustgraph mcp --root /path/to/repo` (add `--readonly` to serve queries without triggering sync).

Batch search and bounded context (v0.8.0): pass several terms in one `search` call to share one snapshot — `rustgraph --root /path/to/repo search parse_config handle_request --context 5 --format markdown` — or omit `--context` for an automatic ±5-line window on low-fanout hits (`--context 0` disables it). Tune the managed resident pool with `RUSTGRAPH_RESIDENT_BUDGET_MB=128 rustgraph --root /path/to/repo mcp --readonly` (default `64 MiB`, clamped `16..=512 MiB`; managed bytes, not a process-RSS hard limit).

## Try It on Your Own Repo in 10 Seconds

Don't take README benchmarks on faith — run these 3 commands on any repository you own to verify real wall-clock indexing speed, on-disk SQLite size, symbol/edge counts, and diff-aware output in under 10 seconds:

```bash
time rustgraph --root /path/to/your-repo index
rustgraph --root /path/to/your-repo status
rustgraph --root /path/to/your-repo review-brief --base HEAD --format markdown
```

- **`index`**: measures real cold-index wall time on your own files.
- **`status`**: prints exact `fileCount`, `symbolCount`, `edgeCount`, language breakdown, and `dbPath` (inspect actual on-disk SQLite size directly with `ls -lh` on `dbPath`).
- **`review-brief --base HEAD`**: produces a live `12 KiB` by default (`--budget 4096` restores `<= 4 KB`) diff-aware review brief for your current working-tree edits (or pass `--base main` for branch diffs).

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

### Google Antigravity (AGY)

Add to global `~/.gemini/config/mcp_config.json` (or open **Plugins → Installed → MCP Servers → Copy Config File Path** in Antigravity App to locate the active config file; plugins use `plugins/<plugin-name>/mcp_config.json`):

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

Verify and manage: run `/mcp` in the Antigravity CLI to inspect or reload servers, or open **Plugins → Installed → MCP Servers** under the **Software Engineering** layout in Antigravity App/IDE (or **... → MCP Servers** in the editor sidebar).

### Muse Code

Register in one command via the CLI (writes globally to `~/.config/muse/settings.json`; pass `--project` to write `<repo>/.mcp.json`):

```bash
# User-global (~/.config/muse/settings.json)
muse mcp add rustgraph -- rustgraph mcp --root /path/to/repo

# Project-scoped (<repo>/.mcp.json)
muse mcp add rustgraph --project -- rustgraph mcp --root /path/to/repo
```

Or manually add under `mcpServers` in `~/.config/muse/settings.json` (or `<repo>/.mcp.json`):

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

Run `muse mcp list` to verify the mounted server status.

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

All 12 MCP tools accept `format` (`markdown` or `json`) and **default to compact `markdown` as of v0.6.0** (cutting combined payload `-55.07%` vs `v0.5.0`; pass `"format": "json"` for structured JSON output, while CLI `rustgraph status`/`index`/`hook` keep default `json` for script compatibility). Lists (`targets`, `symbols`, `files`, `paths`, `changed_files`) accept either string arrays or single strings, with forgiving parameter aliases (`relPath`/`path`, `files`/`paths`, `target`, short-form `changes[]`, and matching-workspace `projectRoot` accepted while out-of-workspace `projectRoot` is strictly rejected). `refs` accepts `"path:42"` / `"path:L10-L40"` shorthand, `fileSha`-free live range objects, or full `EvidenceRef` items returned by `rustgraph_context_pack`; `changes` accepts shorthand strings/objects or full `ChangedRange` objects; `rustgraph_context_pack` and `rustgraph_select_tests` automatically compute working-tree or `base_ref` diffs (with in-memory `git cat-file --batch` baselines) when `include_diff=true` or `base_ref` is supplied.

## CLI reference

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
    REF: path:42 or path:L10-L40. Please batch multiple refs in one call.
    Up to four context bodies and a caller are on by default. Disable with --no-snippets or enable with --snippets (alias --with-evidence).
  --version, -V | --help, -h
```

Examples:

```bash
rustgraph --root /path/to/repo hook --prompt "fix login timeout"
rustgraph skeleton --max-modules 12 --format markdown
rustgraph search parse_config --lang rust --limit 10 --format markdown
rustgraph search parse_config handle_request --context 5 --format markdown
rustgraph search parse_config --format markdown
rustgraph search parse_config --context 0 --format markdown
rustgraph callers handle_request --depth 2 --format markdown
rustgraph callees handle_request --depth 2 --format markdown
rustgraph impact handle_request --depth 2 --format markdown
rustgraph blast-siblings --target handle_request --depth 2 --format markdown
rustgraph cochange-peers --path src/lib.rs --limit 10 --format markdown
rustgraph context-pack --symbol handle_request --budget 4096 --format markdown
rustgraph context-pack --diff --budget 4096 --format markdown
rustgraph review-brief --base main --format markdown
rustgraph select-tests --diff --max-tests 10 --format markdown
rustgraph select-tests --base main --max-tests 10 --format markdown
rustgraph read-evidence src/lib.rs:10-40 --format markdown
rustgraph read-evidence src/lib.rs:10-40 src/main.rs:1-20 --format markdown
RUSTGRAPH_RESIDENT_BUDGET_MB=128 rustgraph --root /path/to/repo mcp --readonly
```

## Measured Impact, Benchmarks & Footprint

All measurements below come from Release builds on Apple Silicon (macOS) in isolated temporary directories, recorded in [CHANGELOG.md](CHANGELOG.md) and the reproducible test suites in this repository (`crates/t3-rustgraph/tests/`). Strictly apples-to-apples same-repo benchmarks come first, and latency tiers (in-process resident CSR, persistent MCP stdio, and fresh CLI subprocess) are reported separately so cold-process wall time is never mixed with in-process microseconds.

### 1. Head-to-Head vs. Mainstream CodeGraph Tools (Apples-to-Apples)

Measured on the same **598-file multi-language monorepo** snapshot (521 indexed source files / ~12.5k symbols / ~78.7k edges) and the **35-task 6-language gold benchmark** in isolated directories on Apple Silicon (macOS). Strictly apples-to-apples indexing, disk, RSS, and distribution metrics are listed first:

| Metric | **RustGraph** | `colbymchenry/codegraph 1.6.7` | `codebase-memory-mcp 0.13.0` | `CodeGraphContext 0.6.16` |
|---|---:|---:|---:|---:|
| **Cold index time** | **`0.93 s`** (`16.5×` / `3.5×` / `284×` faster) | `15.31 s` | `3.29 s` | `263.8 s` |
| **Single-file incremental** | **`31–66 ms`**¹ | `726 ms` | `3,532 ms` | `242.4 s` |
| **No-op sync** | **`5–13 ms`** (report / wall) | `371 ms` | `701 ms` | `235.1 s` |
| **Index size on disk** | **`35.4 MB`** | `124.5 MB` (`3.5×`) | `208.5 MB` (`5.9×`) | `256.9 MB` (`7.3×`) |
| **Peak OS RSS** | **`112.3 MB`** (resident CSR `11.0 MiB`; persistent MCP `~143–149 MiB`) | `2,099 MB` | `5.8 MB`³ | `3,061 MB` |
| **Distribution size** | **`~30 MiB`** (15 langs) / **`~10 MiB`** (6 langs) | `297.9 MB` | `336.3 MB` | `209.3 MB` |
| **`search` P50** (in-process CSR / MCP / cold CLI)² | **`4.63 µs`** (in-process CSR, not cold CLI) / `0.30 ms` / **`9.5 ms`** (cold CLI) | `141 ms` | `710 ms` | `615 ms` |
| **`callers` P50** (in-process CSR / MCP / cold CLI)² | **`23.7 µs` / `0.26 ms` / `18.9 ms`** | `147 ms` | `1,415 ms` | `614 ms` |
| **`impact` P50** (in-process CSR / MCP / cold CLI)² | **`36.2 µs` / `0.27 ms` / `22.0 ms`** | `155 ms` | `703 ms` | `1,843 ms` |
| **Hook RO open / MCP cold start** | **`0.20–0.24 ms`** RO (zero writes) / **`3.47 ms`** MCP P50 | — | — | — |
| **35-task 6-lang gold F1** | **`0.8837`** raw / **`0.9548`** (`--lang`, `97.94%` R) | `0.5281` | `0.4904` | `0.2987` |

1. `31.1 ms` on a local function-body edit; `58 ms` report / `66.0 ms` wall in the 15-language Phase 1.6 run (`69.9 ms` for adding a new isolated function). Building on R9 (`-11.0%` cold index / `-12.2%` CSR build on 400 files), R13 (`b9c29b3`, [r13_packed_csr_and_snapshot_speed.rs](crates/t3-rustgraph/tests/r13_packed_csr_and_snapshot_speed.rs)) further cut `build_resident_snapshot` P50 by `-25.3% ~ -41.8%` (self-repo / 400-file `synth_400`), managed resident RAM by `-11.55% ~ -15.08%`, self-repo cold index P50 by `-8.8%` (`-13.4%` P95), single-file incremental P50 by `-5.7%`, and `synth_400` resident `search` P50 by `-11.5%` (`-27.3%` P95).
2. Three latency tiers are listed separately without mixing: **in-process CSR** = resident CSR table lookup P50 inside an already-loaded process on the 598-file snapshot (**not** cold CLI process startup; `callees` depth 2 is `0.79 µs`; standalone `rustgraph-mcp` hot CSR queries run in `0.07–0.23 ms`, `7.1%–21.1%` faster with flat arena + `u32` CSR); **MCP** = persistent stdio MCP end-to-end P50 on the 553-file multi-language monorepo; **cold CLI** = fresh OS subprocess wall-time P50 on the 598-file snapshot (same cold-process invocation model as the external CLI tools).
3. `codebase-memory-mcp` uses a background daemon; `/usr/bin/time -l` measures only the CLI launcher process and excludes the daemon's RSS.

### 2. Disk Space, RAM & Binary Footprint

| Resource | RustGraph (Measured) | Comparison / Guardrail |
|---|---|---|
| **Binary size (all 15 languages, `lang-all`)** | **`~30 MiB`** (`29.97–30.13 MiB`) | **`7×–11×` smaller** than `CodeGraphContext` (`209.3 MB`), `colbymchenry/codegraph` (`297.9 MB`), `codebase-memory-mcp` (`336.3 MB`); zero Node/Python/Docker/LLM runtime |
| **Binary size (core 6 languages)** | **`~10 MiB`** (`10.16 MiB`) | `t3-rustgraph` with `--no-default-features` (Rust, TS/TSX, JS, Python, Go, SQL; 8 optional feature combinations) |
| **Disk index (`graph.sqlite`, ~30-file repo)** | **`1.5–3.5 MiB`** (`1.47–3.47 MiB`) | Measured on 29–33 file repos (423–892 symbols / 3.5k–6.5k edges) |
| **Disk index (`graph.sqlite`, 436–598 files)** | **`31–50 MiB`** (`~63 KB/file`, `~2.95 KB/symbol`) | 598-file repo: **`35.4 MB`** vs. `colbym` `124.5 MB` (**`3.5×`**), `codebase-memory-mcp` `208.5 MB` (**`5.9×`**), `CodeGraphContext` `256.9 MB` (**`7.3×`**); `DELETE` journal leaves **zero `-wal`/`-shm` files** |
| **Resident CSR RAM (`managed_bytes`)** | **`11.0–12.6 MiB`** (550–598-file repos) | Pure-safe flat string arena (`Intern`) + `u32` indexes (R9 `-5.0%`) + R13 `PackedIndex` flat inverted lists (another **`-11.55% ~ -15.08%`** RAM & **`-25.3% ~ -41.8%`** `build_resident_snapshot` P50); `17%–20%` of the default `64 MiB` budget (`RUSTGRAPH_RESIDENT_BUDGET_MB` `16..=512 MiB`) |
| **Binary CSR snapshot cache (v0.8.0)** | `graph.csr.bin` sidecar, P50 `2,532,883 B` (79-file repo) to `19,898,464 B` (645-file repo) | Disposable accelerator: generation-bound header + SHA-256 trailer, pure-safe checked decode, SQLite authoritative with fallback on mismatch; deleting it is safe |
| **Multi-repo LRU memory guardrail** | **`77.9 MiB` under legacy `90 MB` (90000000 bytes) · `64 MiB` default pool (LRU eviction)** | Historical result, not re-measured under `64 MiB`: 3 × 1,000-file repos (3,000 files / 180,000 symbols total, `77.9 MiB` combined) fit the legacy `90 MB` pool (90000000 bytes), with resident `search` P95 `1.46 µs` (in-process CSR); under the current default `64 MiB` pool (`RUSTGRAPH_RESIDENT_BUDGET_MB` `16..=512 MiB`, managed bytes ≠ process RSS) snapshots exceeding the budget are LRU-evicted instead |
| **Whole-process peak OS RSS** | **`74–114 MiB`** cold index (`112.3 MB` on 598-file repo) · **`~143–149 MiB`** persistent MCP | **`14×–19×` less RAM** than `colbym` (`2,099 MB`), **`21×–27×` less** than `CodeGraphContext` (`3,061 MB`) |

**On-disk storage slimming mechanisms (`schema_version = 3`):**

- Dual-layer bundle/generated-output filtering + `.rustgraphignore` clears **`100%`** of bundle noise before indexing.
- `PRAGMA auto_vacuum = INCREMENTAL` + `prune` reclaims **`-34.7%`** of database size after cleanup.
- Compact worktree slots (`cg_worktrees`: `w1`, `w2`, …) + external-content FTS5 (`content='cg_symbols'`) + contentless-delete FTS5 (`content='', contentless_delete=1`) avoid duplicating symbol text across scopes.
- 12 auxiliary `STRICT` tables clustered with `WITHOUT ROWID` + partial `idx_cg_symbols_body_hash` (`WHERE body_hash <> ''`) cut DB size by **`-6.9%` to `-8.0%`** (and `Impact` P95 by `-20%`).
- Safe multi-language stdlib noise pruning: R8 (Rust / Python / Go) cut multi-language fixture total edges by **`-59.21%`** and DB size by **`-13.76%`**, lifting self-repo `calls` resolution from `47.51% -> 54.67%`; R12 (`91772e6`) extended safe evidence-based pruning to JS/TS Node (`node:*` / built-ins) and Python stdlib imports plus Rust workspace type-alias and enum-variant resolution, lifting `RustGraph` self-repo `calls` resolution to **`54.86%`** (`4,082 / 7,441`) with `0` regressions on resolved edges ([r12_stdlib_and_workspace_precision.rs](crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs)); v0.4.0 (R17 `5d72341`, 74 indexed files, direct Release A/B) further reaches **`55.18%`** (`4,716 / 8,547`; `54.94% -> 55.18%` vs v0.3.0). R16 (`e474aba`) further dedupes linked-worktree sharing via `cg_wt_shares` + immutable `s<N>` slots: 4-worktree DBs shrink `-51.1% ~ -53.0%` with `cg_edges` `-58.3% ~ -78.9%` and `0` freelist pages ([r16_worktree_dedup_and_edge_slim.rs](crates/t3-rustgraph/tests/r16_worktree_dedup_and_edge_slim.rs)).

### 3. Token & Context Savings (vs. Blind Full-File / Full-Diff Reading)

Measured on a real **553-file multi-language monorepo** (~13.9k symbols / ~89.9k edges) comparing exact on-disk character counts when an agent blindly reads full files or full diffs against RustGraph's bounded responses (token savings estimated at `3.5–4.0` chars/token). **Baseline note:** percentages such as `-99.71%` are relative to **an agent blindly reading 42 full source files** — not relative to manual `ripgrep`.

| Workflow Scenario | Agent Blind Full-File / Diff Baseline | RustGraph Bounded Output | Reduction (vs. Blind Read) | Est. Tokens Saved / Call |
|---|---:|---:|---:|---:|
| Core feature localization (`context_pack` vs. blindly reading 42 full files) | 2,051,520 chars | **6,046 chars** | **-99.71%** | **~511k–584k** |
| Pre-edit blast radius & siblings (`blast_siblings` vs. blindly reading 15 full files) | 477,208 chars | **7,829 chars** | **-98.36%** | **~117k–134k** |
| Large 47-file PR impact (`impact_diff` vs. full diff + 47 full files) | 5,418,714 chars | **41,798 chars** | **-99.23%** | **~1.34M–1.54M** |
| Repo architecture onboarding (`architecture_slice` vs. full module files) | 184,256 chars | **5,900 chars** | **-96.80%** | **~45k–51k** |

On a smaller **29-file Rust repo** (~890 symbols / ~6.5k edges), the same primitives reduce blind full-file / full-diff context by **`-99.42%`** (`context_pack`), **`-99.18%`** (`blast_siblings`), **`-91.53%`** (`impact_diff`), and **`-42.98%`** (`architecture_slice`).

**Protocol & format compression (over JSON / multi-call baselines):**

- `review_brief`: budgeted to **`12 KiB` by default** (`--budget 4096` restores `<= 4 KB`), cutting prompt tokens by **`-82.4%` (`5.7×`)** (measured at the former `<= 4 KB` cap; v0.8.0 defaults to 12 KiB) while speeding up hot runs by `-54.2%` (`2.19×`) via single-invocation Git diff; v0.6.0 adds zero-degradation priority truncation & duplicate `ContractConsumerUpdate` aggregation (`×13 refs` on `poly400`, keeping `100%` P0 breaking APIs & unmodified direct callers even at `2 KB`).
- `context_pack_v3`: signal ranking + zero-allocation `ByteCounter` tight budget fitting cuts prompt tokens by **`-78.2%` to `-83.1%`** (vs. uncompressed v2 / JSON) and lowers P50 latency by `-20.9%`.
- Single diff-aware `context_pack(include_diff=true)`: cuts bytes by **`-63.7%`** and P50 latency by **`-52.4%`** compared with chaining 3 separate graph/diff calls.
- Compact `format: "markdown"` across **all 12 MCP & CLI tools** (default on MCP as of v0.6.0; pass `"format": "json"` for JSON): dual-repo direct Release A/B cuts combined payload **`-55.07%`** across 11 query tools (`99.86%` semantic retention; `-56.2%` self-repo / `-48.7%` `poly400`; `rustgraph_read_evidence` `-82.0%` / `5.6×`).
- `read_evidence_fair`: fair multi-file slicing increases slice coverage by **`9×`** within the same byte budget.

### 4. Accuracy, Controlled Regression Fixtures & Worktree Safety

- **Real-repo static `calls` resolution & R12 safe stdlib pruning**: On `RustGraph`'s own 3-crate Rust codebase (v0.4.0, R17 `5d72341`; R12 `91772e6` contributed the safe stdlib pruning and Rust workspace alias/variant precision), static `calls` resolution is **`55.18%`** (74 indexed files, direct Release A/B `54.94% -> 55.18%`, `4,716 / 8,547`), with the remaining `~45%` intentionally left unresolved (external crates, trait objects/dynamic dispatch, macros, unannotated closures) rather than guessed by tail name. R12's reproducible fixture ([r12_stdlib_and_workspace_precision.rs](crates/t3-rustgraph/tests/r12_stdlib_and_workspace_precision.rs)) verifies evidence-backed Node (`node:*`/built-ins) and Python stdlib call-noise pruning (preserving locally shadowed bindings, relative imports, and wildcard namespaces) alongside Rust workspace type-alias and enum-variant payload resolution with zero lexical fallback. R14 ([r14_result_alias_and_split_impl_precision.rs](crates/t3-rustgraph/tests/r14_result_alias_and_split_impl_precision.rs)) resolves custom `Result`/`Option` wrapper aliases and split-`impl` receivers (`12/12` controlled recall, `0` FP); R15 ([r15_cross_crate_audit_and_signatures.rs](crates/t3-rustgraph/tests/r15_cross_crate_audit_and_signatures.rs)) covers cross-crate signatures (`0% -> 100%`, intra-crate `+0 B`) and `.rmeta`/`build.rs` audits; R17 ([r17_typeref_rpc_sql_precision.rs](crates/t3-rustgraph/tests/r17_typeref_rpc_sql_precision.rs)) covers the `type_ref`/`rpc_dispatch`/inline-DDL precision above.
- **35-task 6-language gold benchmark (Go / TS / SQL / JS / Rust / Python)**: **`F1 = 0.8837`** raw (`29/35` perfect) and **`F1 = 0.9548`** with `--lang` (`97.94%` recall, **`30/35` perfect**, common 32 non-SQL tasks **`0.9655`**) — **`+35.6` to `+58.5` percentage points** ahead of `colbymchenry/codegraph` (`0.5281`), `codebase-memory-mcp` (`0.4904`), and `CodeGraphContext` (`0.2987`).
- **Controlled fixture — Wave 2 4-language cross-file calls & `git mv` renames**: On the public 44-case high-difficulty Rust / TypeScript / Python / Go regression fixture ([r7_hook_and_resolver_wave2.rs](crates/t3-rustgraph/tests/r7_hook_and_resolver_wave2.rs): arbitrary workspaces, `pub use` re-exports, `#[path]`, `await`/`Promise<T>`, `tsconfig` paths, typed/union Python annotations, Go multi-value `:=` & same-package cross-file calls with cross-package isolation), recall rose from **`54.5% -> 100.0%`** and false positives dropped from **`6 -> 0`**. On the public R11 rename fixture ([r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs)), multi-line `git mv` module renames (pure moves and header-edited moves) achieve **`0% -> 100%`** whole-file symbol & old-import recall.
- **Controlled fixture — diff-aware `review_brief` & `public_api_guard`**: Automatically loads in-memory baselines via single-process `git cat-file --batch` (up to 64 files, graceful non-git/unborn fallback) for `SignatureChanged` / `Deleted` / `Renamed` detection, residual caller/contract-consumer recall, and `base_files`-mode `public_api_guard` — achieving **`0% -> 100%`** recall on breaking export deletions/signature changes even with `0` internal callers, **`100%`** recall on 3 escaped-bug fixture classes, **`0`** false positives on comment/whitespace-only edits, and **`0%`** pre-existing noise leakage on the public regression suite ([r11_diff_context_and_api_guard.rs](crates/t3-rustgraph/tests/r11_diff_context_and_api_guard.rs)).
- **Controlled fixture — obligation-aware minimal test selection (`select_minimal_tests`)**: Combines 3-hop reverse call traversal (`direct_call > transitive_call > profile_coverage > test_import > module_or_stem`), test-file import affinity, and R11 real diff `impact_between` obligations (deleted callers, renamed importers, cross-language `routes.ts -> client.ts -> client.test.ts` contract consumers) to lift controlled diff-obligation fixture coverage and targeted test recall from **`0% -> 100%`**.
- **Strict Git worktree isolation & zero-write safety**: Linked worktrees overlay the base scope via compact slots (`cg_worktrees`) with strict per-worktree deletion tombstones and zero cross-worktree/cross-project leakage; readonly hooks use `t3_strict_ro` (real SQLite `SHARED` locks, never `immutable=1`), macOS single-syscall `O_NOFOLLOW_ANY`, and a fail-closed 20-byte WAL header guard (`0.205 ms` P50 / `0.389 ms` P95 for `open_readonly_offline + project_skeleton`, well under the `< 5 ms` budget). R16 (`e474aba`) sharing keeps `Store == Resident` identical on 4-worktree fixtures while shrinking DBs `-51.1% ~ -53.0%` ([r16_worktree_dedup_and_edge_slim.rs](crates/t3-rustgraph/tests/r16_worktree_dedup_and_edge_slim.rs)); v0.5.0 (R18 `029958d`, [r18_resident_health_and_inc_speedup.rs](crates/t3-rustgraph/tests/r18_resident_health_and_inc_speedup.rs)) cuts linked-worktree incremental P50 `-22.72% ~ -34.97%` across AS1–AS3b with active `cg_wt_shares = 1,080` (`freelist_count = 0`) and caches same-generation health queries (`268.10×` `bloat_signals`, `136.30×` `detect_cycles` on `large_1200`, `Store == Resident`, strict zero-write).
- **Honest scope boundary (structural vs. conceptual queries)**: Lexical/structural FTS5 achieves `100%` file-level Hit@5 on symbol/identifier queries, while purely conceptual cross-language queries are outside pure FTS5 by design. RustGraph by default sticks to pure lexical/structural retrieval, with zero embedded model weights or external inference dependencies.

Per-version measured comparison tables and schema notes live in [CHANGELOG.md](CHANGELOG.md), and release gates and the version contract are defined in [docs/RELEASE_POLICY.md](docs/RELEASE_POLICY.md).

### 5. v0.10.0 vs v0.9.0 measured improvements (same-host three-version A/B)

Same-host serial alternating three-version A/B (`v0.7.0` / `v0.9.0` / R31 `712185d`, finalized at `4a010a4`) over anonymized corpora (`Small-Rust`, `Large-RustTS` with linked worktree `P1a-wt`, `Large-Polyglot`, `Corpus503`; all `schema_version = 3`). All raw samples are retained with zero slow-value filtering; P50/P95 use nearest-rank.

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

Mechanism: L1 lazy rebindings (`store/scope.rs`, `query.rs`, `context.rs`), L2 knives 1/3 CSR and PageRank speedups (`resident/csr.rs`, `store/rank.rs`), knife 2 P4 zero-reread handoff via `RustGraph::open_or_sync_with_pool`, and L2a lazy resolve index (`store/resolve.rs`), plus the public `.t3/` engineering charter, `.agents/skills/`, and G2 full-suffix scan (`253973b`). Disclosures: (1) 3 `.t3/goals.json` long-term targets (`220 / 180 / 250 ms`) currently measure `277.0 / 212.6 / 258.3 ms` (`-33.6%` to `-39.6%` vs `v0.9.0`; remainder in single-builder `csr::load` and atomic persistence); (2) CLI `hook-bare` wall clock (`5.46–5.84 ms`) includes `~4.3–4.8 ms` macOS process spawn/teardown overhead (Rust `main` `~1.02 ms`, no OS constant subtracted); (3) linked worktree `P1a-wt` has a 1-ULP IEEE-754 f64 summation-order delta in `cg_pagerank` (`1.355e-20` vs `v0.9.0`, `1.735e-18` vs cold) with `0` diff in `fan_in` and `community_id`. `t3-rustgraph` remains `0.1.0` ABI with `schema_version = 3`, 12 MCP tools, and `0` new `unsafe`; existing databases open read-only in place with zero writes and no migration. Full tables are in [CHANGELOG.md](CHANGELOG.md).

## Workspace and storage

- `crates/t3-core` — pure-safe primitives (`SafePathGuard`, `FlockGuard`, `VerifiedProjectIdentity`, `WorktreeContext`, `ro_vfs`, `sha256_hex`, `T3Error` / `T3Result`); zero `unsafe`.
- `crates/t3-rustgraph` — the code graph engine: Tree-sitter extraction, SQLite store, query and context APIs.
- `crates/rustgraph-mcp` — the `rustgraph` binary: CLI plus stdio MCP Server.

Storage uses `STRICT` SQLite tables (`WITHOUT ROWID` on 12 auxiliary tables) with a `DELETE` journal, incremental vacuum, compact worktree slots in `cg_worktrees`, and FTS5 full-text search. Direct SQLite readers should follow the slot-resolution, `WITHOUT ROWID`, and `rowid` join guidance in [CHANGELOG.md](CHANGELOG.md).

## Documentation

- [CHANGELOG.md](CHANGELOG.md) — release notes, per-version measured comparisons, and schema notes.
- [docs/RELEASE_POLICY.md](docs/RELEASE_POLICY.md) — release gates and version contract.

## License

Released under the MIT License. See [LICENSE](LICENSE).
