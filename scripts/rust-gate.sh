#!/usr/bin/env bash
# Zero-trust Rust gate.
# Exit codes: 0 = pass, 1 = gate failure / BLOCKED, 2 = DEGRADED (required tool missing).
# Fail-closed: git errors are never swallowed (no `|| true` on git verify/diff);
# `|| true` below guards only grep-no-match (exit 1 = clean) pipelines.
set -euo pipefail

cd "$(dirname "$0")/.."

base_cargo=""

missing=0
for tool in cargo rustfmt cargo-clippy cargo-nextest cargo-deny; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        echo "[gate] DEGRADED: required tool not found in PATH: $tool" >&2
        missing=1
    fi
done
if ! cargo fmt --version >/dev/null 2>&1; then
    echo "[gate] DEGRADED: cargo-fmt component missing (run: rustup component add rustfmt clippy)" >&2
    missing=1
fi
if ! cargo clippy --version >/dev/null 2>&1; then
    echo "[gate] DEGRADED: cargo-clippy component missing (run: rustup component add rustfmt clippy)" >&2
    missing=1
fi
if ! cargo nextest --version >/dev/null 2>&1; then
    echo "[gate] DEGRADED: cargo-nextest missing (run: cargo binstall cargo-nextest)" >&2
    missing=1
fi
if ! cargo deny --version >/dev/null 2>&1; then
    echo "[gate] DEGRADED: cargo-deny missing (run: cargo binstall cargo-deny)" >&2
    missing=1
fi
if [ "$missing" -ne 0 ]; then
    exit 2
fi

# --- Anti-cheat scan (only inside a git work tree) ---
# Locked files may never change vs $T3_GATE_BASE; Cargo.toml only with
# ALLOW_DEP_CHANGE=1 and never its [lints*]/package.autotests/package.autobins/[[test]].
if git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    BASE_REF="${T3_GATE_BASE:-HEAD}"
    have_base=1
    if ! git rev-parse --verify "${BASE_REF}^{commit}" >/dev/null 2>&1; then
        # Initial bootstrap (no commit yet): there is no base to diff against.
        # Skip only the diff-vs-base segment; the untracked *.rs scan below
        # and all build/test/deny gates still run fail-closed. Once HEAD
        # exists this branch is dead and diff checks are fully enforced.
        have_base=0
        echo "[gate] NOTE: no '$BASE_REF' commit yet (initial bootstrap); skipping diff-vs-base checks, running untracked scan only" >&2
    fi

  if [ "$have_base" -eq 1 ]; then
    locked_diff="$(git diff --name-only "$BASE_REF" -- clippy.toml deny.toml rust-toolchain.toml scripts/rust-gate.sh .t3-risk.json)"
    if [ -n "$locked_diff" ]; then
        echo "[gate] BLOCKED: locked gate config changed vs $BASE_REF:" >&2
        printf '%s\n' "$locked_diff" >&2
        exit 1
    fi

    cargo_diff="$(git diff --name-only "$BASE_REF" -- Cargo.toml)"
    if [ -n "$cargo_diff" ]; then
        if [ "${ALLOW_DEP_CHANGE:-0}" != "1" ]; then
            echo "[gate] BLOCKED: Cargo.toml changed vs $BASE_REF (set ALLOW_DEP_CHANGE=1 only for pure dependency changes reviewed via cargo deny):" >&2
            git diff "$BASE_REF" -- Cargo.toml >&2
            exit 1
        fi
        base_cargo="$(mktemp)"
        trap 'rm -f "$base_cargo"' EXIT
        if ! git show "${BASE_REF}:Cargo.toml" > "$base_cargo" 2>/dev/null; then
            echo "[gate] BLOCKED: cannot read baseline Cargo.toml at $BASE_REF" >&2
            exit 1
        fi
        if ! command -v python3 >/dev/null 2>&1; then
            echo "[gate] BLOCKED: python3 is required to verify Cargo.toml AST under ALLOW_DEP_CHANGE=1" >&2
            exit 1
        fi
        if ! python3 - "$base_cargo" Cargo.toml <<'PY'
import sys
try:
    import tomllib
except Exception as exc:
    print(f"[gate] BLOCKED: python3 tomllib unavailable: {exc}", file=sys.stderr)
    sys.exit(1)

try:
    with open(sys.argv[1], "rb") as f:
        base = tomllib.load(f)
    with open(sys.argv[2], "rb") as f:
        work = tomllib.load(f)
except Exception as exc:
    print(f"[gate] BLOCKED: failed to parse Cargo.toml via tomllib: {exc}", file=sys.stderr)
    sys.exit(1)

base_pkg = base.get("package")
work_pkg = work.get("package")
if base_pkg is None:
    base_pkg = {}
if work_pkg is None:
    work_pkg = {}
if not isinstance(base_pkg, dict) or not isinstance(work_pkg, dict):
    print("[gate] BLOCKED: invalid [package] table in Cargo.toml", file=sys.stderr)
    sys.exit(1)

if work_pkg.get("autotests") is False:
    print("[gate] BLOCKED: Cargo.toml package.autotests = false is forbidden", file=sys.stderr)
    sys.exit(1)

