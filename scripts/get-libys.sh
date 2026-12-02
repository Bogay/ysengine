#!/usr/bin/env bash
# Download libys, the stock YAMLScript runtime that `--runtime libys` and the
# parity checks use (`just libys`). `--runtime libys` is deprecated and leaves
# the engine in 0.3.0; the parity tools keep using libys as a reference:
#
#   scripts/get-libys.sh [VERSION]          # the shared library into ./lib
#   scripts/get-libys.sh --wasm [VERSION]   # the WASI build into web/ys.wasm.gz, for ?runtime=libys
#
# The library comes from the official `yamlscript` Python wheel on PyPI, which
# bundles libys for Linux x86_64, macOS arm64 and Windows x64. ys.wasm (51 MB;
# 9 MB gzipped) is the official `ys` CLI release asset on GitHub.
#
# The SHA-256 of each download is pinned below for each known version and
# platform, and a download that does not match is refused. For another
# version, pass the checksum yourself:
#   LIBYS_SHA256=<wheel hex> scripts/get-libys.sh 0.3.8
#   YS_WASM_SHA256=<archive hex> scripts/get-libys.sh --wasm 0.3.8
set -euo pipefail
wasm=0
if [ "${1:-}" = --wasm ]; then wasm=1; shift; fi
VERSION="${1:-0.3.7}"
cd "$(dirname "$0")/.."

# sha256 FILE: print FILE's SHA-256.
sha256() {
  if command -v sha256sum >/dev/null; then sha256sum "$1" | awk '{print $1}'; else shasum -a 256 "$1" | awk '{print $1}'; fi
}
# verify FILE WANT URL: refuse FILE unless its SHA-256 is WANT.
verify() {
  local have; have=$(sha256 "$1")
  if [ "$have" != "$2" ]; then
    echo "checksum mismatch for $3" >&2
    echo "  expected $2" >&2
    echo "  got      $have" >&2
    exit 1
  fi
}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

if [ $wasm = 1 ]; then
  # Pinned release archive checksums.
  case "$VERSION" in
    0.3.7) pinned=b0cfd64e227b544ccabda9c70ad7d71b3a87af5dc4fa3657a8315e0f5d978be0 ;;
    *)     pinned= ;;
  esac
  want="${YS_WASM_SHA256:-$pinned}"
  if [ -z "$want" ]; then
    echo "no pinned checksum for ys.wasm $VERSION; set YS_WASM_SHA256 to the archive's SHA-256" >&2
    exit 1
  fi
  url="https://github.com/yaml/yamlscript/releases/download/$VERSION/ys-$VERSION-wasm-p1.tar.xz"
  curl -fsSL "$url" -o "$tmp/ys.tar.xz"
  verify "$tmp/ys.tar.xz" "$want" "$url"
  tar -xf "$tmp/ys.tar.xz" -C "$tmp"
  gzip -9 -c "$tmp/ys-$VERSION-wasm-p1/ys.wasm" > web/ys.wasm.gz
  echo "web/ys.wasm.gz ($VERSION)"
  exit 0
fi

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64)  tag=manylinux ;;
  Darwin-arm64)  tag=macosx ;;
  *) echo "no prebuilt libys wheel for $(uname -s)-$(uname -m)" >&2; exit 1 ;;
esac
# Pinned wheel checksums (from https://pypi.org/pypi/yamlscript/<version>/json).
case "$VERSION-$tag" in
  0.3.7-manylinux) pinned=dd1b0599ee1714140fc96c97ca1214d75f338bb5e61c4f5b6fbb98bd74f2eda2 ;;
  0.3.7-macosx)    pinned=f8baacd1264da823b60abe322a2b70ec2c3e2553568dd7a062089de7a33ee741 ;;
  *)               pinned= ;;
esac
want="${LIBYS_SHA256:-$pinned}"
if [ -z "$want" ]; then
  echo "no pinned checksum for libys $VERSION ($tag); set LIBYS_SHA256 to the wheel's SHA-256" >&2
  exit 1
fi
url=$(curl -fsSL "https://pypi.org/pypi/yamlscript/$VERSION/json" |
  python3 -c "import json,sys; print([u['url'] for u in json.load(sys.stdin)['urls'] if '$tag' in u['filename']][0])")
curl -fsSL "$url" -o "$tmp/ys.whl"
verify "$tmp/ys.whl" "$want" "$url"
mkdir -p lib
python3 - "$tmp/ys.whl" <<'PY'
import sys, zipfile, os
z = zipfile.ZipFile(sys.argv[1])
for n in z.namelist():
    base = os.path.basename(n)
    if base.startswith('libys'):
        open(os.path.join('lib', base), 'wb').write(z.read(n))
        print('lib/' + base)
PY
