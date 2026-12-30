#!/usr/bin/env bash
# RustGraph <-> t3-hub wiring helper.
# Modes:
#   --check [--hub-dir <path>]            read-only zero-drift verification (default)
#   --link-path-snippet                   print the exact 2-line local path-link change for t3-hub (never edits t3-hub)
#   --sync-to-hub [--hub-dir <path>] [--force]
#                                         back up then sync crates/t3-rustgraph/{Cargo.toml,src}
#                                         back into t3-hub; refuses a dirty t3-hub worktree unless --force.
# Exit codes: 0 = ok, 1 = check failed / dirty-worktree refusal, 2 = usage.
set -euo pipefail

cd "$(dirname "$0")/.."
ROOT="$(pwd)"

mode="check"
hub_dir="../t3-hub"
force=0

while [ "$#" -gt 0 ]; do
    case "$1" in
        --check) mode="check"; shift ;;
        --link-path-snippet) mode="link"; shift ;;
        --sync-to-hub) mode="sync"; shift ;;
        --hub-dir)
            [ "$#" -ge 2 ] || { echo "[wire] --hub-dir needs a value" >&2; exit 2; }
            hub_dir="$2"; shift 2 ;;
        --hub-dir=*) hub_dir="${1#--hub-dir=}"; shift ;;
        --force) force=1; shift ;;
        -h|--help)
            echo "usage: wire-t3-hub.sh [--check|--link-path-snippet|--sync-to-hub] [--hub-dir <path>] [--force]"
            exit 0 ;;
        *)
            echo "[wire] unknown argument: $1" >&2
            echo "usage: wire-t3-hub.sh [--check|--link-path-snippet|--sync-to-hub] [--hub-dir <path>] [--force]" >&2
            exit 2 ;;
    esac
done

case "$hub_dir" in
    /*) hub_path="$hub_dir" ;;
    *) hub_path="$ROOT/$hub_dir" ;;
esac
# Normalize without requiring the path to be canonicalized by realpath.
hub_path="$(cd "$hub_path" 2>/dev/null && pwd || echo "$hub_path")"

fail() {
    echo "[wire] FAIL: $*" >&2
    exit 1
}

channel_of() {
    # $1 = rust-toolchain.toml path; prints channel value or empty.
    grep -E '^[[:space:]]*channel[[:space:]]*=' "$1" 2>/dev/null | head -n 1 | sed -E 's/.*=[[:space:]]*"([^"]*)".*/\1/' || true
}

check_manifests() {
    python3 - "$ROOT" "$hub_path/rust" "$1" <<'PYTHON'
import sys
import tomllib
from pathlib import Path

local, hub, hub_name = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3]

def manifest(directory):
    return tomllib.loads((directory / "Cargo.toml").read_text())

for root, name in [(local, "t3-rustgraph"), (hub, hub_name)]:
    workspace = manifest(root)["workspace"]
    dep = workspace["dependencies"].get(name, {})
    package = manifest(root / "crates" / name)["package"]
    if package["name"] != name or dep.get("version") != "0.1.0":
        sys.exit(f"[wire] FAIL: expected {name} workspace dependency version 0.1.0 in {root}")
    version = package["version"]
    if version == {"workspace": True}:
        version = workspace["package"]["version"]
    if version != "0.1.0":
        sys.exit(f"[wire] FAIL: {name} package version is {version} in {root}")
    if root == local and dep.get("path") != "crates/t3-rustgraph":
        sys.exit("[wire] FAIL: local t3-rustgraph path drift")
    print(f"[wire] {root}: {name} v{version} OK")

for consumer in ("t3-cli", "t3-daemon", "t3-companion"):
    deps = manifest(hub / "crates" / consumer)["dependencies"]
    if deps.get(hub_name, {}).get("workspace") is not True:
        sys.exit(f"[wire] FAIL: {consumer} must reference {hub_name}.workspace = true")
    print(f"[wire] consumer {consumer}: {hub_name}.workspace = true OK")
PYTHON
}

