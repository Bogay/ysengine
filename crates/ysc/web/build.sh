#!/usr/bin/env bash
# Build ysc for the browser into crates/ysc/web/pkg (wasm-bindgen's --target
# web output). Needs the wasm32-unknown-unknown target and wasm-bindgen-cli
# 0.2.130 (scripts/build-web.sh installs both).
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --release --quiet --lib --target wasm32-unknown-unknown --no-default-features --features web
wasm-bindgen --target web --out-dir web/pkg target/wasm32-unknown-unknown/release/ysc.wasm
