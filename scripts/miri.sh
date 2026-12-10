#!/usr/bin/env bash
# Miri: runs tests in an interpreter that catches undefined behaviour (a bad
# pointer, a use after free, a misaligned or uninitialized read) that a
# normal run lets pass. The unsafe code we own is ysc's counting allocator
# (crates/gay-ys/src/mem.rs) and the VM's register stack (crates/gay-ys/src/vm.rs);
# crates/gay-ys/tests/miri.rs runs both and a small program (a few minutes).
#
#   scripts/miri.sh   # scripts/check.sh --full
#
# Needs nightly with the miri component (installed when missing).
set -euo pipefail
cd "$(dirname "$0")/.."

if ! rustup run nightly cargo miri --version >/dev/null 2>&1; then
    rustup toolchain install nightly --profile minimal --component miri
    cargo +nightly miri setup
fi
cargo +nightly miri test -p gay-ys --test miri
