# The browser engine and studio

Run GAY Engine games in a browser tab, and edit them in the studio (the scene editor as a
page) with the game running beside it, its Console running YS inside the game. The same engine plays exported games (`gay bundle
--web`) and runs the [scene editor](../docs/editor.md) in the browser.

```bash
scripts/build-web.sh          # both below, installing the wasm tools when missing
scripts/build-web.sh engine   # the engine's module (web/engine): YS runtime, wgpu renderer, particles
scripts/build-web.sh physics  # needed by games that use physics (tumble, dominoes)
python3 web/serve.py          # then open http://localhost:8000/web/edit.html#pong
web/build-artifact.sh         # bundles everything into out/artifact/ for static hosting
web/build-artifact.sh --site  # out/site-repl/, the project website's /repl/: the studio
                              # (edit.html) as its index.html
# http://localhost:8000/web/edit.html#pong is the studio: the scene editor as a whole page (docs/editor.md)
# http://localhost:8000/web/sketch.html is the sketch: one main.ys beside its game (docs/commands.md)
# http://localhost:8000/web/play.html#pong is the player alone, the page `gay bundle --web` ships
```

The JS is plain ES modules with no build step. The core files (`engine.js`, `audio.js`,
`audio-bus.js`, `host.js`, `video.js`) are type-checked from their JSDoc with
`tsc -p web/jsconfig.json` (`npm install -g typescript@7`; the web-types step of `cargo xtask
check`). A file opts in with `// @ts-check` on its first line and a place in the jsconfig's
`files`. A field set outside the constructor (by `??=`, another file or the page) is declared
there with its `@type`.

[ENGINE.md](ENGINE.md) maps `engine.js` onto the desktop's code part by part, and
`web/parity.test.mjs` checks that the two play the example recordings to the same state.

The pages run on ysc, the engine's own YS runtime (`web/ysc.js`): the prelude loads in
under half a second, ticks take a fraction of a millisecond, and it runs on the page
with no worker, in any current browser.

Until 0.3.0 a page could also run on ys.wasm (libys's WASI build, in a Web Worker) with
`?runtime=libys`; that was removed, and the parameter now only logs a warning.
`serve.py` sends COOP/COEP headers (`--plain` leaves them out).

## What you get

- **The studio** (`edit.html`, `web/edit.js`): the scene editor game (`editor/`, the same
  YS as `gay edit`) as a whole page, with its Code tool, Console, Log and a **Games**
  dialog (`editor/src/27-studio.ys`). The page only finds the game's files (serve.py's
  `/fs/`, else a `web/project.js` Project with edits in IndexedDB), and does what only it
  can when the editor asks with `to-host` (open another game, copies, zips, the file
  picker), answering in `input.from-host` (`Game.onToHost`, `Game.toPage`). See
  [the editor's docs](../docs/editor.md#in-the-browser).
- **The sketch** (`sketch.html`, `web/sketch.js`): `examples/sketch/main.ys`, a YS app that edits one
  `main.ys` beside the running game. The page only starts it, passes the code from a
  `#code=` link (deflate-raw, base64url) as `env.sketch.code`, and on its Share ask
  (`to-host {"sketch" "share"}`) writes the address and copies the link. Its files (assets the
  player adds, `play/assets/`) are a siteless Project kept in IndexedDB (`ProjectFolder`), and
  the hosted game finds them as blob: URLs (`hostFileUrls`).
- **Sound.** `sound` and `music` effects play through WebAudio (`web/audio.js`),
  by the desktop's rules (`crates/gay-formats/src/audio_rules.rs`, in the engine's wasm module).
  Browsers only allow audio after a click or key press on the page, so sounds
  before that are dropped, and music and loops start on the first press.
