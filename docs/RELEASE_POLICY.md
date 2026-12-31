# RustGraph Release Policy

This document defines the versioning contract, release thresholds, 9-gate verification pipeline, cross-platform distribution layout, and emergency recall procedure for RustGraph.

## 1. Semantic Versioning and Dual-Track ABI

RustGraph maintains a strict dual-track versioning contract so external users receive clear milestone tags while downstream Rust library consumers experience zero ABI or manifest drift:

| Track | Identifier | Policy |
|---|---|---|
| Public Release Tag | `vX.Y.Z` (e.g. `v0.2.0`) | Follows Semantic Versioning for the standalone `rustgraph` CLI, MCP server, and release archives. |
| Core Engine Crate (`t3-rustgraph`) | `0.1.0` (locked) | Fixed at `0.1.0` in `[workspace.package]` and `[workspace.dependencies]` (`path = "crates/t3-rustgraph"`) for zero-drift library ABI compatibility. |
| Rust Edition & Toolchain | Edition `2024`, Toolchain `1.100.1` | Pinned in `Cargo.toml` and `rust-toolchain.toml`; all CI and release builds use the exact pinned toolchain. |
| SQLite Storage Schema | `schema_version = 3` | Backward-compatible storage contract with `STRICT` tables, `DELETE` journal mode, and zero-write `t3_strict_ro` readonly access. |

Any breaking change to the `t3-rustgraph` crate ABI, Rust edition, toolchain channel, or SQLite `schema_version` requires an explicit version-policy update before a release can pass Gate 1.

## 2. Release Trigger Thresholds

Not every commit warrants a public release tag. RustGraph enforces a strict **Significant-Improvement Gate (No Significant Improvement, No Release)**: every new release `vX.Y.Z` must deliver a reproducible, quantifiable net improvement over the previous formal SemVer release tag (`vPrev`) on at least one core North Star dimension, with **zero regression** on all hard redlines (zero intelligence/accuracy degradation, zero relaxation of `frozenPaths` or gate thresholds, `<5 ms` strict readonly zero-write Hook, and zero drift in `t3-rustgraph` `0.1.0` ABI or `schema_version = 3`). Any single core North Star dimension with a measured net improvement of **≥5%** (with all hard redlines at zero regression), or a quantified bug/defect/false-positive/flake reduction under criterion (5), qualifies to trigger a formal release through the 9 gates:

1. **Latency / startup speedup ≥5%**: Cold or incremental indexing, resident CSR build or P50/P95 queries, readonly Hook, or MCP cold start.
2. **Disk DB size or resident memory reduction ≥5%**: Measurable reduction in `graph.sqlite` size or resident RAM with zero drop in symbol or edge coverage.
3. **Agent token / payload reduction ≥5%**: Smaller MCP/CLI responses with zero intelligence loss and zero dropped real callers or contract edges.
4. **Quantifiable precision or capability leap ≥5%**: Reproducible fixed-fixture Before → After precision jump of ≥5% in multi-language call graph resolution, type/contract resolution, retrieval, bug catching, diff impact, or architecture audit, or an equivalently quantifiable key-capability leap.
5. **Verified Bug, defect, false-positive, or flake reduction**: Explicit Before → After quantitative regression evidence (for example, `6 FP -> 0 FP`, `3 bugs -> 0`, `1/20 fail -> 20/20 pass`, or escaped-bug recall `0% -> 100%`). This criterion stands formally on par with performance, size, token, and precision leaps and is not restricted to P0/P1 emergency hotfixes.
6. **P0/P1 critical hotfix**: Immediate correctness, security, data-integrity, or cross-platform CI blocker fix (Hotfix Patch), which must explicitly document the pre-fix failure state vs. post-fix regression metric in its comparison section.

**Real Large-Scale Multi-Loop Proof Gate**: Any ≥5% single-dimension net improvement (or bug/defect/false-positive/flake reduction under criterion 5) must be proven by a real large-scale multi-loop A/B measurement, not by a single sample: the previous and next formal Release binaries (for example, `vPrev` vs `vNext` built from their release commits) run alternately in the same environment on the same file set — a real repository or a large-scale multi-language / multi-worktree fixture — for `N >= 10–30` loops per measurement, reporting P50/P95/Mean statistics, exact storage/row/coverage reconciliation, and zero regression on all hard redlines. Any measurable trade-off or degradation found by the loops (for example, slower cold indexing or a larger single-worktree DB paid for extra resolved edges) must be disclosed as-is in the `### Measured Improvement vs <vPrev>` table instead of being hidden behind a headline gain. Single-run jitter, micro toy examples, and figures stitched together from different environments or different file sets never satisfy this gate and must not be presented as release evidence; in-repo controlled regression fixtures keep their own clearly labelled scope and complement, but never replace, the direct Release-binary multi-loop proof.

**No-fluff / no-water-version rule**: Even if a time cadence has elapsed or routine commits/batches have accumulated, do **not** cut a new release tag if none of the Significant-Improvement Gate thresholds above have been met relative to `vPrev`. Continue accumulating optimization or fix rounds until at least one threshold is measurably satisfied.

