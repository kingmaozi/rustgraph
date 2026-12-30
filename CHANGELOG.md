# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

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

[Unreleased]: https://github.com/kingmaozi/rustgraph/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/kingmaozi/rustgraph/releases/tag/v0.1.0
