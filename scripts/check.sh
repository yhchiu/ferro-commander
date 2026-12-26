#!/bin/sh
# Everything that must pass before a commit. Prints only what matters.
set -eu
cd "$(dirname "$0")/.."

cargo fmt --all --check
cargo clippy --quiet --workspace --all-targets -- -D warnings
cargo test --quiet --workspace --no-fail-fast
scripts/test-release-notes.sh
