# party-player developer commands (M0)
set shell := ["bash", "-euo", "pipefail", "-c"]

default: check

fmt:
    cargo fmt --all

lint:
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets -- -D warnings

test:
    cargo test --workspace

js-test:
    pnpm install --frozen-lockfile=false
    pnpm -r --if-present test

check: lint test js-test
