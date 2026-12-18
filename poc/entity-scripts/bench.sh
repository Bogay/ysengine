#!/usr/bin/env bash
# Times 1000 moving entities per tick, four ways. Run from the repo root
# after `cargo build --release`:  poc/entity-scripts/bench.sh
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
gay="${GAY:-target/release/gay}"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
for v in plain scripts pipeline tree; do
  mkdir -p "$tmp/$v/src"
  cp "$here/bench/$v/main.ys" "$tmp/$v/"
  cp "$here"/game/src/*.ys "$tmp/$v/src/"
  printf '%-9s' "$v"
  "$gay" shot "$tmp/$v" --out "$tmp/$v.png" --ticks 300 2>&1 | grep 'ms/update'
done
