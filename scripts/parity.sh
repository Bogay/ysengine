#!/usr/bin/env bash
# Run every game, the editor and every test file on libys (upstream YS, the
# reference) and on ysc (crates/ysc, our runtime), and compare them tick by
# tick. Exits 1 if any differ. An optional dev tool: the engine itself runs
# only ysc (0.3.0 removed libys); run it when porting a new YS release.
#
#   scripts/parity.sh                      # all games (300 ticks) and all tests
#   scripts/parity.sh --games pong,maze    # some games (and their tests)
#   scripts/parity.sh --ticks 1000 --no-tests
#   scripts/parity.sh --browser            # also: ysc built as wasm in headless
#                                          # Chromium must match desktop ysc
#
# Each game gets the env the engine would give it (`gay-engine dump`) and a
# scripted input (keys, mouse moves, clicks, drags, wheel, typing). Both
# runtimes hash the canonical state and the tick's {fx view} every tick.
# The state must match on every tick; the view may differ only in the last
# bits of floats from sin/cos/exp (Go's math vs Rust's libm; games keep
# those out of the state). Test files must give the same check(...) result,
# and pass on ysc. Files go to out/parity/. Needs ./lib/libys
# (scripts/get-libys.sh); --browser needs the wasm32 target, wasm-bindgen-cli
# 0.2.130 and Playwright (scripts/build-web.sh installs the first two).
set -euo pipefail
cd "$(dirname "$0")/.."

browser=0
args=()
for a in "$@"; do
  case "$a" in
    --browser) browser=1 ;;
    -h|--help) sed -n '2,22p' "$0"; exit 0 ;;
    *) args+=("$a") ;;
  esac
done

if ! ls lib/libys.* >/dev/null 2>&1 && [ -z "${YS_LIBYS:-}" ]; then
  echo "no libys in ./lib: run scripts/get-libys.sh" >&2
  exit 2
fi

cargo build --release --quiet
cargo build --release --quiet -p ysc --features cli
python3 crates/ysc/parity/parity.py "${args[@]}"

if [ $browser = 1 ]; then
  crates/ysc/web/build.sh
  NODE_PATH="${NODE_PATH:-$(npm root -g)}" node crates/ysc/web/run.mjs "${args[@]}"
fi
