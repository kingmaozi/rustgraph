#!/usr/bin/env bash
# RustGraph strict 9-gate local release verification script (G1-G8; G9 runs in GitHub Actions).
# Fail-closed exit codes:
#   0 = all required gates pass
#   1 = gate failure / illegal parameters / blocked
#   2 = DEGRADED (missing required tool; must never allow release)
set -Eeuo pipefail

DEGRADED_EXIT=0
on_err() {
    local rc=$?
    local line="${1:-unknown}"
    if [ "${DEGRADED_EXIT:-0}" -eq 1 ]; then
        exit 2
    fi
    echo "[release-check] FAIL: command failed at line ${line} (raw exit=${rc}; normalized to 1)" >&2
    exit 1
}
trap 'on_err "$LINENO"' ERR

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$REPO_ROOT"

usage() {
    cat <<'USAGE'
Usage: ./scripts/release-check.sh --version vX.Y.Z [OPTIONS]

Required:
  --version vX.Y.Z        Target release tag (strict format: vMAJOR.MINOR.PATCH)
  --version=vX.Y.Z        Equivalent form

Options:
  --verify-existing-tag   Allow verifying an existing local tag (self-test only)
  --allow-dirty           Allow uncommitted working-tree changes (pre-commit self-test only)
  --skip-soak             Run only round 1/3 of cargo test --workspace (self-test only)
  --check-ci              Enable G8 remote GitHub Actions ci.yml green verification (requires gh)
  -h, --help              Show this help message and exit 0

Exit codes:
  0  All gates passed
  1  Gate failure, invalid arguments, or blocked condition
  2  DEGRADED: required tool missing (never release)
USAGE
}

VERSION=""
VERIFY_EXISTING_TAG=0
ALLOW_DIRTY=0
SKIP_SOAK=0
CHECK_CI=0

while [ "$#" -gt 0 ]; do
    case "$1" in
        --version)
            if [ "$#" -lt 2 ]; then
                echo "[release-check] ERROR: --version requires a value (e.g. v0.3.0)" >&2
                exit 1
            fi
            VERSION="$2"
            shift 2
            ;;
        --version=*)
            VERSION="${1#--version=}"
            shift
            ;;
        --verify-existing-tag)
            VERIFY_EXISTING_TAG=1
            shift
            ;;
        --allow-dirty)
            ALLOW_DIRTY=1
            shift
            ;;
        --skip-soak)
            SKIP_SOAK=1
            shift
            ;;
        --check-ci)
            CHECK_CI=1
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "[release-check] ERROR: unknown argument: $1" >&2
            usage >&2
            exit 1
            ;;
    esac
done

if [ -z "$VERSION" ]; then
    echo "[release-check] ERROR: --version is required (format: vX.Y.Z)" >&2
    usage >&2
    exit 1
fi

if ! [[ "$VERSION" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    echo "[release-check] ERROR: invalid --version '$VERSION' (expected strict ^v[0-9]+\\.[0-9]+\\.[0-9]+$)" >&2
    exit 1
fi

SEMVER="${VERSION#v}"

# --- Required tool preflight (missing tool => exit 2 DEGRADED) ---
missing_tool=0
for tool in git python3 cargo; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        echo "[release-check] DEGRADED: required tool not found in PATH: $tool" >&2
        missing_tool=1
    fi
done
if command -v python3 >/dev/null 2>&1; then
    if ! python3 -c "import tomllib" >/dev/null 2>&1; then
        echo "[release-check] DEGRADED: python3 tomllib module unavailable (Python 3.11+ required)" >&2
        missing_tool=1
    fi
fi
if [ "$CHECK_CI" -eq 1 ]; then
    if ! command -v gh >/dev/null 2>&1; then
        echo "[release-check] DEGRADED: --check-ci requires 'gh' CLI in PATH" >&2
        missing_tool=1
    fi
fi
if [ "$missing_tool" -ne 0 ]; then
    DEGRADED_EXIT=1
    exit 2
fi

echo "[release-check] Starting release verification for ${VERSION} (semver=${SEMVER})"

# ==============================================================================
# G1: Repo hygiene, version/ABI lock, tag uniqueness, commit identity, crates diff
# ==============================================================================
echo "[release-check] G1 repo & version lock: starting"

if ! git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    echo "[release-check] G1 FAIL: not inside a git work tree" >&2
    exit 1
fi

if [ "$ALLOW_DIRTY" -eq 0 ]; then
    dirty_status="$(git status --porcelain)"
    if [ -n "$dirty_status" ]; then
        echo "[release-check] G1 FAIL: working tree is dirty (commit/stash or pass --allow-dirty for self-test):" >&2
        printf '%s\n' "$dirty_status" >&2
        exit 1
    fi
else
    echo "[release-check] G1 NOTE: --allow-dirty enabled (pre-commit self-test only; do not use for formal release)"
fi

python3 - "$REPO_ROOT" <<'PY'
import sys
import tomllib
from pathlib import Path

root = Path(sys.argv[1])
root_cargo_path = root / "Cargo.toml"
crate_cargo_path = root / "crates" / "t3-rustgraph" / "Cargo.toml"
toolchain_path = root / "rust-toolchain.toml"

for p in (root_cargo_path, crate_cargo_path, toolchain_path):
    if not p.is_file():
        print(f"[release-check] G1 FAIL: missing required file: {p.relative_to(root)}", file=sys.stderr)
        sys.exit(1)

with root_cargo_path.open("rb") as f:
    root_cargo = tomllib.load(f)
with crate_cargo_path.open("rb") as f:
    crate_cargo = tomllib.load(f)
with toolchain_path.open("rb") as f:
    toolchain = tomllib.load(f)

pkg = crate_cargo.get("package", {})
if pkg.get("name") != "t3-rustgraph":
    print(f"[release-check] G1 FAIL: crates/t3-rustgraph/Cargo.toml package.name={pkg.get('name')!r}, expected 't3-rustgraph'", file=sys.stderr)
    sys.exit(1)

raw_ver = pkg.get("version")
if isinstance(raw_ver, dict) and raw_ver.get("workspace") is True:
    resolved_ver = root_cargo.get("workspace", {}).get("package", {}).get("version")
elif isinstance(raw_ver, str):
    resolved_ver = raw_ver
else:
    resolved_ver = None

if resolved_ver != "0.1.0":
    print(f"[release-check] G1 FAIL: crates/t3-rustgraph resolved version={resolved_ver!r}, expected '0.1.0'", file=sys.stderr)
    sys.exit(1)

ws_dep = root_cargo.get("workspace", {}).get("dependencies", {}).get("t3-rustgraph")
if not isinstance(ws_dep, dict):
    print(f"[release-check] G1 FAIL: root Cargo.toml [workspace.dependencies].t3-rustgraph must be table/dict form, got {type(ws_dep).__name__}", file=sys.stderr)
    sys.exit(1)

if ws_dep.get("version") != "0.1.0" or ws_dep.get("path") != "crates/t3-rustgraph":
    print(
        f"[release-check] G1 FAIL: root Cargo.toml [workspace.dependencies].t3-rustgraph={ws_dep!r}, "
        "expected version='0.1.0' and path='crates/t3-rustgraph'",
        file=sys.stderr,
    )
    sys.exit(1)

channel = toolchain.get("toolchain", {}).get("channel")
if channel != "1.100.1":
    print(f"[release-check] G1 FAIL: rust-toolchain.toml channel={channel!r}, expected '1.100.1'", file=sys.stderr)
    sys.exit(1)

print("[release-check] G1 lock verified: t3-rustgraph=0.1.0 (path=crates/t3-rustgraph), toolchain=1.100.1")
PY

if [ "$VERIFY_EXISTING_TAG" -eq 1 ]; then
    if ! git rev-parse -q --verify "refs/tags/${VERSION}^{commit}" >/dev/null 2>&1; then
        echo "[release-check] G1 FAIL: --verify-existing-tag specified, but local tag refs/tags/${VERSION} does not exist" >&2
        exit 1
    fi
    echo "[release-check] G1 tag verified (existing local tag): ${VERSION}"
else
    if git rev-parse -q --verify "refs/tags/${VERSION}" >/dev/null 2>&1; then
        echo "[release-check] G1 FAIL: tag ${VERSION} already exists locally (use --verify-existing-tag only for self-test)" >&2
        exit 1
    fi
    if ! git remote get-url origin >/dev/null 2>&1; then
        echo "[release-check] G1 FAIL: git remote 'origin' is not configured; cannot verify remote tag uniqueness" >&2
        exit 1
    fi
    if ! remote_tags="$(git ls-remote --tags origin "refs/tags/${VERSION}")"; then
        echo "[release-check] G1 FAIL: git ls-remote --tags origin failed (fail-closed)" >&2
        exit 1
    fi
    if [ -n "$remote_tags" ]; then
        echo "[release-check] G1 FAIL: tag ${VERSION} already exists on origin:" >&2
        printf '%s\n' "$remote_tags" >&2
        exit 1
    fi
    echo "[release-check] G1 tag uniqueness verified: ${VERSION} is unused"
fi

PREV_TAG="$(python3 - "$VERSION" "$VERIFY_EXISTING_TAG" <<'PY'
import re
import subprocess
import sys

target = sys.argv[1]
verify_existing = sys.argv[2] == "1"
m_target = re.fullmatch(r"v(\d+)\.(\d+)\.(\d+)", target)
if not m_target:
    print(f"[release-check] G1 FAIL: invalid target tag format: {target!r}", file=sys.stderr)
    sys.exit(1)
target_tuple = tuple(int(x) for x in m_target.groups())

merge_ref = f"refs/tags/{target}^{{commit}}" if verify_existing else "HEAD"
out = subprocess.run(
    ["git", "tag", "--merged", merge_ref],
    check=True,
    capture_output=True,
    text=True,
).stdout

candidates = []
for line in out.splitlines():
    t = line.strip()
    m = re.fullmatch(r"v(\d+)\.(\d+)\.(\d+)", t)
    if not m:
        continue
    ver = tuple(int(x) for x in m.groups())
    if ver < target_tuple:
        candidates.append((ver, t))

if candidates:
    candidates.sort()
    print(candidates[-1][1])
PY
)"

LATEST_TAG="$(python3 - <<'PY'
import re
import subprocess

out = subprocess.run(
    ["git", "tag", "--merged", "HEAD"],
    check=True,
    capture_output=True,
    text=True,
).stdout

candidates = []
for line in out.splitlines():
    t = line.strip()
    m = re.fullmatch(r"v(\d+)\.(\d+)\.(\d+)", t)
    if not m:
        continue
    ver = tuple(int(x) for x in m.groups())
    candidates.append((ver, t))

if candidates:
    candidates.sort()
    print(candidates[-1][1])
PY
)"

