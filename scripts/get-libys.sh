#!/usr/bin/env bash
# Download the stock libys shared library into ./lib.
# It is taken from the official `yamlscript` Python wheel on PyPI, which
# bundles libys for Linux x86_64, macOS arm64 and Windows x64.
#
# The wheel's SHA-256 is pinned below for each known version and platform, and
# the download is refused when it does not match. For another version, pass
# the wheel's SHA-256 yourself: LIBYS_SHA256=<hex> scripts/get-libys.sh 0.3.8
set -euo pipefail
VERSION="${1:-0.3.7}"
cd "$(dirname "$0")/.."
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
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
curl -fsSL "$url" -o "$tmp/ys.whl"
if command -v sha256sum >/dev/null; then
  have=$(sha256sum "$tmp/ys.whl" | awk '{print $1}')
else
  have=$(shasum -a 256 "$tmp/ys.whl" | awk '{print $1}')
fi
if [ "$have" != "$want" ]; then
  echo "checksum mismatch for $url" >&2
  echo "  expected $want" >&2
  echo "  got      $have" >&2
  exit 1
fi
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
