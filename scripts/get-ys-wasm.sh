#!/usr/bin/env bash
# Download the YAMLScript WASI build (ys.wasm, 51 MB; 9 MB gzipped) into web/ys.wasm.gz for the
# browser REPL. It is the official `ys` CLI release asset, not libys.
#
# The release archive's SHA-256 is pinned below and the download is refused
# when it does not match. For another version: YS_WASM_SHA256=<hex> scripts/get-ys-wasm.sh 0.3.8
set -euo pipefail
VERSION="${1:-0.3.7}"
cd "$(dirname "$0")/.."
case "$VERSION" in
  0.3.7) pinned=b0cfd64e227b544ccabda9c70ad7d71b3a87af5dc4fa3657a8315e0f5d978be0 ;;
  *)     pinned= ;;
esac
want="${YS_WASM_SHA256:-$pinned}"
if [ -z "$want" ]; then
  echo "no pinned checksum for ys.wasm $VERSION; set YS_WASM_SHA256 to the archive's SHA-256" >&2
  exit 1
fi
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
url="https://github.com/yaml/yamlscript/releases/download/$VERSION/ys-$VERSION-wasm-p1.tar.xz"
curl -fsSL "$url" -o "$tmp/ys.tar.xz"
if command -v sha256sum >/dev/null; then
  have=$(sha256sum "$tmp/ys.tar.xz" | awk '{print $1}')
else
  have=$(shasum -a 256 "$tmp/ys.tar.xz" | awk '{print $1}')
fi
if [ "$have" != "$want" ]; then
  echo "checksum mismatch for $url" >&2
  echo "  expected $want" >&2
  echo "  got      $have" >&2
  exit 1
fi
tar -xf "$tmp/ys.tar.xz" -C "$tmp"
gzip -9 -c "$tmp/ys-$VERSION-wasm-p1/ys.wasm" > web/ys.wasm.gz
echo "web/ys.wasm.gz ($VERSION)"