if [ -n "$PREV_TAG" ]; then
    COMMIT_RANGE="${PREV_TAG}..HEAD"
    echo "[release-check] G1 resolved previous tag: ${PREV_TAG} (range: ${COMMIT_RANGE})"
else
    COMMIT_RANGE="HEAD"
    echo "[release-check] G1 no prior ancestor tag < ${VERSION}; falling back to HEAD"
fi

commit_count="$(git rev-list --count "$COMMIT_RANGE")"
if [ "$commit_count" -lt 1 ]; then
    echo "[release-check] G1 FAIL: commit range '${COMMIT_RANGE}' has 0 commits" >&2
    exit 1
fi

python3 - "$COMMIT_RANGE" <<'PY'
import subprocess
import sys

commit_range = sys.argv[1]
expected_ident = "kingmaozi <" + "kingmaozi" + "@" + "users.noreply.github.com>"

out = subprocess.run(
    ["git", "log", "--format=%H\x1f%an <%ae>\x1f%cn <%ce>", commit_range],
    check=True,
    capture_output=True,
    text=True,
).stdout

bad = []
count = 0
for line in out.splitlines():
    if not line.strip():
        continue
    count += 1
    sha, author, committer = line.split("\x1f", 2)
    if author != expected_ident or committer != expected_ident:
        bad.append((sha[:12], author, committer))

if count < 1:
    print(f"[release-check] G1 FAIL: no commits inspected in {commit_range}", file=sys.stderr)
    sys.exit(1)

if bad:
    print(f"[release-check] G1 FAIL: unexpected commit identity in {commit_range} (expected {expected_ident}):", file=sys.stderr)
    for sha, author, committer in bad:
        print(f"  {sha}: author={author!r}, committer={committer!r}", file=sys.stderr)
    sys.exit(1)

print(f"[release-check] G1 commit identity verified ({count} commits)")
PY

if ! python3 - "$PREV_TAG" "$COMMIT_RANGE" <<'PY'
import os
import subprocess
import sys
from pathlib import Path

prev_tag = sys.argv[1]
commit_range = sys.argv[2]

code_exts = {
    ".rs", ".toml", ".sql",
    ".c", ".h", ".cc", ".cpp", ".hpp",
    ".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs",
    ".py", ".go", ".sh", ".ps1", ".swift",
    ".java", ".kt", ".m", ".mm", ".zig",
}

if prev_tag:
    cmd = ["git", "diff", "--name-only", "-z", f"{prev_tag}..HEAD", "--", "crates/"]
else:
    cmd = ["git", "ls-tree", "-r", "--name-only", "-z", "HEAD", "--", "crates/"]

raw_out = subprocess.run(cmd, check=True, capture_output=True).stdout
files = [os.fsdecode(entry) for entry in raw_out.split(b"\x00") if entry]
code_files = [f for f in files if Path(f).suffix.lower() in code_exts]

if not code_files:
    print(f"[release-check] G1 FAIL: no source/manifest code changes under crates/ in {commit_range}", file=sys.stderr)
    sys.exit(1)

print(f"[release-check] G1 crates/ code/manifest changes verified ({len(code_files)} file(s))")
PY
then
    exit 1
fi
echo "[release-check] G1 PASS"

# ==============================================================================
# G2: Privacy & secret scan (fail-closed, zero self-collision)
# ==============================================================================
echo "[release-check] G2 privacy scan: starting"

python3 - "$REPO_ROOT" "$PREV_TAG" "$ALLOW_DIRTY" <<'PY'
import os
import re
import subprocess
import sys
from pathlib import Path

root = Path(sys.argv[1])
prev_tag = sys.argv[2]
allow_dirty = sys.argv[3] == "1"

# Construct patterns dynamically to avoid self-hits when scanning scripts/.
personal_domains = [
    "gm" + "ail.com",
    "q" + "q.com",
    "16" + "3.com",
    "12" + "6.com",
    "out" + "look.com",
    "hot" + "mail.com",
    "ic" + "loud.com",
    "yah" + "oo.com",
    "proton" + "mail.com",
    "pro" + "ton.me",
    "fox" + "mail.com",
    "si" + "na.com",
    "so" + "hu.com",
    "li" + "ve.com",
    "m" + "e.com",
]
personal_domain_alt = "|".join(re.escape(d) for d in personal_domains)

generic_rules = [
    ("macos_home_path", re.compile("\x2f" + "Us" + "ers" + "\x2f[A-Za-z0-9._-]+\x2f")),
    ("linux_home_path", re.compile("\x2f" + "ho" + "me" + "\x2f[A-Za-z0-9._-]+\x2f")),
    ("windows_home_path", re.compile(r"[A-Za-z]:\x5c" + "Us" + "ers" + r"\x5c[A-Za-z0-9._-]+\x5c")),
    ("github_token", re.compile(r"\b" + "gh" + r"[pousr]_[A-Za-z0-9]{20,}\b")),
    ("github_pat", re.compile("github_" + "pat_[A-Za-z0-9_]{20,}")),
    ("api_sk_token", re.compile(r"\b" + "sk" + r"-[A-Za-z0-9_-]{20,}\b")),
    ("aws_access_key", re.compile(r"\b" + "AK" + "IA" + r"[0-9A-Z]{16}\b")),
    ("slack_token", re.compile(r"\b" + "xo" + r"x[baprs]-[A-Za-z0-9-]{10,}\b")),
    ("pem_private_key", re.compile("-----BEGIN " + r"(?:[A-Z0-9 ]+ )?" + "PRIVATE" + " KEY-----")),
    ("personal_email", re.compile(r"[A-Za-z0-9._%+-]+@(?:" + personal_domain_alt + r")\b", re.IGNORECASE)),
]

email_re = re.compile(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}")
allowed_exact_emails = {
    ("kingmaozi" + "@" + "users.noreply.github.com").lower(),
}
allowed_email_domains = (
    "example.com",
    "example.org",
    "example.net",
    "example.invalid",
    "localhost",
)


