# Browser REPL (proof of concept)

Run GAY Engine games in a browser tab, edit `main.ys` with hot reload, and poke at
the running game from a REPL.

```bash
scripts/get-ys-wasm.sh        # fetches ys.wasm (YAMLScript 0.3.7, WASI build) as web/ys.wasm.gz
python3 web/serve.py          # then open http://localhost:8000/web/#pong
web/build-artifact.sh         # bundles everything into out/artifact/ for static hosting
# http://localhost:8000/web/play.html#pong is the player alone, the page `gay-engine bundle --web` ships
```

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
- **Games.** `hello` (the smallest game) and `snake` are written as REPL
  examples. `delve` and `pong` play fully. `glow` runs, but without its shaders.

## How it works

There is no ahead-of-time step. The browser runs the real YAMLScript compiler and
runtime, so hot reload and the REPL behave as they do natively.

```
page (app.js, engine.js)  ── stdin (JSPI or SAB) ──────►  Web Worker
  Canvas 2D renderer                                         ys.wasm (WASI)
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
- ys.wasm is 51 MB, 9 MB gzipped. The worker gunzips it with
  `DecompressionStream` when the bytes start with the gzip header.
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

## Not done yet

- Shaders. `defshader` still converts to WGSL, but the Canvas 2D renderer ignores
  it. The renderer is the piece to swap for wgpu on WebGPU or WebGL2 (the Rust
  renderer already asks for WebGL2-compatible limits).
- Bitmap text uses a monospace web font on the 8 px grid, not the engine's bitmap font.
  TTF fonts (`font:` in a text command) are drawn by the canvas from the game's `assets/`,
  but only the ones listed in `config()` under `fonts:` are loaded.
- No recording or replay.
- Error positions are only remapped for YAML parse errors, as natively.
