# CLAUDE.md

GAY Engine runs 2D games written in YAMLScript (`games/<name>/main.ys`) with a Rust engine (winit + wgpu).
See README.md for the game API.

## Setup

- Games run on ysc, the engine's own YS runtime (crates/ysc), by default. libys is deprecated
  (0.2.0 is the last release with `--runtime libys`; 0.3.0 removes it from the engine): `scripts/get-libys.sh`
  downloads it into `./lib` and checks the wheel against a pinned SHA-256 (`LIBYS_SHA256=<hex>` for an
  unpinned version). The libys tests, scripts/parity.sh and the ys-front parity check need it; they skip
  without it, and scripts/check.sh runs them only with `--full`.
- In cloud sessions the environment setup script already does this, installs the packages below, and pre-builds.

## Build and test

The `justfile` is the front door: `just` lists every recipe (build, check, run, shot, web, serve, artifact,
perf, parity, soak, libys, ...). Each is one call to cargo or a script in `scripts/`, so the commands below
work without just too.

```bash
cargo build --release   # just build
cargo test              # just test; the *_on_libys tests skip without ./lib/libys
scripts/check.sh        # just check: everything before a push: build, Rust, web unit and game tests (--full for all)
scripts/soak.py         # just soak: about an hour: games and the relay keep running, memory stays flat (see docs/performance.md)
scripts/fuzz.sh         # just fuzz: cargo-fuzz (nightly) on every kind of outside input; a crash found becomes a test (fuzz/README.md)
scripts/kani.sh         # just kani: Kani proofs beside the code (`#[cfg(kani)] mod proofs`); scripts/miri.sh: Miri on ysc's allocator
```

The `/verify` skill (`.claude/skills/verify/SKILL.md`) runs `scripts/check.sh` and then shows the change
working (headless shot, Xvfb window or browser). Use it before opening or merging a PR.

Outside input (files, saves, messages, answers, assets, package archives) is parsed only in `src/load.rs`,
`src/load_media.rs` and `src/load_archive.rs`: each kind is an `InputKind` with a fuzz case in `crates/fuzz-cases`, and
clippy.toml disallows the raw parsers anywhere else (fuzz/README.md, "Adding a kind of input").

## Running games without a GPU or display (cloud containers)

The container has no GPU and no display:
- `mesa-vulkan-drivers` (lavapipe) gives wgpu a software Vulkan adapter. Without it you get "no GPU adapter found".
- `xvfb` gives windowed mode a virtual X display.
- `libudev-dev` is needed to build the default `gamepad` feature (gilrs). There are no gamepads in the container; games still see `"pads": []`.
- `libasound2-dev` (ALSA headers) is needed to build the default `audio` feature (rodio). Without it, build with `--no-default-features`. There is no sound card, so `run` falls back to logging `[sound] name`; to capture real output, point ALSA's default PCM at a file (`pcm.!default { type file; slave.pcm "null"; file "/abs/path/audio.raw"; format "raw" }` in `~/.asoundrc`).

Headless rendering (no display needed) is the quickest way to check pixels:

```bash
./target/release/gay-engine shot games/pong --out out/pong.png --ticks 30
```

To run a game in a window, start it under Xvfb. You can drive it with `xdotool` and capture it with ImageMagick's `import`:

```bash
xvfb-run -a -s "-screen 0 1280x720x24" bash -c '
  timeout 10 ./target/release/gay-engine run games/delve &
  sleep 5
  xdotool key Right; sleep 1
  import -window root out/delve.png
  wait'
```

`out/` is gitignored, so it is safe to put screenshots there.

## Browser REPL (web/)

`scripts/build-web.sh` (`just web`) builds the browser's wasm packages, installing the wasm32 target and
`wasm-bindgen-cli` when missing (about 6 minutes in a fresh container, a second after that). Name packages
to build only those: `engine` (`web/engine/pkg`: one wasm module with the pages' YS runtime and the
wgpu renderer, the pages' only renderer, loaded by `web/wasm.js`) and `physics` (`web/physics/pkg`; games that
use physics need it in the browser). `scripts/get-libys.sh --wasm` (or `build-web.sh --libys`) fetches `web/ys.wasm.gz`
(gitignored) for `?runtime=libys`. Headless Chromium has WebGL2; for WebGPU launch it with
`--enable-unsafe-webgpu` (its adapter is SwiftShader; adding the Vulkan flags sometimes leaves it
with no adapter at all). It loses the WebGPU device on the first frame shown on a canvas, so a
WebGPU page in the container shows nothing: open it with `?offscreen` and read pixels back with
`game.renderer.capture()` and `await game.renderer.takePixels()`, as `web/render.e2e.mjs` does. Serve with `python3 web/serve.py`
(it sets the COOP/COEP headers the page needs) and drive it with the preinstalled Playwright
Chromium, for example by waiting for `window.game.hasState` and reading `#status` and `#out`.