def is_whitelisted_email(addr: str) -> bool:
    low = addr.lower()
    if low in allowed_exact_emails:
        return True
    _, _, domain = low.partition("@")
    for allowed in allowed_email_domains:
        if domain == allowed or domain.endswith("." + allowed):
            return True
    return False


hits = []


def scan_lines(label: str, lines: list[tuple[int, str]], check_emails: bool = True) -> None:
    for lineno, line in lines:
        for rule_name, rx in generic_rules:
            if rx.search(line):
                hits.append((label, lineno, rule_name))
        if check_emails:
            for m in email_re.finditer(line):
                if not is_whitelisted_email(m.group(0)):
                    hits.append((label, lineno, "non_whitelisted_email"))


def extract_diff_added_lines(prefix: str, diff_text: str) -> list[tuple[str, int, str]]:
    out = []
    cur_file = "<diff>"
    lineno = 0
    in_hunk = False
    for raw in diff_text.splitlines():
        if raw.startswith("diff --git "):
            in_hunk = False
            continue
        if not in_hunk:
            if raw.startswith("--- "):
                continue
            if raw.startswith("+++ "):
                cur_file = raw[6:] if raw.startswith("+++ b/") else raw[4:]
                continue
            if raw.startswith("@@ "):
                in_hunk = True
                m = re.search(r"\+(\d+)", raw)
                lineno = int(m.group(1)) if m else 1
                continue
            continue
        if raw.startswith("@@ "):
            m = re.search(r"\+(\d+)", raw)
            lineno = int(m.group(1)) if m else 1
            continue
        if raw.startswith("+"):
            out.append((f"{prefix}:{cur_file}", lineno, raw[1:]))
            lineno += 1
        elif raw.startswith("-") or raw.startswith("\\"):
            continue
        else:
            lineno += 1
    return out


def scan_diff_added(prefix: str, diff_text: str) -> None:
    for label, lineno, body in extract_diff_added_lines(prefix, diff_text):
        scan_lines(label, [(lineno, body)], check_emails=True)


# Public-repo anti-reflow guards (fail-closed). Forbidden names and
# patterns are built by concatenation so this script never self-matches.
_forbidden_tracked = {
    ("AG" + "ENTS.md").lower(),
    ("." + "t3" + "-risk.json").lower(),
    ("scripts/wire-" + "t3" + "-hub.sh").lower(),
    ("just" + "file").lower(),
    ("docs/" + "T3" + "_HUB_" + "INTEGRATION.md").lower(),
    "docs/benchmark_vs_codegraph.md",
    "docs/github_ecosystem_survey.md",
    "docs/vector_hybrid_analysis.md",
}
_internal_rules = [
    ("internal_ref_1", re.compile("t3" + r"-hub", re.IGNORECASE)),
    ("internal_ref_2", re.compile("t3" + r"\s+hub", re.IGNORECASE)),
    ("internal_ref_3", re.compile("t3" + r"\s+code", re.IGNORECASE)),
    ("internal_ref_4", re.compile("wire-" + "t3" + r"-hub", re.IGNORECASE)),
    ("internal_ref_5", re.compile("AG" + r"ENTS\.md", re.IGNORECASE)),
]


def _ls_files(extra_args) -> list[str]:
    raw = subprocess.run(
        ["git", "ls-files", "-z"] + list(extra_args),
        check=True,
        capture_output=True,
    ).stdout
    return [os.fsdecode(e) for e in raw.split(b"\x00") if e]


def _is_public_doc(rel: str) -> bool:
    low = rel.lower()
    if "/" not in rel:
        return low == "changelog.md" or (low.startswith("readme") and low.endswith(".md"))
    return low.startswith("docs/") and low.endswith(".md")


def _is_public_charter_or_skill(rel: str) -> bool:
    low = rel.lower()
    return low in (".t3", ".agents") or low.startswith(".t3/") or low.startswith(".agents/")


_tracked_rels = _ls_files([])
# Narrow exception to the ban above: only the repo-root file with the exact
# lower-case name, a regular non-symlink worktree file, and a single stage-0
# index entry with mode 100644 whose blob is byte-identical to the constant
# below. Byte equality also rejects duplicate keys, extra fields and variants.
_t3_risk_rel = "." + "t3" + "-risk.json"
_t3_risk_content = b'{"redHardPaths": ["crates/t3-rustgraph/src/schema.rs", "crates/t3-rustgraph/src/store.rs"], "acceptanceTests": ["crates/t3-rustgraph/tests/t3_hub_native_contract.rs"]}'


def _t3_risk_exception_ok() -> bool:
    _p = root / _t3_risk_rel
    try:
        if _p.is_symlink() or not _p.is_file():
            return False
        if _p.read_bytes() != _t3_risk_content:
            return False
        _raw = subprocess.run(
            ["git", "ls-files", "-s", "-z", "--", _t3_risk_rel],
            check=True,
            capture_output=True,
            cwd=str(root),
        ).stdout
        _entries = [e for e in _raw.split(b"\x00") if e]
        if len(_entries) != 1:
            return False
        _meta, _path = _entries[0].split(b"\t", 1)
        _mode, _sha, _stage = _meta.split(b" ")
        if _mode != b"100644" or _stage != b"0" or _path != os.fsencode(_t3_risk_rel):
            return False
        _blob = subprocess.run(
            ["git", "cat-file", "blob", _sha.decode("ascii")],
            check=True,
            capture_output=True,
            cwd=str(root),
        ).stdout
    except (OSError, ValueError, subprocess.SubprocessError):
        return False
    return _blob == _t3_risk_content


_t3_risk_ok = _t3_risk_exception_ok() if _t3_risk_rel in _tracked_rels else False
_forbidden_hits = [
    r
    for r in _tracked_rels
    if r.lower() in _forbidden_tracked
    and not (r == _t3_risk_rel and _t3_risk_ok)
]
if _forbidden_hits:
    print("[release-check] G2 FAIL: forbidden internal file(s) tracked by git:", file=sys.stderr)
    for _rel in _forbidden_hits:
        print(f"  {_rel} [forbidden_tracked_file]", file=sys.stderr)
    sys.exit(1)

public_doc_rels = [r for r in _tracked_rels if _is_public_doc(r)]
charter_or_skill_rels = [r for r in _tracked_rels if _is_public_charter_or_skill(r)]
if allow_dirty:
    for _rel in _ls_files(["--others", "--exclude-standard"]):
        if _is_public_doc(_rel) and _rel not in public_doc_rels:
            public_doc_rels.append(_rel)
        if _is_public_charter_or_skill(_rel) and _rel not in charter_or_skill_rels:
            charter_or_skill_rels.append(_rel)
    # Ignore-filtered untracked files under the charter directories are
    # invisible to the listing above, so walk those trees explicitly
    # (without following links) and collect every file found there.
    for _entry in sorted(root.iterdir(), key=lambda e: e.name.lower()):
        if _entry.name.lower() not in (".t3", ".agents"):
            continue
        if _entry.is_symlink():
            print(f"[release-check] G2 FAIL: top-level charter directory is a symlink (fail-closed): {_entry.name}", file=sys.stderr)
            sys.exit(1)
        if not _entry.is_dir():
            continue
        for _dirpath, _dirnames, _filenames in os.walk(_entry, followlinks=False):
            for _d in _dirnames:
                _dp = Path(_dirpath) / _d
                if _dp.is_symlink():
                    print(f"[release-check] G2 FAIL: charter directory is a symlink (fail-closed): {_dp.relative_to(root).as_posix()}", file=sys.stderr)
                    sys.exit(1)
            for _f in _filenames:
                _fp = Path(_dirpath) / _f
                _rel_walk = _fp.relative_to(root).as_posix()
                if _fp.is_symlink():
                    print(f"[release-check] G2 FAIL: charter file is a symlink (fail-closed): {_rel_walk}", file=sys.stderr)
                    sys.exit(1)
                if _is_public_charter_or_skill(_rel_walk) and _rel_walk not in charter_or_skill_rels:
                    charter_or_skill_rels.append(_rel_walk)
for _rel in public_doc_rels:
    if not (root / _rel).is_file():
        print(f"[release-check] G2 FAIL: public document missing on disk: {_rel}", file=sys.stderr)
        sys.exit(1)

