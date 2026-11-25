#!/usr/bin/env bash
# loom: run the relay's shared state (crates/loom-tests) under every
# interleaving of its threads. Builds in target/loom so the --cfg loom
# flag doesn't rebuild the main target (scripts/check.sh --full runs it).
set -euo pipefail
cd "$(dirname "$0")/.."
RUSTFLAGS="--cfg loom" CARGO_TARGET_DIR=target/loom \
    cargo test --release -p gay-loom-tests "$@"
