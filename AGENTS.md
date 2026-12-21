# AGENTS.md

Notes for coding agents working on this repo. GAY Engine runs games written in YAMLScript
(`examples/games/<name>/main.ys`) with a Rust engine (winit + wgpu). README.md is the short overview for
people; the details live in `docs/`. CONTRIBUTING.md has the repo layout and the rules for a change.

## Where things are documented

- The game API (`config`, `init`, `update` input and effects, `view` draw commands, scene files,
  plugins, the prelude list): docs/game-api.md. Drawing details: docs/drawing.md; 3D: docs/3d.md;
  physics: docs/physics.md.
- Every `gay` command and option, dev tools, the browser pages: docs/commands.md.
  Bundles: docs/sharing.md; a scene as one cartridge file (the editor's cartridge plugin): docs/cartridges.md. Licences and notices: docs/notices.md.
- How ysc runs YS and the YAMLScript traps: docs/yamlscript.md (and crates/gay-ys/README.md).
- The sample games: docs/games.md. Limits: docs/known-limits.md.
- Command-line tools in YS (`gay script FILE.ys`): docs/scripts.md.
- Searching and rewriting `.ys` files by syntax (`scripts/ast-grep.sh run -l ys -p 'f($$$A)' -r 'g($$$A)'`):
  crates/tree-sitter-ys/README.md.
- Driving the scene editor without a window: `gay edit <dir> --cmd CMDS` (docs/editor.md,
  "Commands for agents and scripts").

Tests read some docs, so keep them in step with the code:
- docs/game-api.md's `config()` block lists every key in `crates/gay-formats/src/config_keys.rs`.
- docs/game-api.md's effects table (`| Effect | Meaning |`) lists every effect in
  `crates/gay-ys-host/src/effects.rs` (checked in `crates/gay/src/tools/lint.rs`).
- docs/game-api.md and docs/stability.md name every capability in `crates/gay-core/src/capabilities.rs`.
- docs/lint.md has a row for every lint rule.

## Code rules

- Keep the engine core thin. A new feature goes in a YS package or a plugin (docs/plugins.md) when it
  can; change the core only for what those can't do.
- Before each minor release, and after a big refactor merges (a crate split, a replaced subsystem),
  review code quality: duplicate helpers, stale comments, oversized files, inconsistent patterns.
  Fix what it finds in small pull requests before the release is prepared (CONTRIBUTING.md,
  "Making a release").

## Setup

- Games run on ysc, the engine's own YS runtime (crates/gay-ys), and nothing else (0.3.0 removed libys;
  0.2.0 was the last release with `--runtime libys`). Nothing in the repo uses libys any more.
- In cloud sessions the environment setup script installs the packages below and pre-builds.

## Build and test

The `justfile` is the front door: `just` lists every recipe (build, check, run, shot, web, serve, artifact,
perf, soak, ...). A short job is the recipe itself (read it in the justfile to run it without
just); a longer one is a script in `scripts/` that its recipe calls.

```bash
cargo build --release   # just build
cargo test              # just test
cargo xtask check       # just check (crates/xtask): everything before a push: build, Rust, web unit and game tests (--full for all)
scripts/soak.py         # just soak: about an hour: games and the relay keep running, memory stays flat (see docs/performance.md)
cargo xtask fuzz        # just fuzz: cargo-fuzz (nightly) on every kind of outside input; a crash found becomes a test (fuzz/README.md)
just kani               # Kani proofs beside the code (`#[cfg(kani)] mod proofs`); just miri: Miri on ysc's unsafe code
```

The `/verify` skill (`.claude/skills/verify/SKILL.md`) runs `cargo xtask check` and then shows the change
working (headless shot, Xvfb window or browser). Use it before opening or merging a PR.

Outside input (files, saves, messages, answers, assets, package archives) is parsed only in `crates/gay-formats/src/load.rs`,
`crates/gay-formats/src/load_media.rs` (with its submodules in `load_media/`) and `crates/gay-formats/src/load_archive.rs`: each kind is an `InputKind` with a fuzz case in `crates/fuzz-cases`, and
clippy.toml disallows the raw parsers anywhere else (fuzz/README.md, "Adding a kind of input").

## Running games without a GPU or display (cloud containers)

The container has no GPU and no display:
- `mesa-vulkan-drivers` (lavapipe) gives wgpu a software Vulkan adapter. Without it you get "no GPU adapter found".
- `xvfb` gives windowed mode a virtual X display.
- `libudev-dev` is needed to build the default `gamepad` feature (gilrs). There are no gamepads in the container; games still see `"pads": []`.
- `gnome-keyring` and `libsecret-tools` let `scripts/keychain-test.sh` (in `xtask check --full`) test the secret effect's OS keychain in a private D-Bus session; without them it is skipped (and fails under CI, `GAY_CI`: CONTRIBUTING.md, "Before you push"). No new build dependency: the Secret Service store is pure Rust (zbus).
- `nasm` builds the video plugin's AV1 decoder (rav1d's x86 assembly; crates/gay-video, `--features video`), which `cargo xtask check` tests. The default engine build doesn't need it.
- `libasound2-dev` (ALSA headers) is needed to build the default `audio` feature (rodio). Without it, build with `--no-default-features`. There is no sound card, so `run` falls back to logging `[sound] name`; to capture real output, point ALSA's default PCM at a file (`pcm.!default { type file; slave.pcm "null"; file "/abs/path/audio.raw"; format "raw" }` in `~/.asoundrc`).

Headless rendering (no display needed) is the quickest way to check pixels:

```bash
./target/release/gay shot examples/games/pong --out out/pong.png --ticks 30
```

To run a game in a window, start it under Xvfb. You can drive it with `xdotool` and capture it with ImageMagick's `import`:

```bash
xvfb-run -a -s "-screen 0 1280x720x24" bash -c '
  timeout 10 ./target/release/gay run examples/games/delve &
  sleep 5
  xdotool key Right; sleep 1
  import -window root out/delve.png
  wait'
```

`out/` is gitignored, so it is safe to put screenshots there.

## Browser pages (web/)

`scripts/build-web.sh` (`just web`) builds the browser's wasm packages, installing the wasm32 target and
`wasm-bindgen-cli` when missing (about 6 minutes in a fresh container, a second after that). Name packages
to build only those: `engine` (`web/engine/pkg`: one wasm module with the pages' YS runtime and the
wgpu renderer, the pages' only renderer, loaded by `web/wasm.js`) and `physics` (`web/physics/pkg`; games that
use physics need it in the browser). Headless Chromium has WebGL2; for WebGPU launch it with
`--enable-unsafe-webgpu` (its adapter is SwiftShader; adding the Vulkan flags sometimes leaves it
with no adapter at all). It loses the WebGPU device on the first frame shown on a canvas, so a
WebGPU page in the container shows nothing: open it with `?offscreen` and read pixels back with
`game.renderer.capture()` and `await game.renderer.takePixels()`, as `web/render.e2e.mjs` does. Serve with `python3 web/serve.py`
(it sets the COOP/COEP headers the page needs) and drive it with the preinstalled Playwright
Chromium, for example by waiting for `window.game.hasState` and reading `#status` (play.html, edit.html) and the console.
