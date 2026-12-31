# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.5.0] - 2026-12-31

Milestone release covering batch R18 (`029958d`): generation-checked lazy health caching on `GraphSnapshot` and `RustGraph`, linked-worktree incremental sync acceleration while preserving `cg_wt_shares` deduplication, and Rust cross-crate `{self as alias}` re-export resolution with production-first `callers()` ordering. The `t3-rustgraph` crate keeps version `0.1.0` and `schema_version = 3` for zero-drift host ABI compatibility (`extractor_version = 17`, `edge_resolver_version = 14`).

### Measured Improvement vs v0.4.0

Direct Release-binary multi-loop A/B comparisons alternate the formal `v0.4.0` (`a3eb08f`) and `v0.5.0` (R18 `029958d`) Release binaries in the same environment on identical file sets; trade-offs are disclosed as measured, never hidden behind headline gains.

| Metric / Dimension | v0.4.0 Baseline | v0.5.0 Measured | Net Improvement | Fixture / Scope |
|---|---|---|---|---|
| Linked-worktree AS1 branch-unique local edit (direct Release A/B) | wall P50 `124.04 ms` (P95 `134.59 ms`, Mean `126.20 ms`); `elapsedMs` P50 `119 ms` | wall P50 `80.66 ms` (P95 `94.65 ms`, Mean `84.57 ms`); `elapsedMs` P50 `75 ms` | wall P50 `-34.97%` (`1.54×`); `elapsedMs` P50 `-36.97%` (`1.59×`); zero coverage drop across all 4 views (`417` files / `1,442` symbols / `3,279` edges identical), DB `5,554,176 B`, `freelist_count = 0`, `cg_wt_shares = 1,080` | Direct Release A/B (`a3eb08f` vs `029958d`), 417-file multi-language 4-worktree overlay with active `s1` shares (`cg_wt_shares = 1,080`), `wt3` single-file incremental N=20 alternating (part of 200 CLI steps); pure base-inherited 4-wt (`cg_wt_shares = 0`) A1 local edit P50 `128.4 -> 76.7 ms` (`-40.3%`) |
| Linked-worktree AS2 branch-unique new symbol / signature change (direct Release A/B) | wall P50 `126.57 ms` (P95 `158.97 ms`, Mean `133.15 ms`); `elapsedMs` P50 `121 ms` | wall P50 `94.12 ms` (P95 `113.27 ms`, Mean `101.40 ms`); `elapsedMs` P50 `91 ms` | wall P50 `-25.63%` (`1.35×`); `elapsedMs` P50 `-27.27%` (`1.38×`); pure base-inherited 4-wt (`cg_wt_shares = 0`) A2 global edit P50 `107.1 -> 77.8 ms` (`-27.3%`) | Direct Release A/B (`a3eb08f` vs `029958d`), 417-file 4-worktree overlay (`cg_wt_shares = 1,080`), `wt3` N=20 alternating |
| Linked-worktree AS3a edit `s1` shared file (release `1080 -> 1079`) (direct Release A/B) | wall P50 `132.65 ms` (P95 `180.76 ms`, Mean `137.51 ms`) | wall P50 `95.31 ms` (P95 `113.60 ms`, Mean `97.38 ms`) | wall P50 `-28.15%` (`1.39×`); `0` orphan slots, `0` dangling shares, AS3 toggle `1080 <-> 1079` `80/80` assertions passed | Direct Release A/B (`a3eb08f` vs `029958d`), 417-file 4-worktree overlay (`cg_wt_shares = 1,080`), `wt3` N=20 alternating |
| Linked-worktree AS3b revert `s1` shared file (re-share `1079 -> 1080`) (direct Release A/B) | wall P50 `131.50 ms` (P95 `149.10 ms`, Mean `135.02 ms`) | wall P50 `101.62 ms` (P95 `108.98 ms`, Mean `104.45 ms`) | wall P50 `-22.72%` (`1.29×`); final DB `5,554,176 B`, `freelist_count = 0`, `cg_wt_shares = 1,080` restored cleanly | Direct Release A/B (`a3eb08f` vs `029958d`), 417-file 4-worktree overlay (`cg_wt_shares = 1,080`), `wt3` N=20 alternating |
| Large-repo health signals (`bloat_signals` & `detect_cycles`, same-generation hot) | `bloat_signals` P50 `1,083.7 µs` (P95 `1,199.0 µs`, Mean `1,081.9 µs`); `detect_cycles` P50 `522.6 µs` (P95 `585.3 µs`, Mean `524.2 µs`); `GraphSnapshot::build` P50 `20,857 µs` | `bloat_signals` P50 `4.042 µs` (P95 `7.542 µs`, Mean `4.753 µs`); `detect_cycles` P50 `3.834 µs` (P95 `6.458 µs`, Mean `4.286 µs`); `GraphSnapshot::build` P50 `20,306 µs`; Resident hot `bloat` `0.542 µs` / `cycles` `0.125 µs` | `bloat_signals` `268.10×` (`-99.63%`), `detect_cycles` `136.30×` (`-99.27%`), `GraphSnapshot::build` `-2.64%`; `Store == Resident` 100% serialized-hash identical; `open_readonly_offline` strict zero-write (`0` sidecars, identical SHA-256); trade-offs: first cold call on `GraphSnapshot` `430 µs` (`bloat`) / `385 µs` (`cycles`), `managed_bytes` `+0.29%–0.36%` (`+3.5–8.9 KB`), tiny 4-edge `module_deps` floor gives Store `detect_cycles` `1.90×` (`7.04 -> 3.71 µs`) | `large_1200` (1,200 files / 3,712 symbols / 8,079 edges / 997 `module_deps` with real module cycles & bloat items), N=30 alternating (900 samples) |
| Cross-crate `{self as alias}` & production-first `callers()` + self-repo cold index & RO hook (direct Release A/B) | `callers("review_brief", 1, 15)` production recall `0%` (top-15 saturated by test callers); full-graph `ALL` `64.51%`; cold `index` P50 `374.76 ms` (Mean `386.62 ms`, N=10); RO `hook` P50 `5.584 ms` (N=30) | `callers("review_brief", 1, 15)` production recall `100%` (`crates/rustgraph-mcp/src/tools.rs:557` Rank #1); `calls +4` / `ALL +8` (`64.56%`); cold `index` P50 `362.73 ms` (Mean `388.30 ms`, N=10); RO `hook` P50 `5.689 ms` (N=30, `60/60` zero-write) | Production caller recall `0% -> 100%` (Rank #1), `calls +4` / `ALL +8` (`+0.05 pp`), cold `index` P50 `-3.21%` (Mean `+0.43%` noise, 1 P95 outlier at `519.96 ms`), RO `hook` `+1.88%` noise (`60/60` strict zero-write) | Direct Release A/B (`a3eb08f` vs `029958d`), fixed self-repo snapshot (75 indexed files), N=10 cold index / N=30 RO hook alternating |

### Added

- **Lazy generation-checked health caching (R18 `029958d`)**: Added thread-safe `OnceLock` + bounded `BloatThresholds` caching on `GraphSnapshot` and generation-checked zero-write caching on `RustGraph`, with identical deterministic tie-breakers across `Store` and `Resident` (`100%` serialized-hash match, covered in `crates/t3-rustgraph/tests/r18_resident_health_and_inc_speedup.rs`).
- **Rust cross-crate `{self as alias}` & leading `::` alias resolution (R18 `029958d`)**: Resolved Rust re-exports that collide with submodule names as well as leading `::` paths (`calls +4` / `ALL +8` resolved edges on the self-repo snapshot, lifting full-graph resolution `64.51% -> 64.56%`).

### Changed

- **Production-first `callers()` ordering per BFS depth (R18 `029958d`)**: Partitioned `callers()` results production-first at each traversal depth before truncation in both `Store` and `Resident`, lifting `callers("review_brief", 1, 15)` production recall from `0% -> 100%` (`crates/rustgraph-mcp/src/tools.rs:557` strictly Rank #1).
- **`edge_resolver_version = 14` (R18 `029958d`)**: Advanced `edge_resolver_version` from `13` to `14` in place on the first writable open; `extractor_version = 17`, `schema_version = 3`, and the `t3-rustgraph` `0.1.0` ABI lock remain unchanged, and offline readonly opens stay strictly zero-write.

### Performance

- **Linked-worktree incremental sync acceleration (R18 `029958d`, direct Release A/B)**: Eliminated override delete/re-clone vacuum churn, shared `InheritedRebindings` across edge resolution and PageRank, extended incremental `classify_edit` and bounded `inherited_overrides` to linked worktrees, gated `shadow_refs`, and scoped `share_candidates`/`gc_orphan` probes. Across 200 alternating CLI steps on the 417-file 4-worktree overlay with active `s1` shares (`cg_wt_shares = 1,080`), `wt3` single-file incremental wall P50 improved `-34.97%` (`1.54×`, AS1 branch-unique local edit), `-25.63%` (`1.35×`, AS2 new symbol/signature), `-28.15%` (`1.39×`, AS3a shared release `1080 -> 1079`), and `-22.72%` (`1.29×`, AS3b re-share `1079 -> 1080`), with pure base-inherited 4-wt (`cg_wt_shares = 0`) controls improving `-40.3%` (A1) and `-27.3%` (A2) — zero coverage drop, `freelist_count = 0`, `0` orphan slots, and `0` dangling shares.
- **Large-repo health query caching (R18 `029958d`)**: On `large_1200` (1,200 files / 3,712 symbols / 8,079 edges / 997 `module_deps`, N=30 alternating, 900 samples), same-generation `RustGraph::bloat_signals` P50 dropped `1,083.7 -> 4.042 µs` (`268.10×` / `-99.63%`), `RustGraph::detect_cycles` P50 dropped `522.6 -> 3.834 µs` (`136.30×` / `-99.27%`), `GraphSnapshot::build` P50 trimmed `20,857 -> 20,306 µs` (`-2.64%`), and Resident hot queries reached `0.542 µs` (`bloat_signals`) / `0.125 µs` (`detect_cycles`) with `open_readonly_offline` strictly zero-write.
- **Candid trade-offs disclosed**:
  - Lazy deferral on `GraphSnapshot` shifts first-call health computation on `large_1200` to `430 µs` (`bloat_signals`) / `385 µs` (`detect_cycles`) (`build + first call` roughly neutral, subsequent same-generation hot calls `< 1 µs`), and increases `managed_bytes` by `+0.29%–0.36%` (`+3.5–8.9 KB`).
  - Tiny module graphs (4 `module_deps` edges) hit a fixed-overhead floor (`Store` `detect_cycles` `7.04 -> 3.71 µs`, `1.90×`) versus `136.30×` on 997-edge production dependency graphs.
  - Self-repo cold `index` N=10 alternating saw 1 P95 outlier run at `519.96 ms` (P50 `-3.21%` `374.76 -> 362.73 ms`, Mean `+0.43%` `386.62 -> 388.30 ms`); RO `hook` N=30 stayed within `+1.88%` noise (`5.584 -> 5.689 ms`, `60/60` strict zero-write).

### Fixed

- **Test callers saturating top-15 `callers()` output (R18 `029958d`)**: Fixed bounded `callers()` truncation where test callers crowded out production callers (`callers("review_brief", 1, 15)` production recall `0% -> 100%`, `crates/rustgraph-mcp/src/tools.rs:557` Rank #1).
- **Submodule-colliding Rust re-exports & linked-worktree override `type_ref` pruning (R18 `029958d`)**: Fixed `{self as alias}` / leading `::` re-export resolution and restored pruned `type_ref` edges on existing linked-worktree overrides during incremental sync.

### SQLite Storage & Schema Notes (schema_version = 3)

- `v0.5.0` keeps `schema_version = 3`, `extractor_version = 17`, and the `t3-rustgraph` `0.1.0` ABI lock completely unchanged, with zero modifications to SQLite table definitions, indexes, `cg_worktrees` slot mapping, or `cg_wt_shares` sharing layout.
- Only `edge_resolver_version` advances from `13` to `14`: the first writable open refreshes cross-file edge resolution in place without re-parsing unchanged files, while offline readonly opens (`t3_strict_ro` VFS) remain strictly zero-write (`0` sidecars, identical SHA-256) and backward-compatible with existing `schema_version = 3` databases.

## [0.4.0] - 2026-12-31

Milestone release covering batches R14–R17 and public-repository / CI reliability upgrades. The `t3-rustgraph` crate keeps version `0.1.0` and `schema_version = 3` for zero-drift host ABI compatibility (`extractor_version = 17`, `edge_resolver_version = 13`).

### Measured Improvement vs v0.3.0

Direct Release-binary multi-loop A/B rows (rows 1–2) alternate the formal `v0.3.0` (`84c5e86`) and `v0.4.0` (`5d72341`) Release binaries in the same environment on identical file sets; remaining rows are in-repo controlled regression fixtures with their own labelled scope. Trade-offs are reported as measured, never hidden behind headline gains.

| Metric / Dimension | v0.3.0 Baseline | v0.4.0 Measured | Net Improvement | Fixture / Scope |
|---|---|---|---|---|
| Real self-repo static edge resolution & readonly Hook (direct Release A/B) | `type_ref` 62.30% (1,375/2,207), `sql_table` 0.00% (0/593), `calls` 54.94% (4,688/8,533), full-graph `ALL` 52.80% (6,569/12,442), CLI RO `hook` P50 3.66 ms (N=30), cold `index` P50 296.15 ms (N=10), single-worktree DB 6.86 MiB | `type_ref` 87.69% (3,312/3,777), `sql_table` 89.70% (479/534), `calls` 55.18% (4,716/8,547), full-graph `ALL` 64.54% (9,013/13,965), CLI RO `hook` P50 3.77 ms (N=30), cold `index` P50 363.54 ms (N=10), single-worktree DB 7.79 MiB | `type_ref` +25.39 pp (resolved edges +140.9%), `sql_table` +89.70 pp (`0` fake symbols from inline `CREATE TABLE/VIEW` DDL), `calls` +0.24 pp, full-graph +11.74 pp (+2,444 edges, +37.2%), CLI RO hook parity within +2.7% noise (`0` sidecars, identical size/mtime/SHA-256; in-process RO Hook P50 58.9 µs / P95 68.7 µs); trade-off: cold index +22.8% P50 (Mean +23.5%), DB +13.6% for +1,523 total graph edges (+1,570 unpacked `type_ref` edges, +2,444 resolved edges overall) & inline SQL/RPC binding | Direct Release A/B multi-loop: `v0.3.0` (`84c5e86`) vs `v0.4.0` (`5d72341`), fixed `5d72341` snapshot, identical 74 indexed files, N=10 cold index / N=30 RO hook alternating |
| 400-file multi-language 4-worktree overlay DB slimming & hot queries (direct Release A/B) | `graph.sqlite` 10.14 MiB (10,629,120 B), `cg_symbols` 6,776 rows, `cg_files` 1,629 rows, `cg_edges` 14,518 rows, `wt3` single-file incremental P50 102.51 ms (N=20) | `graph.sqlite` 7.95 MiB (8,339,456 B, `freelist_count = 0`), `cg_symbols` 3,816 rows, `cg_files` 909 rows, `cg_edges` 13,725 rows, `wt3` single-file incremental P50 145.14 ms (N=20) | DB `-21.54%`, `cg_symbols` `-43.68%`, `cg_files` `-44.20%`, `cg_edges` `-5.46%`, zero coverage drop in all 4 views (417 files/view identical, +133 edges/view), hot queries parity within noise (abs Mean delta <= 2.02%; `impact` P95 `-3.08%`, `context-pack` P95 `-4.38%`, `review-brief` 20/20 = 237 B `<= 4096 B`); trade-off: `wt3` incremental index +41.6% P50 (Mean +40.0%) | Direct Release A/B N=20 alternating on `wt3`: 417 indexed files/view (160 Rust + 100 TS + 80 Python + 60 Go + 21 entry/hub/test; 360 shared + 40 per-branch unique), real `git worktree add` |
| Rust-dense 4-worktree DB dedup & Resident snapshot (controlled fixture) | Per-worktree duplicated edges & snapshots (4-worktree DBs) | Shared `cg_wt_shares` slots + slimmed `cg_edges` (`freelist_count = 0`) | DB `-51.1%` (90%-shared) / `-53.0%` (hub-edit), `cg_edges` `-58.3%` / `-78.9%` (`cg_edges + 8 indexes dbstat -58.1%`), `wt4` Resident snapshot `24 ms -> 15 ms` (`-37.5%`), `Store == Resident` 100% identical | Controlled fixtures (R16 `e474aba`, `r16_worktree_dedup_and_edge_slim.rs`) |
| Cross-language `rpc_dispatch` & contract consumer recall | 2–3 segment RPC actions unbound across Rust/TS/JS/Py/Go/Rust CLI | 7/7 segment actions bound (100%) | `0% -> 100%` bound (7/7), `0` self-loops, `0` FP on URLs/timestamps/CSS/`::`/Windows paths | Cross-language RPC fixture (R17 `5d72341`) |
| Workspace cross-crate callee signatures & static audit | Cross-crate callee signatures 0% in context packs | 100% single-line signatures in `context_pack_v3` & `review_brief <= 4 KB` | `0% -> 100%` coverage (intra-crate `+0 B`), `0` leak into `contract_peers`, `0` new MCP tools, `0` external `Cargo.lock` indexing | Workspace fixture: `max_cross_crate_fanout` (`.rmeta` fanout) & `check_build_rs_rerun` AST audits (R15 `1c5b159`) |
| Custom `Result`/`Option` wrapper alias unwrapping & split-`impl` receiver resolution | Custom wrapper-alias & split-`impl` `self.field.method()` chains unresolved (0/12 controlled call sites bound) | 12/12 controlled call sites bound to `Foo::hit` (3/3 `Foo::start`, tuple slot `Other::second`) | `0% -> 100%` controlled recall (12/12), `0` FP (bad/wrap/shadow/rest stay unresolved), `Store == Resident` parity | Controlled fixture `r14_result_alias_and_split_impl_precision.rs` (R14 `0d7a18c`) |
| Release gate & cross-platform CI reliability | `macos-latest` readonly Hook benchmark flake (intermittent CI failures) | Flake eliminated, 3/3 CI green, Release Hook P50 0.236 ms / P95 0.359 ms | `1` flaky CI job `-> 0` flakes (3/3 CI green, 509/509 nextest x3 with `0` flake), `0` threshold relaxation, fail-closed Measured-Improvement & public-hygiene guards | GitHub Actions `ubuntu-latest` / `macos-latest` / deny + `scripts/release-check.sh` (`dddb02f`, `8347ee4`) |

### Added

- **Self-repo `type_ref` & `sql_table` static edge resolution (R17 `5d72341`, direct Release A/B)**: Alternating `v0.3.0` (`84c5e86`) vs `v0.4.0` (`5d72341`) Release binaries on the fixed `5d72341` snapshot (identical 74 indexed files) resolve `type_ref` to `87.69%` (`62.30% -> 87.69%`, `1,375/2,207 -> 3,312/3,777`, resolved edges `+140.9%`) and inline-DDL `sql_table` to `89.70%` (`0.00% -> 89.70%`, `0/593 -> 479/534`), lifting full-graph resolution to `64.54%` (`52.80% -> 64.54%`, `+11.74 pp`) with `0` fake symbols from inline `CREATE TABLE/VIEW` DDL; shadowed stdlib and unknown project types are preserved. Candid trade-off: cold `index` N=10 P50 `296.15 -> 363.54 ms` (`+22.8%`) and single-worktree DB `6.86 -> 7.79 MiB` (`+13.6%`) for the extra composite-edge unpacking and inline SQL/RPC binding.
- **Cross-language `rpc_dispatch` binding (R17 `5d72341`)**: Bound 2–3 segment RPC actions across Rust ↔ TS/JS/Py/Go/Rust CLI paths (`7/7`, `100%`) with `0` self-loops and `0` false positives on URLs, timestamps, CSS selectors, `::` paths, and Windows-style paths.
- **Workspace cross-crate callee signatures & static audits (R15 `1c5b159`)**: Added single-line cross-crate callee signatures to `context_pack_v3` and `review_brief` (workspace coverage `0% -> 100%` within `<= 4 KB`, intra-crate payload `+0 B`) plus `max_cross_crate_fanout` (`.rmeta` fanout) and `check_build_rs_rerun` AST audits, with `0` leak into `contract_peers`, `0` new MCP tools, and `0` external `Cargo.lock` indexing.
- **Custom `Result`/`Option` wrapper alias unwrapping & split-`impl` receiver resolution (R14 `0d7a18c`)**: Resolved evidence-based cross-file calls through custom wrapper aliases (including nested/tuple slots and generic/lifetime owners) and split-`impl` `self.field.method()` chains — `12/12` controlled call sites bound to `Foo::hit` with `0` FP on the controlled fixture (`r14_result_alias_and_split_impl_precision.rs`), warm/cold and linked-worktree parity verified.

### Changed

- **`extractor_version = 17`, `edge_resolver_version = 13` (R14–R17)**: Advanced extractor and edge-resolver versions in place on the first writable open; `schema_version = 3` and the `t3-rustgraph` `0.1.0` lock are unchanged, and offline readonly opens remain strictly zero-write.
- **Release trigger thresholds lowered to ≥5% per dimension + Real Large-Scale Multi-Loop Proof Gate (`docs/RELEASE_POLICY.md` §2)**: Any single core North Star dimension with a measured net improvement of ≥5% (zero hard-redline regression), or a quantified bug/defect/false-positive/flake reduction, now qualifies for a gated formal release — but only when proven by alternating the `vPrev`/`vNext` formal Release binaries on the same environment and file set over `N >= 10–30` loops (P50/P95/Mean, exact storage/coverage reconciliation, trade-offs disclosed as measured). Single-run jitter, toy examples, and cross-environment/cross-fileset stitch-ups are explicitly banned as release evidence; the documentation-only exclusion (Gate 1 requires code changes under `crates/`) and dual local/remote fail-closed Measured-Improvement checks are unchanged.

### Performance

- **Multi-worktree sharing & `cg_edges` slimming (R16 `e474aba`)**: 4-worktree 90%-shared DB `-51.1%` (`freelist_count = 0`), `cg_edges` `-58.3%`, 4-worktree hub-edit DB `-53.0%` & `cg_edges` `-78.9%`, `wt4` Resident snapshot build `24 ms -> 15 ms` (`-37.5%`), `Store == Resident` 100% identical.
- **Self-repo cold index trade-off & readonly Hook parity (R17 `5d72341`, direct Release A/B)**: Cold `index` N=10 P50 `296.15 -> 363.54 ms` (`+22.8%`, Mean `298.84 -> 369.20 ms` / `+23.5%`) on the identical 74 indexed files — slower because composite `type_ref` unpacking plus inline SQL/RPC binding now extract `+1,523` more total edges (+1,570 unpacked `type_ref` edges) and resolve `+2,444` more edges overall (+1,937 `type_ref`, +479 `sql_table`, +28 `calls`); CLI readonly `hook` N=30 parity within noise (P50 `3.66 -> 3.77 ms`, P95 `4.47 -> 4.51 ms`, strict zero-write PASS with `0` sidecars and identical size/mtime/SHA-256; in-process RO Hook P50 `58.9 µs` / P95 `68.7 µs`).
- **400-file multi-language 4-worktree overlay (direct Release A/B, N=20 on `wt3`)**: `graph.sqlite` `10.14 -> 7.95 MiB` (`-21.54%`, `freelist_count = 0`) with zero coverage drop across all 4 views; hot CLI queries parity within noise (abs Mean delta `<= 2.02%`). Trade-off: `wt3` single-file incremental `index` P50 `102.51 -> 145.14 ms` (`+41.6%`, Mean `+40.0%`).
- **Release gate & cross-platform CI reliability (`dddb02f`, `8347ee4`)**: Eliminated the `macos-latest` readonly Hook benchmark flake with `0` threshold relaxation (Release P50 `0.236 ms` / P95 `0.359 ms`, `3/3` CI green); hardened fail-closed `### Measured Improvement vs <vPrev>` extraction and public-hygiene guards.

### Fixed

- **`macos-latest` Hook benchmark flake (`dddb02f`, `8347ee4`)**: Removed the intermittent cross-platform CI flake at its measurement root cause with zero gate-threshold relaxation; Release Hook P50 `0.236 ms` / P95 `0.359 ms`, `3/3` CI jobs green.

### SQLite Storage & Schema Notes (schema_version = 3)

- Linked worktrees borrow identical files by relative path, content hash and extractor version. The new `cg_wt_shares` table maps borrowers to immutable `s<N>` slots. The `idx_cg_wt_shares_source` index supports reverse lookups and cleanup after the last borrower releases a file. The base remains self-contained.
- Writable opens add the table and index to existing v3 databases. Offline readers check the available schema and use the original visibility rules when the table is absent, without writing to the database or creating sidecars.
- Inherited calls reuse edges when the visible symbol and destination path still match after rebinding. The index audit retained all eight `cg_edges` indexes for destination, source, kind, import and file probes, including file promotion and deletion. Incremental vacuum returns free pages after pruning, promotion and orphan cleanup. Legacy databases defer full vacuum until enough pages accumulate.
- `v0.4.0` keeps `schema_version = 3` with zero drift in the `t3-rustgraph` `0.1.0` lock. Only `extractor_version` advances to `17` and `edge_resolver_version` advances to `13`: the first writable open smoothly refreshes extraction and edge resolution in place (including the `cg_wt_shares` sharing table), while offline readonly opens remain strictly zero-write and backward-compatible with existing `schema_version = 3` databases that predate the table.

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

[Unreleased]: https://github.com/kingmaozi/rustgraph/compare/v0.5.0...HEAD
[0.5.0]: https://github.com/kingmaozi/rustgraph/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/kingmaozi/rustgraph/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/kingmaozi/rustgraph/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/kingmaozi/rustgraph/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/kingmaozi/rustgraph/releases/tag/v0.1.0
