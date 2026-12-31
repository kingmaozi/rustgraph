# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### SQLite Storage & Schema Notes (schema_version = 3)

- Linked worktrees borrow identical files by relative path, content hash and extractor version. The new `cg_wt_shares` table maps borrowers to immutable `s<N>` slots. The `idx_cg_wt_shares_source` index supports reverse lookups and cleanup after the last borrower releases a file. The base remains self-contained.
- Writable opens add the table and index to existing v3 databases. Offline readers check the available schema and use the original visibility rules when the table is absent, without writing to the database or creating sidecars.
- Inherited calls reuse edges when the visible symbol and destination path still match after rebinding. The index audit retained all eight `cg_edges` indexes for destination, source, kind, import and file probes, including file promotion and deletion. Incremental vacuum returns free pages after pruning, promotion and orphan cleanup. Legacy databases defer full vacuum until enough pages accumulate.

## [0.3.0] - 2026-12-31

Milestone release covering batches R11–R13 and open-source engineering infrastructure upgrades. The `t3-rustgraph` crate keeps version `0.1.0` and `schema_version = 3` for zero-drift host ABI compatibility (`extractor_version = 14`, `edge_resolver_version = 11`).

### Measured Improvement vs v0.2.0

| Metric / Dimension | v0.2.0 Baseline | v0.3.0 Measured | Net Improvement | Fixture / Scope |
|---|---|---|---|---|
| Resident snapshot build, RAM & search | 13 separate `Csr` inverted indexes & per-symbol `cg_pagerank` subqueries | Flat `PackedIndex` + zero-fragmentation rank CSR | Snapshot P50 `-41.8%` / P95 `-42.0%`, managed RAM `-15.08%`, search P50 `-11.5%` / P95 `-27.3%` | `synth_400` 400-file fixture (R13 `b9c29b3`) |
| Self-repo snapshot, cold/incremental index & Hook RO | `v0.2.0` resident snapshot, cold/incremental index & Hook RO | Hook RO `0.21–0.23 ms` P50 (strict zero-write), `471/471` nextest x3 (`0` flake) | Snapshot P50 `-25.3%` / P95 `-27.7%`, managed RAM `-11.55%`, cold P50 `-8.8%` / P95 `-13.4%`, inc P50 `-5.7%` | `RustGraph` 3-crate self-repo (R13 `b9c29b3`) |
| Readonly Hook `project_skeleton(<=24, <=24)` fast path | `ReadState::load` + `sqlite_master` scan path | Direct `cg_hook_summary` fast path (strict zero-write; unblocks `macos-latest` `2 ms` CI gate) | `-33.2%` Release / `-51.5%` Debug latency (zero threshold relaxation) | Readonly Hook path (`84c5e86`) |
| Diff-aware `rustgraph_context_pack` vs 3-tool chain | 3-tool chain (diff + impact + context_pack) | Single diff-aware `rustgraph_context_pack` call | `-63.7%` bytes & `-52.4%` P50 latency | Diff-aware MCP workflow (R11 `b2ea9ec`) |
| `base_files` `public_api_guard`, `git mv` rename & `select_tests` | `0%` controlled fixture recall | `100%` controlled fixture recall (`0` FP) | `0% -> 100%` recall (`0 FP`) | Controlled diff/rename/obligation fixtures (R11 `b2ea9ec`) |
| Node.js/Python stdlib pruning & Rust workspace precision | Multi-language fixture `calls` resolution `40.74%` | Fixture `calls` `88.24%`; self-repo `54.86%` (`4,082 / 7,441`, `0` valid edges lost) | Fixture total edges `-20.41%`, `calls` `40.74% -> 88.24%` | Multi-language fixture & 3-crate self-repo (R12 `91772e6`) |

### Added

