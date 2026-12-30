# RustGraph task entry. Run `just` to list recipes.
default:
    @just --list

# Full zero-trust gate (fmt + clippy + nextest>0 + doc tests + cargo deny).
check:
    ./scripts/rust-gate.sh

fmt:
    cargo fmt --all

[private]
fmt-check:
    cargo fmt --all -- --check

lint:
    cargo clippy --all-targets -- -D warnings

test:
    cargo nextest run --no-tests=fail

doc-test:
    cargo test --doc

# Native T3 Hub ABI contract (signatures + camelCase JSON + zero-write RO).
contract:
    cargo nextest run --test t3_hub_native_contract --no-tests=fail

# Read-only zero-drift check against ../t3-hub.
hub-check:
    ./scripts/wire-t3-hub.sh --check

audit:
    cargo deny check
