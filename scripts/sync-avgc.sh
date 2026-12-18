#!/usr/bin/env bash
# Bring avgc's runtime and test stories into this repo (`just sync-avgc`).
#
#   scripts/sync-avgc.sh REV [AVGC_DIR]
#
# avgc (github.com/Bogay/avgc, MIT) is the outside tool that builds and
# verifies AVG stories; the `avg` native plugin (crates/gay-avg) runs them
# with avgc's own VM, crate `avg-vm`. Its source is kept here as a copy
# (crates/avg-vm, the commit in crates/avg-vm/UPSTREAM), so building the
# engine needs no access to the avgc repository.
#
# This script copies, from avgc at REV:
#   - crates/avg-vm/src and LICENSE into crates/avg-vm (the Cargo.toml here
#     is ours: it leaves out serde_json's preserve_order, which would change
#     the engine's map order everywhere);
#   - the scenarios and the IRs they play into crates/gay-avg/tests/avgc,
#     for the parity test (crates/gay-avg/tests/scenarios.rs);
#   - the tutorial's IR into examples/games/avg-tutorial/story.
#
# Building the IRs needs Typst 0.15 (cargo install --locked typst-cli
# --version 0.15.0) and runs avgc's own `make` targets, which also play every
# scenario in avgc's VMs (node for the JS one). AVGC_DIR is a checkout to use
# (it is checked out at REV); without it the script clones into a temp dir.
set -euo pipefail
REV="${1:?usage: scripts/sync-avgc.sh REV [AVGC_DIR]}"
cd "$(dirname "$0")/.."
ROOT=$PWD

if [ -n "${2:-}" ]; then
  SRC=$(cd "$2" && pwd)
else
  SRC=$(mktemp -d)
  trap 'rm -rf "$SRC"' EXIT
  git clone --quiet https://github.com/Bogay/avgc "$SRC"
fi
git -C "$SRC" checkout --quiet "$REV"
FULL=$(git -C "$SRC" rev-parse HEAD)

# The VM.
rm -rf crates/avg-vm/src
cp -r "$SRC/crates/avg-vm/src" crates/avg-vm/src
cp "$SRC/LICENSE" crates/avg-vm/LICENSE
echo "$FULL" > crates/avg-vm/UPSTREAM

# The stories: avgc's make targets build each IR and play its scenarios.
(cd "$SRC" && make --quiet tutorial wuxia gullhaven battle-demo zh-sample test-scenarios >/dev/null)
T=crates/gay-avg/tests/avgc
rm -rf "$T"
mkdir -p "$T/scenarios"
# IR: the story each scenario folder plays (the top-level ones play the heist demo).
for s in tutorial wuxia gullhaven battle zh; do
  cp "$SRC/build/$s.ir.json" "$T/$s.ir.json"
  cp -r "$SRC/scenarios/$s" "$T/scenarios/$s"
done
cp "$SRC/build/story.fixed.ir.json" "$T/heist.ir.json"
mkdir -p "$T/scenarios/heist"
cp "$SRC"/scenarios/*.json "$T/scenarios/heist/"
cp "$SRC/LICENSE" "$T/LICENSE"
echo "$FULL" > "$T/UPSTREAM"

mkdir -p examples/games/avg-tutorial/story
cp "$SRC/build/tutorial.ir.json" examples/games/avg-tutorial/story/tutorial.ir.json

echo "synced avgc $FULL"
echo "now: cargo test -p gay-avg"