- **Diff-aware `rustgraph_context_pack` & obligation-aware `rustgraph_select_tests` (R11 `b2ea9ec`)**: Added `changes`, `base_ref`, and `include_diff` to `rustgraph_context_pack` (single call replaces a 3-tool chain; measured `-63.7%` bytes and `-52.4%` P50 latency) and upgraded `rustgraph_select_tests` to combine real diff contracts and cross-language obligations (`0% -> 100%` controlled fixture recall).
- **5-language mirrored homepages, AGY & Muse Code MCP guides, transparent engineering boundaries, and 10-second self-test (`629dd4a`, `f8e9235`, `3c9e5f5`, `0166c63`)**: Added symmetrically maintained homepages (`README.md`, `README.zh-CN.md`, `README.ja.md`, `README.ko.md`, `README.es.md`), Google Antigravity (AGY) and Muse Code MCP configuration instructions, explicit Tree-sitter vs. LSP engineering boundaries with candid real-repo resolution rates, and copy-pasteable 10-second self-test commands.
- **Zero-friction GitHub Issue Forms & 9-gate release automation (`3820a56`, `feb7b71`)**: Added structured GitHub Issue Form templates (`bug_report`, `precision_report`, `feature_request`, `config`) and the strict 9-gate release verification and publishing pipeline (`scripts/release-check.sh`, `.github/workflows/release.yml`, `docs/RELEASE_POLICY.md`) that automatically builds, verifies, and publishes prebuilt `macOS arm64` + `Linux x86_64` archives and `SHA256SUMS.txt` on `v*.*.*` tags.

### Changed

- **`base_files` `public_api_guard` & `git mv` whole-file rename coverage (R11 `b2ea9ec`)**: Aligned `base_files`-mode `public_api_guard` with zero redundant Tree-sitter reparsing (controlled fixture recall `0% -> 100%`, `0` FP) and added full-file rename coverage for both pure and header-edited `git mv` moves (`0% -> 100%` fixture recall).
- **Evidence-based JS/TS/Python stdlib pruning & Rust workspace precision (R12 `91772e6`)**: Added evidence-based call-noise pruning for Node.js (`node:*` and built-in core modules, ESM + CJS) and Python stdlib imports while preserving all `Imports` edges and locally shadowed bindings; improved Rust multi-crate `type_alias` and `@variants:` enum payload receiver resolution with full `warm == cold` incremental invalidation (`RustGraph` 3-crate self-repo static `calls` resolution `54.86%` = `4,082 / 7,441`, `0` previously resolved edges lost; multi-language fixture total edges `-20.41%`, `calls` resolution `40.74% -> 88.24%`).

### Performance

- **Packed CSR inverted indexes, scan elimination & flat rank CSR (R13 `b9c29b3`)**: Replaced all 13 `Csr` inverted indexes with flat contiguous `PackedIndex` arrays, eliminated redundant SQLite scans and per-symbol correlated `cg_pagerank` subqueries in `build_resident_snapshot`, and flattened `store/rank.rs` adjacency lists into a zero-fragmentation CSR layout (400-file `synth_400` snapshot build P50 **`-41.8%`** / P95 **`-42.0%`**, `snapshot.managed_bytes()` **`-15.08%`**, resident `search` P50 `-11.5%` / P95 `-27.3%`; `RustGraph` self-repo snapshot build P50 **`-25.3%`** / P95 **`-27.7%`**, managed memory **`-11.55%`**, cold index P50 **`-8.8%`** / P95 **`-13.4%`**, single-file incremental P50 **`-5.7%`**; Hook RO `0.21–0.23 ms` P50 strict zero-write; `471/471` nextest across 3 consecutive runs with `0` flake).
- **Readonly Hook `project_skeleton(<=24, <=24)` fast path (`84c5e86`)**: Bypassed `ReadState::load` and `sqlite_master` scans by querying `cg_hook_summary` directly on the readonly Hook path (`-33.2%` Release / `-51.5%` Debug latency, strictly zero-write while preserving cache-miss and `v2` fallback), unblocking the `macos-latest` `2 ms` CI gate with zero threshold relaxation.

### SQLite Storage & Schema Notes (schema_version = 3)

