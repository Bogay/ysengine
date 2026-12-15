#!/usr/bin/env bash
# Check the repo before a push or a merge: build, run the tests, and print one
# summary line per step. Exits 1 if any step failed.
#
#   scripts/check.sh            # build, Rust tests, web unit tests, and the
#                               # game tests of what changed since origin/main
#   scripts/check.sh --full     # the same, with every game's and the editor's
#                               # tests, Rust tests with debug assertions
#                               # on, clippy, the parse guard, 30 s of
#                               # fuzzing per input kind, the browser e2e
#                               # test and a short desktop + browser
#                               # physics match
#   scripts/check.sh --base REF # compare with REF instead of origin/main
#
# Steps that need something missing (node, Playwright) are reported as
# "skip", not as a failure. The full run takes about 12 minutes in
# a cloud container, most of it `cargo test`. Logs go to out/check/.
set -uo pipefail
cd "$(dirname "$0")/.."

full=0
base=origin/main
while [ $# -gt 0 ]; do
  case "$1" in
    --full) full=1 ;;
    --base) base="$2"; shift ;;
    -h|--help) sed -n '2,15p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
  shift
done

logs=out/check
rm -rf "$logs"
mkdir -p "$logs"
results=()
failed=0

# step NAME COMMAND...: run COMMAND with its output in out/check/NAME.log. Each step's
# result and seconds also go to out/check/timings.tsv (NAME, ok/FAIL/skip, seconds).
step() {
  local name="$1"; shift
  local log="$logs/$name.log" start=$SECONDS
  printf '%-24s ' "$name"
  if "$@" >"$log" 2>&1; then
    printf 'ok    %4ss\n' $((SECONDS - start))
    printf '%s\tok\t%s\n' "$name" $((SECONDS - start)) >>"$logs/timings.tsv"
    results+=("ok    $name")
  else
    printf 'FAIL  %4ss  (see %s)\n' $((SECONDS - start)) "$log"
    printf '%s\tFAIL\t%s\n' "$name" $((SECONDS - start)) >>"$logs/timings.tsv"
    # The checks that failed (a long log's tail may not show them), then the tail.
    # Cargo names a failing test as `test NAME ... FAILED` and says where it panicked.
    grep -m 10 -E '^ *FAIL |^test .* FAILED$|panicked at' "$log" | sed 's/^ */    /' || true
    tail -n 20 "$log" | sed 's/^/    /'
    results+=("FAIL  $name")
    failed=1
  fi
}

skip() {
  printf '%-24s skip  (%s)\n' "$1" "$2"
  printf '%s\tskip\t\n' "$1" >>"$logs/timings.tsv"
  results+=("skip  $1: $2")
}

# --- File sizes ---------------------------------------------------------------
# No code file over 1500 lines, and the older big ones (scripts/file-sizes.txt) don't
# grow. A second, so it runs first.
step file-sizes scripts/file-sizes.sh

# --- Build -------------------------------------------------------------------
step build cargo build --release
if [ ! -x target/release/gay ]; then
  echo "no binary, stopping"; exit 1
fi

# --- Rust tests ----------------------------------------------------------------
# With --full, the tests build in the `checked` profile (Cargo.toml): release
# speed with debug_assert! and overflow checks on, which the plain release
# build leaves out. It is its own build (target/checked/, about 5 minutes the
# first time); the tests take as long as in release.
test_profile=(--release)
[ $full = 1 ] && test_profile=(--profile checked)
# Every package in the workspace (the engine and crates/*) in one cargo call:
# one build with the features of all of them together, so the engine's tests
# also run with gay-server's (json-order, serde_json's preserve_order), which
# the engine's own build doesn't have (#714): tests must not lean on key order.
# ysc runs with its `cli` feature, as its tests always have. --no-fail-fast, so one failing test binary doesn't hide the rest.
step rust-tests cargo test "${test_profile[@]}" --workspace --features gay-ys/cli --no-fail-fast

