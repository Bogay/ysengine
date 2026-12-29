#!/usr/bin/env bash
# scripts/wasm-plugins.sh [--check] [NAME...]: build the repo's WebAssembly plugins written
# in Rust (every */plugin-src/, or those NAMEd, whose modules are kept in git at
# ../plugins/NAME/NAME.wasm), after their own tests. With --check (a step of `cargo xtask
# check`) it writes nothing and fails when a kept module isn't what its source builds.
#
# The same source gives the same bytes only with the same Rust, so that is fixed here:
# raise RUST, run this and commit the modules. Where the checkout and cargo's folder are, and the
# engine's version, would change the bytes too: the paths are replaced, and
# scripts/wasm-plugins-rustc.sh does the rest.
set -euo pipefail
cd "$(dirname "$0")/.."

RUST=1.100.1
WASM=wasm32-unknown-unknown

check=0
if [ "${1:-}" = --check ]; then check=1; shift; fi

if ! cargo "+$RUST" --version >/dev/null 2>&1 || ! rustup target list --installed --toolchain "$RUST" | grep -qx "$WASM"; then
  rustup toolchain install "$RUST" --profile minimal --target "$WASM" --no-self-update
fi
export CARGO_TARGET_DIR="$PWD/target/wasm-plugins"
# The last match wins, so cargo's folder comes second: it may be inside the checkout.
paths="--remap-path-prefix=$PWD=/engine --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}/registry/src=/registry"
# With the rust-src component installed, rustc names the standard library's files by where they
# are here, and without it as /rustc/COMMIT.
std=$(rustc "+$RUST" --print sysroot)/lib/rustlib/src/rust
paths+=" --remap-path-prefix=$std=/rustc/$(rustc "+$RUST" -vV | sed -n 's/^commit-hash: //p')"

bad=0 found=0
for toml in $(git ls-files '*/plugin-src/Cargo.toml'); do
  src=$(dirname "$toml")
  name=$(sed -n 's/^name = "\(.*\)"/\1/p' "$toml" | head -1)
  if [ $# -gt 0 ] && [[ " $* " != *" $name "* ]]; then continue; fi
  found=$((found + 1))
  kept=$(dirname "$src")/plugins/$name/$name.wasm
  echo "== $name ($src)"
  cargo "+$RUST" test --quiet --locked --release --manifest-path "$toml"
  RUSTC_WRAPPER=$PWD/scripts/wasm-plugins-rustc.sh RUSTFLAGS=$paths cargo "+$RUST" build --quiet --locked --release --target "$WASM" --manifest-path "$toml"
  built=$CARGO_TARGET_DIR/$WASM/release/$name.wasm
  if cmp -s "$built" "$kept"; then
    echo "$kept is what its source builds"
  elif [ $check = 1 ]; then
    echo "$kept is not what $src builds with Rust $RUST: run scripts/wasm-plugins.sh $name and commit it" >&2
    bad=1
  else
    cp "$built" "$kept"
    echo "$kept written ($(wc -c <"$kept") bytes)"
  fi
done
if [ $found = 0 ]; then
  echo "no such plugin: $*" >&2
  exit 2
fi
exit $bad
