# AGENTS.md (web/)

Rules for work on the browser pages, beside the repo's own [AGENTS.md](../AGENTS.md).
[README.md](README.md) says how the pages and the engine's module work.

## Rules

- Rust decides, the browser only does IO. A rule goes in a crate that the desktop compiles too, and
  the JavaScript asks for it through `web/engine/src/`.
- `web/` has no build step and no packages: plain ES modules, type-checked from their JSDoc
  (`tsc -p web/jsconfig.json`).
- Never call into the module from a JavaScript function that Rust called: the module is still busy.
- What a browser allows only after a click or key (sound, fullscreen, the pointer lock, a popup) runs
  inside that event's handler, not in the next update.
- A test in `web/` drives a game with inputs and messages (`pageInbox`, `game.console(code)`,
  `game.getState()`), not by calling the effect's function, which goes around the core.

## Building

```bash
scripts/build-web.sh          # web/engine/pkg, the pages' module (just web)
scripts/build-web.sh search   # web/search/pkg, the website's docs search
python3 web/serve.py          # then http://localhost:8000/web/play.html#pong
```

`scripts/build-web.sh` installs the wasm32 target and `wasm-bindgen-cli` when missing (about 6 minutes
in a fresh container, a second after that). The pages' module is one wasm module with the game core, the YS
runtime, the physics and the wgpu renderer, loaded by `web/wasm.js`. `serve.py` sets the COOP/COEP headers the pages need.

## Driving a page in a container

- Use the preinstalled Playwright Chromium. Wait for `window.game.hasState`, then read `#status`
  (play.html, edit.html) and the console.
- Headless Chromium has WebGL2. For WebGPU launch it with `--enable-unsafe-webgpu` (its adapter is
  SwiftShader; adding the Vulkan flags sometimes leaves it with no adapter at all).
- It loses the WebGPU device on the first frame shown on a canvas, so a WebGPU page in the container
  shows nothing: open it with `?offscreen` and read pixels back with `game.renderer.capture()` and
  `await game.renderer.takePixels()`, as `web/render.e2e.ys` does.

## Adding a test

- A test without a browser is `web/<name>.test.mjs`; `cargo xtask check` runs every one.
- A new browser test is a script (`web/<name>.e2e.ys`, run by `browser_e2e_ys` in
  `crates/xtask/src/check.rs`): it requires `web/browser.ys` and drives Chrome with the webdriver
  plugin, as `web/limits.e2e.ys` does.
