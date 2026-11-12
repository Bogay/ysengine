#!/usr/bin/env bash
# Download the stock libys shared library into ./lib.
# It is taken from the official `yamlscript` Python wheel on PyPI, which
# bundles libys for Linux x86_64, macOS arm64 and Windows x64.
set -euo pipefail
VERSION="${1:-0.3.7}"
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64)  tag=manylinux ;;
  Darwin-arm64)  tag=macosx ;;
  *) echo "no prebuilt libys wheel for $(uname -s)-$(uname -m)"; exit 1 ;;
esac
url=$(curl -fsSL "https://pypi.org/pypi/yamlscript/$VERSION/json" |
  python3 -c "import json,sys; print([u['url'] for u in json.load(sys.stdin)['urls'] if '$tag' in u['filename']][0])")
tmp=$(mktemp -d)
curl -fsSL "$url" -o "$tmp/ys.whl"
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
rm -rf "$tmp"
