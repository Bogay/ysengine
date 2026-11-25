#!/usr/bin/env bash
# Build what the browser needs (`just web`):
#   web/render/pkg/    render:  the wgpu renderer (src/gpu.rs + src/draw.rs); without it
#                               the page falls back to Canvas 2D, no shaders
#   web/physics/pkg/   physics: Rapier (src/physics); without it physics games stop
#   web/particles/pkg/ particles: the particle evaluator (crates/gay-particles) for
#                               Canvas 2D; without it Canvas 2D skips particle files
#   web/ysc/pkg/       ysc:     the engine's own YS runtime (crates/ys-front + crates/ysc)
#   web/ys.wasm.gz     libys's YAMLScript runtime, only with --libys (scripts/get-libys.sh --wasm)
# After it, `gay-engine bundle <game> --web`, web/build-artifact.sh and
# `python3 web/serve.py` have all of it.
#
#   scripts/build-web.sh               # build all four, install tools if needed
#   scripts/build-web.sh render ysc    # build only these packages
#   scripts/build-web.sh --no-install  # don't install the wasm32 target or wasm-bindgen-cli
#   scripts/build-web.sh --libys       # also fetch ys.wasm, for ?runtime=libys
#
# cargo builds only what changed (under a second when nothing did), so the
# packages never go stale. The builds need the wasm32-unknown-unknown target
# and a wasm-bindgen CLI of the version in the packages' Cargo.lock files;
# unless --no-install, they are installed with rustup and cargo install.
set -euo pipefail
cd "$(dirname "$0")/.."

install=1
libys=0
pkgs=()
for a in "$@"; do
  case "$a" in
    --no-install) install=0 ;;
    --libys) libys=1 ;;
    render|physics|particles|ysc) pkgs+=("$a") ;;
    -h|--help) sed -n '2,21p' "$0"; exit 0 ;;
    *) echo "unknown argument: $a (packages: render physics particles ysc)" >&2; exit 2 ;;
  esac
done
[ ${#pkgs[@]} -gt 0 ] || pkgs=(render physics particles ysc)

# --- ys.wasm (libys in the browser, only with --libys) ----------------------
if [ $libys = 1 ]; then
  if [ -f web/ys.wasm.gz ]; then
    echo "web/ys.wasm.gz: already there"
  else
    scripts/get-libys.sh --wasm
  fi
fi

# --- tools ------------------------------------------------------------------
bindgen_version() { grep -A1 '^name = "wasm-bindgen"$' "web/$1/Cargo.lock" | sed -n 's/^version = "\(.*\)"/\1/p'; }
want=$(bindgen_version render)
for p in physics particles ysc; do
  if [ "$(bindgen_version $p)" != "$want" ]; then
    echo "web/render uses wasm-bindgen $want but web/$p uses $(bindgen_version $p); they need the same CLI" >&2
    exit 1
  fi
done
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

# --- the packages -------------------------------------------------------------
# build DIR CRATE: build web/DIR to wasm and bind it into web/DIR/pkg.
build() {
  echo "== web/$1/pkg"
  (cd "web/$1" &&
    cargo build --release --target wasm32-unknown-unknown &&
    wasm-bindgen --target web --no-typescript --out-dir pkg "target/wasm32-unknown-unknown/release/$2.wasm" &&
    ls -l pkg)
}
for p in "${pkgs[@]}"; do
  case "$p" in
    render) build render gay_render_web ;;
    physics) build physics gay_physics_web ;;
    particles) build particles gay_particles_web ;;
    # A 16 MB shadow stack (Rust's default is 1 MB): a call nesting as deep as
    # ysc's eval::STACK_BUDGET allows needs a few MB of it. Without it, deep
    # recursion overflows into memory below the stack and crashes the tab.
    ysc) RUSTFLAGS="${RUSTFLAGS:-} -C link-arg=-zstack-size=16777216" build ysc gay_ysc_web ;;
  esac
done

echo "web build ready: ${pkgs[*]/#/web/}$([ $libys = 1 ] && echo ', web/ys.wasm.gz')"
