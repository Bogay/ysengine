# engine.js: what it holds and where each part goes

`web/engine.js` is the browser's game engine: one `Game` class of about 3,050 lines and 560
lines of helpers around it. It follows the desktop's flow by hand. The desktop's flow lives in
`crates/gay-core/src/game/` (the `Game` every platform shares) and in the binary's shell
(`crates/gay/src/app/`, `host.rs`, `network/`). This page maps one onto the other, for the work
that moves the browser onto `gay-core`.

The rule for that work: Rust decides, the browser only does IO.

`web/parity.test.mjs` is the yardstick. It plays the example games' recordings on the browser
engine and on the desktop and compares the states they end in.

## The parts

Line numbers are from main at the commit that added this page (3,612 lines).

| Lines | Part | Size | The desktop's code | Where it goes |
| --- | --- | ---: | --- | --- |
| 1-390 | Key and button names, cursors, `attachInput` and `attachIme` (DOM listeners), the physics loader, locale and effect helpers, rollback helpers | 390 | `gay-core` `keys.rs`, `input.rs`; `gay-formats` `netcode.rs` | Listeners stay; names and rules to Rust |
| 392-544 | `Game` constructor: every field | 153 | `gay-core` `game/mod.rs` | Rust |
| 545-876 | Loading: packs, wasm plugins, sources, data, scenes, edited files | 332 | `game/open.rs`, `game/plugins.rs`, `scenes.rs`, `packs.rs` | Rust; the page fetches the files |
| 877-913 | Save slots in `localStorage` | 37 | `save.rs` | Rules to Rust; storage stays |
| 914-1282 | Load, hot reload, start, capability checks | 369 | `game/reload.rs`, `game/open.rs`, `game/tick.rs` | Rust |
| 1283-1344 | State reads, the driver call, physics step, the view | 62 | `game/state.rs`, `game/tick.rs` | Rust |
| 1345-1581 | Taking effects and routing them: load, http, source, notify, secret, open, schedule | 237 | `game/tick.rs`, `game/requests.rs`, `crates/gay/src/app/effects.rs` | Rust decides; IO commands come out |
| 1582-1771 | IME, content scale, font fallback, cursor, pointer lock, rumble, close, fullscreen, layout | 190 | `crates/gay/src/app/effects.rs`, `gay-render` `draw.rs` (scaling) | Browser calls stay; layout to Rust |
| 1772-1911 | Gamepads, building the input, the edge rule, pick answers | 140 | `gay-core` `input.rs` (`Input`), `gay-render` `draw.rs` | Rust (`Input` takes events) |
| 1912-2109 | Folders, `fs` answers, file dialogs, watches | 198 | `gay-core` `files.rs`, `fs_check.rs` | Rules are Rust already; storage stays |
| 2110-2200 | `update`, tick timing, hosted games before and after | 91 | `crates/gay/src/app/tick.rs`, `app/headless.rs` | Rust |
| 2201-2310 | Debugger, profiler and memory requests | 110 | `gay-core` `profiler.rs`, `memprof.rs` | Rust |
| 2311-2390 | Particle and shader sync, hosted picks | 80 | `crates/gay/src/app/tick.rs` | Rust |
| 2391-3059 | Online play: joining, the lobby, lockstep ticks, rollback, desync reports, rejoin | 669 | `crates/gay/src/app/online.rs`, `app/netplay.rs`, `network/net.rs`, `network/rollplay.rs` | Rust (a crate both shells use); sockets stay |
| 3060-3133 | The run loops (offline, online) | 74 | `crates/gay/src/app/run.rs`, `app/tick.rs` | The frame callback stays; catch-up to Rust |
| 3134-3274 | Key, mouse, touch and wheel handlers | 141 | `crates/gay/src/app/events.rs`, `gay-core` `input.rs` | Thin handlers stay; they feed `Input` |
| 3275-3443 | Fonts, languages, drawing a frame, lost GPU | 169 | `gay-render`, `crates/gay/src/app/tick.rs` | Rust; font fetch stays |
| 3444-3612 | Pack redirects, overlays, scene diff and merge, source order, plugin setup | 169 | `gay-core` `pack_override.rs`, `scenes.rs`, `plugin_sources.rs` | Rust |

About 2,700 of the 3,612 lines are a second copy of logic the desktop has. About 900 are
browser calls and stay, in a thinner file.

## The other files