# With --full, the crates (crates/*) once more, one package per cargo call, so
# no crate's features leak into another's build: a crate that only builds or
# passes with another's features fails here. About 10 minutes of building,
# so only in the full (nightly) run.
# crate_tests PROFILE_FLAG: --release, or --profile checked.
crate_tests() {
  local rc=0
  for m in crates/*/Cargo.toml; do
    local name; name=$(sed -n 's/^name *= *"\(.*\)"/\1/p' "$m" | head -1)
    # Its own workspace, built for wasm32 only (the core-wasm step below).
    [ "$name" = gay-game-core ] && continue
    local feats=(); [ "$name" = gay-ys ] && feats=(--features cli)
    echo "== $name"
    cargo test "$@" -p "$name" "${feats[@]}" || rc=1
  done
  return $rc
}
if [ $full = 1 ] && ls crates/*/Cargo.toml >/dev/null 2>&1; then
  step crate-tests crate_tests "${test_profile[@]}"
fi

# gay-server apps (docs/server.md): each examples/server/*/ and the website with a test/ folder
# (storage and crypto asks for real), the website's export (its links), the leaderboard's 42 HTTP checks on
# examples/server/server-leaderboard, the cloud-saves flows (tests/server/cloud-saves.e2e.mjs),
# channels over real streams (tests/server/live-board.e2e.mjs), signing in with
# the fake GitHub (plugins/auth/e2e.mjs; tests/server/level-hub.e2e.mjs and
# tests/server/github-sign-in.e2e.mjs in a browser), a package registry with gay pkg (tests/server/registry.e2e.mjs),
# a cartridge shelf (tests/server/cart-shelf.e2e.mjs),
# both targets, and every kind of ask on gay-server and (with wrangler on PATH or in WRANGLER)
# as a Cloudflare Worker.
server_apps() {
  cargo build --release --quiet -p gay-server || return 1
  local rc=0
  for t in examples/server/*/test website/test plugins/*/test-app/test plugins/auth/fake-github/test crates/gay-server/tests/asks-app/test; do
    [ -d "$t" ] || continue
    echo "== ${t%/test}"
    target/release/gay-server test "${t%/test}" --db || rc=1
  done
  # The website: exporting it checks every link between the docs.
  echo "== website: export"
  target/release/gay-server export website --out out/website >/dev/null || rc=1
  if command -v node >/dev/null; then
    echo "== tests/server/server-leaderboard.e2e.mjs"
    GAY_SERVER=target/release/gay-server node tests/server/server-leaderboard.e2e.mjs || rc=1
    echo "== tests/server/cloud-saves.e2e.mjs"
    GAY_SERVER=target/release/gay-server node tests/server/cloud-saves.e2e.mjs || rc=1
    echo "== tests/server/live-board.e2e.mjs"
    GAY_SERVER=target/release/gay-server node tests/server/live-board.e2e.mjs || rc=1
    echo "== plugins/auth: e2e.mjs"
    node plugins/auth/e2e.mjs || rc=1
    echo "== tests/server/level-hub.e2e.mjs"
    NODE_PATH="$(npm root -g)" node tests/server/level-hub.e2e.mjs || rc=1
    echo "== tests/server/github-sign-in.e2e.mjs"
    NODE_PATH="$(npm root -g)" node tests/server/github-sign-in.e2e.mjs || rc=1
    echo "== tests/server/registry.e2e.mjs"
    node tests/server/registry.e2e.mjs || rc=1
    echo "== tests/server/cart-shelf.e2e.mjs"
    node tests/server/cart-shelf.e2e.mjs || rc=1
    echo "== crates/gay-server/workers: e2e.mjs"
    node crates/gay-server/workers/e2e.mjs || rc=1
  fi
  return $rc
}
step server-apps server_apps

# The game core (src/game/ and the modules it needs) builds for the
# browser: crates/game-core compiles them for wasm32 (web-unify G1).
if rustup target list --installed 2>/dev/null | grep -q '^wasm32-unknown-unknown$'; then
  step core-wasm cargo check --manifest-path crates/game-core/Cargo.toml --target wasm32-unknown-unknown
else
  skip core-wasm "no wasm32 target (rustup target add wasm32-unknown-unknown)"
fi

if [ $full = 1 ]; then
  step clippy cargo clippy --release --quiet
fi

# The parse guard: outside input is parsed only in the loader (crates/gay-formats/src/load.rs,
# crates/gay-formats/src/load_media.rs, crates/gay-formats/src/load_archive.rs), where every kind has a fuzz case. clippy.toml lists the
# raw parsers as disallowed_methods; this fails on a call anywhere else.
# An allow attribute would switch the lint off, so only the files below may
# have one (each says why), and the calls clippy can't see (trait impls) are
# grepped for.
parse_guard_allowed=(
  crates/gay-formats/src/load.rs crates/gay-formats/src/load_media.rs crates/gay-formats/src/load_archive.rs   # the loader
  crates/gay-ys/src/core.rs          # ys::json/load; the http fuzz case covers it
  crates/gay-ys/src/main.rs          # the ysc CLI, a developer tool
  build/notices.rs                # cargo metadata's output
  crates/gay-avg/src/lib.rs       # a story IR (InputKind::Story; the story fuzz case covers it)
)
parse_guard() {
  cargo clippy --release --workspace --all-features --quiet -- -A clippy::all -D clippy::disallowed_methods || return 1
  local rc=0 hits
  hits=$(grep -rnE '(allow|expect)\([^)]*clippy::(disallowed_methods|all|style)\b' \
      --include='*.rs' src crates build | grep -v '/tests/' | grep -vF "$(printf '%s:\n' "${parse_guard_allowed[@]}")" || true)
  if [ -n "$hits" ]; then
    echo "parse guard: the disallowed_methods lint is switched off outside the loader:"
    echo "$hits"; rc=1
  fi
  hits=$(grep -rnE 'parse::<\s*(serde_json::)?Value\s*>|Decoder::try_from' \
      --include='*.rs' src crates build | grep -v '/tests/' | grep -vE '^crates/gay-formats/src/load(_media|_archive)?\.rs:' || true)
  if [ -n "$hits" ]; then
    echo "parse guard: a raw parser clippy can't see; use crates/gay-formats/src/load.rs:"
    echo "$hits"; rc=1
  fi
  return $rc
}
if [ $full = 1 ]; then
  step parse-guard parse_guard
fi

# --- ysc, the Rust YS runtime (crates/gay-ys; rust-tests above runs its tests) ---
if [ $full = 1 ]; then
  step ysc-clippy cargo clippy --release --quiet -p gay-ys --features cli -- -D warnings
fi

# --- Web unit tests ------------------------------------------------------------
if command -v node >/dev/null; then
  web_units() {
    local rc=0
    for t in web/*.test.mjs; do
      echo "== $t"
      node "$t" || rc=1
    done
    return $rc
  }
  step web-unit web_units
else
  skip web-unit "no node"
fi

# --- The leaderboard built for Workers (examples/server/server-leaderboard) -----------
# With --full, the app built with `gay-server build --target workers` under
# `wrangler dev`, when wrangler is there (WRANGLER=path or PATH). The build
# needs the wasm32 target.
leaderboard_workers() {
  target/release/gay-server build examples/server/server-leaderboard --target workers --out out/leaderboard-worker >/dev/null &&
    LEADERBOARD_DIR=out/leaderboard-worker node tests/server/server-leaderboard.e2e.mjs
}
if [ $full = 1 ]; then
  if ! command -v node >/dev/null; then
    skip leaderboard-workers "no node"
  elif WRANGLER="${WRANGLER:-$(command -v wrangler || true)}" && [ -n "$WRANGLER" ]; then
    export WRANGLER
    step leaderboard-workers leaderboard_workers
  else
    skip leaderboard-workers "no wrangler (WRANGLER=path)"
  fi
fi

# --- Game and editor tests (gay test) ------------------------------------
# (Built-in plugins in plugins/ aren't games: package-tests below runs theirs.)
# Which folders: all with --full. Otherwise only the games changed since $base,
# or all of them when the engine side (src/, editor/) changed.
all_suites() {
  for d in games/*/ editor/; do
    [ -d "$d/tests" ] && echo "${d%/}"
  done
}
suites=()
if [ $full = 1 ]; then
  mapfile -t suites < <(all_suites)
else
  changed=$( { git diff --name-only "$base"...HEAD 2>/dev/null; git diff --name-only HEAD; git ls-files --others --exclude-standard; } | sort -u)
  if ! git rev-parse --verify -q "$base" >/dev/null; then
    echo "note: no $base to compare with: testing every game"
    mapfile -t suites < <(all_suites)
  elif echo "$changed" | grep -qE '^(src/|editor/|build\.rs|Cargo\.)'; then
    mapfile -t suites < <(all_suites)
  else
    mapfile -t suites < <(echo "$changed" | grep -oE '^games/[^/]+' | sort -u |
      while read -r d; do [ -d "$d/tests" ] && echo "$d"; done)
  fi
fi

jobs=$(nproc 2>/dev/null || echo 2)
# game_tests SUITE...: the suites, side by side (they are independent processes).
game_tests() {
  printf '%s\n' "$@" |
    xargs -P "$jobs" -I{} sh -c './target/release/gay test "$1" > "$2/test-$(echo "$1" | tr / -).log" 2>&1 || { echo "FAIL $1"; grep -E "FAIL|rror" "$2/test-$(echo "$1" | tr / -).log" | head -n 20; exit 1; }' _ {} "$logs"
}
if [ ${#suites[@]} = 0 ]; then
  skip game-tests "no changed game has tests"
else
  echo "game tests: ${suites[*]}"
  step game-tests game_tests "${suites[@]}"
fi

# Built-in plugins (plugins/<name>/): their tests in a throwaway game, and
# vendored copies in games/*/plugins/ must match. Quick, so always all of them.
if ls -d plugins/*/ >/dev/null 2>&1; then
  step package-tests scripts/test-packages.sh
fi

# --- Fuzzing (only with --full) ---------------------------------------------
# Every kind of outside input (crates/gay-formats/src/load.rs InputKind) for 30 s, a target per
# core at a time (about 4 minutes on 4 cores, plus the first build). A crash
# is saved in fuzz/regressions/<target>/ (see fuzz/README.md).
if [ $full = 1 ]; then
  if ! rustup run nightly rustc --version >/dev/null 2>&1 || ! cargo fuzz --version >/dev/null 2>&1; then
    skip fuzz "needs nightly and cargo-fuzz (scripts/fuzz.sh installs them)"
  else
    step fuzz scripts/fuzz.sh --all "${FUZZ_SECS:-30}" --jobs "$(nproc 2>/dev/null || echo 2)"
  fi
fi

# --- Proofs and undefined behaviour (only with --full) -------------------------
# Kani proofs (just kani, about a minute) and Miri on the code around
# ysc's unsafe allocator (just miri, about a minute).
if [ $full = 1 ]; then
  if cargo kani --version >/dev/null 2>&1; then
    step kani cargo kani -p gay-ys --lib --output-format terse
  else
    skip kani "needs Kani (just kani installs it)"
  fi
  if rustup run nightly cargo miri --version >/dev/null 2>&1; then
    step miri cargo +nightly miri test -p gay-ys --test miri
  else
    skip miri "needs nightly with miri (just miri installs it)"
  fi
  # The relay's connection count under every thread interleaving (loom, a
  # few seconds after its first build in target/loom).
  step loom env RUSTFLAGS="--cfg loom" CARGO_TARGET_DIR=target/loom cargo test --release -p gay-loom-tests
  # The secret effect's keychain on a real Secret Service (gnome-keyring in a
  # private D-Bus session): no bus, locked, unlocked (about 30 s).
  if command -v gnome-keyring-daemon >/dev/null && command -v secret-tool >/dev/null; then
    step keychain scripts/keychain-test.sh
  else
    skip keychain "needs gnome-keyring and libsecret-tools"
  fi
fi

# --- Browser e2e (only with --full) ----------------------------------------------
has_playwright() { NODE_PATH="$(npm root -g 2>/dev/null)" node -e "require('playwright')" >/dev/null 2>&1; }
if [ $full = 1 ]; then
  if [ ! -f web/engine/pkg/gay_engine_web_bg.wasm ]; then
    skip web-e2e "no web/engine/pkg (scripts/build-web.sh)"
  elif ! has_playwright; then
    skip web-e2e "no Playwright"
  else
    step web-e2e env NODE_PATH="$(npm root -g)" node web/input.e2e.mjs
    # A game's other windows: frames on the page and popups (web/desk.js).
    step web-desk env NODE_PATH="$(npm root -g)" node web/desk.e2e.mjs
    # The pages without WebGPU and WebGL2 say so; with them, wgpu draws.
    step web-no-renderer env NODE_PATH="$(npm root -g)" node web/no-renderer.e2e.mjs
    # ysc's stack and memory limits hold in Chromium.
    step web-limits env NODE_PATH="$(npm root -g)" node web/limits.e2e.mjs
    # The http effect through fetch, against the mock leaderboard (port 8787).
    step web-http env NODE_PATH="$(npm root -g)" node web/http.e2e.mjs
    # A cartridge loaded with http "as" "pack" in cartshell (a shelf on port 8765).
    step web-cart env NODE_PATH="$(npm root -g)" node web/cart.e2e.mjs
    # The secret effect: sealed in page storage, the key in IndexedDB (port 8787).
    step web-secrets env NODE_PATH="$(npm root -g)" node web/secrets.e2e.mjs
    # The wgpu renderer on WebGPU against WebGL2, every game, pixels read back.
    step web-render env NODE_PATH="$(npm root -g)" node web/render.e2e.mjs
    # The studio (web/index.html): game list, edits kept in the page and sent to the running game.
    step web-studio env NODE_PATH="$(npm root -g)" node web/studio.e2e.mjs
    # Hosted games: files in memory, the time limit and game-relative folders.
    step web-host env NODE_PATH="$(npm root -g)" node web/host.e2e.mjs
    # Two pages meet in a relay's lobby and play (the hand-over from the lobby).
    step web-lobby env NODE_PATH="$(npm root -g)" node web/lobby.e2e.mjs
    # Open seats (#485): a desktop player alone, browsers dropping in and out.
    if ! command -v Xvfb >/dev/null || ! command -v xdotool >/dev/null || ! command -v import >/dev/null; then
      skip web-open-seats "no Xvfb, xdotool or ImageMagick import"
    else
      step web-open-seats env NODE_PATH="$(npm root -g)" node web/open-seats.e2e.mjs
      step web-open-seats-rollback env NODE_PATH="$(npm root -g)" node web/open-seats.e2e.mjs --netcode rollback
      # Spectators (#485): a desktop and a browser watching a pong match.
      step web-watch env NODE_PATH="$(npm root -g)" node web/watch.e2e.mjs
      step web-watch-lockstep env NODE_PATH="$(npm root -g)" node web/watch.e2e.mjs --netcode lockstep
    fi
    # A short mixed desktop/browser physics match (scripts/net-physics.sh
    # runs the long ones, every combination).
    if [ ! -d web/physics/pkg ]; then
      skip net-physics "no web/physics/pkg (scripts/build-web.sh physics)"
    elif ! command -v Xvfb >/dev/null || ! command -v xdotool >/dev/null; then
      skip net-physics "no Xvfb or xdotool"
    else
      # Lockstep, desktop and browser in one room.
      step net-physics env NODE_PATH="$(npm root -g)" node web/net-physics.e2e.mjs --game tumble --peers db --ticks 1200 \
        --netcode lockstep
      # Rollback netcode (tumble's own), desktop and browser under relay lag:
      # in sync on every settled tick, and they did roll back.
      step net-rollback env NODE_PATH="$(npm root -g)" node web/net-physics.e2e.mjs --game tumble --peers db --ticks 1200 \
        --netcode rollback --lag 80 --jitter 30
    fi
  fi
fi

echo
echo "summary:"
printf '  %s\n' "${results[@]}"
exit $failed
