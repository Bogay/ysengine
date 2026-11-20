#!/usr/bin/env bash
# Build ysc for the browser into crates/ysc/web/pkg (wasm-bindgen's --target
# web output). Needs the wasm32-unknown-unknown target and wasm-bindgen-cli
# 0.2.130 (scripts/build-web.sh installs both).
set -euo pipefail
cd "$(dirname "$0")/.."
# A 16 MB shadow stack (Rust's default is 1 MB): a call nesting as deep as
# eval::STACK_BUDGET allows needs a few MB of it. Without it, deep recursion
# overflows into memory below the stack and crashes the tab.
export RUSTFLAGS="${RUSTFLAGS:-} -C link-arg=-zstack-size=16777216"
cargo build --release --quiet -p ysc --lib --target wasm32-unknown-unknown --features web
# ysc is in the root workspace, so it builds into the root's target/.
wasm-bindgen --target web --out-dir web/pkg ../../target/wasm32-unknown-unknown/release/ysc.wasm