| File | Lines | What it holds | Verdict |
| --- | ---: | --- | --- |
| `host.js` | 732 | Hosted games as more YS instances in the page, viewports, slow and stuck checks | Rules move with hosted games; the desktop runs them as child processes (`gay host`), so the browser needs an in-process host built on the same requests |
| `fs.js` | 685 | Folder kinds (memory, server, OPFS, picked), watches, dialogs | Stays: storage IO; its checks are Rust already (`fsCheck`) |
| `net.js` | 622 | Sockets (WebSocket, WebTransport), reconnect, lobby client | Sockets stay; the session logic moves |
| `game-packs.js` | 491 | Fetching, checking and keeping game packs | Fetch and storage stay; checks are Rust (`pack_check`) |
| `perf.js` | 101 | The F1 overlay's keys, the performance record, and what both need from the page | Stays, over the Rust `gay_ys_host::overlay` |
| `pace.js` | 74 | When the loop draws: no frame before the browser has shown the last one | Stays: animation frames |
| `desk.js` | 419 | A game's other windows as frames and popups | Stays: DOM |
| `secrets.js` | 404 | Sealed secrets, passkeys | Stays: WebCrypto, IndexedDB |
| `audio.js`, `audio-bus.js` | 731 | Web Audio playback of the mixer's commands, buses | Stays: Web Audio |
| `http.js` | 293 | `fetch`, streaming into `HttpDownload` | Stays: fetch |
| `remote.js`, `video.js`, `notify.js`, `pack-store.js`, `project*.js`, `picked.js`, `zip.js` | about 1,360 | Remote play link, video frames, notifications, kept packs, projects | Stay: browser APIs |
| `ysc.js`, `ys.js`, `wasm.js`, `gpu.js` | 406 | Loading the wasm module, the YS handle, the renderer pick | Shrink into one loader |
| `play.js`, `edit.js`, `sketch.js` | 595 | The pages | Stay: page UI |
| `vendor/js-yaml.mjs` | vendored | YAML parsing, used only by `engine.js` | Goes when loading runs in Rust |

## What the desktop's core needs before the browser can use it

The pages use helpers from `gay-core` today (`fs_check`, `pack_override`, `capabilities`,
`videos`, ...), not its `Game`. Three things in the core assume a desktop.

- **Files are read at once.** `Platform`'s `Disk` answers `read` and `list` directly
  (`crates/gay-core/src/platform.rs`). The page has to fetch a game's sources, scenes and data
  before it opens the game, and hand them over as a disk in memory (`WebFiles`), as `Overlay`
  does for hosted games.
- **The `fs` effect writes with `std::fs`.** `crates/gay-core/src/files.rs` does the file
  operations in place. Browser storage (OPFS, a picked folder) answers later, so the
  operations need a seam: the core checks and names the operation, the platform carries it
  out and answers in a later update. The checks (`fs_check.rs`) are shared already.
- **Hosted games are child processes.** `crates/gay/src/host.rs` starts `gay host` and talks
  JSON lines to it. A page has no processes: the browser needs the same requests answered by
  `Game`s in the same wasm module, under the call limit that guards against endless loops.

`http` already has the seam (`gay_http::Transport`), and so have notifications and dialogs
(`Platform::notifier`, `Platform::dialog`). `Game::update` is one plain call that returns the
effects the shell has to carry out.

## The core in the wasm module

`web/engine/src/game.rs` exports the core's `Game` as `WebGame`. The page hands over the game's
folder as bytes (`WebFiles`), opens the game and calls `update` once per update with the input as
JSON text; the effects left for the page come back as JSON text. It touches no browser API, so it
runs in Node as it does on a page.

```js
const m = await loadEngine();
const files = new m.WebFiles();
files.add('main.ys', bytes);
const game = m.WebGame.open(files, 1, '');
const fx = JSON.parse(game.update(JSON.stringify({ dt: 1 / 60 })));
```

`play.html` runs the game on it (`web/core-game.js`, a `Game` whose load, start, update
and state go to `WebGame`). `play.html?core=0` runs it on `engine.js`'s own flow, the way back until
that flow is deleted, one release after the core became the page's default. The studio
(`edit.html`) and the sketch are the same. A sandboxed frame (`frame.html`) has no way back: its game runs
on the core, which holds the allow list itself (`WebGame.sandbox`, `crates/gay-core/src/sandbox.rs`), set
before the game loads. The input, the drawing, the sounds and the save slots' storage are
still `engine.js`'s code. `web/parity.test.mjs` plays the recordings on `WebGame`, and
`web/core.e2e.mjs` compares the two pages in a browser: the same state and the same frame after
the same events.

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

