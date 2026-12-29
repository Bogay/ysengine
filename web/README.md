# The browser engine and studio

Run GAY Engine games in a browser tab, and edit them in the studio (the scene editor as a
page) with the game running beside it, its Console running YS inside the game. The same engine plays exported games (`gay bundle
--web`) and runs the [scene editor](../docs/editor.md) in the browser.

```bash
scripts/build-web.sh          # the engine's module (web/engine), installing the wasm tools when missing
python3 web/serve.py          # then open http://localhost:8000/web/edit.html#pong
web/build-artifact.sh         # bundles everything into out/artifact/ for static hosting
web/build-artifact.sh --site  # out/site-repl/, the project website's /repl/: the studio
                              # (edit.html) as its index.html
# http://localhost:8000/web/edit.html#pong is the studio: the scene editor as a whole page (docs/editor.md)
# http://localhost:8000/web/sketch.html is the sketch: one main.ys beside its game (docs/commands.md)
# http://localhost:8000/web/play.html#pong is the player alone, the page `gay bundle --web` ships
```

The JS is plain ES modules with no build step. The files that `web/jsconfig.json` lists are
type-checked from their JSDoc with `tsc -p web/jsconfig.json` (`npm install -g typescript@7`; the web-types step of `cargo xtask
check`). A file opts in with `// @ts-check` on its first line and a place in the jsconfig's
`files`. A field set outside the constructor (by `??=`, another file or the page) is declared
there with its `@type`.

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

Rust decides, the browser only does IO. A rule both sides need is in a Rust crate that the desktop
and the page compile; the JavaScript here has what only a browser can do.

There is no ahead-of-time step. The page runs the engine's own YS compiler and runtime (gay-ys-front
and gay-ys, in `web/engine`'s wasm module), so hot reload and the Console behave as they do
natively.

```text
page (edit.js / play.js / sketch.js)
  engine.js: the loop, the browser's events, drawing, files, storage, online play
  wasm.js loads web/engine, one wasm module:
    core-game.js ── the game core: compile YS, keep the state, run init / update / view
    gpu.js ──────── wgpu renderer ◄── the view, as packed bytes
```

`web/engine` compiles the engine's own crates unchanged into one module, which every page loads
once.

- A game is a `CoreGame` (`web/core-game.js`), which extends `Game` (`web/engine.js`). It runs on the
  desktop's own `Game` (`crates/gay-core/src/game/`), which `web/engine/src/game.rs` exports as
  `WebGame`. Every game on the page (the editor and each game it hosts) has its own core in the one
  module.
- The state stays in the module between ticks, so only the input goes in and only the view and the
  effects come out; `game.getState()` fetches the state. A tick that runs past 5 s stops with an
  error instead of freezing the tab.
- `WebGame` touches no browser API, so it runs in Node as it does on a page:

```js
const m = await loadEngine();
const files = new m.WebFiles();
files.add('main.ys', bytes);
const game = m.WebGame.open(files, 1, '');
const fx = JSON.parse(game.update(JSON.stringify({ dt: 1 / 60 })));
```

### What the page does

The left side is JavaScript; the right side is the Rust that decides for it.

