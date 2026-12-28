#!/usr/bin/env bash
# Test the conflict plugin against git, and build it into
# ../plugins/conflict/conflict.wasm (needs the wasm32-unknown-unknown target:
# rustup target add wasm32-unknown-unknown). The one there is Rust 1.100.1's, which
# gives the same bytes again; another version gives others.
set -euo pipefail
cd "$(dirname "$0")"
cargo test --release
cargo build --release --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/conflict.wasm ../plugins/conflict/conflict.wasm
ls -l ../plugins/conflict/conflict.wasm