- `v0.3.0` keeps `schema_version = 3` with zero changes to SQLite table definitions or indexes. Only `extractor_version` advances to `14` and `edge_resolver_version` advances to `11`: the first writable open smoothly refreshes extraction and edge resolution in place, while readonly offline opens remain strictly zero-write and backward-compatible with existing `schema_version = 3` databases.

## [0.2.0] - 2026-12-31

Milestone release covering batches R4–R10. The `t3-rustgraph` crate keeps version `0.1.0` and `schema_version = 3` for zero-drift host ABI compatibility (extractor version `13`, edge resolver version `10`).

### Measured Improvement vs v0.1.0

| Metric / Dimension | v0.1.0 Baseline | v0.2.0 Measured | Net Improvement | Fixture / Scope |
|---|---|---|---|---|
| SQLite `WITHOUT ROWID` clustering & index slimming | Rowid auxiliary tables & unfiltered secondary indexes | 12 `WITHOUT ROWID` `STRICT` tables + partial indexes | DB size `-6.9%` ~ `-8.0%` (mixed fixture `-13.76%`, total edges `-59.21%`), Impact P95 `-20%` | Self-repo & mixed fixture (R5 `d0bebab`, R8 `686db6a`) |
| Flat CSR string arena & path guard pipeline | `v0.1.0` resident CSR & `SafePathGuard` | Flat `Intern` arena, `u32` index tables & `O(E)` edge scatter | Cold index `-11.0%`, CSR build `-12.2%`, resident RAM `-5.0%`, 5 resident query classes P50 `-7.1%` ~ `-21.1%` | 400-file fixture (R9 `a1aa23a`) |
| Hot `review_brief` & `context_pack_v3` latency | 2 `git` invocations & repeated serialization trimming | Single `git diff` + zero-allocation `ByteCounter` / `O(1)` prefix-sum | Hot `review_brief` `-54.2%` (`2.19x`), `context_pack_v3` P50 `-20.9%` | Hot diff & context-pack benchmarks (R6 `55ce4fb`, R10 `15f6bbc`) |
| Compact `format: "markdown"` across 11/12 MCP & CLI tools | JSON-only output on 8 graph tools & `rustgraph_read_evidence` | Compact Markdown across 11/12 MCP & CLI tools | 8 graph tools combined `-57.43%` (`2.35x`), `rustgraph_read_evidence` `-82.0%` bytes | MCP & CLI payload benchmarks (R6 `55ce4fb`, R10 `15f6bbc`) |
| Four-language cross-file call resolution & FP reduction | Wave 2 44-case recall `54.5%` (`6 FP`); mixed fixture `27.78%` | Wave 2 44-case recall `100.0%` (`0 FP`); mixed fixture `83.78%` | `54.5% -> 100.0%` recall, `6 FP -> 0 FP`, mixed `27.78% -> 83.78%`, self-repo `+644` resolved edges | Rust/TS/JS/Python/Go 44-case, mixed & self-repo (R4 `d239c0f`, R7 `36c9d9c`) |
| Safe stdlib noise pruning & self-repo calls resolution | Self-repo static `calls` resolution `47.51%` | Self-repo static `calls` resolution `54.67%` (`0` regression on resolved edges) | `47.51% -> 54.67%` (`0` resolved self-repo edges lost) | Rust/Python/Go stdlib pruning & self-repo (R8 `686db6a`) |
| Sub-ms RO Hook & critical bug fixes | RO open `0.244 ms`; `3` bugs (`FlockGuard` lock leak, WAL header guard, `>2048`-file freshness blind spot) | RO open `0.20–0.22 ms` P50 (`0.22–0.30 ms` P95, `0` writes); `0` bugs | `0.244 ms -> 0.20–0.22 ms` P50, `3 bugs -> 0` | Readonly Hook & core reliability (R6 `55ce4fb`, R7 `36c9d9c`) |

### Added

