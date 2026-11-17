#!/usr/bin/env bash
# Build the browser's YS runtime (web/ysc: crates/ys-front + crates/ysc through
# crates/ysc-host, compiled to wasm) into web/ysc/pkg/. Needs the wasm32 target
# and the wasm-bindgen CLI of the version in web/ysc/Cargo.toml (0.2.130, the
# same as web/render and web/physics); scripts/build-web.sh installs both.
set -euo pipefail
cd "$(dirname "$0")/../web/ysc"
# A 16 MB shadow stack (Rust's default is 1 MB): a call nesting as deep as
# ysc's eval::STACK_BUDGET allows needs a few MB of it. Without it, deep
# recursion overflows into memory below the stack and crashes the tab.
export RUSTFLAGS="${RUSTFLAGS:-} -C link-arg=-zstack-size=16777216"
cargo build --release --target wasm32-unknown-unknown
wasm-bindgen --target web --no-typescript --out-dir pkg \
  target/wasm32-unknown-unknown/release/gay_ysc_web.wasm
ls -l pkg
