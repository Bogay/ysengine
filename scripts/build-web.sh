#!/usr/bin/env bash
# Build everything the browser needs, in one go:
#   web/ys.wasm.gz     the YAMLScript runtime        (scripts/get-ys-wasm.sh)
#   web/render/pkg/    the wgpu renderer, shaders    (scripts/build-web-render.sh)
#   web/physics/pkg/   the Rapier physics            (scripts/build-web-physics.sh)
#   web/ysc/pkg/       the engine's own YS runtime   (scripts/build-web-ysc.sh)
# After it, `gay-engine bundle <game> --web`, web/build-artifact.sh and
# `python3 web/serve.py` have all of it.
#
#   scripts/build-web.sh               # fetch ys.wasm if missing, build both, install tools if needed
#   scripts/build-web.sh --no-install  # don't install the wasm32 target or wasm-bindgen-cli
#
# The renderer and physics are always built: cargo builds only what changed
# (under a second when nothing did), so the packages never go stale.
# The wasm builds need the wasm32-unknown-unknown target and a wasm-bindgen CLI
# of the version in web/render/Cargo.lock; unless --no-install, they are
# installed with rustup and cargo install when missing.
set -euo pipefail
cd "$(dirname "$0")/.."

install=1
for a in "$@"; do
  case "$a" in
    --no-install) install=0 ;;
    -h|--help) sed -n '2,16p' "$0"; exit 0 ;;
    *) echo "unknown argument: $a" >&2; exit 2 ;;
  esac
done

# --- ys.wasm ----------------------------------------------------------------
if [ -f web/ys.wasm.gz ]; then
  echo "web/ys.wasm.gz: already there"
else
  scripts/get-ys-wasm.sh
fi

# --- tools ------------------------------------------------------------------
want=$(grep -A1 '^name = "wasm-bindgen"$' web/render/Cargo.lock | sed -n 's/^version = "\(.*\)"/\1/p')
want_physics=$(grep -A1 '^name = "wasm-bindgen"$' web/physics/Cargo.lock | sed -n 's/^version = "\(.*\)"/\1/p')
if [ "$want" != "$want_physics" ]; then
  echo "web/render uses wasm-bindgen $want but web/physics uses $want_physics; they need the same CLI" >&2
  exit 1
fi
if ! rustup target list --installed 2>/dev/null | grep -qx wasm32-unknown-unknown; then
  if [ $install = 1 ]; then
    rustup target add wasm32-unknown-unknown
  else
    echo "missing the wasm32 target: rustup target add wasm32-unknown-unknown" >&2
    exit 1
  fi
fi
have=$(wasm-bindgen --version 2>/dev/null | awk '{print $2}' || true)
if [ "$have" != "$want" ]; then
  if [ $install = 1 ]; then
    echo "installing wasm-bindgen-cli $want (have: ${have:-none})"
    cargo install wasm-bindgen-cli --version "$want" --locked
  else
    echo "need wasm-bindgen CLI $want (have: ${have:-none}): cargo install wasm-bindgen-cli --version $want --locked" >&2
    exit 1
  fi
fi

# --- renderer and physics ---------------------------------------------------
scripts/build-web-render.sh
scripts/build-web-physics.sh
scripts/build-web-ysc.sh

echo "web build ready: web/ys.wasm.gz, web/render/pkg, web/physics/pkg, web/ysc/pkg"
