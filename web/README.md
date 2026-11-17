# Browser REPL (proof of concept)

Run GAY Engine games in a browser tab, edit `main.ys` with hot reload, and poke at
the running game from a REPL.

```bash
scripts/build-web.sh          # all three below, installing the wasm tools when missing
scripts/get-ys-wasm.sh        # fetches ys.wasm (YAMLScript 0.3.7, WASI build) as web/ys.wasm.gz
scripts/build-web-render.sh   # optional: the wgpu renderer, for shaders (see Rendering)
scripts/build-web-physics.sh  # needed by games that use physics (tumble, dominoes)
scripts/build-web-ysc.sh      # the engine's own YS runtime (web/ysc), for ?runtime=ysc
python3 web/serve.py          # then open http://localhost:8000/web/#pong
web/build-artifact.sh         # bundles everything into out/artifact/ for static hosting
# http://localhost:8000/web/play.html#pong is the player alone, the page `gay-engine bundle --web` ships
# http://localhost:8000/web/edit.html#tumble is the scene editor (docs/editor.md)
```

Add `?runtime=ysc` to any page (`play.html?runtime=ysc#pong`, `edit.html?runtime=ysc#maze`)
to run it on ysc, the engine's own YS runtime (`web/ysc.js`), instead of ys.wasm: the
prelude loads in under half a second instead of 20-30 s, ticks take a fraction of a
millisecond, and it runs on the page with no worker. A `<meta name="ysweb-runtime"
content="ysc">` does the same for a page. ys.wasm is still the default.

Chrome and Edge 137+ need nothing special. Other browsers need the page served
with COOP/COEP headers, which `serve.py` sends (`--plain` leaves them out).

## What you get

- **Editor.** Every edit reloads `main.ys` after a short pause, and the state is
  kept, just like `gay-engine run`. Ctrl+S reloads right away. A YS error shows as
  an overlay until you fix it.
- **REPL.** It runs in the same YS runtime as the game, so `main.ys` and prelude
  functions are in scope. `S` is the current state. A `defn` you type there takes
  effect on the next frame, so `defn view(s):: ...` patches a running game.
  `:set EXPR` replaces the state, `:restart` and `:pause` do what they say.
  `:mute` toggles sound (or open the page with `?mute`).
- **Sound.** `sound` and `music` effects play through WebAudio (`web/audio.js`).
  Browsers only allow audio after a click or key press on the page, so sounds
  before that are dropped and music starts on the first press.
- **Online play.** The player page joins a room on a `gay-engine serve` relay with
  `play.html?net=ws://HOST:7878/ROOM#pong` (`&players=N&delay=N` for the first player in the room).
  `web/net.js` speaks the same YAML protocol as `src/net.rs` (with js-yaml, vendored in
  `web/vendor/`), so browser and desktop players can share a room. See `docs/multiplayer.md`.
- **Games.** `hello` (the smallest game) and `snake` are written as REPL
  examples. `delve` and `pong` play fully. `glow` and `pixels` draw shaders with the wgpu renderer,
  `sparks` shows particles, `maze` tilemaps, flow fields and A*, `widgets` the UI widgets, `inspector` the UI fields and `cubes` real 3D.
  The canvas scales to the pane, following the game's `scale` and `resizable` config.

## How it works

There is no ahead-of-time step. The browser runs the real YAMLScript compiler and
runtime, so hot reload and the REPL behave as they do natively.

```
page (app.js, engine.js)  ── stdin (JSPI or SAB) ──────►  Web Worker
  wgpu renderer (wasm)                                       ys.wasm (WASI)
  update loop, input       ◄── one JSON line per reply ───   long-running eval loop
```

- `ys.wasm` is the official WASI release of the `ys` CLI. There is no WASI `libys`,
  so `ys-worker.js` starts the CLI with a small YS program (`-e`) that reads one
  request per stdin line, evaluates it and prints one JSON reply. Definitions
  persist between requests, the same as the `load_ys_to_json` calls in `src/ys.rs`.
- `wasi.js` is a minimal WASI host with no filesystem. The Go runtime inside
  ys.wasm reads stdin synchronously, so the host has to block until the page
  sends the next request. With WebAssembly JSPI it suspends the wasm stack on a
  Promise (`WebAssembly.Suspending`), which works on any page. Without JSPI it
  blocks the worker with `Atomics.wait` on a `SharedArrayBuffer`, which needs a
  cross-origin isolated page.
- ys.wasm is 51 MB, 9 MB gzipped. The worker downloads, gunzips and compiles it as
  one stream (`DecompressionStream` into `WebAssembly.compileStreaming`), so compiling
  starts with the first bytes and the plain 51 MB never sit in memory as one buffer.
  `serve.py` sends the file with `Content-Encoding: gzip`, so the browser gunzips it;
  static hosts send the gzip bytes and the worker gunzips them (it checks the first
  two bytes). The status line shows the download as it goes.
- `fs` effects (`fs.js`, see `docs/prelude/fs.md`) work in the game's folder through
  `serve.py`'s `/fs/` endpoints (GET, PUT and POST under `games/`, on 127.0.0.1 only),
  in a folder picked with the File System Access API (`game.useFolder(...)`), or in
  memory when neither is there. YAML is written by `src/yaml_out.rs` compiled into
  `web/render` (`yamlDump`), or by its copy `yaml-out.js` when that isn't built;
  `node web/yaml-out.test.mjs` checks the copy against the Rust writer's expected files.