- **In-memory `base_files` baseline diffing & `ContextRequestV3` passthrough (R8 `686db6a`, R10 `15f6bbc`)**: Added optional in-memory `base_files` to `ImpactBetweenRequest`, `ReviewBriefRequest`, and `ContextRequestV3` for zero-write baseline extraction. `rustgraph-mcp` automatically feeds `review_brief` via a single-process `git cat-file --batch` loader (up to 64 files, with graceful non-git/unborn fallback), lifting `baseline_degraded=true` and delivering true `SignatureChanged`, `Deleted`, and `Renamed` detection, residual caller and contract consumer recall for deleted/renamed symbols, and zero false positives on comment/whitespace-only edits (identical across `Store` and `Resident`).
- **Compact `format: "markdown"` across 11/12 MCP & CLI tools (R6 `55ce4fb`, R10 `15f6bbc`)**: Added backward-compatible `format: "markdown" | "json"` (default `json`) to 8 graph tools (`rustgraph_skeleton`, `rustgraph_search`, `rustgraph_callers`, `rustgraph_callees`, `rustgraph_impact`, `rustgraph_blast_siblings`, `rustgraph_cochange_peers`, `rustgraph_select_tests`, combined `-57.43%` / `2.35x` byte compression) and to `rustgraph_read_evidence` (`-82.0%` bytes). Together with `rustgraph_context_pack` and `rustgraph_review_brief` (default `markdown`), 11 of 12 MCP tools now support compact Markdown output.
- **3-hop test selection with import affinity (R10 `15f6bbc`)**: Upgraded `select_minimal_tests` to 3-hop reverse call traversal (`direct_call > transitive_call > profile_coverage > test_import > module_or_stem`), test-file `imports` affinity (`test_imports_by_dst`), and preferential recognition of actual test functions.

### Changed

- **Cross-file call resolution Waves 1 & 2 (R4 `d239c0f`, R7 `36c9d9c`)**:
  - R4: Improved Rust call resolution across parent wildcards (`super::*`), `#[path]` attributes, multi-hop `pub use` re-exports, separate `impl` blocks, same-crate type aliases, and tuple/factory receivers, plus CommonJS destructuring, `module.exports`, and object-literal factories across files (self-repo `+644` resolved edges; mixed fixture `27.78% -> 83.78%`; extractor version `11`, edge resolver version `9`).
  - R7: Shipped Wave 2 four-language call resolver precision across Rust (arbitrary workspace layouts, custom `[lib]` paths, crate/module aliases, sibling `pub use` re-exports, `as_ref` transparent unwrapping, multi-hop `#[path]`), TypeScript/JavaScript (`await`/`Promise<T>`, generic/nullable type annotations, namespace/barrel and `tsconfig` paths), Python (`await` and typed annotations), and Go (`:=` multi-value returns and same-package cross-file calls with cross-package isolation). Four-language 44-case fixture recall rose from `54.5% -> 100.0%` with false positives reduced from `6 -> 0` (extractor version `12`, edge resolver version `10`).
- **Safe multi-language stdlib noise pruning (R8 `686db6a`)**: Safely pruned stdlib/builtin call noise across Rust (evidence-based `std`/`core`/`alloc` imports and stdlib methods while preserving local, crate, factory, wildcard, and workspace calls plus `HashMap::get`), Python, and Go (0 regression on resolved self-repo edges; `calls` resolution rate `47.51% -> 54.67%`; multi-language fixture total edges `-59.21%`, DB size `-13.76%`; extractor version `13`).
- **Hardened Git dirty hashing & env isolation (R4 `d239c0f`)**: Rehashes current and previously dirty files even after a full-scan fallback; isolates Git repository override environment variables across census and co-change commands; disables `fsmonitor` and `untrackedCache` during discovery.

### Fixed

- **macOS `FlockGuard` lock leak across subprocess spawns (R6 `55ce4fb`)**: Explicitly unlocks `FlockGuard` with pure-safe `File::unlock()` in `Drop` (and constructs the guard before post-lock verification) to eliminate macOS OFD/BSD flock leaks across concurrent multi-threaded subprocess spawns.
- **Zero-write WAL header guard in core readonly opener (R6 `55ce4fb`)**: Sunk the 20-byte SQLite WAL header guard into `t3_rustgraph::schema::open_readonly_offline` so all readonly consumers fail closed on WAL databases without creating sidecars.
- **`WorkspaceStamp` `>2048`-file freshness blind spot (R6 `55ce4fb`)**: Eliminated the `>2048` file freshness blind spot in `rustgraph-mcp` via a bounded single-pass walk and Git porcelain v2 status digest.

