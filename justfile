# GAY Engine commands. `just` lists them. A short job is a recipe here (its command is the
# documentation: copy it to run it without just); a longer one is a script in scripts/ or a
# task in crates/xtask (`cargo xtask check`) that its recipe calls.

bin := "./target/release/gay"

[private]
default:
    @just --list --unsorted

# --- everyday -----------------------------------------------------------------

# With an app's own native plugins when GAY_PLUGINS names its gay-extra crate
# (scripts/plugins.sh, docs/plugins.md). Other arguments go to cargo.
# Build the engine (release)
build *args:
    cargo build --release $(scripts/plugins.sh) {{args}}

# Run the Rust tests
test *args:
    cargo test {{args}}

# Everything before a push: build, Rust, web unit and changed games' tests (--full for all; crates/xtask)
check *args:
    cargo xtask check {{args}}

# No code file over 1500 lines but the ones in scripts/file-sizes.txt (--update lowers their numbers)
file-sizes *args:
    cargo xtask file-sizes {{args}}

# A `TODO` names its issue, a lint switched off has a reason, and comments are short (scripts/comments.txt; --update shrinks it)
comments *args:
    cargo xtask comments {{args}}

# The functions whose code changed since BASE (default: origin/main) while the comment in front didn't
stale-comments *args:
    cargo xtask stale-comments {{args}}

# How many lines of code this branch gives to read (CONTRIBUTING.md, "The size of a pull request")
pr-size *args:
    cargo xtask pr-size {{args}}

# Every file that a comment or a doc names is there (examples: scripts/made-up-paths.txt)
paths:
    cargo xtask paths

# Play a game in a window: just run pong
run game *args: build
    {{bin}} run examples/games/{{game}} {{args}}

# Render a game headlessly to out/<game>.png: just shot pong --ticks 30
shot game *args: build
    {{bin}} shot examples/games/{{game}} --out out/{{game}}.png {{args}}

# Run a game's tests (examples/games/<game>/tests), or the editor's: just game-test editor
game-test dir *args: build
    {{bin}} test {{ if path_exists(dir) == "true" { dir } else { "examples/games/" + dir } }} {{args}}

# Open the scene editor on a game: just edit maze
edit game *args: build
    {{bin}} edit examples/games/{{game}} {{args}}

# --- browser --------------------------------------------------------------------

# Build the browser's wasm packages: just web [engine|search] [--no-install]
web *args:
    scripts/build-web.sh {{args}}

# Build the engine's wasm module and serve the pages on http://localhost:8000/web/ (edit.html#pong is the studio)
serve: web
    python3 web/serve.py

# Bundle the browser studio into out/artifact/ for static hosting (--site: out/site-repl/, the website's /repl/)
artifact *args:
    web/build-artifact.sh {{args}}

# --- release ---------------------------------------------------------------------

# Run it where every crate is downloaded (after `just build` and `just web`). GAY_NOTICES_REGEN
# changes each time, so cargo reruns the build script (build/notices.rs) that writes the file.
# Regenerate notices.yaml, the third-party license list builds and bundles ship, and gay-server's
notices:
    GAY_NOTICES_REGEN="$(date +%s%N)" cargo check --quiet --locked

# Fail when the notices are stale: regenerate them, then compare with the committed files
notices-check: notices
    @git diff --quiet -- notices.yaml crates/gay-server/THIRD_PARTY_NOTICES.txt || { echo "the notices were stale: just notices rewrote them; commit that" >&2; exit 1; }

# Prepare a release commit (checks, CHANGELOG, versions, studio bundle; never tags): just release minor --dry-run
release *args:
    cargo xtask release {{args}}

# Remake release/vX.Y.Z on top of main when the release PR is behind or conflicts
release-rebase:
    cargo xtask release-rebase

# --- slower checks ----------------------------------------------------------------

# About 2 minutes. Any `gay bench` flag works: --against OTHER/gay (compare with another build,
# twice the time), --only pong,sparks, --update (keep the numbers in out/ to compare with later), --gpu (GPU ms per frame, shown only), --runs N, --tolerance PCT.
# Time every game (docs/performance.md)
perf *args: build
    {{bin}} bench {{args}}

# Physics games online in every desktop/browser peer pairing, checked for desyncs
net-physics *args:
    scripts/net-physics.sh {{args}}

# Every game and app of gay-engine-examples against this engine (test, lint, a headless shot)
examples-check *args: (build)
    cargo build --release -p gay-server
    target/release/gay script scripts/examples-check.ys {{args}}

