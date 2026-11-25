#!/usr/bin/env bash
# Play the physics games online in every peer combination and check that the
# machines stay in sync (web/net-physics.e2e.mjs: the engine's desync check,
# random clicks and keys on every peer). Two to twelve minutes per match (tumble with a
# browser is the slow one, as the crates pile up).
#
#   scripts/net-physics.sh                 # tumble and dominoes: dd, bb, db; 5000 ticks
#   scripts/net-physics.sh --ticks 600     # quicker
#   GAMES="tumble" PEERS="db" scripts/net-physics.sh --seed 7
#   scripts/net-physics.sh --netcode rollback --lag 80 --jitter 30   # rollback on a slow network
#
# tumble plays by rollback (its config says `netcode: rollback`) and dominoes
# by lockstep; --netcode rollback|lockstep plays both one way. With --lag a
# rollback match also fails unless some machine rolled back.
#
# Needs a release build, web/engine/pkg and web/physics/pkg
# (scripts/build-web.sh), Playwright with Chromium, Xvfb and xdotool, and
# web/ys.wasm.gz with --runtime libys. Extra arguments go to every match.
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
