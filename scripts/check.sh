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
#                               # test, a short desktop + browser physics
#                               # match and scripts/parity.sh (ysc vs libys)
#   scripts/check.sh --base REF # compare with REF instead of origin/main
#
# Steps that need something missing (libys, node, ys.wasm, Playwright) are
# reported as "skip", not as a failure. libys is deprecated, so its steps
# (ys-front-parity, the libys game and package tests, the *_on_libys Rust
# tests) run only with --full. The full run takes about 12 minutes in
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

# step NAME COMMAND...: run COMMAND with its output in out/check/NAME.log.
step() {
  local name="$1"; shift
  local log="$logs/$name.log" start=$SECONDS
  printf '%-24s ' "$name"
  if "$@" >"$log" 2>&1; then
    printf 'ok    %4ss\n' $((SECONDS - start))
    results+=("ok    $name")
  else
    printf 'FAIL  %4ss  (see %s)\n' $((SECONDS - start)) "$log"
    tail -n 20 "$log" | sed 's/^/    /'
    results+=("FAIL  $name")
    failed=1
  fi
}

skip() {
  printf '%-24s skip  (%s)\n' "$1" "$2"
  results+=("skip  $1: $2")
}

have_libys=0
if ls lib/libys.* >/dev/null 2>&1 || [ -n "${YS_LIBYS:-}" ]; then have_libys=1; fi
# libys is deprecated (removed in 0.3.0): its steps and tests run only with
# --full. GAY_ENGINE_SKIP_LIBYS makes the Rust tests skip their libys halves.
if [ $full = 0 ] && [ $have_libys = 1 ]; then
  have_libys=0
  export GAY_ENGINE_SKIP_LIBYS=1
  libys_why="libys is deprecated: only with --full"
fi

# --- Build -------------------------------------------------------------------
step build cargo build --release
if [ ! -x target/release/gay-engine ]; then
  echo "no binary, stopping"; exit 1
fi

# --- Rust tests ----------------------------------------------------------------
if [ $have_libys = 0 ] && [ -z "${libys_why:-}" ]; then
  echo "note: no libys in ./lib (scripts/get-libys.sh): libys tests will skip or fail"
fi
# With --full, the tests build in the `checked` profile (Cargo.toml): release
# speed with debug_assert! and overflow checks on, which the plain release
# build leaves out. It is its own build (target/checked/, about 5 minutes the
# first time); the tests take as long as in release.
test_profile=(--release)
[ $full = 1 ] && test_profile=(--profile checked)
step rust-tests cargo test "${test_profile[@]}"

