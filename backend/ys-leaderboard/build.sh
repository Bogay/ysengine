#!/bin/sh
# Build ysc (and the YS front end) for the Worker: wasm/ -> ys.wasm.
# YS_PRECOMPILED=1 builds the module without the front end (smaller; the
# Worker then needs main.ys compiled to Clojure first, which this spike
# measures but doesn't wire up).
set -e
cd "$(dirname "$0")"
rustup target list --installed 2>/dev/null | grep -q wasm32-unknown-unknown || rustup target add wasm32-unknown-unknown
features=""
[ -n "$YS_PRECOMPILED" ] && features="--no-default-features"
cargo build --quiet --release --target wasm32-unknown-unknown --manifest-path wasm/Cargo.toml $features
cp wasm/target/wasm32-unknown-unknown/release/ys_worker.wasm ys.wasm