- Input: an update can take longer here than a click or a key tap, so `engine.js`
  holds a release back until an update has seen its press (`Game.edge`): each press
  gets an update with the button down, and quick presses of one key (four
  Backspaces) land in as many updates instead of one. `node web/input.test.mjs`
  checks this; `NODE_PATH=$(npm root -g) node web/input.e2e.mjs` checks it in
  Chromium with Playwright, on the inputs game and the editor (about a minute).
- `engine.js` follows `src/game.rs`: it loads `src/prelude.ys` (`serve.py` joins `src/prelude/*.ys` into it) + `main.ys` +
  `src/driver.ys` into the runtime, then drives `init`, `update` and `view`.
- A request is either YS source (compiled, then evaluated) or
  `{"call": name, "args": [...]}`, which calls a function directly. Compiling
  even `=>: 1` costs about 15 ms in ys.wasm, so the per-tick calls use the direct
  path (`engine-start`, `engine-tick`, from `src/driver.ys`). The state stays in
  the runtime between ticks, so only the input goes in and only the view and
  effects come out (see `docs/performance.md`). `game.getState()` fetches it.

## Numbers (headless Chromium, software rendering, Linux x86_64)

| | browser (ys.wasm) | native (libys) |
|---|---|---|
| Load `main.ys` the first time | 3–4.5 s | |
| Hot reload | 1.5–2 s | |
| Pong tick | ~3–5 ms (60 ticks/s) | ~5 ms |
| Delve turn | ~35 ms | ~15 ms |
| Any eval that compiles YS | ≥ 15 ms | |

`ys.wasm` is 51 MB (14 MB as the release `.tar.xz`), so download size is the main cost.
Shrinking it further would mean rewriting the official binary (for example with
binaryen's `wasm-opt`), which this repo doesn't do yet.

## Rendering

`web/render` builds the engine's own renderer (`src/gpu.rs`, `src/draw.rs` and
`src/fonts.rs`, unchanged) for `wasm32-unknown-unknown`. The page then draws
what the desktop engine draws: `defshader` shaders, the bitmap font, TTF text,
sprites and the error overlay. It uses WebGPU where the browser has it and WebGL2
otherwise. The renderer asks for `assets/<file>` as it meets them, and the page
fetches them and draws again.

```bash
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked   # the version in web/render/Cargo.lock
scripts/build-web-render.sh                                 # writes web/render/pkg/ (3.5 MB, 1.1 MB gzipped)
```

Without the build, or in a browser with neither WebGPU nor WebGL2, the page falls
back to its Canvas 2D renderer, which has no shaders, draws bitmap text in a
monospace web font, and only loads the TTF fonts listed in `config()` under `fonts:`.
The REPL log says which renderer is in use. `?renderer=webgpu`, `webgl` or `canvas`
in the URL picks one.

**Resolution.** Like the desktop engine in its window, the wgpu renderer draws at the
screen's resolution: the canvas's drawing buffer is its CSS size times
`devicePixelRatio`, and the game's logical canvas is placed in it by `scale` (fit,
integer or stretch). So TTF text, CRT scanlines and shapes stay sharp at any size,
and integer zoom is a whole number of *device* pixels per game pixel. Mouse positions
still arrive in game coordinates. When the browser draws on the CPU (SwiftShader or
llvmpipe: no GPU, or a blocked one, as in headless Chromium in a container), every
extra pixel costs frame rate (typeset at 2x: 57 fps at game size, 13 at screen size),
so the page draws at the game's size there and lets the browser scale it up.
`?res=native` or `?res=game` in the URL overrides that. Canvas 2D always draws at the
game's size.

## Physics

`web/physics` builds the engine's physics (`src/physics`, Rapier 2D and 3D) for
`wasm32-unknown-unknown` with the same wasm-bindgen as the renderer. `engine.js`
loads it the first time a game returns a `physics` effect, steps it before each
update and applies the effects after, as `src/game.rs` does. Rapier runs with
enhanced-determinism, so a game gives the same bodies in the browser as on the
desktop: `games/tumble` ends 120 ticks bit for bit equal to `gay-engine shot`.
The build is 3.1 MB (about 1 MB gzipped). Without it, a game that uses physics
stops with an error.

## Hosted games

`host.js` is the browser's `src/host.rs`. A game's `game` effects open other
games (see `docs/prelude/host.md`), each in a second Web Worker with its own
ys.wasm (about 50 MB more memory per game, and a few seconds to start). Each
one runs as a headless `Game` (`headless: true`: no canvas, no saves to
`localStorage`, no title or fullscreen). Hosted games advance inside the
hosting game's updates, as on the desktop, and never stall them: each game's
requests run in a promise chain of its own that the host doesn't wait for, so
a game that is loading or stuck in a loop only stops itself (closing it
terminates its worker; restarting it starts a new one). Their views reach the wgpu renderer
through `Renderer.setHosted`, and their assets are fetched from their own
folders: the renderer asks for them by scoped name, and `host.js` turns that
name into the URL. Canvas 2D draws a `viewport` itself, clipped, with the
hosted game's own sprites and fonts (no 3D, as always there). Folders in
`open` effects start at the folder that holds `games/`. `games/studio` is the
sample.

## Not done yet

- Bitmap text in the Canvas 2D fallback uses a monospace web font, not the engine's bitmap font.
- No recording or replay.
- Error positions are only remapped for YAML parse errors, as natively.