# A symlinked top-level charter directory would let every read below
# escape the repository root, so reject it before any charter path is
# touched, regardless of what the index or the working tree claims.
for _entry in root.iterdir():
    if _entry.name.lower() in (".t3", ".agents") and _entry.is_symlink():
        print(f"[release-check] G2 FAIL: top-level charter directory is a symlink (fail-closed): {_entry.name}", file=sys.stderr)
        sys.exit(1)

# Fail-closed validation for public charter/skill text files: every
# tracked (or, with --allow-dirty, untracked) .t3/ and .agents/ path must
# exist on disk as a regular non-symlink text file. Every path segment
# is checked, the resolved path must stay inside the repository root,
# and missing, symlink, escaping, or binary (NUL-containing) content
# fails immediately; nothing is skipped.
_root_resolved = root.resolve()
for _rel in charter_or_skill_rels:
    _cur = root
    for _part in Path(_rel).parts:
        _cur = _cur / _part
        if _cur.is_symlink():
            print(f"[release-check] G2 FAIL: public charter/skill path is a symlink (fail-closed): {_rel}", file=sys.stderr)
            sys.exit(1)
    _p = root / _rel
    if not _p.is_file():
        print(f"[release-check] G2 FAIL: public charter/skill file missing on disk: {_rel}", file=sys.stderr)
        sys.exit(1)
    if not _p.resolve().is_relative_to(_root_resolved):
        print(f"[release-check] G2 FAIL: public charter/skill file escapes repository root (fail-closed): {_rel}", file=sys.stderr)
        sys.exit(1)
    if b"\x00" in _p.read_bytes():
        print(f"[release-check] G2 FAIL: public charter/skill file is binary (fail-closed): {_rel}", file=sys.stderr)
        sys.exit(1)

# 1. Full text of doc files
doc_files = [root / "CHANGELOG.md", root / "docs" / "RELEASE_POLICY.md"]
doc_files.extend(sorted(root.glob("README*.md")))
doc_files.extend(root / _rel for _rel in public_doc_rels)
doc_files.extend(root / _rel for _rel in charter_or_skill_rels)
seen_docs = set()
for p in doc_files:
    if p.is_file() and p not in seen_docs:
        seen_docs.add(p)
        text = p.read_text(encoding="utf-8", errors="replace")
        scan_lines(str(p.relative_to(root)), list(enumerate(text.splitlines(), 1)), check_emails=True)

# 2. Added lines in <prev_tag>..HEAD diff (or empty_tree..HEAD when no prev_tag)
if prev_tag:
    diff_cmd = ["git", "-c", "core.quotepath=false", "diff", "--no-color", "-U0", f"{prev_tag}..HEAD"]
    diff_label = f"diff({prev_tag}..HEAD)"
else:
    empty_tree = subprocess.run(
        ["git", "hash-object", "-t", "tree", "/dev/null"],
        check=True,
        capture_output=True,
        text=True,
    ).stdout.strip()
    diff_cmd = ["git", "-c", "core.quotepath=false", "diff", "--no-color", "-U0", f"{empty_tree}..HEAD"]
    diff_label = "diff(EMPTY_TREE..HEAD)"
diff_out = subprocess.run(diff_cmd, check=True, capture_output=True, text=True).stdout
scan_diff_added(diff_label, diff_out)

# 3. If --allow-dirty, scan working-tree diff + staged diff + staged index
# blobs + all untracked non-binary text files. Working-tree and staged
# content are both checked, so neither plane can mask the other.
_index_internal_hits = []
if allow_dirty:
    wt_diff = subprocess.run(
        ["git", "-c", "core.quotepath=false", "diff", "--no-color", "-U0", "HEAD"],
        check=True,
        capture_output=True,
        text=True,
    ).stdout
    if wt_diff:
        scan_diff_added("working-tree-diff", wt_diff)

    staged_diff = subprocess.run(
        ["git", "-c", "core.quotepath=false", "diff", "--cached", "--no-color", "-U0", "HEAD"],
        check=True,
        capture_output=True,
        text=True,
    ).stdout
    if staged_diff:
        scan_diff_added("staged-diff", staged_diff)

    _index_raw = subprocess.run(
        ["git", "ls-files", "-s", "-z"],
        check=True,
        capture_output=True,
        cwd=str(root),
    ).stdout
    for _idx_entry in _index_raw.split(b"\x00"):
        if not _idx_entry:
            continue
        _idx_meta, _idx_path_b = _idx_entry.split(b"\t", 1)
        _idx_mode_b, _idx_sha_b, _idx_stage_b = _idx_meta.split(b" ")
        _idx_rel = os.fsdecode(_idx_path_b)
        _idx_is_charter = _is_public_charter_or_skill(_idx_rel)
        if not (_idx_is_charter or _is_public_doc(_idx_rel)):
            continue
        if _idx_is_charter and _idx_mode_b not in (b"100644", b"100755"):
            print(f"[release-check] G2 FAIL: staged charter/skill index entry has non-regular mode {_idx_mode_b.decode('ascii', 'replace')} (fail-closed): {_idx_rel}", file=sys.stderr)
            sys.exit(1)
        _idx_blob = subprocess.run(
            ["git", "cat-file", "blob", _idx_sha_b.decode("ascii")],
            check=True,
            capture_output=True,
            cwd=str(root),
        ).stdout
        if _idx_is_charter and b"\x00" in _idx_blob:
            print(f"[release-check] G2 FAIL: staged charter/skill index blob is binary (fail-closed): {_idx_rel}", file=sys.stderr)
            sys.exit(1)
        _idx_text = _idx_blob.decode("utf-8", errors="replace")
        scan_lines(f"index:{_idx_rel}", list(enumerate(_idx_text.splitlines(), 1)), check_emails=True)
        for _lineno, _line in enumerate(_idx_text.splitlines(), 1):
            for _rule_name, _rx in _internal_rules:
                if _rx.search(_line):
                    _index_internal_hits.append((f"index:{_idx_rel}", _lineno, _rule_name))

    untracked = subprocess.run(
        ["git", "ls-files", "-z", "--others", "--exclude-standard"],
        check=True,
        capture_output=True,
    ).stdout
    for raw_rel in untracked.split(b"\x00"):
        if not raw_rel:
            continue
        rel = os.fsdecode(raw_rel)
        p = root / rel
        if p.is_symlink():
            continue
        if p.is_file():
            raw_bytes = p.read_bytes()
            if b"\x00" in raw_bytes:
                continue
            text = raw_bytes.decode("utf-8", errors="replace")
            scan_lines(f"untracked:{rel}", list(enumerate(text.splitlines(), 1)), check_emails=True)

_internal_hits = list(_index_internal_hits)
for _rel in list(public_doc_rels) + [r for r in charter_or_skill_rels if r not in public_doc_rels]:
    _text = (root / _rel).read_text(encoding="utf-8", errors="replace")
    for _lineno, _line in enumerate(_text.splitlines(), 1):
        for _rule_name, _rx in _internal_rules:
            if _rx.search(_line):
                _internal_hits.append((_rel, _lineno, _rule_name))
if _internal_hits:
    print(f"[release-check] G2 FAIL: {len(_internal_hits)} internal-workspace reference hit(s) in public documents:", file=sys.stderr)
    for _rel, _lineno, _rule_name in _internal_hits[:50]:
        print(f"  {_rel}:{_lineno} [{_rule_name}]", file=sys.stderr)
    sys.exit(1)

if hits:
    print(f"[release-check] G2 FAIL: {len(hits)} privacy/secret pattern hit(s) detected:", file=sys.stderr)
    for label, lineno, rule_name in hits[:50]:
        print(f"  {label}:{lineno} [{rule_name}]", file=sys.stderr)
    sys.exit(1)

print("[release-check] G2 PASS (0 privacy/secret hits)")
PY

# ==============================================================================
# G3: CHANGELOG & 5-language README symmetry + relative link integrity
# ==============================================================================
echo "[release-check] G3 CHANGELOG & 5-language README symmetry: starting"

python3 - "$REPO_ROOT" "$VERSION" "$SEMVER" "$PREV_TAG" "$VERIFY_EXISTING_TAG" "$LATEST_TAG" <<'PY'
import re
import sys
from pathlib import Path

root = Path(sys.argv[1])
version = sys.argv[2]
semver = sys.argv[3]
prev_tag = sys.argv[4]
verify_existing_tag = sys.argv[5] == "1"
latest_tag = sys.argv[6]

errors = []


def parse_semver_tag(tag: str):
    m = re.fullmatch(r"v(\d+)\.(\d+)\.(\d+)", tag)
    if not m:
        return None
    return tuple(int(x) for x in m.groups())