- **Online play.** The player page joins a room on a relay (`gay-server run examples/server/relay`) with
  `play.html?net=ws://HOST:7878/ROOM#pong` (`&players=N&delay=N` for the first player in the room; `&netcode=rollback` plays rollback whatever the
  game's `netcode` config says, for tests).
  The protocol is the desktop's own code: `crates/gay-formats/src/netcode.rs` and `crates/gay-formats/src/wire.rs`, compiled into the
  engine's module (`web/engine/src/net.rs`); `web/net.js` only holds the sockets and localStorage,
  so browser and desktop players can share a room. See `docs/multiplayer.md`.
- **Games.** `hello` is the smallest game. The studio opens `#name` or `?game=name`. `delve` and `pong` play fully. `glow` and `pixels` draw shaders with the wgpu renderer,
  `sparks` shows particles, `maze` tilemaps, flow fields and A*, `widgets` the UI widgets, `inspector` the UI fields and `cubes` real 3D.
  The canvas scales to the window, following the game's `scale` and `resizable` config.

## How it works

There is no ahead-of-time step. The page runs the engine's own YS compiler and runtime
(gay-ys-front and ysc, in `web/engine`'s wasm module), so hot reload and the Console behave as they do
natively.

```
page (edit.js / play.js / sketch.js, engine.js)
  update loop, input, audio, net
  wasm.js loads web/engine, one wasm module:
    ysc.js ── ysc: compile YS, keep the state, run init / update / view
    gpu.js ── wgpu renderer ◄── the view, as packed bytes
```

`web/engine` compiles the engine's own Rust (crates/gay-ys-host, crates/gay-render/src/draw/, crates/gay-render/src/gpu/,
crates/gay-formats/src/yaml_out.rs, ...) unchanged into one module of 7.6 MB (2.3 MB gzipped), which
every page loads once. Physics (`web/physics`) is a second module that only games
using it load.

- `ysc.js` loads the ysc wasm module once per page; every game on it (the editor and
  each game it hosts) is its own instance, with its own names. `eval(source)` compiles
  and evaluates YS, and `call(name, ...args)` calls a function directly, which is what
  the per-tick calls (`engine-start`, `engine-tick`, from `crates/gay-core/src/driver.ys`) use. The state
  stays in the runtime between ticks, so only the input goes in and only the view and
  effects come out. `game.getState()` fetches the state.
- `play.html` runs a game on the desktop's own `Game` (`crates/gay-core/src/game/`, exported as
  `WebGame`): `core-game.js` hands it the game's files and each update's input, and `engine.js`
  does the drawing, the sound, the input and the storage around it. `?core=0` goes back to
  `engine.js`'s own flow, which the studio, the sketch and sandboxed frames still use
  ([ENGINE.md](ENGINE.md)).
- `engine.js`'s own flow follows `crates/gay-core/src/game/`: it loads `src/prelude.ys` (`serve.py` joins
  `crates/gay-core/prelude/*.ys` into it) + `main.ys` + `crates/gay-core/src/driver.ys` into the runtime, then drives
  `init`, `update` and `view`. A tick that runs past 5 s stops with an error instead of
  freezing the tab. The rules it shares with the desktop come from `src/` in
  `web/engine` (`rules.rs`): the engine version and file formats, config `requires:`,
  joining the game's files and naming the file and line of an error, save slots, and
  plugin manifests with config `plugins:`.
- The view reaches the wgpu renderer as packed bytes (`crates/gay-render/src/packed.rs`) that it reads in
  place; editors that read the view in JS (hosted games' viewports) get JSON instead.
- `fs` effects (`fs.js`, see `docs/prelude/fs.md`) work in the game's folder through
  `serve.py`'s `/fs/` endpoints (GET, PUT and POST under `examples/games/`, on 127.0.0.1 only),
  in a folder picked with the File System Access API (`game.useFolder(...)`), or in
  memory when neither is there. What they do is decided by the desktop's own code,
  `crates/gay-core/src/fs_check.rs` compiled into `web/engine` (`web/engine/src/fs.rs`: path checks,
  `user://` routing, the YAML and JSON a write puts down, answers, errors, watches);
  `fs.js` only stores the files. `node web/fs.test.mjs` runs an in-memory folder
  through it.
- Input: an update can take longer here than a click or a key tap, so `engine.js`
  holds a release back until an update has seen its press (`Game.edge`): each press
  gets an update with the button down, and quick presses of one key (four
  Backspaces) land in as many updates instead of one. `node web/input.test.mjs`
  checks this; `NODE_PATH=$(npm root -g) node web/input.e2e.mjs` checks it in
  Chromium with Playwright, on the inputs game and the editor (about a minute).

## Numbers

On ysc the prelude loads in under half a second, a hot reload is about as fast, and most
games' ticks take a fraction of a millisecond. With the swarm probe (1000 moving
entities, headless Chromium on WebGL2 in a cloud container) a step takes about 2 ms and a
draw about 1.5 ms. [docs/performance.md](../docs/performance.md) has the details.

## Rendering

The engine's module (`web/engine`) holds the engine's own renderer (`crates/gay-render/src/gpu/`,
`crates/gay-render/src/draw/` and `crates/gay-render/src/fonts.rs`, unchanged), built for `wasm32-unknown-unknown`. The page then draws
what the desktop engine draws: `defshader` shaders, the bitmap font, TTF text,
sprites and the error overlay. It uses WebGPU where the browser has it and WebGL2
otherwise. The renderer asks for `assets/<file>` as it meets them, and the page
fetches them and draws again.

