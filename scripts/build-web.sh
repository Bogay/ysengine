#!/usr/bin/env bash
# Build what the browser needs (`just web`):
#   web/engine/pkg/    engine:  the engine as one wasm module: its own YS runtime
#                               (crates/ys-front + crates/ysc), the wgpu renderer
#                               (src/gpu.rs + src/draw.rs, with crates/gay-particles),
#                               which every page needs to draw. `ysc`, `render` and `particles`,
#                               the separate modules it replaced, build it too.
#   web/physics/pkg/   physics: Rapier (src/physics), loaded by games that use it;
#                               without it physics games stop
#   web/ys.wasm.gz     libys's YAMLScript runtime, only with --libys (scripts/get-libys.sh --wasm)
# After it, `gay-engine bundle <game> --web`, web/build-artifact.sh and
# `python3 web/serve.py` have all of it.
#
#   scripts/build-web.sh               # build both, install tools if needed
#   scripts/build-web.sh engine        # build only these packages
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
    engine|physics) pkgs+=("$a") ;;
    ysc|render|particles) pkgs+=(engine) ;;
    -h|--help) sed -n '2,22p' "$0"; exit 0 ;;
    *) echo "unknown argument: $a (packages: engine physics)" >&2; exit 2 ;;
  esac
done
[ ${#pkgs[@]} -gt 0 ] || pkgs=(engine physics)
# One build each, in the order given.
read -r -a pkgs <<< "$(printf '%s\n' "${pkgs[@]}" | awk '!seen[$0]++' | tr '\n' ' ')"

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
want=$(bindgen_version engine)
if [ "$(bindgen_version physics)" != "$want" ]; then
  echo "web/engine uses wasm-bindgen $want but web/physics uses $(bindgen_version physics); they need the same CLI" >&2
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
    # A 16 MB shadow stack (Rust's default is 1 MB): a call nesting as deep as
    # ysc's eval::STACK_BUDGET allows needs a few MB of it. Without it, deep
    # recursion overflows into memory below the stack and crashes the tab.
    engine) RUSTFLAGS="${RUSTFLAGS:-} -C link-arg=-zstack-size=16777216" build engine gay_engine_web ;;
    physics) build physics gay_physics_web ;;
  esac
done

echo "web build ready: ${pkgs[*]/#/web/}$([ $libys = 1 ] && echo ', web/ys.wasm.gz')"
