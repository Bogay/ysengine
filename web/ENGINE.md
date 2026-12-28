# The browser engine: the page and the game core

A game in the browser is a `CoreGame` (`web/core-game.js`), which extends `Game` (`web/engine.js`).
The game itself (loading, `init`, `update`, `view`, physics, hot reload, the debugger) runs on the
desktop's own `Game` (`crates/gay-core/src/game/`) in the engine's wasm module. The page around it
is JavaScript: input, sound, drawing, files, storage and online play. This page says which part is
where, for the work that moves more of the page into Rust.

The rule for that work: Rust decides, the browser only does IO.

`web/parity.test.mjs` is the yardstick. It plays the example games' recordings in the browser's
module and on the desktop and compares the states they end in.

## What engine.js holds

| Part | The desktop's code |
| --- | --- |
| Key and button names, cursors, `attachInput` and `attachIme` (DOM listeners) | `gay-core` `keys.rs`, `input.rs` |
| Gamepads, building the input, a press quicker than an update (`Game.edge`), touches | `gay-core` `input.rs` (`Input`) |
| The run loops, offline and online: when a tick is due, catching up | `crates/gay/src/app/run.rs`, `app/tick.rs` |
| Carrying out the effects the core left for the page (`effect`) | `crates/gay/src/app/effects.rs` |
| Fetching the game's files, scenes and data for the page's own readers (assets, `fs`, a linked editor) | `gay-core` `scenes.rs`, `packs.rs` |
| Folders, `fs` answers, file dialogs, watches | `gay-core` `files.rs`, `fs_check.rs` |
| Online play: joining, the lobby, lockstep ticks, rollback, desync reports, rejoining | `crates/gay/src/app/online.rs`, `app/netplay.rs`, `network/` |
| Layout and scaling, the IME, pointer lock, fullscreen, rumble | `crates/gay/src/app/effects.rs`, `gay-render` `draw.rs` |
| Fonts and assets for the renderer, drawing a frame, a lost GPU | `gay-render`, `crates/gay/src/app/tick.rs` |

## The other files

| File | Lines | What it holds | Verdict |
| --- | ---: | --- | --- |
| `host.js` | 700 | Hosted games as more `CoreGame`s in the page, viewports, slow and stuck checks | Rules move with hosted games; the desktop runs them as child processes (`gay host`) |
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
| `core-game.js` | 640 | The game on the core: files in, input in, view and effects out | Stays: the seam between the page and the core |
| `wasm.js`, `gpu.js` | 200 | Loading the wasm module, the renderer pick | Stay |
| `play.js`, `edit.js`, `sketch.js` | 595 | The pages | Stay: page UI |
| `vendor/js-yaml.mjs` | vendored | YAML parsing, used only by `engine.js` | Goes when the page's own readers use the core's |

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

Every page's game runs on it: `play.html`, the studio (`edit.html`), the sketch (`sketch.html`) and a
sandboxed frame (`frame.html`), where the core holds the allow list itself (`WebGame.sandbox`,
`crates/gay-core/src/sandbox.rs`), set before the game loads. `web/parity.test.mjs` plays the recordings
on `WebGame`, and `web/core.e2e.mjs` drives `play.html` in a browser and compares its state with
the desktop's on the same inputs.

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
`CoreGame`'s `debugRequest` and `profileRequest` serve the page's dev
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
runtime's clock and memory limit (`page_limits` in `web/engine/src/runtime.rs`): without the clock an endless loop would never stop.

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
when the tick is settled. A rollback game's `http` effects are dropped in the browser;
the desktop sends the ones of the player they name.

Physics runs inside the core (it holds `gay-physics`), so the module links Rapier: 9.0 MB
gzipped with `WebGame`, 6.6 MB before.

## Tests

```bash
scripts/build-web.sh engine
cargo build --release
node web/parity.test.mjs
```

`web/parity.test.mjs` runs in the `web-unit` step of `cargo xtask check`. Its `GAMES` list
names the recordings and, per game, the state paths that differ today. `web/core.e2e.mjs` needs
Playwright and runs in the `web-core` step of `cargo xtask check --full`
(`NODE_PATH=$(npm root -g) node web/core.e2e.mjs`).