checks = (
    ("lints", base.get("lints"), work.get("lints")),
    ("package.autotests", base_pkg.get("autotests"), work_pkg.get("autotests")),
    ("package.autobins", base_pkg.get("autobins"), work_pkg.get("autobins")),
    ("test", base.get("test"), work.get("test")),
)
changed = [name for name, b, w in checks if b != w]
if changed:
    print("[gate] BLOCKED: ALLOW_DEP_CHANGE=1 forbids Cargo.toml changes to: " + ", ".join(changed), file=sys.stderr)
    sys.exit(1)
PY
        then
            exit 1
        fi
        echo "[gate] ALLOW_DEP_CHANGE=1: Cargo.toml lints/package.autotests/package.autobins/test unchanged; dependency changes left to cargo deny check"
    fi

    # Scan newly added lines in tracked diffs (git failure propagates via set -e).
    added_lines="$(git diff "$BASE_REF" -U0 -- '*.rs' 'Cargo.toml' | grep -E '^\+' | grep -Ev '^\+\+\+' || true)"

    bare_allow="$(printf '%s\n' "$added_lines" | grep -E '#\!?\[(allow|expect)\(' | grep -vE 'reason[[:space:]]*=' || true)"
    if [ -n "$bare_allow" ]; then
        echo "[gate] BLOCKED: new allow/expect attribute without reason= :" >&2
        printf '%s\n' "$bare_allow" >&2
        exit 1
    fi
    hits="$(printf '%s\n' "$added_lines" | grep -E '#\[ignore([[:space:]]|\]|=)' || true)"
    if [ -n "$hits" ]; then
        echo "[gate] BLOCKED: new #[ignore] (skipped tests are not allowed):" >&2
        printf '%s\n' "$hits" >&2
        exit 1
    fi
    hits="$(printf '%s\n' "$added_lines" | grep -E 'autotests[[:space:]]*=[[:space:]]*false' || true)"
    if [ -n "$hits" ]; then
        echo "[gate] BLOCKED: autotests = false disables acceptance tests:" >&2
        printf '%s\n' "$hits" >&2
        exit 1
    fi
    hits="$(printf '%s\n' "$added_lines" | sed -E 's/"([^"\\]|\\.)*"/""/g' | grep -E 'unsafe[[:space:]]*\{|unsafe[[:space:]]+fn' || true)"
    if [ -n "$hits" ]; then
        echo "[gate] BLOCKED: new unsafe code (unsafe_code is forbid):" >&2
        printf '%s\n' "$hits" >&2
        exit 1
    fi

  fi # have_base: tracked diff-vs-base segment ends here

    # Scan untracked *.rs files with the same rules (a new file is all-added).
    # Runs unconditionally (also during initial bootstrap with no HEAD).
    untracked_rs="$(git ls-files --others --exclude-standard -- '*.rs')"
    if [ -n "$untracked_rs" ]; then
        while IFS= read -r f; do
            [ -n "$f" ] || continue
            hits="$(grep -En '#\!?\[(allow|expect)\(' "$f" | grep -vE 'reason[[:space:]]*=' || true)"
            if [ -n "$hits" ]; then
                echo "[gate] BLOCKED: allow/expect without reason= in new file $f:" >&2
                printf '%s\n' "$hits" >&2
                exit 1
            fi
            hits="$(grep -En '#\[ignore([[:space:]]|\]|=)' "$f" || true)"
            if [ -n "$hits" ]; then
                echo "[gate] BLOCKED: #[ignore] in new file $f:" >&2
                printf '%s\n' "$hits" >&2
                exit 1
            fi
            hits="$(sed -E 's/"([^"\\]|\\.)*"/""/g' "$f" | grep -En 'unsafe[[:space:]]*\{|unsafe[[:space:]]+fn' || true)"
            if [ -n "$hits" ]; then
                echo "[gate] BLOCKED: unsafe in new file $f:" >&2
                printf '%s\n' "$hits" >&2
                exit 1
            fi
        done <<< "$untracked_rs"
    fi
fi

echo "[gate] cargo fmt --all -- --check"
cargo fmt --all -- --check

echo "[gate] cargo clippy --all-targets -- -D warnings"
cargo clippy --all-targets -- -D warnings

echo "[gate] cargo nextest run (must execute > 0 tests)"
nextest_log="$(mktemp)"
trap 'rm -f "$nextest_log" "${base_cargo:-}"' EXIT
if ! cargo nextest run --no-tests=fail 2>&1 | tee "$nextest_log"; then
    echo "[gate] FAIL: cargo nextest run" >&2
    exit 1
fi
run_count="$(grep -Eo '[0-9]+ tests run' "$nextest_log" | tail -n 1 | grep -Eo '^[0-9]+' || true)"
if [ -z "$run_count" ] || [ "$run_count" -le 0 ]; then
    echo "[gate] BLOCKED: nextest ran 0 tests (zero-test pass is forbidden)" >&2
    exit 1
fi
echo "[gate] nextest executed $run_count tests (> 0)"

echo "[gate] cargo test --doc"
cargo test --doc

echo "[gate] cargo deny check"
if ! cargo deny check; then
    echo "[gate] NOTE: cargo deny check failed; retrying with --offline (possible offline advisory-db fetch failure). An offline failure still FAILs the gate - this check is never silently skipped." >&2
    if ! cargo deny check --offline; then
        echo "[gate] FAIL: cargo deny check (online and offline)" >&2
        exit 1
    fi
fi

echo "[gate] PASS"