### Performance

- **SQLite `WITHOUT ROWID` clustering & index slimming (R5 `d0bebab`)**: Clustered 12 `STRICT` auxiliary tables by primary key with `WITHOUT ROWID`, dropped low-selectivity `idx_cg_symbols_kind`, converted `idx_cg_symbols_body_hash` to a partial index (`WHERE body_hash <> ''`), deduplicated `cg_decl_facts.file_sha`, and built resident token postings from borrowed fields with a shared 48-token limit and worktree range scans (DB size `-6.9% ~ -8.0%`, Impact P95 `-20%`).
- **Single-invocation Git diff for `review_brief` (R6 `55ce4fb`)**: Reduced default `diff::changes` from 2 `git` invocations to 1 when `HEAD` exists (hot `review_brief` `-54.2%` / `2.19x`).
- **Sub-millisecond readonly Hook startup (R7 `36c9d9c`)**: Added macOS single-syscall `O_NOFOLLOW_ANY` readonly probing, lazy `edge_columns` checks, and deduplicated `PRAGMA schema_version` roundtrips (Release Hook readonly open `0.20–0.22 ms` P50 / `0.22–0.30 ms` P95 with zero writes).
- **Flat CSR string arena & leaner path guard pipeline (R9 `a1aa23a`)**: Switched resident CSR storage to a pure-safe flat string arena (`Intern`), `u32` index tables, and `O(E)` linear edge scatter, and trimmed redundant syscalls in `SafePathGuard` and `cochange` (400-file fixture cold index `-11.0%`, CSR build `-12.2%`, resident memory `-5.0%`, five resident query classes P50 faster by `7.1%–21.1%`).
- **Zero-allocation budget fitting (R10 `15f6bbc`)**: Replaced repeated serialization in `context_pack_v3` and `review_brief` with zero-allocation `ByteCounter` and `O(1)` prefix-sum budget trimming (`context_pack_v3` P50 `-20.9%`).

### SQLite Storage & Schema Notes (schema_version = 3)

- Batch R5 clusters these `STRICT` tables by primary key with `WITHOUT ROWID`: `cg_meta`, `cg_worktrees`, `cg_files`, `cg_cochange`, `cg_pagerank`, `cg_module_deps`, `cg_type_facts`, `cg_symbol_keys`, `cg_arch_slice`, `cg_hook_summary`, `cg_memory_links` and `cg_decl_facts`. Direct readers should use their declared keys and resolve worktree slots through `cg_worktrees`. The first writable open migrates existing tables. Offline reads leave the previous layout intact.
- `cg_contract_sites` retains rowids because its two secondary indexes grow with the composite key. `cg_edges` keeps its integer ID and FTS5 hits still join to `cg_symbols.rowid`.
- Removed `idx_cg_symbols_kind`. The partial `idx_cg_symbols_body_hash` covers `WHERE body_hash <> ''`. Readers should avoid forcing index names.
- New declarations store an empty `file_sha`. For both layouts, use `COALESCE(NULLIF(d.file_sha,''), f.content_sha, '')` with `cg_decl_facts d LEFT JOIN cg_files f USING (worktree_id, rel_path)`. Migration retains historical hashes that differ from the file record.

## [0.1.0] - 2026-12-31

First open-source release of RustGraph: standalone single-binary `rustgraph` CLI and 12-tool stdio MCP Server, backed by the `t3-rustgraph` code graph engine and pure-safe `t3-core` primitives.

### Added