| In the page | The rules |
| --- | --- |
| `engine.js`: the browser's key, mouse, touch, gamepad and IME events | `crates/gay-core/src/input.rs`, through `web/engine/src/input.rs` |
| `engine.js`, `pace.js`: waiting for the next tick and for the screen | `crates/gay-shell/src/clock.rs` and `refresh.rs`, through `web/engine/src/shell.rs` |
| `effects.js`: carrying out a title, a cursor, a rumble and the like | `crates/gay-shell/src/effects.rs` |
| `engine.js`, `net.js`: online play: the sockets, the lobby, the bookkeeping of lockstep and rollback | `crates/gay-formats/src/netcode.rs` and `wire.rs`, through `web/engine/src/net.rs` |
| `fs.js`, `picked.js`: folders, file dialogs, watches | `crates/gay-core/src/fs_check.rs`, through `web/engine/src/fs.rs` |
| `engine.js`, `gpu.js`, `fallback-font.js`: fetching assets and fonts, sizing the canvas, starting the renderer | `crates/gay-render`, through `web/engine/src/render.rs` |
| `http.js`: `fetch` | `crates/gay-http/src/lib.rs` |
| `audio.js`, `audio-bus.js`, `audio-tap.js`: Web Audio | `crates/gay-formats/src/audio_rules.rs` and `audio_buses.rs` |
| `video.js`: hidden `<video>` elements | `crates/gay-core/src/videos.rs` |
| `host.js`, `host-meshes.js`: hosted games | `crates/gay-render/src/host_input.rs`; the desktop's side is `crates/gay/src/host.rs` |
| `desk.js`: a game's other windows, as frames and popups | `desk.js` has its own checks, after `crates/gay-desktop/src/desk.rs` |
| `game-packs.js`, `pack-store.js`: fetching and keeping packs | `crates/gay-core/src/pack_check.rs` |
| `windows.js`, `sandbox.js`, `window-store.js`, `frame.js`: other people's games in a sandboxed frame ([docs/frame.md](../docs/frame.md)) | `crates/gay-core/src/sandbox.rs` |
| `secrets.js`: sealed secrets and passkeys (WebCrypto, IndexedDB) | `crates/gay-http/src/lib.rs` fills the headers |
| `perf.js`, `report.js`: the F1 overlay, the performance record, what a bug report says | `crates/gay-ys-host/src/overlay.rs` |
| `remote.js`: the link to an editor on another machine | The protocol is in `crates/gay/src/remote/mod.rs` |
| `project.js`, `project-folder.js`, `zip.js`: the studio's and the sketch's projects | None: only the browser has them |

### What the page and the core tell each other

The page hands over the game's folder as bytes (`WebFiles`), opens the game and calls `update` once
per update with the input as JSON text; the effects left for the page come back as JSON text. In a
sandboxed frame (`frame.html`) the core holds the allow list itself (`WebGame.sandbox`), set before
the game loads.

An `http` request stays the core's from the effect to the answer: it checks the request, counts
how many are out and puts the answer in a later input, as on the desktop. The page is only its
transport. After each update it takes the checked requests (`takeHttp`), sends each with
`web/http.js`'s `send` and hands the answer back (`httpDone`). `setLive(true)` turns sending on;
a game opens with it off, as a replay wants.

An `fs` request is the page's to carry out, since its folders are the browser's storage. The
core queues what the game asked, as on the desktop; `takeFs` hands the requests to the page, and
`engine.js`'s `answerFs` (`web/fs.js`, whose checks are the core's own) puts the answers in a
later input's `fs`, which the core passes on as it does a recording's.

A `pick` is answered by the renderer, which the page holds: `takePicks` hands the effects over and
`engine.js`'s `answerPicks` puts the answer in the next input's `picks`.

The secrets are the page's to keep (`web/secrets.js`, sealed in its storage) and the core's to
use. The core's store asks for them the first time a request names one (`secretsWanted`), which is
when a passkey would ask the player; the request waits until the page answers
(`secretsOpened`), and the core fills the header as the request leaves. What a `secret` effect
sets comes out with `takeSecrets` for the page to keep.

The debugger and the profiler are the core's as well (`Game::debug`, `Game::profile`). `WebGame`'s
`debug` and `profile` take a request as a host's `debug` and `profile` effects give it, so
`CoreGame`'s `debugRequest` and `profileRequest` serve the page's dev
tools, a host and a linked editor (`web/remote.js`). The frame times are the page's own. While
the debugger has the game stopped, an update does nothing.

A hot reload is the core's own (`Game::poll_reload`, the one `gay run` does when a file changes).
The page hands over the game's folder as it is now (`WebGame.reload`), the core compiles what
changed and keeps the state, and a changed scene file reaches the game as its next input's
`scene-edit`. A disk tells the core what changed by each file's time; the page's files carry the
count of the load that last changed their bytes instead. `load(text)` reloads, for the page's
game and a hosted one; `load(text, { keepState: false })` opens the game again.

A few things the page reads are the core's to say. `env.platform` comes from the platform
(`Platform::name`: "web" for the page, "desktop" for the binary). A `tick-rate` effect changes the
rate inside the core, and the page's loop follows `tickRate`. A turn-based game's `load` waits for
an input that nothing else would bring, so the page asks `loadWaiting` and updates for it. Init's
meshes come out with `takeInitMeshes`, so the first frame has them. `WebGame.open` sets the YS
runtime's clock and memory limit (`page_limits` in `web/engine/src/runtime.rs`): without the clock
an endless loop would never stop.

