#!/usr/bin/env bash
# Random programs run by the VM and by Babashka, and their answers compared
# (crates/gay-ys/examples/babashka/README.md): exits 1 when they differ.
#
#   scripts/babashka-compare.sh [--seconds 60] [--seed 1]
#   scripts/babashka-compare.sh --program '(defn f [a] (inc a)) || (f 1)'
#
# BB=/path/to/bb uses that Babashka. Without it, the version below is fetched
# from its GitHub release into out/babashka (25 MB, Linux on x86-64 only).
set -euo pipefail
cd "$(dirname "$0")/.."
version=1.12.207
sha256=78bd6f9ba967afd4cfc6eb34fca0d9d6fc521c5b5243f4b1ed13ae2e45e6fe4d
if [ -z "${BB:-}" ]; then
  BB=out/babashka/$version/bb
  if [ ! -x "$BB" ]; then
    [ "$(uname -sm)" = "Linux x86_64" ] || { echo "install Babashka $version and give its path: BB=/path/to/bb" >&2; exit 2; }
    dir=out/babashka/$version
    mkdir -p "$dir"
    curl -fsSL --retry 3 -o "$dir/bb.tar.gz" \
      "https://github.com/babashka/babashka/releases/download/v$version/babashka-$version-linux-amd64-static.tar.gz"
    echo "$sha256  $dir/bb.tar.gz" | sha256sum -c --quiet
    tar xzf "$dir/bb.tar.gz" -C "$dir" bb
    rm "$dir/bb.tar.gz"
  fi
fi
cargo run --quiet --release -p gay-ys --example babashka -- "$BB" "$@"