# Every game on random input for a while: just games-fuzz --also ../gay-engine-examples [--time 60]
games-fuzz *args: (build)
    target/release/gay script scripts/games-fuzz.ys {{args}}

# A picture of every example in Chrome with WebGPU, against the desktop's: just pictures --examples ../gay-engine-examples [--only eaveline]
pictures *args: (build)
    NODE_PATH=$(npm root -g) node web/pictures.mjs {{args}}

# What this engine costs in the scenes of perf/scenes.yaml, needs valgrind and faketime: just perf-metrics --examples ../gay-engine-examples [--reference DIR/gay]
perf-metrics *args: (build)
    target/release/gay script scripts/perf-metrics.ys {{args}}

# About an hour: games and the relay keep running and their memory stays flat
soak *args:
    scripts/soak.py {{args}}

# gay-server under load for an hour (examples/server/server-leaderboard): its memory stays flat
soak-server *args:
    scripts/soak-server.py {{args}}

# Fuzz every kind of outside input (nightly + cargo-fuzz): just fuzz [target] [secs], or just fuzz --all 30 --jobs 4
fuzz *args:
    cargo xtask fuzz {{args}}

# List code that looks written twice, needs node (scripts/duplicate-code.ys): just duplicate-code [--tests] [--min-lines N] [--top N] [PATH ..]
duplicate-code *args: (build)
    target/release/gay script scripts/duplicate-code.ys {{args}}

# Random programs in the VM and in Babashka, answers compared (crates/gay-ys/examples/babashka/README.md): just babashka [--seconds 60] [--seed 1]
babashka *args:
    scripts/babashka-compare.sh {{args}}

# Mutation testing report (cargo-mutants) of gay-ys and gay-physics: just mutants [--since WHEN] [--weekly] [--engine N]
mutants *args:
    cargo xtask mutants {{args}}

# Kani proofs beside the code (`#[cfg(kani)] mod proofs`, fuzz/README.md "Proofs"): just kani [crate] [harness]
kani crate="gay-ys" harness="": kani-setup
    cargo kani -p {{crate}} --lib {{ if harness == "" { "" } else { "--harness " + harness } }} --output-format terse

# Install Kani when it is missing (about 2 minutes)
[private]
kani-setup:
    @cargo kani --version >/dev/null 2>&1 || { cargo install --locked kani-verifier && cargo kani setup; }

# crates/gay-ys/tests/miri.rs: ysc's allocator, the VM's register stack and a small program.
# Miri (nightly): undefined behaviour in ysc's unsafe code (a few minutes)
miri: miri-setup
    cargo +nightly miri test -p gay-ys --test miri

# Install nightly with the miri component when it is missing
[private]
miri-setup:
    @rustup run nightly cargo miri --version >/dev/null 2>&1 || { rustup toolchain install nightly --profile minimal --component miri && cargo +nightly miri setup; }

# The leaderboard app on http://localhost:8787 (docs/leaderboard.md)
leaderboard:
    target/release/gay-server run examples/server/server-leaderboard

# Its 42 API checks on gay-server (skips without target/release/gay-server)
leaderboard-test:
    target/release/gay script tests/server/server-leaderboard.e2e.ys

# Build the tree-sitter grammar for YS as a shared library, for editors and scripts/ast-grep.sh (crates/tree-sitter-ys)
tree-sitter-ys:
    mkdir -p out
    ${CC:-cc} -shared -fPIC -O2 -I crates/tree-sitter-ys/src crates/tree-sitter-ys/src/parser.c crates/tree-sitter-ys/src/scanner.c -o out/tree-sitter-ys.so

# A YS app that answers HTTP, reloading on save (docs/server.md): just server examples/server/hello
server app="examples/server/hello":
    cargo run --release -p gay-server -- dev {{app}}

# An app as a Cloudflare Worker, in <app>/dist (docs/server.md): just server-workers examples/server/hello
server-workers app="examples/server/hello":
    cargo run --release -p gay-server -- build {{app}} --target workers

# An app's tests (test/*.yaml): no network, no clock
server-test app="examples/server/hello":
    cargo run --release -p gay-server -- test {{app}}

# --- avgc ----------------------------------------------------------------------

# Copy avgc's VM, test stories and the tutorial's IR from avgc at REV (needs Typst 0.15)
sync-avgc *args:
    scripts/sync-avgc.sh {{args}}

# --- assets ---------------------------------------------------------------------------

# Regenerate the sample games' sound effects
sounds:
    python3 scripts/assets/gen-sounds.py

# Draw the terrain layout pictures: just terrain docs|maze|template OUT.png LAYOUT
terrain *args="docs":
    python3 scripts/assets/terrain-layouts.py {{args}}