lints_block() {
    # $1 = Cargo.toml; prints [workspace.lints.*] tables without standalone comments or blank lines.
    awk '
        /^\[workspace\.lints\./ { inblock=1 }
        /^\[/ && !/^\[workspace\.lints\./ { inblock=0 }
        inblock && !/^[[:space:]]*(#|$)/ { print }
    ' "$1"
}

do_check() {
    echo "[wire] mode=check hub=$hub_path root=$ROOT (read-only, no files written)"

    [ -d "$hub_path" ] || fail "hub dir not found: $hub_path"
    [ -f "$hub_path/rust/Cargo.toml" ] || fail "missing $hub_path/rust/Cargo.toml"
    [ -f "$hub_path/rust/rust-toolchain.toml" ] || fail "missing $hub_path/rust/rust-toolchain.toml"
    [ -f "$ROOT/rust-toolchain.toml" ] || fail "missing $ROOT/rust-toolchain.toml"
    [ -f "$ROOT/Cargo.toml" ] || fail "missing $ROOT/Cargo.toml"

    local hub_channel local_channel
    hub_channel="$(channel_of "$hub_path/rust/rust-toolchain.toml")"
    local_channel="$(channel_of "$ROOT/rust-toolchain.toml")"
    echo "[wire] toolchain channel: hub=$hub_channel rustgraph=$local_channel"
    [ "$hub_channel" = "1.100.1" ] && [ "$hub_channel" = "$local_channel" ] \
        || fail "rust-toolchain channel drift: hub='$hub_channel' rustgraph='$local_channel'"
    if ! diff -q "$hub_path/rust/rust-toolchain.toml" "$ROOT/rust-toolchain.toml" >/dev/null 2>&1; then
        echo "[wire] NOTE: rust-toolchain.toml files are not byte-identical (channel matches; profile/components may differ)" >&2
    fi

    local hub_name=t3-rustgraph
    if [ ! -d "$hub_path/rust/crates/$hub_name" ]; then
        [ -d "$hub_path/rust/crates/t3-codegraph" ] || fail "hub has neither t3-rustgraph nor t3-codegraph"
        hub_name=t3-codegraph
        echo "[wire] NOTE: hub still on legacy crate t3-codegraph (awaiting Step 2 mirror to t3-rustgraph)"
    fi
    check_manifests "$hub_name" || fail "manifest or consumer wiring mismatch"

    local hub_lints local_lints
    hub_lints="$(lints_block "$hub_path/rust/Cargo.toml")"
    local_lints="$(lints_block "$ROOT/Cargo.toml")"
    if [ "$hub_lints" != "$local_lints" ]; then
        echo "[wire] hub lints:" >&2; printf '%s\n' "$hub_lints" >&2
        echo "[wire] rustgraph lints:" >&2; printf '%s\n' "$local_lints" >&2
        fail "[workspace.lints.*] drift between hub and RustGraph"
    fi
    echo "[wire] [workspace.lints.*] identical to hub (zero drift)"

    echo "[wire] src diff summary (local vs hub, read-only):"
    local local_src="$ROOT/crates/t3-rustgraph/src"
    local hub_src="$hub_path/rust/crates/$hub_name/src"
    [ -d "$local_src" ] || fail "missing $local_src"
    [ -d "$hub_src" ] || fail "missing $hub_src"
    local all_files
    all_files="$( (cd "$local_src" && find . -type f; cd "$hub_src" && find . -type f) | sed 's|^\./||' | sort -u )"
    printf '%s\n' "$all_files" | while IFS= read -r f; do
        [ -n "$f" ] || continue
        if [ ! -f "$local_src/$f" ]; then
            echo "  ONLY-IN-HUB  $f"
        elif [ ! -f "$hub_src/$f" ]; then
            echo "  ONLY-IN-RUSTGRAPH $f"
        elif cmp -s "$local_src/$f" "$hub_src/$f"; then
            echo "  SAME         $f"
        else
            echo "  DIFF         $f"
        fi
    done
    # Drift is reported, not fatal in --check: RustGraph may legitimately be
    # ahead of hub during development. The hard zero-drift contracts are
    # channel + version + lints + consumer wiring above.
    if ! cmp -s "$ROOT/crates/t3-rustgraph/Cargo.toml" "$hub_path/rust/crates/$hub_name/Cargo.toml"; then
        echo "[wire] NOTE: crates/t3-rustgraph/Cargo.toml differs from hub (expected only if intentionally evolved; versions/lints still locked above)" >&2
    else
        echo "[wire] crates/t3-rustgraph/Cargo.toml identical to hub"
    fi
    echo "[wire] PASS check"
}

do_link_snippet() {
    cat <<EOF
[link] Local path-link snippet (Mode 2) — apply manually in t3-hub, this script never edits t3-hub:

In $hub_path/rust/Cargo.toml:
1. Under [workspace] members, comment out:
    # "crates/t3-rustgraph",

2. Under [workspace.dependencies], replace:

    t3-rustgraph = { version = "0.1.0", path = "crates/t3-rustgraph" }

with:

    t3-rustgraph = { version = "0.1.0", path = "../../RustGraph/crates/t3-rustgraph" }

If your hub checkout is not a sibling of RustGraph, use the absolute path:
    t3-rustgraph = { version = "0.1.0", path = "$ROOT/crates/t3-rustgraph" }

Then verify natively (do NOT restart T3 Code to test):
    cargo check --manifest-path $hub_path/rust/Cargo.toml -p t3-cli -p t3-daemon -p t3-companion
    node --test $hub_path/tests/hub-companion-contract.test.cjs

Revert by restoring the path = "crates/t3-rustgraph" line above.
EOF
}

do_sync() {
    [ -d "$hub_path" ] || fail "hub dir not found: $hub_path"
    local src_local="$ROOT/crates/t3-rustgraph"
    local dst_hub="$hub_path/rust/crates/t3-rustgraph"
    [ -f "$src_local/Cargo.toml" ] || fail "missing $src_local/Cargo.toml"
    [ -d "$src_local/src" ] || fail "missing $src_local/src"
    [ -d "$dst_hub" ] || fail "complete Step 2 first: migrate the hub crate directory and consumers to t3-rustgraph"
    do_check

    if [ "$force" -ne 1 ]; then
        if ! git -C "$hub_path" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
            fail "hub is not a git work tree; refusing sync without --force"
        fi
        local hub_status
        hub_status="$(git -C "$hub_path" status --short)"
        if [ -n "$hub_status" ]; then
            echo "[wire] REFUSING sync: t3-hub worktree is dirty (protect concurrent sessions):" >&2
            printf '%s\n' "$hub_status" >&2
            echo "[wire] Commit/stash in t3-hub first, or re-run with --force only if you own those changes." >&2
            exit 1
        fi
        echo "[wire] t3-hub worktree clean; sync allowed"
    else
        echo "[wire] WARNING: --force given; syncing despite possible dirty t3-hub worktree" >&2
        git -C "$hub_path" status --short >&2 || true
    fi

    local ts backup_dir
    ts="$(date +%Y%m%d%H%M%S)"
    backup_dir="$HOME/.t3/hub/backups/rustgraph-sync-$ts"
    mkdir -p "$backup_dir/t3-rustgraph"
    cp -R "$dst_hub/Cargo.toml" "$dst_hub/src" "$backup_dir/t3-rustgraph/"
    echo "[wire] backup of previous hub t3-rustgraph -> $backup_dir/t3-rustgraph"

    cp "$src_local/Cargo.toml" "$dst_hub/Cargo.toml"
    rm -rf "$dst_hub/src"
    cp -R "$src_local/src" "$dst_hub/src"

    echo "[wire] sha256 compare (local vs synced hub):"
    local mismatch=0
    while IFS= read -r rel; do
        [ -n "$rel" ] || continue
        local a b
        a="$(shasum -a 256 "$src_local/src/$rel" | awk '{print $1}')"
        b="$(shasum -a 256 "$dst_hub/src/$rel" | awk '{print $1}')"
        if [ "$a" = "$b" ]; then
            echo "  OK   src/$rel $a"
        else
            echo "  MISMATCH src/$rel local=$a hub=$b" >&2
            mismatch=1
        fi
    done < <(cd "$src_local/src" && find . -type f | sed 's|^\./||' | sort)
    a="$(shasum -a 256 "$src_local/Cargo.toml" | awk '{print $1}')"
    b="$(shasum -a 256 "$dst_hub/Cargo.toml" | awk '{print $1}')"
    if [ "$a" = "$b" ]; then echo "  OK   Cargo.toml $a"; else echo "  MISMATCH Cargo.toml" >&2; mismatch=1; fi
    [ "$mismatch" -eq 0 ] || fail "sha256 mismatch after sync (backup at $backup_dir)"

    cat <<EOF
[wire] sync complete. Native verification (do NOT restart T3 Code; rebuild + hot-reload per t3-hub runbook):
    cargo test --manifest-path $hub_path/rust/Cargo.toml -p t3-rustgraph
    cargo check --manifest-path $hub_path/rust/Cargo.toml -p t3-cli -p t3-daemon -p t3-companion
    node --test $hub_path/tests/hub-companion-contract.test.cjs
Backup: $backup_dir/t3-rustgraph
EOF
}

case "$mode" in
    check) do_check ;;
    link) do_link_snippet ;;
    sync) do_sync ;;
    *) echo "[wire] unknown mode: $mode" >&2; exit 2 ;;
esac
