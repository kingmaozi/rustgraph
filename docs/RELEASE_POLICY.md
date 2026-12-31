# RustGraph Release Policy

This document defines the versioning contract, release thresholds, 9-gate verification pipeline, cross-platform distribution layout, and emergency recall procedure for RustGraph.

## 1. Semantic Versioning and Dual-Track ABI

RustGraph maintains a strict dual-track versioning contract so external users receive clear milestone tags while downstream Rust host embeddings experience zero ABI or manifest drift:

| Track | Identifier | Policy |
|---|---|---|
| Public Release Tag | `vX.Y.Z` (e.g. `v0.2.0`) | Follows Semantic Versioning for the standalone `rustgraph` CLI, MCP server, and release archives. |
| Core Engine Crate (`t3-rustgraph`) | `0.1.0` (locked) | Fixed at `0.1.0` in `[workspace.package]` and `[workspace.dependencies]` (`path = "crates/t3-rustgraph"`) for zero-drift host ABI compatibility. |
| Rust Edition & Toolchain | Edition `2024`, Toolchain `1.100.1` | Pinned in `Cargo.toml` and `rust-toolchain.toml`; all CI and release builds use the exact pinned toolchain. |
| SQLite Storage Schema | `schema_version = 3` | Backward-compatible storage contract with `STRICT` tables, `DELETE` journal mode, and zero-write `t3_strict_ro` readonly access. |

Any breaking change to the `t3-rustgraph` crate ABI, Rust edition, toolchain channel, or SQLite `schema_version` requires an explicit version-policy update before a release can pass Gate 1.

## 2. Release Trigger Thresholds

Not every commit warrants a public release tag. Releases are cut only when one of the following thresholds is met:

- **Minor release (`v0.X.0`)**: Cut after at least 3 verified code-optimization batches or upon completing a major user-visible milestone.
- **Patch release (`v0.X.Y`)**: Cut immediately for P0/P1 correctness, security, or data-integrity fixes, or for cross-platform CI regression fixes.
- **Documentation-only changes**: Changes that touch only documentation, comments, or non-code metadata do **not** receive their own release tag. Gate 1 enforces that every release commit range contains at least one code change under `crates/`.

## 3. Nine Fail-Closed Release Gates

Every release must pass all 9 fail-closed gates. Gates G1 through G8 run locally via `./scripts/release-check.sh`, and Gate G9 runs remotely in GitHub Actions via `.github/workflows/release.yml`.

| Gate | Scope | Fail-Closed Check |
|---|---|---|
| **G1** | Repo & Version Lock | Clean Git working tree, `t3-rustgraph` locked at `0.1.0` (`path = "crates/t3-rustgraph"`), `rust-toolchain.toml` channel `1.100.1`, unique tag locally and on `origin` (fail-closed if `origin` is unconfigured), verified commit author/committer identity across `<prev_tag>..HEAD`, and at least one source/manifest code change under `crates/`. |
| **G2** | Privacy & Secret Scan | Scans `CHANGELOG.md`, all `README*.md`, `docs/RELEASE_POLICY.md`, committed/working-tree diff added lines, and untracked text files for home-directory paths, API/VCS tokens, PEM private keys, and any non-whitelisted email address. Zero hits required. |
| **G3** | Changelog & 5-Language README Symmetry | Validates `## [X.Y.Z] - YYYY-MM-DD` with non-empty body and reference links in `CHANGELOG.md`; verifies all 5 READMEs (`README.md`, `README.zh-CN.md`, `README.ja.md`, `README.ko.md`, `README.es.md`) contain matching release badges/links, identical heading sequences, identical table dimensions, and zero broken or escaping relative file links. |
| **G4** | Local Zero-Trust Gate | Executes `./scripts/rust-gate.sh` (`cargo fmt`, `cargo clippy -D warnings`, `cargo nextest` with `> 0` tests, `cargo test --doc`, `cargo deny check`, and anti-cheat checks). Propagates exit code `2` if any tool is missing. |
| **G5** | Host ABI Zero-Drift | Runs `./scripts/wire-t3-hub.sh --check` when a sibling host workspace is present; explicitly prints `SKIP` in standalone open-source environments. |
| **G6** | 3x Workspace Test Soak | Runs `cargo test --workspace` 3 consecutive times to confirm zero test flakiness. |
| **G7** | Release Binary & 12-Tool MCP Live Smoke | Builds `cargo build --release -p rustgraph-mcp`, verifies `--version`, `index` + `status` JSON (`ok`, `available`, `fileCount > 0`, `symbolCount > 0`, `dbPath`), strict zero-write `hook` (identical directory snapshot, zero `-wal`/`-shm`/`-journal` sidecars, unchanged `graph.sqlite` SHA-256), diff-aware `review-brief` (`<= 4096` UTF-8 bytes), and stdio MCP handshake + exact 12-tool list with cold-start latency measurement. |
| **G8** | Remote CI Green Check | Enabled with `--check-ci`; queries `gh run list` for `ci.yml` on `HEAD` and requires the latest run to be `completed` with `success`. |
| **G9** | GitHub Actions Release Pipeline | `.github/workflows/release.yml` pins `build` and `publish` to the verified immutable tag commit SHA, runs independent `verify`, dual-platform `build` (`x86_64-unknown-linux-gnu` and `aarch64-apple-darwin`) with MCP smoke tests, explicit checksum verification (`SHA256SUMS.txt`), changelog extraction, and fail-closed idempotent GitHub Release publishing. |

### Exit-Code Semantics

`./scripts/release-check.sh` strictly enforces three exit codes:

- **`0` (PASS)**: All enabled gates passed.
- **`1` (FAIL / BLOCKED)**: Invalid CLI parameters, policy violation, test failure, or remote check failure.
- **`2` (DEGRADED)**: A required tool (`git`, `python3` with `tomllib`, `cargo`, `gh` when `--check-ci` is set, or any tool required by `scripts/rust-gate.sh`) is missing. **A DEGRADED result must never be treated as a pass or used to approve a release.**

## 4. Running `./scripts/release-check.sh`

### Formal Release Verification

Before creating a release tag on a clean `main` checkout, run all local gates including the remote CI check:

```bash
./scripts/release-check.sh --version v0.3.0 --check-ci
```

### Self-Test Flags (Not for Formal Release)

The script provides opt-in flags strictly for local dry-runs and pre-commit self-testing:

- `--verify-existing-tag`: Allows verifying an already-published local tag (for example, `--version v0.2.0 --verify-existing-tag`).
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
