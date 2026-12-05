#!/usr/bin/env bash
# Build the terra plugin into ../plugins/terra/terra.wasm (needs the
# wasm32-unknown-unknown target: rustup target add wasm32-unknown-unknown).
set -euo pipefail
cd "$(dirname "$0")"
cargo build --release --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/terra.wasm ../plugins/terra/terra.wasm
ls -l ../plugins/terra/terra.wasm
