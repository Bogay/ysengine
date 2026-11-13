#!/usr/bin/env bash
# Download the YAMLScript WASI build (ys.wasm, 51 MB; 9 MB gzipped) into web/ys.wasm.gz for the
# browser REPL. It is the official `ys` CLI release asset, not libys.
set -euo pipefail
VERSION="${1:-0.3.7}"
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
curl -fsSL "https://github.com/yaml/yamlscript/releases/download/$VERSION/ys-$VERSION-wasm-p1.tar.xz" -o "$tmp/ys.tar.xz"
tar -xf "$tmp/ys.tar.xz" -C "$tmp"
gzip -9 -c "$tmp/ys-$VERSION-wasm-p1/ys.wasm" > web/ys.wasm.gz
rm -rf "$tmp"
echo "web/ys.wasm.gz ($VERSION)"