A game that hosts games gets them from the page, as a desktop game gets them from its shell. Its
`game` effects come back from `update` (init's from `initGames`), `web/host.js` carries them
out, and `input.games` says how each hosted game is. Each hosted game is a core game too: a
headless `CoreGame` (`hosted` in `web/core-game.js`) with its own `WebGame`, which `host.js` steps
on the input it routes there. Its files are the folder's with the open effect's `files`, a
studio's edits or a game package laid over them, and its host's scenes go in as the core's
overrides (`open`, `setOverrides`). The requests a host makes of it are the core's own calls, as
on the desktop (`crates/gay/src/host/child.rs`): `statePaths`, `setState`, `console`, `keep`, `recall`
and `setTimeLimit`.

The debugger and the profiler are the core's as well (`Game::debug`, `Game::profile`). `WebGame`'s
`debug` and `profile` take a request as a host's `debug` and `profile` effects give it, so
`CoreGame`'s `debugRequest` and `profileRequest` answer what engine.js's do, for the page's dev
tools, a host and a linked editor (`web/remote.js`). The frame times stay the page's own. While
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
runtime's clock and memory limit (`page_limits` in `web/engine/src/runtime.rs`), as the page's own
runtimes do: without the clock an endless loop would never stop.

What the core has to say (a refused request, a save that failed) goes to stderr on the desktop.
A module has none, so the core and the renderer write their messages with `note!` (`crates/gay-formats/src/notes.rs`),
`WebGame` keeps them, and the page puts them in its log after each call (`takeNotes`).

A pack that comes over `http` (`"as" "pack"`) is checked and kept by the page, with the code
engine.js has for it: the core hands the request over like any other, and the page's answer goes
back whole. An asset pack is mounted for the renderer (`loadPack`), a game package is kept for
`host-open-pack` (`web/game-packs.js`), one kept already answers with no download, and a
`pack-forget` effect reaches the page's keeper. While a game package comes the page says how much
has (`httpProgress`), for `input.http-progress`. The page's `?server.NAME=URL` go to the core once (`WebGame.setServers`), as
the desktop's `--server NAME=URL` do.

Videos, notifications and plugin sources are the page's to carry out as well: the core hands their
effects back (`Platform::page`), init's with `initPage`, and what they answer goes in with the
input, by the code `engine.js` has for them. `setMissing` tells the core what a config's
`requires:` can name and this page lacks. An update that no frame shows runs without `view`
(`update(input, false)`); `freshView` draws the state when something needs the view after all.

Online play runs on the core too. The connection, the lobby and the bookkeeping of lockstep and
rollback stay engine.js's and `web/net.js`'s for now (`goOnline`, `netTick`, `rollbackStep`); what
they ask of the game goes to the core, as the desktop's loop asks it (`crates/gay/src/app/online.rs`).
`setOnline` gives the next start its `env.net` and `env.lobby` and no save slots. A lockstep
tick is an `update` on every player's input. Rollback keeps frames with `snap`, goes back with
`load`, runs a tick without view with `advance` and draws once with `render`; the physics world,
the tick rate and the locale are part of a frame inside the core. The desync check reads
`stateHash`, `frameHash` and `hashedState`, and a rollback tick's `save` waits for `commitSaves`
when the tick is settled. engine.js reaches these through the names it calls on its YS runtime
(`coreOnline` in `web/core-game.js`). A rollback game's `http` effects are dropped in the browser,
on both pages; the desktop sends the ones of the player they name.

Physics runs inside the core (it holds `gay-physics`), so the module links Rapier: 9.0 MB
gzipped with `WebGame`, 6.6 MB before. The separate `web/physics` module (1.15 MB gzipped) and
the YS runtime's own exports stay for the pages that run on `engine.js`'s flow.

## Tests

```bash
scripts/build-web.sh engine physics
cargo build --release
node web/parity.test.mjs
```

`web/parity.test.mjs` runs in the `web-unit` step of `cargo xtask check`. Its `GAMES` list
names the recordings and, per game, the state paths that differ today. `web/core.e2e.mjs` needs
Playwright and runs in the `web-core` step of `cargo xtask check --full`
(`NODE_PATH=$(npm root -g) node web/core.e2e.mjs`).