What the core has to say (a refused request, a save that failed) goes to stderr on the desktop. A
module has none, so the core and the renderer write their messages with `note!`
(`crates/gay-formats/src/notes.rs`), `WebGame` keeps them, and the page puts them in its log after
each call (`takeNotes`).

A pack that comes over `http` (`"as" "pack"`) is checked and kept by the page, with `engine.js`'s
code: the core hands the request over like any other, and the page's answer goes back whole. An
asset pack is mounted for the renderer (`loadPack`), a game package is kept for `host-open-pack`
(`web/game-packs.js`), one kept already answers with no download, and a `pack-forget` effect reaches
the page's keeper. While a game package comes the page says how much has (`httpProgress`), for
`input.http-progress`. The page's `?server.NAME=URL` go to the core once (`WebGame.setServers`), as
the desktop's `--server NAME=URL` do.

Videos, notifications and plugin sources are the page's to carry out as well: the core hands their
effects back (`Platform::page`), init's with `initPage`, and what they answer goes in with the
input. `setMissing` tells the core what a config's `requires:` can name and this page lacks. An
update that no frame shows runs without `view` (`update(input, false)`); `freshView` draws the state
when something needs the view after all.

Online play runs on the core too. The connection, the lobby and the bookkeeping of lockstep and
rollback are in `engine.js` and `web/net.js` (`goOnline`, `netTick`, `rollbackStep`); what
they ask of the game goes to the core, as the desktop's loop asks it (`crates/gay/src/app/online.rs`).
`setOnline` gives the next start its `env.net` and `env.lobby` and no save slots. A lockstep
tick is an `update` on every player's input. Rollback keeps frames with `snap`, goes back with
`load`, runs a tick without view with `advance` and draws once with `render`; the physics world,
the tick rate and the locale are part of a frame inside the core. The desync check reads
`stateHash`, `frameHash` and `hashedState`, and what a rollback tick must not do on a guess
(a `save`, an `http` request, a new title) waits for `commit`, when the tick is settled.

## Files

`fs` effects ([docs/prelude/fs.md](../docs/prelude/fs.md)) work in the game's folder through
`serve.py`'s `/fs/` endpoints (GET, PUT and POST under `examples/games/`, on 127.0.0.1 only), in a
folder picked with the File System Access API (`game.useFolder(...)`), or in memory when neither is
there. What they do is decided by `crates/gay-core/src/fs_check.rs`: path checks, `user://` routing,
the YAML and JSON a write puts down, answers, errors, watches. `fs.js` only stores the files.

## Input

An update can take longer here than a click or a key tap. The input rules
(`crates/gay-core/src/input.rs`, the same in a window) hold a release back until an update has seen
its press: each press gets an update with the button down, and quick presses of one key (four
Backspaces) land in as many updates instead of one.

## Rendering

The engine's module (`web/engine`) holds the engine's own renderer (`crates/gay-render/src/gpu/`,
`crates/gay-render/src/draw/` and `crates/gay-render/src/fonts.rs`, unchanged), built for
`wasm32-unknown-unknown`. The page draws what the desktop engine draws: `defshader` shaders, the
bitmap font, TTF text, sprites and the error overlay. It uses WebGPU where the browser has it and
WebGL2 otherwise. The renderer asks for `assets/<file>` as it meets them, and the page fetches them
and draws again.

```bash
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked   # the version in web/engine/Cargo.lock
scripts/build-web.sh engine                                 # writes web/engine/pkg/
```

