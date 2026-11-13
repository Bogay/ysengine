#!/usr/bin/env bash
# Build the browser renderer (web/render: src/gpu.rs + src/draw.rs compiled to
# wasm) into web/render/pkg/. Needs the wasm32 target and a wasm-bindgen CLI
# that matches the wasm-bindgen version in web/render/Cargo.lock:
#   rustup target add wasm32-unknown-unknown
#   cargo install wasm-bindgen-cli --version <that version> --locked
# Without the build the page falls back to Canvas 2D (no shaders).
set -euo pipefail
cd "$(dirname "$0")/../web/render"
cargo build --release --target wasm32-unknown-unknown
want=$(grep -A1 '^name = "wasm-bindgen"$' Cargo.lock | sed -n 's/^version = "\(.*\)"/\1/p')
have=$(wasm-bindgen --version | awk '{print $2}')
if [ "$want" != "$have" ]; then
  echo "wasm-bindgen CLI is $have, the crate uses $want: cargo install wasm-bindgen-cli --version $want --locked" >&2
  exit 1
fi
wasm-bindgen --target web --no-typescript --out-dir pkg \
  target/wasm32-unknown-unknown/release/gay_render_web.wasm
ls -l pkg
