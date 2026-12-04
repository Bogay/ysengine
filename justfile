# GAY Engine commands. `just` lists them; every recipe also works without just,
# by running the command it shows (scripts/ or cargo).

bin := "./target/release/gay-engine"

[private]
default:
    @just --list --unsorted

# --- everyday -----------------------------------------------------------------

# Build the engine (release)
build *args:
    scripts/build.sh {{args}}

# Run the Rust tests
test *args:
    cargo test {{args}}

# Everything before a push: build, Rust, web unit and changed games' tests (--full for all)
check *args:
    scripts/check.sh {{args}}

# Play a game in a window: just run pong
run game *args: build
    {{bin}} run games/{{game}} {{args}}

# Render a game headlessly to out/<game>.png: just shot pong --ticks 30
shot game *args: build
    {{bin}} shot games/{{game}} --out out/{{game}}.png {{args}}

# Run a game's tests (games/<game>/tests), or the editor's: just game-test editor
game-test dir *args: build
    {{bin}} test {{ if path_exists(dir) == "true" { dir } else { "games/" + dir } }} {{args}}

# Open the scene editor on a game: just edit maze
edit game *args: build
    {{bin}} edit games/{{game}} {{args}}

# --- browser --------------------------------------------------------------------

# Build the browser's wasm packages: just web [engine|physics] [--no-install]
web *args:
    scripts/build-web.sh {{args}}

# Build the wasm packages and serve the REPL on http://localhost:8000/web/
serve: web
    python3 web/serve.py

# Bundle the browser REPL into out/artifact/ for static hosting
artifact:
    web/build-artifact.sh

# --- release ---------------------------------------------------------------------

# Regenerate notices.yaml, the third-party license list builds and bundles ship (--check: fail when stale)
notices *args:
    scripts/notices.sh {{args}}

# Prepare a release commit (checks, CHANGELOG, versions, REPL bundle; never tags): just release minor --dry-run
release *args:
    scripts/release.sh {{args}}

# --- slower checks ----------------------------------------------------------------

# Time every game against the perf baseline (--update rewrites it; docs/performance.md)
perf *args:
    scripts/perf.sh {{args}}

# Physics games online in every desktop/browser peer pairing, checked for desyncs
net-physics *args:
    scripts/net-physics.sh {{args}}

# About an hour: games and the relay keep running and their memory stays flat
soak *args:
    scripts/soak.py {{args}}

# gay-server under load for an hour (backend/server-leaderboard): its memory stays flat
soak-server *args:
    scripts/soak-server.py {{args}}

# Fuzz every kind of outside input (nightly + cargo-fuzz): just fuzz [target] [secs], or just fuzz --all 30 --jobs 4
fuzz *args:
    scripts/fuzz.sh {{args}}

# Kani proofs (ysc's reader escapes): just kani [crate] [harness]
kani *args:
    scripts/kani.sh {{args}}

# loom on the relay's shared connection count
loom:
    scripts/loom.sh

# Miri (nightly) on ysc's unsafe allocator and a small program on it
miri:
    scripts/miri.sh

# The leaderboard Worker template on http://localhost:8787 (docs/leaderboard.md)
leaderboard:
    cd backend/leaderboard && npx wrangler dev

# Its tests: the rules, then the Worker under wrangler dev (skips without wrangler)
leaderboard-test:
    node --test backend/leaderboard/rules.test.mjs && node backend/leaderboard/dev.e2e.mjs

# A YS app that answers HTTP, reloading on save (docs/server.md): just server backend/hello
server app="backend/hello":
    cargo run --release -p gay-server -- dev {{app}}

# An app as a Cloudflare Worker, in <app>/dist (docs/server.md): just server-workers backend/hello
server-workers app="backend/hello":
    cargo run --release -p gay-server -- build {{app}} --target workers

# An app's tests (test/*.yaml): no network, no clock
server-test app="backend/hello":
    cargo run --release -p gay-server -- test {{app}}

# --- libys (optional: only the parity tools use it) ---------------------------

# Download libys into ./lib (for the parity tools), checked against pinned SHA-256s
libys *args:
    scripts/get-libys.sh {{args}}

# Copy avgc's VM, test stories and the tutorial's IR from avgc at REV (needs Typst 0.15)
sync-avgc *args:
    scripts/sync-avgc.sh {{args}}

# ysc against libys on every game and test file, tick by tick
parity *args:
    scripts/parity.sh {{args}}

# The YS front end (crates/ys-front) against libys on every .ys file
front-parity *args:
    python3 crates/ys-front/parity/parity.py {{args}}

# --- assets ---------------------------------------------------------------------------

# Regenerate the sample games' sound effects
sounds:
    python3 scripts/assets/gen-sounds.py

# Draw the terrain layout pictures: just terrain docs|maze|template OUT.png LAYOUT
terrain *args="docs":
    python3 scripts/assets/terrain-layouts.py {{args}}