- Standalone `rustgraph` binary: CLI (`index`, `status`, `hook`, `search`, `callers`, `callees`, `impact`, `context-pack`, `review-brief`, `select-tests`, `mcp`) plus a 12-tool stdio MCP Server (`rustgraph_status`, `rustgraph_skeleton`, `rustgraph_search`, `rustgraph_callers`, `rustgraph_callees`, `rustgraph_impact`, `rustgraph_blast_siblings`, `rustgraph_context_pack`, `rustgraph_read_evidence`, `rustgraph_review_brief`, `rustgraph_cochange_peers`, `rustgraph_select_tests`). Release cold start (first MCP response): 3.72 ms P50 / 4.24 ms P95; resident CSR hot queries: 0.07-0.23 ms; hook path (in-process readonly open): 0.244 ms with zero writes.
- 15-language Tree-sitter engine in `t3-rustgraph` (Rust / TypeScript incl. TSX / JavaScript / Python / Go / SQL / Shell / Swift / C / C++ / PowerShell / Java / Kotlin / Objective-C / Zig; default feature `lang-all` with 8 optional language-feature combinations) plus deterministic SQL DDL extraction, and the 100% pure-safe `t3-core` crate (`#![forbid(unsafe_code)]`: `SafePathGuard`, `FlockGuard`, `VerifiedProjectIdentity`, `WorktreeContext`, `ro_vfs`, `sha256_hex`, `T3Error` / `T3Result`).
- Dual-layer bundle and generated-output filtering plus `.rustgraphignore`; three partial `cg_edges` indexes (`idx_cg_edges_wt_target`, `idx_cg_edges_dst_id`, `idx_cg_edges_kind`); controlled `auto_vacuum = INCREMENTAL` with `prune` space reclamation (database size -34.7% after prune; bundle noise cleared 100%).
- Deterministic `review_brief` capped at <= 4 KB with a Markdown review outline (prompt tokens -82.4%; 3 escaped-bug classes recalled 100%; 0% leakage of pre-existing noise).
- `context_pack_v3` signal ordering with tight budget fitting and `format_context_pack_v3` (prompt tokens -78.2% ~ -83.1%); fair evidence slicing via `read_evidence_fair` (9x slice coverage); cross-language minimal test selection via `select_minimal_tests`.

### SQLite Storage & Schema Notes (schema_version = 3)

1. Compact worktree slot mapping: `cg_worktrees (slot TEXT PRIMARY KEY, worktree_id TEXT NOT NULL UNIQUE) STRICT` stores linked-worktree scopes as short slots (`w1`, `w2`, ...); the base scope keeps the empty slot `""`. The next-slot counter lives in `cg_meta['worktree_slot_seq']`.
2. External-content FTS5: `cg_symbols_fts` uses `content='cg_symbols', content_rowid='rowid'` with `tokenize="unicode61 tokenchars '_-'"`, so full-text rows are indexed from `cg_symbols` by `rowid` instead of duplicating column text.
3. Contentless-delete FTS5 side table: `cg_symbols_fts_tokens` uses `content='', contentless_delete=1` with `tokenize="unicode61"`; split tokens (camelCase / snake_case fragments) are stored by `cg_symbols.rowid`.
4. Journal and readonly protocol: `DELETE` journal mode (normally no `-wal` / `-shm` sidecars), `PRAGMA auto_vacuum = INCREMENTAL`, and the `t3_strict_ro` zero-write readonly VFS (real SQLite `SHARED` locks; never `immutable=1`).
5. Guidance for direct SQLite readers: resolve the logical `worktree_id` to its compact `slot` through `cg_worktrees` before querying worktree-scoped rows, e.g. `SELECT coalesce((SELECT slot FROM cg_worktrees WHERE worktree_id = ?1), ?1)`; join FTS5 hits back to `cg_symbols` by `rowid` - original columns cannot be read from the contentless `cg_symbols_fts_tokens` table.

[Unreleased]: https://github.com/kingmaozi/rustgraph/compare/v0.3.0...HEAD
[0.3.0]: https://github.com/kingmaozi/rustgraph/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/kingmaozi/rustgraph/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/kingmaozi/rustgraph/releases/tag/v0.1.0