def split_md_row(line: str):
    s = line.strip()
    if len(s) < 2 or not s.startswith("|") or not s.endswith("|"):
        return None
    bs = 0
    k = len(s) - 2
    while k >= 0 and s[k] == "\\":
        bs += 1
        k -= 1
    if bs % 2 == 1:
        return None

    inner = s[1:-1]
    cells = []
    buf = []
    i = 0
    n = len(inner)
    code_ticks = 0
    while i < n:
        ch = inner[i]
        if code_ticks == 0:
            if ch == "\\" and i + 1 < n:
                buf.append(ch)
                buf.append(inner[i + 1])
                i += 2
                continue
            if ch == "`":
                j = i
                while j < n and inner[j] == "`":
                    j += 1
                run = j - i
                closing = False
                p = j
                while p < n:
                    if inner[p] == "`":
                        q = p
                        while q < n and inner[q] == "`":
                            q += 1
                        if (q - p) == run:
                            closing = True
                            break
                        p = q
                    else:
                        p += 1
                if closing:
                    code_ticks = run
                buf.append(inner[i:j])
                i = j
                continue
            if ch == "|":
                cells.append("".join(buf).strip())
                buf = []
                i += 1
                continue
            buf.append(ch)
            i += 1
        else:
            if ch == "`":
                j = i
                while j < n and inner[j] == "`":
                    j += 1
                if (j - i) == code_ticks:
                    code_ticks = 0
                buf.append(inner[i:j])
                i = j
                continue
            buf.append(ch)
            i += 1
    cells.append("".join(buf).strip())
    return cells


fence_open_re = re.compile(r"^ {0,3}(`{3,}|~{3,})(.*)$")
fence_close_re = re.compile(r"^ {0,3}(`{3,}|~{3,})[ \t]*$")


def update_fence(line: str, fence_char, fence_len: int):
    if fence_char is None:
        m = fence_open_re.match(line)
        if m:
            seq, rest = m.group(1), m.group(2)
            if seq[0] == "`" and "`" in rest:
                return None, 0, False
            return seq[0], len(seq), True
        return None, 0, False
    m_close = fence_close_re.match(line)
    if m_close:
        c_seq = m_close.group(1)
        if c_seq[0] == fence_char and len(c_seq) >= fence_len:
            return None, 0, True
    return fence_char, fence_len, True


def extract_changelog_section(cl_lines: list[str], semver_str: str):
    sec_re = re.compile(rf"^## \[{re.escape(semver_str)}\] - [0-9]{{4}}-[0-9]{{2}}-[0-9]{{2}}$")
    link_def_re = re.compile(r"^\[[^\]]+\]:\s+https?://")
    fence_char, fence_len = None, 0
    sec_idx = None
    section_lines = []
    for idx, line in enumerate(cl_lines):
        fence_char, fence_len, in_fence = update_fence(line, fence_char, fence_len)
        if sec_idx is None:
            if not in_fence and sec_re.match(line):
                sec_idx = idx
        else:
            if not in_fence and (line.startswith("## ") or link_def_re.match(line)):
                break
            section_lines.append(line)
    return sec_idx, section_lines


date_re = re.compile(
    r"\b(?:(?:19|20)\d{2}[-/.]\d{1,2}[-/.]\d{1,2}|\d{1,2}[-/.]\d{1,2}[-/.](?:19|20)\d{2})\b"
)
ver_re = re.compile(r"\bv?\d+\.\d+\.\d+\b")


def strip_non_metric(text: str) -> str:
    return ver_re.sub("", date_re.sub("", text))


def validate_measured_improvement(section_lines: list[str], semver_str: str, prev_tag_str: str) -> list[str]:
    if not prev_tag_str:
        return []
    sub_errors = []
    expected_h3 = f"### Measured Improvement vs {prev_tag_str}"
    h3_re = re.compile(r"^###\s+(.+?)\s*$")
    mi_h3_re = re.compile(r"^###\s+Measured Improvement\b", re.IGNORECASE)

    h3_headings = []
    fence_char, fence_len = None, 0
    for idx, line in enumerate(section_lines):
        fence_char, fence_len, in_fence = update_fence(line, fence_char, fence_len)
        if in_fence:
            continue
        if h3_re.match(line):
            h3_headings.append((idx, line.strip()))

    mi_headings = [h for _, h in h3_headings if mi_h3_re.match(h)]
    if len(mi_headings) > 1:
        sub_errors.append(
            f"CHANGELOG.md [{semver_str}] contains duplicate '### Measured Improvement' subheadings: {mi_headings}"
        )

    if not h3_headings:
        sub_errors.append(
            f"CHANGELOG.md [{semver_str}] missing required first subheading '{expected_h3}'"
        )
        return sub_errors

    first_idx, first_h3 = h3_headings[0]
    if first_h3 != expected_h3:
        sub_errors.append(
            f"CHANGELOG.md [{semver_str}] first '###' subheading must be '{expected_h3}', found '{first_h3}'"
        )
        return sub_errors

    end_idx = h3_headings[1][0] if len(h3_headings) > 1 else len(section_lines)
    sub_raw_lines = section_lines[first_idx + 1 : end_idx]

    non_fenced = []
    fence_char, fence_len = None, 0
    for orig_idx, line in enumerate(sub_raw_lines):
        fence_char, fence_len, in_fence = update_fence(line, fence_char, fence_len)
        if in_fence:
            continue
        non_fenced.append((orig_idx, line))

    placeholder_en_re = re.compile(r"\b(?:TBD|TODO|PLACEHOLDER|FIXME)\b", re.IGNORECASE)
    placeholder_zh_re = re.compile(r"(?:待补充|待填写|待测|占位)")
    na_re = re.compile(r"\bN/A\b", re.IGNORECASE)
    na_quant_re = re.compile(r"\bN/A\s*\([^)]*\d[^)]*\)", re.IGNORECASE)

    for _, line in non_fenced:
        if placeholder_en_re.search(line) or placeholder_zh_re.search(line):
            sub_errors.append(
                f"CHANGELOG.md [{semver_str}] '{expected_h3}' contains forbidden placeholder text: {line.strip()!r}"
            )
        if na_re.search(line):
            cleaned_na = strip_non_metric(line)
            if not re.search(r"\d", cleaned_na) or not na_quant_re.search(cleaned_na):
                sub_errors.append(
                    f"CHANGELOG.md [{semver_str}] '{expected_h3}' contains digitless 'N/A' placeholder: {line.strip()!r}"
                )

    sep_cell_re = re.compile(r"^:?-{3,}:?$")
    unit_list = (
        r"(?:ns|us|µs|μs|ms|secs?|KiB|MiB|GiB|KB|MB|GB|bytes?|tokens?|tok|"
        r"FPs?|bugs?|defects?|flakes?|failures?|fails?|errors?|crashes?|edges?|resolved\s+edges?|leaks?)"
    )
    rule_a_patterns = [
        re.compile(r"[+-]\s*\d+(?:\.\d+)?\s*(?:%|pp\b)", re.IGNORECASE),
        re.compile(r"\b(?:\d+\.\d+|\d{2,}|[2-9])\s*[x×](?![A-Za-z0-9_])", re.IGNORECASE),
        re.compile(
            r"(?:^|[\s(`\[,;|])"
            r"(?:[+-]?\d[\d,]*(?:\.\d+)?(?:\s*/\s*\d[\d,]*)?(?:\s*[A-Za-z%µμ]+){0,2})"
            r"\s*(?:->|→|=>|⇒)\s*"
            r"(?:[+-]?\d[\d,]*(?:\.\d+)?(?:\s*/\s*\d[\d,]*)?(?:\s*[A-Za-z%µμ]+){0,2})"
        ),
        re.compile(
            rf"(?:^|[\s(`\[,;|])[+-]\d[\d,]*(?:\.\d+)?\s*{unit_list}\b",
            re.IGNORECASE,
        ),
        re.compile(r"(?:^|[\s(`\[,;|])[+-]\d[\d,]*(?:\.\d+)?\s*B\b"),
        re.compile(r"(?:^|[\s(`\[,;|])[+-]\d+\.\d+\s*s\b"),
    ]
    rule_b_patterns = [
        re.compile(r"\d+(?:\.\d+)?\s*%"),
        re.compile(rf"\b\d[\d,]*(?:\.\d+)?\s*{unit_list}\b", re.IGNORECASE),
        re.compile(r"\b\d[\d,]*(?:\.\d+)?\s*B\b"),
        re.compile(r"\b\d+\.\d+\s*s\b"),
        re.compile(r"\b\d[\d,]*\s*/\s*\d[\d,]*\b"),
    ]

    valid_tables = 0
    table_errors = 0
    pos = 0
    while pos + 1 < len(non_fenced):
        idx0, line0 = non_fenced[pos]
        idx1, line1 = non_fenced[pos + 1]
        header_cells = split_md_row(line0)
        sep_cells = split_md_row(line1) if idx1 == idx0 + 1 else None
        if (
            header_cells is not None
            and sep_cells is not None
            and len(header_cells) >= 2
            and sum(1 for c in header_cells if c) >= 2
            and len(sep_cells) == len(header_cells)
            and all(sep_cell_re.fullmatch(c) for c in sep_cells)
        ):
            col_count = len(header_cells)
            data_rows = []
            cur = pos + 2
            prev_orig = idx1
            while cur < len(non_fenced):
                c_orig, c_line = non_fenced[cur]
                if c_orig != prev_orig + 1:
                    break
                if not c_line.strip().startswith("|"):
                    break
                data_rows.append(c_line)
                prev_orig = c_orig
                cur += 1
            if not data_rows:
                sub_errors.append(
                    f"CHANGELOG.md [{semver_str}] '{expected_h3}' table has no data rows"
                )
                table_errors += 1
            else:
                table_ok = True
                for r_i, row_line in enumerate(data_rows, 1):
                    row_cells = split_md_row(row_line)
                    if row_cells is None or len(row_cells) != col_count:
                        sub_errors.append(
                            f"CHANGELOG.md [{semver_str}] '{expected_h3}' table row {r_i} "
                            f"column count mismatch (expected {col_count}): {row_line.strip()!r}"
                        )
                        table_ok = False
                        table_errors += 1
                        continue
                    if sum(1 for c in row_cells if c) < 2:
                        sub_errors.append(
                            f"CHANGELOG.md [{semver_str}] '{expected_h3}' table row {r_i} "
                            f"must have at least 2 non-empty cells: {row_line.strip()!r}"
                        )
                        table_ok = False
                        table_errors += 1
                        continue
                    metric_cells = [strip_non_metric(c) for c in row_cells[1:]]
                    has_rule_a = any(
                        rx.search(cell)
                        for cell in metric_cells
                        for rx in rule_a_patterns
                    )
                    rule_b_count = sum(
                        1
                        for cell in metric_cells
                        if any(rx.search(cell) for rx in rule_b_patterns)
                    )
                    if not (has_rule_a or rule_b_count >= 2):
                        sub_errors.append(
                            f"CHANGELOG.md [{semver_str}] '{expected_h3}' table row {r_i} "
                            f"missing quantitative comparison signal: {row_line.strip()!r}"
                        )
                        table_ok = False
                        table_errors += 1
                if table_ok:
                    valid_tables += 1
            pos = cur
        else:
            pos += 1

    if valid_tables < 1 and table_errors == 0:
        sub_errors.append(
            f"CHANGELOG.md [{semver_str}] '{expected_h3}' must include at least 1 valid "
            "Markdown table with header, separator row, and >=1 quantitative data row"
        )

    return sub_errors


