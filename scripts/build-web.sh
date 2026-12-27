#!/usr/bin/env bash
# Build what the browser needs (`just web`):
#   web/engine/pkg/    engine:  the engine as one wasm module: its own YS runtime
#                               (crates/gay-ys-front + crates/gay-ys), the wgpu renderer
#                               (crates/gay-render/src/gpu/ + crates/gay-render/src/draw/, with crates/gay-particles),
#                               which every page needs to draw. `ysc`, `render` and `particles`,
#                               the separate modules it replaced, build it too.
#   web/physics/pkg/   physics: Rapier (crates/gay-physics), loaded by games that use it;
#                               without it physics games stop
#   web/search/pkg/    search:  only the YS runtime (crates/gay-ys-host, no plugins), for
#                               the website's docs search (website/public/search.js);
#                               the Website workflow copies it to /search/
# After it, `gay bundle <game> --web`, web/build-artifact.sh and
# `python3 web/serve.py` have all of it.
#
#   scripts/build-web.sh               # build engine and physics, install tools if needed
#   scripts/build-web.sh engine        # build only these packages
#   scripts/build-web.sh --no-install  # don't install the wasm32 target or wasm-bindgen-cli
#
# cargo builds only what changed (under a second when nothing did), so the
# packages never go stale. The builds need the wasm32-unknown-unknown target
# and a wasm-bindgen CLI of the version in the packages' Cargo.lock files;
# unless --no-install, they are installed with rustup and cargo install.
# With GAY_PLUGINS set to an app's gay-extra crate, the engine module has its
# native plugins too (scripts/plugins.sh, docs/plugins.md).
# The modules have no function names (wasm-bindgen --remove-name-section): they
# were 6% of the engine's download, gzipped. GAY_WASM_NAMES=1 keeps them, for
# a browser profile or a crash's stack that names Rust functions.
# cargo xtask wasm-sizes checks the sizes against scripts/wasm-sizes.txt.
set -euo pipefail
cd "$(dirname "$0")/.."

install=1
pkgs=()
for a in "$@"; do
  case "$a" in
    --no-install) install=0 ;;
    --libys) echo "--libys: ys.wasm was removed in gay-engine 0.3.0; pages run on ysc" >&2; exit 2 ;;
    engine|physics|search) pkgs+=("$a") ;;
    ysc|render|particles) pkgs+=(engine) ;;
    -h|--help) sed -n '2,29p' "$0"; exit 0 ;;
    *) echo "unknown argument: $a (packages: engine physics search)" >&2; exit 2 ;;
  esac
done
[ ${#pkgs[@]} -gt 0 ] || pkgs=(engine physics)
# One build each, in the order given.
read -r -a pkgs <<< "$(printf '%s\n' "${pkgs[@]}" | awk '!seen[$0]++' | tr '\n' ' ')"

# --- tools ------------------------------------------------------------------
bindgen_version() { grep -A1 '^name = "wasm-bindgen"$' "web/$1/Cargo.lock" | sed -n 's/^version = "\(.*\)"/\1/p'; }
want=$(bindgen_version engine)
for other in physics search; do
  if [ "$(bindgen_version $other)" != "$want" ]; then
    echo "web/engine uses wasm-bindgen $want but web/$other uses $(bindgen_version $other); they need the same CLI" >&2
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
flags=$(scripts/plugins.sh)
plugins=()
[ -z "$flags" ] || mapfile -t plugins <<< "$flags"
names=(--remove-name-section)
[ "${GAY_WASM_NAMES:-}" != 1 ] || names=()
# build DIR CRATE: build web/DIR to wasm and bind it into web/DIR/pkg.
build() {
  echo "== web/$1/pkg"
  (cd "web/$1" &&
    cargo build --release --target wasm32-unknown-unknown "${@:3}" &&
    wasm-bindgen --target web --no-typescript "${names[@]}" --out-dir pkg "target/wasm32-unknown-unknown/release/$2.wasm" &&
    ls -l pkg)
}
for p in "${pkgs[@]}"; do
  case "$p" in
    # WebAssembly SIMD makes heavy physics 16 to 19% faster and the file a little smaller; a
    # browser without it (before 2023 on iOS) gets a message instead (web/wasm.js).
    # A 16 MB shadow stack (Rust's default is 1 MB): a call nesting as deep as
    # ysc's eval::STACK_BUDGET allows needs a few MB of it. Without it, deep
    # recursion overflows into memory below the stack and crashes the tab.
    engine) RUSTFLAGS="${RUSTFLAGS:-} -C target-feature=+simd128 -C link-arg=-zstack-size=16777216" build engine gay_engine_web "${plugins[@]}" ;;
    physics) build physics gay_physics_web ;;
    search) build search gay_search_web ;;
  esac
done

echo "web build ready: ${pkgs[*]/#/web/}"