It is the page's only renderer: a browser with neither WebGPU nor WebGL2 (or a page whose
`web/engine` isn't built) shows a message saying so (`gpu.js` `showNoRenderer`) instead of a game.
The browser console says which renderer is in use and, on WebGL2, why WebGPU isn't: the browser has
none, offers no adapter (a blocked GPU or driver), or its device was lost while the renderer showed
its first two frames (it checks before settling on WebGPU). A device lost later in a game stops the
drawing with a log line, and the tab's next load starts on WebGL2. `?renderer=webgpu` or `webgl` in
the URL picks one; `webgpu` shows the message rather than falling back. Picks
(`crates/gay-render/src/draw/`) and packed views (`unpackView`) also come from the module, so the
page has no JS copy of them. The view reaches the renderer as packed bytes
(`crates/gay-render/src/packed.rs`) that it reads in place; editors that read the view in JS (hosted
games' viewports) get JSON instead. A page can't list a folder, so it loads only the TTF fonts
listed in `config()` under `fonts:`. `?offscreen` makes the wgpu renderer draw into a texture
instead of the canvas, so nothing shows: it is for tests where the browser can't show WebGPU (the
cloud container's Chromium). `game.renderer.capture()` then `await game.renderer.takePixels()` reads
a frame back from the GPU as `{width, height, data}` (RGBA); `web/render.e2e.ys` uses both to check
that every game draws the same on WebGPU as on WebGL2, and that the page falls back to WebGL2 when
WebGPU fails.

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

The engine's physics (`crates/gay-physics`, Rapier 2D and 3D) is inside the game core in the
engine's module, and runs with enhanced-determinism, so a game gives the same bodies in the
browser as on the desktop: `examples/games/tumble` ends 120 ticks bit for bit equal to `gay shot`.

## Hosted games

A game's `game` effects open other games ([docs/prelude/host.md](../docs/prelude/host.md)), and
`host.js` is the browser's `crates/gay/src/host.rs`. The hosting game's `game` effects come back
from `update` (init's from `initGames`), `web/host.js` carries them out, and `input.games` says how
each hosted game is. Each hosted game is a core game too: a headless `CoreGame` (`hosted` in
`web/core-game.js`) with its own `WebGame`, which `host.js` steps on the input it routes there. Its
files are the folder's with the open effect's `files`, a studio's edits or a game package laid over
them, and its host's scenes go in as the core's overrides (`open`, `setOverrides`). The requests a
host makes of it are the core's own calls, as on the desktop (`crates/gay/src/host/child.rs`):
`statePaths`, `setState`, `console`, `keep`, `recall` and `setTimeLimit`.

A hosted game has no canvas, no saves in `localStorage`, no title and no fullscreen (`headless:
true`). Hosted games advance inside the hosting game's updates, as on the desktop, and never stall
them: each game's requests run in a promise chain of its own that the host doesn't wait for, so a
game that is loading or stuck in a loop only stops itself (closing it ends it; restarting it starts
a new one). Their views reach the wgpu renderer through `Renderer.setHosted`, and their assets are
fetched from their own folders: the renderer asks for them by scoped name, and `host.js` turns that
name into the URL. Where each `viewport` lands and what a hosted game gets of its host's input
(keys, the mouse in its own canvas, touches, input gathered while it was busy) is the desktop's
code, `crates/gay-render/src/draw/` and `crates/gay-render/src/host_input.rs`, in the engine's
module (`web/engine/src/host.rs`); it reads a packed view as it is. Folders in `open` effects start
at the folder that holds `examples/games/`. `examples/games/studio` is the sample.

## Cost

The module is 22.6 MB, 8.2 MB gzipped, and a page loads it once.

On ysc the prelude loads in under half a second, a hot reload is about as fast, and most
games' ticks take a fraction of a millisecond. With the swarm probe (1000 moving
entities, headless Chromium on WebGL2 in a cloud container) a step takes about 2 ms and a
draw about 1.5 ms. [docs/performance.md](../docs/performance.md) has the details.

## Limits

- There is no recording or replay of a game's input.
- Error positions are only remapped for YAML parse errors, as natively.

## Tests

```bash
scripts/build-web.sh engine
cargo build --release
node web/parity.test.mjs
```

- `web/parity.test.mjs` plays the example games' recordings in the browser's module and on the
  desktop and compares the states they end in. Its `GAMES` list names the recordings and, per game,
  the state paths that differ. It skips itself without the two builds above.
- `web/*.test.mjs` run in Node, in the web-unit step of `cargo xtask check`: `web/fs.test.mjs` runs an
  in-memory folder through the `fs` rules, `web/input.test.mjs` the input.
- `web/*.e2e.mjs` need Playwright (`NODE_PATH=$(npm root -g) node web/core.e2e.mjs`), and `web/*.e2e.ys`
  need chromedriver (`gay script web/limits.e2e.ys`). `cargo xtask check --full` runs them.
  `web/core.e2e.mjs` drives `play.html` and compares its state with the desktop's on the same inputs.
