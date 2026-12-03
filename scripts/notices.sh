#!/usr/bin/env bash
# Regenerate notices.yaml (the third-party notices every build and bundle ships, see
# build/notices.rs) from cargo metadata. Run it where every crate is downloaded: a checkout
# that has built the engine and the wasm packages (scripts/build-web.sh).
#   scripts/notices.sh           rewrite notices.yaml
#   scripts/notices.sh --check   also fail when that changed it (it was stale)
set -euo pipefail
cd "$(dirname "$0")/.."
before=$(cat notices.yaml 2>/dev/null || true)
# A new value each time: cargo reruns the build script only when the variable changed, and it
# would not notice a Cargo.lock change between two regenerations.
GAY_NOTICES_REGEN="$(date +%s%N)" cargo check --quiet --locked
if [ "${1:-}" = "--check" ] && [ "$before" != "$(cat notices.yaml)" ]; then
  echo "notices.yaml was stale: scripts/notices.sh rewrote it; commit that" >&2
  exit 1
fi