# The other crates in the workspace (crates/*), such as the YS front end.
# ysc runs with its `cli` feature, as its tests always have; one package per
# cargo call, so no crate's features leak into another's build.
# crate_tests PROFILE_FLAG: --release, or --profile checked.
crate_tests() {
  local rc=0
  for m in crates/*/Cargo.toml; do
    local name; name=$(sed -n 's/^name *= *"\(.*\)"/\1/p' "$m" | head -1)
    # Its own workspace, built for wasm32 only (the core-wasm step below).
    [ "$name" = gay-game-core ] && continue
    local feats=(); [ "$name" = ysc ] && feats=(--features cli)
    echo "== $name"
    cargo test "$@" -p "$name" "${feats[@]}" || rc=1
  done
  return $rc
}
if ls crates/*/Cargo.toml >/dev/null 2>&1; then
  step crate-tests crate_tests "${test_profile[@]}"
fi

# gay-server apps (docs/server.md): each backend/*/ with a test/ folder
# (storage and crypto asks for real), the leaderboard's 42 HTTP checks on
# backend/server-leaderboard, and every kind of ask on gay-server and (with
# wrangler on PATH or in WRANGLER) as a Cloudflare Worker.
server_apps() {
  cargo build --release --quiet -p gay-server || return 1
  local rc=0
  for t in backend/*/test; do
    [ -d "$t" ] || continue
    echo "== ${t%/test}"
    target/release/gay-server test "${t%/test}" --db || rc=1
  done
  if command -v node >/dev/null; then
    echo "== backend/server-leaderboard: dev.e2e.mjs"
    GAY_SERVER=target/release/gay-server LEADERBOARD_DIR=backend/server-leaderboard node backend/leaderboard/dev.e2e.mjs || rc=1
    echo "== crates/gay-server/workers: e2e.mjs"
    node crates/gay-server/workers/e2e.mjs || rc=1
  fi
  return $rc
}
step server-apps server_apps

# The game core (src/game.rs and the modules it needs) builds for the
# browser: crates/game-core compiles them for wasm32 (web-unify G1).
if rustup target list --installed 2>/dev/null | grep -q '^wasm32-unknown-unknown$'; then
  step core-wasm cargo check --manifest-path crates/game-core/Cargo.toml --target wasm32-unknown-unknown
else
  skip core-wasm "no wasm32 target (rustup target add wasm32-unknown-unknown)"
fi

# The YS front end against libys on every .ys file in the repo: each stage,
# and the Clojure text it compiles to (about 25 seconds).
if [ -d crates/ys-front ]; then
  if [ -n "${libys_why:-}" ]; then
    skip ys-front-parity "$libys_why"
  elif [ -f lib/libys.so.0.3.7 ] && command -v python3 >/dev/null; then
    ys_front_parity() { python3 crates/ys-front/parity/parity.py && python3 crates/ys-front/parity/parity.py --compile; }
    step ys-front-parity ys_front_parity
  else
    skip ys-front-parity "needs lib/libys.so.0.3.7 and python3"
  fi
fi

if [ $full = 1 ]; then
  step clippy cargo clippy --release --quiet
fi

# The parse guard: outside input is parsed only in the loader (src/load.rs,
# src/load_media.rs, src/load_archive.rs), where every kind has a fuzz case. clippy.toml lists the
# raw parsers as disallowed_methods; this fails on a call anywhere else.
# An allow attribute would switch the lint off, so only the files below may
# have one (each says why), and the calls clippy can't see (trait impls) are
# grepped for.
parse_guard_allowed=(
  src/load.rs src/load_media.rs src/load_archive.rs   # the loader
  crates/ysc/src/core.rs          # ys::json/load; the http fuzz case covers it
  crates/ysc/src/web.rs           # JSON from the engine's own page
  crates/ysc/src/main.rs          # the ysc CLI reading its own parity files
  build/notices.rs                # cargo metadata's output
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
      --include='*.rs' src crates build | grep -v '/tests/' | grep -vE '^src/load(_media|_archive)?\.rs:' || true)
  if [ -n "$hits" ]; then
    echo "parse guard: a raw parser clippy can't see; use src/load.rs:"
    echo "$hits"; rc=1
  fi
  return $rc
}
if [ $full = 1 ]; then
  step parse-guard parse_guard
fi

# --- ysc, the Rust YS runtime (crates/ysc; crate-tests above runs its tests) ---
if [ $full = 1 ]; then
  step ysc-clippy cargo clippy --release --quiet -p ysc --features cli -- -D warnings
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

# --- The leaderboard Worker template (backend/leaderboard) --------------------
# Its rules always; the Worker itself under `wrangler dev` with --full, when
# wrangler is there (WRANGLER=path, PATH, or backend/leaderboard/node_modules).
if command -v node >/dev/null; then
  step leaderboard-unit node --test backend/leaderboard/rules.test.mjs
  if [ $full = 1 ]; then
    if [ -n "${WRANGLER:-}" ] || [ -x backend/leaderboard/node_modules/.bin/wrangler ] || command -v wrangler >/dev/null; then
      step leaderboard-dev node backend/leaderboard/dev.e2e.mjs
    else
      skip leaderboard-dev "no wrangler (WRANGLER=path, or npm i wrangler in backend/leaderboard)"
    fi
  fi
else
  skip leaderboard-unit "no node"
fi

# --- Game, editor and plugin tests (gay-engine test) ---------------------------
# Which folders: all with --full. Otherwise only the games changed since $base,
# or all of them when the engine side (src/, editor/) changed.
all_suites() {
  for d in games/*/ editor/ plugins/*/; do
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
    mapfile -t suites < <(echo "$changed" | grep -oE '^(games|plugins)/[^/]+' | sort -u |
      while read -r d; do [ -d "$d/tests" ] && echo "$d"; done)
  fi
fi

# On ysc, the default runtime.
jobs=$(nproc 2>/dev/null || echo 2)
# game_tests_on RUNTIME SUITE...: the suites, side by side (they are independent processes).
game_tests_on() {
  local rt="$1"; shift
  printf '%s\n' "$@" |
    xargs -P "$jobs" -I{} sh -c './target/release/gay-engine test "$1" --runtime "$3" > "$2/test-$3-$(echo "$1" | tr / -).log" 2>&1 || { echo "FAIL $1"; grep -E "FAIL|rror" "$2/test-$3-$(echo "$1" | tr / -).log" | head -n 20; exit 1; }' _ {} "$logs" "$rt"
}
if [ ${#suites[@]} = 0 ]; then
  skip game-tests "no changed game has tests"
else
  echo "game tests: ${suites[*]}"
  step game-tests game_tests_on ysc "${suites[@]}"
fi

# The same suites on libys (`--runtime libys`, deprecated: only with --full),
# but for games that need a native plugin (`requires: [spatial]`): only ysc
# has those, and on libys such a game stops at config() by design.
native_plugins=$(grep -h -A1 'fn name(&self)' crates/gay-*/src/lib.rs | grep -oE '"[a-z0-9-]+"' | tr -d '"')
libys_suites=()
for s in "${suites[@]}"; do
  if [ -n "$native_plugins" ] && grep -qE "requires:.*\b($(echo $native_plugins | tr ' ' '|'))\b" "$s/main.ys" 2>/dev/null; then
    echo "game tests on libys: skipping $s (needs a native plugin)"
  else
    libys_suites+=("$s")
  fi
done
if [ $have_libys = 0 ]; then
  skip game-tests-libys "${libys_why:-no libys}"
elif [ ${#libys_suites[@]} = 0 ]; then
  skip game-tests-libys "no changed game has tests libys can run"
else
  step game-tests-libys game_tests_on libys "${libys_suites[@]}"
fi

# Built-in packages (packages/<name>/): their tests in a throwaway game, and
# vendored copies in games/*/plugins/ must match. Quick, so always all of them.
if ls -d packages/*/ >/dev/null 2>&1; then
  step package-tests scripts/test-packages.sh
  if [ $have_libys = 1 ]; then
    step package-tests-libys env RUNTIME=libys scripts/test-packages.sh
  else
    skip package-tests-libys "${libys_why:-no libys}"
  fi
fi

# --- Fuzzing (only with --full) ---------------------------------------------
# Every kind of outside input (src/load.rs InputKind) for 30 s, a target per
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
# Kani proofs (scripts/kani.sh, about a minute) and Miri on the code around
# ysc's unsafe allocator (scripts/miri.sh, about a minute).
if [ $full = 1 ]; then
  if cargo kani --version >/dev/null 2>&1; then
    step kani scripts/kani.sh
  else
    skip kani "needs Kani (cargo install --locked kani-verifier && cargo kani setup)"
  fi
  if rustup run nightly cargo miri --version >/dev/null 2>&1; then
    step miri scripts/miri.sh
  else
    skip miri "needs nightly with miri (rustup +nightly component add miri)"
  fi
  # The relay's connection count under every thread interleaving (loom, a
  # few seconds after its first build in target/loom).
  step loom scripts/loom.sh
fi

# --- ysc vs libys on every game and test file (only with --full) ---------------
if [ $full = 1 ]; then
  if [ $have_libys = 0 ]; then
    skip parity "${libys_why:-no libys}"
  else
    parity_args=()
    if command -v wasm-bindgen >/dev/null && rustup target list --installed 2>/dev/null | grep -q wasm32 &&
       NODE_PATH="$(npm root -g 2>/dev/null)" node -e "require('playwright')" >/dev/null 2>&1; then
      parity_args=(--browser)
    else
      echo "note: no wasm32 target, wasm-bindgen or Playwright: parity runs without --browser"
    fi
    step parity scripts/parity.sh "${parity_args[@]}"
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
    # The pages without WebGPU and WebGL2 say so; with them, wgpu draws.
    step web-no-renderer env NODE_PATH="$(npm root -g)" node web/no-renderer.e2e.mjs
    # The http effect through fetch, against the mock leaderboard (port 8787).
    step web-http env NODE_PATH="$(npm root -g)" node web/http.e2e.mjs
    # The wgpu renderer on WebGPU against WebGL2, every game, pixels read back.
    step web-render env NODE_PATH="$(npm root -g)" node web/render.e2e.mjs
    # Hosted games: files in memory, the time limit and game-relative folders.
    step web-host env NODE_PATH="$(npm root -g)" node web/host.e2e.mjs
    # Two pages meet in a relay's lobby and play (the hand-over from the lobby).
    step web-lobby env NODE_PATH="$(npm root -g)" node web/lobby.e2e.mjs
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
  # The pages on ys.wasm (?runtime=libys, deprecated, removed in 0.3.0).
  if [ ! -f web/ys.wasm.gz ]; then
    skip web-e2e-libys "no web/ys.wasm.gz (scripts/build-web.sh --libys)"
  elif ! has_playwright; then
    skip web-e2e-libys "no Playwright"
  else
    step web-e2e-libys env NODE_PATH="$(npm root -g)" node web/input.e2e.mjs --runtime libys
  fi
fi

echo
echo "summary:"
printf '  %s\n' "${results[@]}"
exit $failed