ver_tuple = parse_semver_tag(version)
latest_tuple = parse_semver_tag(latest_tag) if latest_tag else None
if (
    verify_existing_tag
    and latest_tag
    and ver_tuple is not None
    and latest_tuple is not None
    and ver_tuple < latest_tuple
):
    head_release_tag = latest_tag
else:
    head_release_tag = version

# --- CHANGELOG.md checks ---
changelog_path = root / "CHANGELOG.md"
if not changelog_path.is_file():
    print("[release-check] G3 FAIL: CHANGELOG.md not found", file=sys.stderr)
    sys.exit(1)

cl_lines = changelog_path.read_text(encoding="utf-8").splitlines()
sec_idx, section_lines = extract_changelog_section(cl_lines, semver)

if sec_idx is None:
    errors.append(f"CHANGELOG.md missing section header '## [{semver}] - YYYY-MM-DD'")
else:
    if not any(line.strip() for line in section_lines):
        errors.append(f"CHANGELOG.md section '## [{semver}]' has an empty body")
    else:
        errors.extend(validate_measured_improvement(section_lines, semver, prev_tag))

non_fenced_cl_lines = []
fence_char, fence_len = None, 0
for line in cl_lines:
    fence_char, fence_len, in_fence = update_fence(line, fence_char, fence_len)
    if not in_fence:
        non_fenced_cl_lines.append(line)

compare_re = re.compile(
    rf"^\[{re.escape(semver)}\]: https://github\.com/kingmaozi/rustgraph/compare/.+\.\.\.{re.escape(version)}$"
)
tag_010_re = re.compile(
    r"^\[0\.1\.0\]: https://github\.com/kingmaozi/rustgraph/releases/tag/v0\.1\.0$"
)
unreleased_re = re.compile(
    rf"^\[Unreleased\]: https://github\.com/kingmaozi/rustgraph/compare/{re.escape(head_release_tag)}\.\.\.HEAD$"
)

has_ver_ref = any(
    compare_re.match(line) or (semver == "0.1.0" and tag_010_re.match(line))
    for line in non_fenced_cl_lines
)
if not has_ver_ref:
    errors.append(f"CHANGELOG.md missing reference link for [{semver}] -> ...{version}")

if not any(unreleased_re.match(line) for line in non_fenced_cl_lines):
    errors.append(f"CHANGELOG.md missing '[Unreleased]: https://github.com/kingmaozi/rustgraph/compare/{head_release_tag}...HEAD'")

# --- 5-language README checks ---
readmes = [
    "README.md",
    "README.zh-CN.md",
    "README.ja.md",
    "README.ko.md",
    "README.es.md",
]

heading_re = re.compile(r"^(#{1,6})\s+")
inline_code_re = re.compile(r"(`+)([^`]*?)\1")
link_dest_re = re.compile(r"\]\(([^)\n]+)\)")


def parse_readme(path: Path):
    text = path.read_text(encoding="utf-8")
    lines = text.splitlines()
    in_fence = False
    headings = []
    tables = []
    cur_table_rows = 0
    cur_table_cols = 0
    rel_links = []

    for lineno, line in enumerate(lines, 1):
        stripped = line.lstrip()
        if stripped.startswith("```"):
            if cur_table_rows > 0:
                tables.append((cur_table_rows, cur_table_cols))
                cur_table_rows = 0
                cur_table_cols = 0
            in_fence = not in_fence
            continue
        if in_fence:
            continue

        if stripped.startswith("|"):
            if cur_table_rows == 0:
                parts = stripped.split("|")
                if parts and parts[0].strip() == "":
                    parts = parts[1:]
                if parts and parts[-1].strip() == "":
                    parts = parts[:-1]
                cur_table_cols = len(parts)
            cur_table_rows += 1
        else:
            if cur_table_rows > 0:
                tables.append((cur_table_rows, cur_table_cols))
                cur_table_rows = 0
                cur_table_cols = 0

        hm = heading_re.match(line)
        if hm:
            headings.append(len(hm.group(1)))

        cleaned = inline_code_re.sub("", line)
        for lm in link_dest_re.finditer(cleaned):
            raw_dest = lm.group(1).strip()
            if not raw_dest:
                continue
            if raw_dest.startswith("<") and ">" in raw_dest:
                dest = raw_dest[1 : raw_dest.index(">")].strip()
            else:
                dest = raw_dest.split()[0]
            low = dest.lower()
            if (
                low.startswith("http://")
                or low.startswith("https://")
                or low.startswith("mailto:")
                or low.startswith("data:")
                or dest.startswith("#")
            ):
                continue
            dest = dest.split("#", 1)[0].split("?", 1)[0]
            if dest:
                rel_links.append((lineno, dest))

    if cur_table_rows > 0:
        tables.append((cur_table_rows, cur_table_cols))

    return text, headings, tables, rel_links


expected_badge = f"Release-{head_release_tag}"
expected_release_url = f"https://github.com/kingmaozi/rustgraph/releases/tag/{head_release_tag}"

base_headings = None
base_tables = None