Release-type alignment:

- **Minor release (`v0.X.0`)**: Cut only when accumulated batches or a major user-visible milestone satisfy at least one Significant-Improvement Gate criterion (1–5) relative to `vPrev` with zero redline regression.
- **Patch release (`v0.X.Y`)**: Cut for verified bug/defect/FP/flake reductions meeting criterion (5) or immediately for P0/P1 correctness, security, data-integrity, or cross-platform CI blocker fixes meeting criterion (6), with explicit Before → After regression metrics.
- **Documentation-only changes**: Changes that touch only documentation, comments, or non-code metadata do **not** satisfy the Significant-Improvement Gate and never receive their own release tag. Gate 1 enforces that every release commit range contains at least one code change under `crates/`.

## 3. Nine Fail-Closed Release Gates

Every release must pass all 9 fail-closed gates. Gates G1 through G8 run locally via `./scripts/release-check.sh`, and Gate G9 runs remotely in GitHub Actions via `.github/workflows/release.yml`.

| Gate | Scope | Fail-Closed Check |
|---|---|---|
| **G1** | Repo & Version Lock | Clean Git working tree, `t3-rustgraph` locked at `0.1.0` (`path = "crates/t3-rustgraph"`), `rust-toolchain.toml` channel `1.100.1`, unique tag locally and on `origin` (fail-closed if `origin` is unconfigured), verified commit author/committer identity across `<prev_tag>..HEAD`, and at least one source/manifest code change under `crates/`. |
| **G2** | Privacy & Secret Scan + Public-Repo Anti-Reflow Guard | Scans `CHANGELOG.md`, all `README*.md`, `docs/RELEASE_POLICY.md`, committed/working-tree diff added lines, and untracked text files for home-directory paths, API/VCS tokens, PEM private keys, and any non-whitelisted email address. Zero hits required. Also fail-closed: Git must not track any internal-only file, and tracked public documents (`CHANGELOG.md`, root `README*.md`, `docs/**/*.md`) must contain zero internal-workspace references. Any hit exits `1`. |
| **G3** | Changelog, Measured Improvement & 5-Language README Symmetry | Validates `## [X.Y.Z] - YYYY-MM-DD` with non-empty body and reference links in `CHANGELOG.md`. Automatically resolves the strictly-less SemVer predecessor tag `vPrev` (first release `v0.1.0` has no predecessor); whenever `vPrev` exists, enforces that `### Measured Improvement vs <vPrev>` appears before all other `###` subsections (with no duplicate `### Measured Improvement` heading) and contains at least 1 valid Markdown table (header + separator + `>= 1` non-empty quantitative data row) with real performance, size, memory, token, precision, or bug/FP/flake reduction signals (e.g. `6 FP -> 0 FP`, `3 bugs -> 0`, `1/20 fail -> 20/20 pass`), strictly forbidding `TBD`/`TODO`/`PLACEHOLDER`/`FIXME` and digitless `N/A` placeholders. Also verifies all 5 READMEs (`README.md`, `README.zh-CN.md`, `README.ja.md`, `README.ko.md`, `README.es.md`) contain matching release badges/links, identical heading sequences, identical table dimensions, and zero broken or escaping relative file links. |
| **G4** | Local Zero-Trust Gate | Executes `./scripts/rust-gate.sh` (`cargo fmt`, `cargo clippy -D warnings`, `cargo nextest` with `> 0` tests, `cargo test --doc`, `cargo deny check`, and anti-cheat checks). Propagates exit code `2` if any tool is missing. |
| **G5** | Public API & ABI Contract | Runs the core engine (`t3-rustgraph`) public API, ABI, and zero-write readonly contract test suite, requiring `>= 1 passed`, `0 failed`, and `0 ignored` (verified from the actual test output; any shortfall exits `1`). |
| **G6** | 3x Workspace Test Soak | Runs `cargo test --workspace` 3 consecutive times to confirm zero test flakiness. |
| **G7** | Release Binary & 12-Tool MCP Live Smoke | Builds `cargo build --release -p rustgraph-mcp`, verifies `--version`, `index` + `status` JSON (`ok`, `available`, `fileCount > 0`, `symbolCount > 0`, `dbPath`), strict zero-write `hook` (identical directory snapshot, zero `-wal`/`-shm`/`-journal` sidecars, unchanged `graph.sqlite` SHA-256), diff-aware `review-brief` (`<= 4096` UTF-8 bytes), and stdio MCP handshake + exact 12-tool list with cold-start latency measurement. |
| **G8** | Remote CI Green Check | Enabled with `--check-ci`; queries `gh run list` for `ci.yml` on `HEAD` and requires the latest run to be `completed` with `success`. |
| **G9** | GitHub Actions Release Pipeline | `.github/workflows/release.yml` pins `build` and `publish` to the verified immutable tag commit SHA with `fetch-depth: 0` in both `verify` and `publish` (so full SemVer predecessor tag history is resolved), runs the exact same fail-closed `### Measured Improvement vs <vPrev>` validation in both `verify` and `publish` (before extracting `CHANGELOG.md` into `dist/RELEASE_NOTES.md`), performs dual-platform `build` (`x86_64-unknown-linux-gnu` and `aarch64-apple-darwin`) with MCP smoke tests, explicit checksum verification (`SHA256SUMS.txt`), and fail-closed idempotent GitHub Release publishing so every GitHub Release page prominently displays measured improvements vs. the previous version at the top in lockstep with `CHANGELOG.md`. |

