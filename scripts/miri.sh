#!/usr/bin/env bash
# Miri: runs tests in an interpreter that catches undefined behaviour (a bad
# pointer, a use after free, a misaligned or uninitialized read) that a
# normal run lets pass. The only unsafe code we own is ysc's counting
# allocator (crates/ysc/src/mem.rs); crates/ysc/tests/miri.rs runs it and a
# small program on it (about a minute).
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
cargo +nightly miri test -p ysc --test miri