for name in readmes:
    p = root / name
    if not p.is_file():
        errors.append(f"Missing README file: {name}")
        continue
    text, headings, tables, rel_links = parse_readme(p)
    if expected_badge not in text:
        errors.append(f"{name} missing badge token '{expected_badge}'")
    if expected_release_url not in text:
        errors.append(f"{name} missing release link '{expected_release_url}'")

    if name == "README.md":
        base_headings = headings
        base_tables = tables
    else:
        if base_headings is not None and headings != base_headings:
            errors.append(
                f"{name} heading structure differs from README.md "
                f"(count {len(headings)} vs {len(base_headings)})"
            )
        if base_tables is not None and tables != base_tables:
            errors.append(
                f"{name} table structure differs from README.md "
                f"({tables} vs {base_tables})"
            )

    resolved_root = root.resolve()
    for lineno, dest in rel_links:
        target_path = (p.parent / dest).resolve()
        if not target_path.is_relative_to(resolved_root):
            errors.append(f"{name}:{lineno} relative link escapes repository root: '{dest}'")
        elif not target_path.exists():
            errors.append(f"{name}:{lineno} broken relative link '{dest}'")

if errors:
    print(f"[release-check] G3 FAIL ({len(errors)} issue(s)):", file=sys.stderr)
    for err in errors:
        print(f"  - {err}", file=sys.stderr)
    sys.exit(1)

print(
    f"[release-check] G3 PASS (CHANGELOG [{semver}] ok; 5 READMEs symmetric: "
    f"{len(base_headings or [])} headings, {len(base_tables or [])} tables, 0 broken links)"
)
PY

# ==============================================================================
# G4: Local zero-trust gate (./scripts/rust-gate.sh)
# ==============================================================================
echo "[release-check] G4 local zero-trust gate: running ./scripts/rust-gate.sh"
if ./scripts/rust-gate.sh; then
    g4_rc=0
else
    g4_rc=$?
fi
if [ "$g4_rc" -eq 2 ]; then
    echo "[release-check] G4 DEGRADED: ./scripts/rust-gate.sh exited 2 (missing required tool)" >&2
    DEGRADED_EXIT=1
    exit 2
elif [ "$g4_rc" -ne 0 ]; then
    echo "[release-check] G4 FAIL: ./scripts/rust-gate.sh exited $g4_rc" >&2
    exit 1
fi
echo "[release-check] G4 PASS"

# ==============================================================================
# G5: Public API & ABI contract (core engine contract test suite)
# ==============================================================================
echo "[release-check] G5 public API & ABI contract: starting"
g5_log="$(mktemp)"
g5_cleanup() { rm -f "${g5_log:-}"; }
trap g5_cleanup EXIT
if ! cargo test -p t3-rustgraph --test t3_hub_native_contract 2>&1 | tee "$g5_log"; then
    echo "[release-check] G5 FAIL: contract test suite exited non-zero" >&2
    exit 1
fi
if ! grep -Eq '^test result: ok\. [1-9][0-9]* passed; 0 failed; 0 ignored;' "$g5_log"; then
    echo "[release-check] G5 FAIL: contract test suite did not report >= 1 passed, 0 failed, 0 ignored" >&2
    exit 1
fi
rm -f "$g5_log"
trap - EXIT
echo "[release-check] G5 PASS"

# ==============================================================================
# G6: 3x workspace test soak
# ==============================================================================
echo "[release-check] G6 3x workspace soak: starting"
if [ "$SKIP_SOAK" -eq 1 ]; then
    echo "[release-check] G6 round 1/3: cargo test --workspace"
    if ! cargo test --workspace; then
        echo "[release-check] G6 FAIL: cargo test --workspace failed on round 1/3" >&2
        exit 1
    fi
    echo "[release-check] G6 NOTE: --skip-soak enabled; skipping rounds 2/3 and 3/3 (self-test only, NOT valid for formal release)"
    echo "[release-check] G6 PASS (1/3 self-test mode)"
else
    for round in 1 2 3; do
        echo "[release-check] G6 round ${round}/3: cargo test --workspace"
        if ! cargo test --workspace; then
            echo "[release-check] G6 FAIL: cargo test --workspace failed on round ${round}/3" >&2
            exit 1
        fi
    done
    echo "[release-check] G6 PASS (3/3 consecutive green)"
fi

# ==============================================================================
# G7: Release binary + 12-tool MCP live smoke + hook zero-write + review-brief
# ==============================================================================
echo "[release-check] G7 release binary & 12-tool MCP live smoke: building release binary"
if ! cargo build --release -p rustgraph-mcp; then
    echo "[release-check] G7 FAIL: cargo build --release -p rustgraph-mcp failed" >&2
    exit 1
fi

BIN_PATH="${REPO_ROOT}/target/release/rustgraph"
if [ ! -x "$BIN_PATH" ]; then
    echo "[release-check] G7 FAIL: release binary not found at $BIN_PATH" >&2
    exit 1
fi

if ! python3 - "$BIN_PATH" <<'PY'
import hashlib
import json
import os
import select
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

def require(cond, msg):
    if not cond:
        print(f"[release-check] G7 FAIL: {msg}", file=sys.stderr)
        sys.exit(1)

binary = str(Path(sys.argv[1]).resolve())
bin_bytes = os.path.getsize(binary)
bin_mib = bin_bytes / (1024.0 * 1024.0)
print(f"[release-check] G7 binary size: {bin_bytes} bytes ({bin_mib:.2f} MiB)")

expected_tools = [
    "rustgraph_status",
    "rustgraph_skeleton",
    "rustgraph_search",
    "rustgraph_callers",
    "rustgraph_callees",
    "rustgraph_impact",
    "rustgraph_blast_siblings",
    "rustgraph_context_pack",
    "rustgraph_read_evidence",
    "rustgraph_review_brief",
    "rustgraph_cochange_peers",
    "rustgraph_select_tests",
]

tmp_base = Path(tempfile.mkdtemp(prefix="rustgraph-release-smoke-"))
tmp_repo = tmp_base / "repo"
tmp_data = tmp_base / "data"
proc = None


def run_cmd(args, cwd=None, timeout=30):
    return subprocess.run(
        args,
        cwd=cwd,
        check=True,
        capture_output=True,
        text=True,
        timeout=timeout,
    )


def find_db_path(obj):
    if isinstance(obj, dict):
        for k in ("dbPath", "db_path", "path"):
            v = obj.get(k)
            if isinstance(v, str) and v:
                return v
        for v in obj.values():
            found = find_db_path(v)
            if found:
                return found
    elif isinstance(obj, list):
        for item in obj:
            found = find_db_path(item)
            if found:
                return found
    return None


def snapshot_dir(base: Path):
    entries = []
    sqlite_hashes = {}
    sidecars = []
    for root_dir, dirs, files in os.walk(base):
        dirs.sort()
        files.sort()
        root_path = Path(root_dir)
        for d in dirs:
            p = root_path / d
            st = p.lstat()
            entries.append((str(p.relative_to(base)), True, st.st_size, st.st_mtime_ns))
        for f in files:
            p = root_path / f
            st = p.lstat()
            rel = str(p.relative_to(base))
            entries.append((rel, False, st.st_size, st.st_mtime_ns))
            if f.endswith(("-wal", "-shm", "-journal")):
                sidecars.append(rel)
            if f == "graph.sqlite":
                sqlite_hashes[rel] = hashlib.sha256(p.read_bytes()).hexdigest()
    entries.sort()
    return entries, sqlite_hashes, sidecars


