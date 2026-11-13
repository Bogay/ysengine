# Browser REPL (proof of concept)

Run ysengine games in a browser tab, edit `main.ys` with hot reload, and poke at
the running game from a REPL.

```bash
scripts/get-ys-wasm.sh        # fetches ys.wasm (YAMLScript 0.3.7, WASI build) into web/
python3 web/serve.py          # then open http://localhost:8000/web/  (?game=pong)
```

`serve.py` exists because the page needs COOP/COEP headers (see below). Any
server that sends those two headers works.

## What you get

- **Editor.** Every edit reloads `main.ys` after a short pause, and the state is
  kept, just like `ysengine run`. Ctrl+S reloads right away. A YS error shows as
  an overlay until you fix it.
- **REPL.** It runs in the same YS runtime as the game, so `main.ys` and prelude
  functions are in scope. `S` is the current state. A `defn` you type there takes
  effect on the next frame, so `defn view(s):: ...` patches a running game.
  `:set EXPR` replaces the state, `:restart` and `:pause` do what they say.
- **Games.** `delve` and `pong` play fully. `glow` runs, but without its shaders.

## How it works

There is no ahead-of-time step. The browser runs the real YAMLScript compiler and
runtime, so hot reload and the REPL behave as they do natively.

```
page (app.js, engine.js)  ── SharedArrayBuffer stdin ──►  Web Worker
  Canvas 2D renderer                                         ys.wasm (WASI)
  update loop, input       ◄── one JSON line per reply ───   long-running eval loop
```

- `ys.wasm` is the official WASI release of the `ys` CLI. There is no WASI `libys`,
  so `ys-worker.js` starts the CLI with a small YS program (`-e`) that reads one
  request per stdin line, evaluates it and prints one JSON reply. Definitions
  persist between requests, the same as the `load_ys_to_json` calls in `src/ys.rs`.
- `wasi.js` is a minimal WASI host with no filesystem. Its stdin blocks the worker
  with `Atomics.wait` until the page sends the next request. That is why the page
  must be cross-origin isolated: `SharedArrayBuffer` needs the COOP/COEP headers.
- `engine.js` follows `src/game.rs`: it loads `src/prelude.ys` + `main.ys` +
  `src/driver.ys` into the runtime, then drives `init`, `update` and `view`.
- A request is either YS source (compiled, then evaluated) or
  `{"call": name, "args": [...]}`, which calls a function directly. Compiling
  even `=>: 1` costs about 15 ms in ys.wasm, so the per-tick calls use the direct
  path (`engine-tick` and `engine-start` are added after the driver).

## Numbers (headless Chromium, software rendering, Linux x86_64)

| | browser (ys.wasm) | native (libys) |
|---|---|---|
| Load `main.ys` the first time | 3–4.5 s | |
| Hot reload | 1.5–2 s | |
| Pong tick | ~4.5 ms (60 ticks/s) | 8–10 ms |
| Delve turn | ~35 ms | ~15 ms |
| Any eval that compiles YS | ≥ 15 ms | |

`ys.wasm` is 51 MB (14 MB as the release `.tar.xz`), so download size is the main cost.

## Not done yet

- Shaders. `defshader` still converts to WGSL, but the Canvas 2D renderer ignores
  it. The renderer is the piece to swap for wgpu on WebGPU or WebGL2 (the Rust
  renderer already asks for WebGL2-compatible limits).
- Text uses a monospace web font on the 8 px grid, not the engine's bitmap font.
- No sound, recording or replay.
- Error positions are only remapped for YAML parse errors, as natively.