### Exit-Code Semantics

`./scripts/release-check.sh` strictly enforces three exit codes:

- **`0` (PASS)**: All enabled gates passed.
- **`1` (FAIL / BLOCKED)**: Invalid CLI parameters, policy violation, test failure, or remote check failure.
- **`2` (DEGRADED)**: A required tool (`git`, `python3` with `tomllib`, `cargo`, `gh` when `--check-ci` is set, or any tool required by `scripts/rust-gate.sh`) is missing. **A DEGRADED result must never be treated as a pass or used to approve a release.**

## 4. Running `./scripts/release-check.sh`

### Formal Release Verification

Before creating a release tag on a clean `main` checkout, run all local gates including the remote CI check:

```bash
./scripts/release-check.sh --version v0.4.0 --check-ci
```

### Self-Test Flags (Not for Formal Release)

The script provides opt-in flags strictly for local dry-runs and pre-commit self-testing:

- `--verify-existing-tag`: Allows verifying an already-published local tag (for example, `--version v0.2.0 --verify-existing-tag`). When verifying a historical tag, G1/G3 automatically resolve its SemVer predecessor tag (e.g., `v0.1.0` for `v0.2.0`) to validate its `### Measured Improvement vs <vPrev>` section while checking `[Unreleased]` and 5-language README release badges against the latest formal SemVer tag on `HEAD`.
- `--allow-dirty`: Permits uncommitted working-tree changes and extends G2 to scan working-tree diffs and all untracked non-binary text files in the repository.
- `--skip-soak`: Runs only round `1/3` of `cargo test --workspace` and logs an explicit skip notice for rounds `2/3` and `3/3`.

Example pre-commit self-test against an existing tag:

```bash
./scripts/release-check.sh --version v0.2.0 --verify-existing-tag --allow-dirty --skip-soak
```

## 5. Pre-Tagging CI Discipline

Never create or push a release tag on an unverified commit:

1. Push the release preparation commit to `main` and wait for `.github/workflows/ci.yml` to finish **3/3 green** (`ubuntu-latest`, `macos-latest`, and `deny`).
2. Run `./scripts/release-check.sh --version vX.Y.Z --check-ci` and confirm exit code `0`.
3. Create an annotated tag and push it:

```bash
git tag -a vX.Y.Z -m "RustGraph vX.Y.Z"
git push origin vX.Y.Z
```

## 6. Prebuilt Archive Layout and Checksum Verification

Pushing a `vX.Y.Z` tag triggers `.github/workflows/release.yml`, which publishes prebuilt archives for two targets:

- `rustgraph-vX.Y.Z-x86_64-unknown-linux-gnu.tar.gz` (plus `.sha256`)
- `rustgraph-vX.Y.Z-aarch64-apple-darwin.tar.gz` (plus `.sha256`)
- `SHA256SUMS.txt` (merged, sorted checksum manifest covering all release archives)

Each `.tar.gz` archive unpacks cleanly with three top-level files:

```text
rustgraph
LICENSE
README.md
```

### Verifying Downloads

On Linux:

```bash
sha256sum -c SHA256SUMS.txt --ignore-missing
```

On macOS:

```bash
shasum -a 256 -c SHA256SUMS.txt --ignore-missing
```

Or verify a single archive against its companion `.sha256` file:

```bash
# Linux
sha256sum -c rustgraph-vX.Y.Z-x86_64-unknown-linux-gnu.tar.gz.sha256

# macOS
shasum -a 256 -c rustgraph-vX.Y.Z-aarch64-apple-darwin.tar.gz.sha256
```

## 7. Emergency Recall Procedure

Published release tags are immutable. If a critical defect is discovered after a release is published:

1. **Never delete, move, or force-push a published `vX.Y.Z` tag.** Rewriting tags breaks downstream checksums and audit trails.
2. **Mark the affected GitHub Release** as deprecated or prerelease and prepend a clear warning banner to its release notes.
3. **Fix forward with a patch release (`vX.Y.(Z+1)`)**: Land the fix on `main`, wait for `ci.yml` 3/3 green, run `./scripts/release-check.sh --version vX.Y.(Z+1) --check-ci`, and push the new annotated tag.
4. **Re-upload assets if a build or upload step was interrupted**: Trigger `.github/workflows/release.yml` manually via `workflow_dispatch` with `inputs.tag = vX.Y.Z`. The `publish` job is idempotent (`gh release upload --clobber`) and preserves existing non-empty release notes.