try:
    tmp_repo.mkdir(parents=True, exist_ok=True)
    tmp_data.mkdir(parents=True, exist_ok=True)

    # Create sample git repo with Rust call relations
    (tmp_repo / "src").mkdir(parents=True, exist_ok=True)
    (tmp_repo / "Cargo.toml").write_text(
        '[package]\nname = "smoke_sample"\nversion = "0.1.0"\nedition = "2024"\n',
        encoding="utf-8",
    )
    (tmp_repo / "src" / "lib.rs").write_text(
        "pub fn helper() -> i32 {\n"
        "    41\n"
        "}\n\n"
        "pub fn check_helper() -> i32 {\n"
        "    helper() + 1\n"
        "}\n\n"
        "pub fn entry() -> i32 {\n"
        "    check_helper()\n"
        "}\n",
        encoding="utf-8",
    )
    run_cmd(["git", "init", "-q"], cwd=tmp_repo)
    run_cmd(["git", "config", "user.name", "RustGraph Smoke"], cwd=tmp_repo)
    run_cmd(["git", "config", "user.email", "test@example.invalid"], cwd=tmp_repo)
    run_cmd(["git", "add", "."], cwd=tmp_repo)
    run_cmd(["git", "commit", "-q", "-m", "initial smoke fixture"], cwd=tmp_repo)

    # 1. --version
    version_out = run_cmd([binary, "--version"], timeout=15).stdout.strip()
    require(bool(version_out), "empty --version output")
    expected_version = version_out.split()[-1]
    print(f"[release-check] G7 CLI --version: {version_out}")

    # 2. index + status (global opts before subcommand)
    run_cmd([binary, "--root", str(tmp_repo), "--data-dir", str(tmp_data), "index"], timeout=60)
    status_out = run_cmd(
        [binary, "--root", str(tmp_repo), "--data-dir", str(tmp_data), "status"], timeout=30
    ).stdout
    status = json.loads(status_out)
    require(status.get("ok") is True, f"status.ok != True: {status}")
    require(status.get("available") is True, f"status.available != True: {status}")
    require(int(status.get("fileCount", 0)) > 0, f"status.fileCount <= 0: {status}")
    require(int(status.get("symbolCount", 0)) > 0, f"status.symbolCount <= 0: {status}")

    db_path_str = find_db_path(status)
    require(bool(db_path_str), f"dbPath missing in status output: {status}")
    db_path = Path(db_path_str).resolve()
    require(db_path.is_file(), f"dbPath does not exist: {db_path}")
    require(
        db_path.name == "graph.sqlite" or db_path_str.endswith("graph.sqlite"),
        f"unexpected dbPath: {db_path_str}",
    )
    resolved_data = tmp_data.resolve()
    require(
        resolved_data == db_path.parent or resolved_data in db_path.parents,
        f"dbPath {db_path} is not inside data_dir {resolved_data}",
    )
    print(
        f"[release-check] G7 status OK: files={status['fileCount']}, "
        f"symbols={status['symbolCount']}, db={db_path.name}"
    )

    # 3. hook strict read-only zero-write verification
    before_entries, before_hashes, before_sidecars = snapshot_dir(tmp_data)
    require(bool(before_hashes), "graph.sqlite not found in data_dir before hook")
    require(not before_sidecars, f"unexpected SQLite sidecars before hook: {before_sidecars}")

    hook_out = run_cmd(
        [binary, "--root", str(tmp_repo), "--data-dir", str(tmp_data), "hook", "--prompt", "check helper"],
        timeout=30,
    ).stdout
    hook_json = json.loads(hook_out)
    require(hook_json.get("available") is True, f"hook available != True: {hook_json}")

    after_entries, after_hashes, after_sidecars = snapshot_dir(tmp_data)
    require(not after_sidecars, f"hook produced SQLite sidecars: {after_sidecars}")
    require(before_entries == after_entries, f"hook mutated data_dir metadata: {before_entries} != {after_entries}")
    require(before_hashes == after_hashes, "hook mutated graph.sqlite sha256")
    print("[release-check] G7 hook zero-write verified (0 sidecars, identical mtime/size/sha256)")

    # 4. Working-tree diff + review-brief <= 4096 UTF-8 bytes
    (tmp_repo / "src" / "lib.rs").write_text(
        "pub fn helper(delta: i32) -> i32 {\n"
        "    41 + delta\n"
        "}\n\n"
        "pub fn check_helper() -> i32 {\n"
        "    helper(1) + 1\n"
        "}\n\n"
        "pub fn entry() -> i32 {\n"
        "    check_helper()\n"
        "}\n",
        encoding="utf-8",
    )
    brief_out = run_cmd(
        [
            binary,
            "--root",
            str(tmp_repo),
            "--data-dir",
            str(tmp_data),
            "review-brief",
            "--base",
            "HEAD",
            "--format",
            "markdown",
        ],
        timeout=30,
    ).stdout
    brief_bytes = len(brief_out.encode("utf-8"))
    require(brief_bytes > 0, "review-brief output is empty")
    require(brief_bytes <= 4096, f"review-brief exceeded 4096 bytes: {brief_bytes}")
    print(f"[release-check] G7 review-brief OK: {brief_bytes} UTF-8 bytes (<= 4096)")

    # 5. Stdio MCP Server handshake + 12-tool verification + cold-start latency
    t0 = time.monotonic()
    proc = subprocess.Popen(
        [binary, "--data-dir", str(tmp_data), "mcp", "--root", str(tmp_repo)],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        text=True,
    )

    def send(obj):
        proc.stdin.write(json.dumps(obj) + "\n")
        proc.stdin.flush()

    pending = bytearray()

    def recv():
        deadline = time.monotonic() + 15
        while b"\n" not in pending:
            remaining = max(0, deadline - time.monotonic())
            if not remaining or not select.select([proc.stdout], [], [], remaining)[0]:
                raise subprocess.TimeoutExpired(proc.args, 15)
            chunk = os.read(proc.stdout.fileno(), 65536)
            require(bool(chunk), "MCP server closed stdout unexpectedly")
            pending.extend(chunk)
        line, _, rest = pending.partition(b"\n")
        pending[:] = rest
        return json.loads(line)

    send({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {"protocolVersion": "2024-11-05"},
    })
    init_resp = recv()
    cold_ms = (time.monotonic() - t0) * 1000.0
    info = init_resp["result"]["serverInfo"]
    require(info["name"] == "rustgraph", f"unexpected serverInfo.name: {info}")
    require(info["version"] == expected_version, f"serverInfo.version mismatch: {info} vs {expected_version}")

    send({"jsonrpc": "2.0", "method": "notifications/initialized"})
    send({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}})
    tools_resp = recv()
    names = sorted(t["name"] for t in tools_resp["result"]["tools"])
    require(names == sorted(expected_tools), f"MCP tools mismatch: {names}")
    print(
        f"[release-check] G7 MCP smoke OK: name={info['name']} version={info['version']} "
        f"tools={len(names)} cold_start={cold_ms:.2f}ms"
    )
finally:
    cleanup_err = None
    if proc is not None:
        try:
            if proc.stdin and not proc.stdin.closed:
                proc.stdin.close()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.terminate()
                try:
                    proc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait(timeout=5)
        except (OSError, subprocess.TimeoutExpired) as exc:
            cleanup_err = RuntimeError("MCP process cleanup failed")
            cleanup_err.__cause__ = exc
    shutil.rmtree(tmp_base, ignore_errors=True)
    if cleanup_err is not None:
        raise cleanup_err
PY
then
    exit 1
fi
echo "[release-check] G7 PASS"

# ==============================================================================
# G8: Remote GitHub Actions CI green check (--check-ci only)
# ==============================================================================
if [ "$CHECK_CI" -eq 1 ]; then
    echo "[release-check] G8 remote CI check: querying ci.yml for HEAD"
    head_sha="$(git rev-parse HEAD)"
    if ! runs_json="$(gh run list --commit "$head_sha" --workflow ci.yml --json status,conclusion,name,databaseId,url)"; then
        echo "[release-check] G8 FAIL: gh run list failed for commit ${head_sha}" >&2
        exit 1
    fi
    if ! python3 - "$head_sha" "$runs_json" <<'PY'
import json
import sys

head_sha = sys.argv[1]
raw = sys.argv[2]
runs = json.loads(raw)
if not isinstance(runs, list) or not runs:
    print(f"[release-check] G8 FAIL: no ci.yml workflow runs found for commit {head_sha}", file=sys.stderr)
    sys.exit(1)

latest = max(runs, key=lambda r: int(r.get("databaseId", 0)))
status = latest.get("status")
conclusion = latest.get("conclusion")
url = latest.get("url", "")
run_id = latest.get("databaseId")

if status != "completed" or conclusion != "success":
    print(
        f"[release-check] G8 FAIL: latest ci.yml run #{run_id} for {head_sha[:12]} is "
        f"status={status!r}, conclusion={conclusion!r} ({url})",
        file=sys.stderr,
    )
    sys.exit(1)

print(f"[release-check] G8 PASS: ci.yml run #{run_id} for {head_sha[:12]} completed/success ({url})")
PY
    then
        exit 1
    fi
else
    echo "[release-check] G8 SKIP: remote CI check disabled (pass --check-ci before tagging)"
fi

echo "[release-check] ALL GATES PASSED for ${VERSION}"
exit 0