```bash
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked   # the version in web/engine/Cargo.lock
scripts/build-web.sh engine                                 # writes web/engine/pkg/ (7.6 MB, 2.3 MB gzipped)
```

It is the page's only renderer: a browser with neither WebGPU
nor WebGL2 (or a page whose `web/engine` isn't built) shows a message saying so
(`gpu.js` `showNoRenderer`) instead of a game. The browser console says which renderer is in
use and, on WebGL2, why WebGPU isn't: the browser has none, offers no adapter (a blocked
GPU or driver), or its device was lost while the renderer showed its first two frames (it
checks before settling on WebGPU). A device lost later in a game stops the drawing with a
log line, and the tab's next load starts on WebGL2. `?renderer=webgpu` or `webgl` in the
URL picks one; `webgpu` shows the message rather than falling back. Picks
(`crates/gay-render/src/draw/`), font metrics (`fontMetrics`, from `crates/gay-render/src/fonts.rs`) and packed views
(`unpackView`) also come from the module, so the page has no JS copy of them. A page
can't list a folder, so it loads only the TTF fonts listed in `config()` under `fonts:`.
`?offscreen` makes the wgpu renderer draw into a texture instead of the canvas, so
nothing shows: it is for tests where the browser can't show WebGPU (the cloud container's
Chromium). `game.renderer.capture()` then `await game.renderer.takePixels()` reads a
frame back from the GPU as `{width, height, data}` (RGBA); `web/render.e2e.mjs` uses
both to check that every game draws the same on WebGPU as on WebGL2, and that the
page falls back to WebGL2 when WebGPU fails.

**Resolution.** Like the desktop engine in its window, the wgpu renderer draws at the
screen's resolution: the canvas's drawing buffer is its CSS size times
`devicePixelRatio`, and the game's logical canvas is placed in it by `scale` (fit,
integer or stretch). So TTF text, CRT scanlines and shapes stay sharp at any size,
and integer zoom is a whole number of *device* pixels per game pixel. Mouse positions
still arrive in game coordinates. When the browser draws on the CPU (SwiftShader or
llvmpipe: no GPU, or a blocked one, as in headless Chromium in a container), every
extra pixel costs frame rate (typeset at 2x: 57 fps at game size, 13 at screen size),
so the page draws at the game's size there and lets the browser scale it up.
`?res=native` or `?res=game` in the URL overrides that.

## Physics

`web/physics` builds the engine's physics (`crates/gay-physics`, Rapier 2D and 3D) for
`wasm32-unknown-unknown` with the same wasm-bindgen as the renderer. The game core on
`play.html` has the same code inside; `engine.js`'s own flow
loads this module the first time a game returns a `physics` effect, steps it before each
update and applies the effects after, as `crates/gay-core/src/game/` does. Rapier runs with
enhanced-determinism, so a game gives the same bodies in the browser as on the
desktop: `examples/games/tumble` ends 120 ticks bit for bit equal to `gay shot`.
The build is 3.1 MB (about 1 MB gzipped). Without it, a game that uses physics
stops with an error.

## Hosted games

`host.js` is the browser's `crates/gay/src/host.rs`. A game's `game` effects open other
games (see `docs/prelude/host.md`), each in its own ysc instance. Each one runs as a headless `Game` (`headless: true`: no canvas, no saves to
`localStorage`, no title or fullscreen). Hosted games advance inside the
hosting game's updates, as on the desktop, and never stall them: each game's
requests run in a promise chain of its own that the host doesn't wait for, so
a game that is loading or stuck in a loop only stops itself (closing it ends it;
restarting it starts a new one). Their views reach the wgpu renderer
through `Renderer.setHosted`, and their assets are fetched from their own
folders: the renderer asks for them by scoped name, and `host.js` turns that
name into the URL. Where each `viewport` lands and what a hosted game gets of
its host's input (keys, the mouse in its own canvas, touches, input gathered
while it was busy) is the desktop's code, `crates/gay-render/src/draw/` and `crates/gay-render/src/host_input.rs`,
in the engine's module (`web/engine/src/host.rs`); it reads a packed view as it
is. Folders in
`open` effects start at the folder that holds `examples/games/`. `examples/games/studio` is the
sample.

## Not done yet

- No recording or replay.
- Error positions are only remapped for YAML parse errors, as natively.
