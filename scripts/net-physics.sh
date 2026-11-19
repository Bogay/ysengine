#!/usr/bin/env bash
# Play the physics games online in every peer combination and check that the
# machines stay in sync (web/net-physics.e2e.mjs: the engine's desync check,
# random clicks and keys on every peer). Two to twelve minutes per match (tumble with a
# browser is the slow one, as the crates pile up).
#
#   scripts/net-physics.sh                 # tumble and dominoes: dd, bb, db; 5000 ticks
#   scripts/net-physics.sh --ticks 600     # quicker
#   GAMES="tumble" PEERS="db" scripts/net-physics.sh --seed 7
#
# Needs a release build, web/ys.wasm.gz (scripts/get-libys.sh --wasm),
# web/physics/pkg (scripts/build-web.sh physics), Playwright with Chromium,
# Xvfb and xdotool. Extra arguments go to every match.
set -uo pipefail
cd "$(dirname "$0")/.."
GAMES=${GAMES:-"tumble dominoes"}
PEERS=${PEERS:-"dd bb db"}
export NODE_PATH="${NODE_PATH:-$(npm root -g)}"
failed=()
for g in $GAMES; do
  for p in $PEERS; do
    node web/net-physics.e2e.mjs --game "$g" --peers "$p" --ticks 5000 "$@" || failed+=("$g $p")
  done
done
if [ ${#failed[@]} -gt 0 ]; then
  printf 'out of sync or failed: %s\n' "${failed[@]}"
  exit 1
fi
echo "all in sync"
