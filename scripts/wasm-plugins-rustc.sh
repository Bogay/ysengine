#!/usr/bin/env bash
# What scripts/wasm-plugins.sh has cargo run in place of rustc (RUSTC_WRAPPER), as
# `wasm-plugins-rustc.sh rustc ARGS...`. Cargo gives each crate a number (-C metadata) made
# from the folder and the version of the repo's own crates among others, and rustc orders a
# module's functions by it. So the number is the crate's name here, with the version for one
# from crates.io: the module then doesn't change with the checkout's folder or a release.
set -euo pipefail
id=${CARGO_PKG_NAME:-}
case "${CARGO_MANIFEST_DIR:-}" in
  */registry/src/*) id=$id-${CARGO_PKG_VERSION:-} ;;
esac
args=()
for a in "$@"; do
  case "$a" in
    metadata=*) args+=("metadata=$id") ;;
    *) args+=("$a") ;;
  esac
done
exec "${args[@]}"
