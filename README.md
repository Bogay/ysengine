# GAY Engine (Great Animated Yaml Engine)

Write 2D games entirely in [YAMLScript](https://github.com/yaml/yamlscript).
The engine is a generic Rust program (winit + wgpu) that owns the window,
input, time, rendering and side effects. A game is a folder holding
`main.ys` (plus optional `assets/`), written as pure functions in the Elm style:

```
config()             -> settings          (optional)
init(env)            -> state
update(state input)  -> state   or   fx(state effect...)
view(state)          -> [draw commands]
```

Games run on ysc, the engine's own YS runtime, built into the engine on the desktop and
compiled to wasm for the browser (see [How the engine runs YS](#how-the-engine-runs-ys)).
The state stays inside the runtime between ticks.

The same game runs in a desktop window, headless (for screenshots and tests), in a
browser tab and in the [scene editor](docs/editor.md). GAY Engine is at version 0.1:
[docs/stability.md](docs/stability.md) says what stays stable before 1.0, and
[CHANGELOG.md](CHANGELOG.md) lists every change a game author could notice. It is
developed and tested on Linux x86_64; see [Known limits](#known-limits).

**New here?** [docs/getting-started.md](docs/getting-started.md) builds a small game
from an empty folder in about ten minutes. When something doesn't start, see
[docs/troubleshooting.md](docs/troubleshooting.md).

```
┌──────────── Rust engine ─────────────┐   JSON    ┌──── main.ys ─────┐
│ winit window, keyboard/mouse/gamepad │ ────────► │ init / update    │
│ fixed-step or turn-based loop        │           │ (pure functions) │
│ wgpu 2D renderer, bitmap font        │ ◄──────── │ view → draw cmds │
│ effects, hot reload, record/replay   │           └──────────────────┘
└──────────────────────────────────────┘
```

## Quick start

```bash
cargo run --release -- run games/delve
cargo run --release -- run games/pong
```

You need a recent stable Rust (1.88 or later). On Linux you also need the
usual desktop libraries (X11 or Wayland, `libxkbcommon-x11`), a Vulkan or GL driver, and two
development packages: the ALSA headers for audio and libudev for gamepads. On Debian or Ubuntu:

```bash
sudo apt-get install -y libasound2-dev libudev-dev
```

To build without them, use `cargo build --release --no-default-features` (no sound, no
gamepads, no clipboard); add back the ones you have, as in
`--no-default-features --features audio,clipboard`.

The repo's development commands are in the [`justfile`](justfile): run `just` to list them
(`just run pong`, `just check`, `just web`, `just perf`, ...). Each recipe is a one-line call
to cargo or a script in `scripts/`, so they also work without [just](https://github.com/casey/just).

## Commands

| Command | What it does |
|---|---|
| `gay-engine --version` | Print the engine version and the file formats it reads. |
| `gay-engine run <dir> [--seed N] [--record FILE] [--mute] [--profile] [--history N] [--profile-out F.json] [--flame F.svg] [--trace F.json] [--vfx-quality Q]` | Play. `--history N` keeps N states for F2 time travel (default 600, `0` turns it off; the game's `history` config key sets the same). `--vfx-quality 0.5` draws half the [particle file](docs/prelude/particle-file.md#quality) particles. `--record` writes every input to a replay file ([replaying it in `shot`](docs/testing.md#input-recordings-run---record-shot---input)). `--mute` turns sound off. `--profile` prints [where the time went](docs/performance.md#which-functions-take-the-time---profile) and [what takes the memory](docs/performance.md#what-takes-the-memory) when the window closes; `--flame` writes a flame graph, `--trace` a timeline for Perfetto and `--profile-out` a JSON report ([docs](docs/performance.md#where-the-time-goes-call-by-call---flame-and---trace)). |
| `gay-engine run <dir> --net ws://HOST:7878/ROOM [--players N] [--delay N] [--netcode rollback] [--name N] [--meta JSON] [--watch]` (or `wss://`) | Play online with the other players in ROOM, or with `--watch`, [watch](docs/multiplayer.md#spectators) their game without a seat. `--netcode` overrides the game's [netcode](docs/multiplayer.md#rollback). `--name` and `--meta` tell the others who you are ([player meta](docs/multiplayer.md#player-meta); they work with `--relay` too). See [Online multiplayer](#online-multiplayer). |
| `gay-engine run <dir> --relay ws://HOST:7878` | Start in the relay's lobby, where the game lists open rooms and joins or opens one. See [The lobby](docs/multiplayer.md#the-lobby). |
| `gay-engine serve [--port 7878] [--host ADDR] [--token T] [--jwt-key KEY] [--rejoin-timeout 30] [--wt-port N] [--cert PEM --key PEM] [--no-wt] [--stats S] [--max-rooms 1000] [--max-connections 1024] [--max-per-ip 32] [--lag MS --jitter MS]` | Run the relay that online players connect to (WebSocket on TCP, WebTransport on UDP). It listens on every interface; with no `--token` or `--jwt-key` it warns that anyone who can reach it can join (`--host 127.0.0.1` for this machine only). `--jwt-key` turns on [player accounts](docs/multiplayer.md#player-accounts). `--rejoin-timeout` is how long a dropped player's seat is held. `--stats S` prints its rooms, seats and input-log size every S seconds. The `--max-*` options cap what it takes on at once ([limits](docs/multiplayer.md#hosting-a-relay)). `--lag` and `--jitter` delay what it sends, to [test on a slow network](docs/multiplayer.md#testing-on-a-slow-network). |
| `gay-engine token keygen \| new --id ID --name NAME --key KEY \| check TOKEN` | Make signing keys and login tokens for a relay with accounts. |
| `gay-engine edit <dir> [--editor DIR] [--cmd CMDS\|-]` | Open the [scene editor](docs/editor.md) on the game in `<dir>`. `--editor` runs the editor game from DIR instead of the built-in one (to work on the editor itself). `--cmd CMDS` (or `--cmd -` for stdin) runs [editor commands](docs/editor.md#commands-for-agents-and-scripts) without a window, for agents and scripts. |
| `gay-engine vfx-strip <dir> <system> --out F.png [--times 0,0.5,1] [--seed N] [--with JSON] [--burst N]` | Headless: a contact sheet of a [particle file](docs/prelude/particle-file.md#contact-sheets) at several ages, each cell with its age and live particle count. |
| `gay-engine replay <dir> <FILE>` | Play back a recording in a window. |
| `gay-engine bundle <dir> --out DIR\|F.zip [--web] [--engine FILE]` | Package the game to share: a runnable desktop folder, or a static web export. See [Sharing a game](#sharing-a-game). |
| `gay-engine shot <dir> --out F.png [--input FILE] [--ticks N] [--at 10,50] [--state S.json] [--saves DIR] [--scale N] [--profile] [--profile-out F.json] [--flame F.svg] [--trace F.json]` | Headless: run the game on recorded input and save PNG frames and the final state. The frames are the game's size; `--scale 3` draws them three times as big, as a window that size shows the game (shapes, TTF text and 3D at full resolution, sprites scaled with the game's `filter`). `--saves` starts from the save slots in DIR (read only). Exits non-zero when the game fails (the picture, with the error, is still saved). `--profile` prints [the time per function](docs/performance.md#which-functions-take-the-time---profile) and [the memory](docs/performance.md#what-takes-the-memory); `--flame`, `--trace` and `--profile-out` write it to files, as with `run`. |
| `gay-engine movie <dir> --input FILE --out DIR\|F.gif\|F.mp4 [--from S] [--to S] [--fps N] [--scale N] [--mute]` | Headless: play a recording and save it as a movie: PNG frames in DIR (`frame-00000.png`, ...), an animated GIF, or, when `ffmpeg` is on the PATH, a video (`.mp4`, `.webm`, `.mov`, `.mkv`). The replay is exact, in the recording's languages (or `--locale`), so every frame is what the player saw. `--from`/`--to` cut it to that span of game time, in seconds (`--to` is needed without `--input`); `--fps` defaults to the tick rate (30 for a GIF; 2 for a turn-based game, GIF or not, where each update is a frame); `--scale 2` draws it twice as big and `0.5` half as big, as a window that size shows the game, as `shot --scale` does (shapes, TTF text and 3D at full resolution, sprites scaled with the game's `filter`), so a 1080p or 4K trailer of a small game stays sharp. Sound and music are mixed offline in step with the frames (to the sample, however slow the render): a video gets them as its sound track, PNG frames get `audio.wav` (48 kHz stereo) beside them; a GIF has none, and `--mute` leaves them out. Desktop only. |
| `gay-engine test <dir> [NAME]` | Headless: run the game's `tests/*.ys` (only files whose name contains NAME, if given) and exit non-zero on a failure. See [docs/testing.md](docs/testing.md). |
| `gay-engine fmt <dir\|file.ys>... [--check]` | Lay out a game's YS (`main.ys`, `src/`, `plugins/`, `tests/`) or the named files without changing what it means: remove trailing whitespace (not inside `\|`/`>` text blocks), turn CRLF into LF, end each file with one newline. A change is kept only when the file compiles to the same code. `--check` changes nothing and exits 1 when a file would change. See [docs/lsp.md](docs/lsp.md#gay-engine-fmt). |
| `gay-engine lint <dir>... [-D\|-W\|-A RULE] [--max-line N] [--no-layout] [--strict] [--json]` | Check games' YS without running them, with the same checks as the editor and `lsp` plus layout ones (trailing whitespace, line ends, the final newline, lines over `--max-line`), at the levels in the game's `lint.yaml`. One line per problem; exits 1 on an error (on any problem with `--strict`), for CI. `--rules` lists the rules, `--explain RULE` describes one. See [docs/lint.md](docs/lint.md). |
| `gay-engine lsp` | Run a Language Server Protocol server on stdin and stdout, so VS Code, Neovim, Helix and other editors check YS as you type, complete names, go to definitions and find references. See [docs/lsp.md](docs/lsp.md). |
| `gay-engine doc [<dir>...] [--out DIR] [--private] [--missing]` | Write an HTML reference, like rustdoc, for the prelude and the given games (default `out/doc/index.html`), from the `#` comments above each definition. See [docs/doc-comments.md](docs/doc-comments.md). |
| `gay-engine bench [--only NAME,..] [--update]` | Headless: time every game in `games/` and compare with `perf/baseline-ysc.json`; exits non-zero on a slowdown. `scripts/perf.sh` builds and runs it. See [docs/performance.md](docs/performance.md#regression-check). |
| `gay-engine bench --rollback [--games DIR] [--input FILE] [--only NAME,..]` | What a [rollback](docs/performance.md#what-rollback-costs-bench---rollback) costs: time every game folder in DIR (default `games`; a single game folder works too), on `--input FILE` or the game's `bench.jsonl`/`demo.jsonl`. No baseline. |
| `gay-engine licenses [--self \| --web] [--yaml]` | Print the third-party notices for this binary (`--web`: for a web export; `--self`: GAY Engine's own license). See [Third-party notices](#third-party-notices). |

While `run` is going, saving `main.ys` (or any `src/*.ys`) hot-reloads it and keeps the current state.
On ysc, when `init` changed, the keys a fresh `init(env)` returns that the state lacks are added to it,
so a new field starts with its init value; only a changed macro starts the game over.
A YS error pauses the game and shows an error overlay until the file is fixed.

### Dev tools: overlay and time travel

In a `run` or `replay` window:

- **F1** shows an overlay with FPS, update time, the time spent inside YS, the GPU time
  per frame (where the GPU has timestamp queries; see docs/performance.md), updates per
  second, the draw-command count, a graph of the last 600 ticks' times (a line at one
  tick's budget, spikes in red; see docs/performance.md) and the current state,
  pretty-printed (PgUp/PgDn scroll it).
- **F2** pauses. The engine keeps the last 600 states (10 seconds at 60 ticks per second,
  or 600 turns), fewer when they hold more than about 64 MB together. While paused, Left/Right step back and forward through them (Shift: 10 at
  a time, Home/End: oldest and newest, `[`/`]`: the previous/next spike, marked red on the
  timeline) and Up/Down scroll the state view. F2 again resumes
  from the state on screen; the states after it are dropped. Pausing, editing `main.ys`
  and resuming is a good way to try a fix on the moment that went wrong.

Recordings stay replayable: with `--record`, resuming from an earlier state cuts the file back
to that state, and in `replay` the inputs after it are played again. Save slots are not rewound.

### Online multiplayer

```bash
gay-engine serve                                         # the relay, on port 7878
gay-engine run games/pong --net ws://localhost:7878/pong # on each player's machine
# or in a browser: web/play.html?net=ws://localhost:7878/pong#pong
gay-engine run games/pong --relay ws://localhost:7878     # or pick a room in the lobby
# in a browser: web/play.html?relay=ws://localhost:7878#pong
```

Every machine runs the same game on the same inputs (lockstep): `update` gets
`input.players`, every player's input in player order, and `init` gets `env.net`
(`{"me" 0 "players" 2}`). The relay only forwards inputs; it never runs a game.
Messages are YAML documents. Native and browser players can share a room.
The [net](docs/prelude/net.md) prelude module reads it all, and the same game
still runs alone. With `--relay` (or `relay:` in `config()`), the game starts in
the relay's lobby instead: the [lobby](docs/prelude/lobby.md) prelude module has a
ready-made room browser built with the ui widgets, and `games/pong` uses it.
A player who drops out mid-match (lost network, closed window or tab) has 30
seconds to come back: the engine reconnects by itself, and starting it again
with the same `--net` URL (or reloading the page) takes the seat back and
replays the match up to now. See [Rejoining](docs/multiplayer.md#rejoining).
See [docs/multiplayer.md](docs/multiplayer.md), and
[docs/cloudflare.md](docs/cloudflare.md) to run the relay on Cloudflare Workers
and host the game on Cloudflare Pages.

### In a browser

```bash
scripts/build-web.sh && python3 web/serve.py   # open http://localhost:8000/web/#pong
```

The browser engine runs the same games, on ysc built to wasm, in any current browser: it
draws with the engine's own wgpu renderer on WebGPU or WebGL2 (a browser with neither
gets a message saying so instead of the game), plays sound with WebAudio, saves to `localStorage` and plays
online with desktop players. Three pages: `web/index.html` (an editor with hot reload and
a REPL into the running game), `web/play.html` (the player alone, what `bundle --web`
ships) and `web/edit.html` (the [scene editor](docs/editor.md)).

`scripts/build-web.sh` (`just web`) builds the engine's wasm module (ysc and the wgpu renderer
in one, which every page needs) and the physics (name one, as in `scripts/build-web.sh
engine`, to build only that), installing
the wasm32 target and the matching `wasm-bindgen-cli` when they are missing. The
first run takes a few minutes; later runs only rebuild what changed.

Open the pages through `serve.py` or another web server, not as `file://`. See
[web/README.md](web/README.md) for the REPL and how the pages work.

### Sharing a game

```bash
gay-engine bundle games/pong --out pong.zip           # desktop: binary + game
gay-engine bundle games/pong --web --out pong-web     # static web export
```

`--out` is a new folder, or a `.zip` holding one folder of the same name.

A bundle takes every file in the game's folder except dotfiles, `saves/` and `user/`. To leave
more out (`tests/`, source art, demos), list it in `bundle.ignore` in the game folder, one
pattern per line in `.gitignore` syntax (`#` comments, `!` to take a match back, `/` at the end
for folders only, `/` at the start or in the middle to anchor it to the game folder, `*`, `?`,
`**`, `[a-z]`, `\` to escape). It applies to `bundle` and `bundle --web` (the web export leaves out
ignored `.ys`, data and scene files too, as the desktop one does), there is no default list, and `bundle` prints
how many files each line removed, so a pattern that matches nothing shows up as 0:

```
tests/
aseprite/
assets/generated/**
```

`bundle.ignore` itself is not shipped. The `games/` samples that have tests list `tests/`.

- **Desktop**: the `gay-engine` binary and the game in `game/` (without `saves/`); ysc is
  in the binary. Started with no arguments, the binary runs the `game/` next to it, so a
  double-click plays it. Its saves go to the player's data folder (see
  [save](docs/prelude/save.md#where-saves-go)), not the bundle, and so do its
  [`user://` files](docs/prelude/fs.md#the-players-folder-user); its own `game/` folder is
  read-only to `fs`. It is for the platform you bundle on, unless `--engine FILE` names another
  `gay-engine` binary of the same version to ship instead (see below).
- **Web**: `index.html` (a player page, `web/play.html`), the browser engine, its wasm
  module (`web/engine/pkg`: ysc and the wgpu renderer), the prelude and driver this binary was built with, and the game,
  with `data/*.json` (and `.yaml`) joined into one `data.json`. Any static host works, in current
  browsers.
  Run `scripts/build-web.sh` first: it builds the engine's module (`web/engine/pkg`)
  and the physics (`web/physics/pkg`). Every web export needs the engine's module, which
  draws it. A game that uses physics (`phys-` calls, or scene entities with a `body`) is
  not bundled when the physics is missing, rather than exported without it;
  `--allow-missing` bundles it anyway.

**Another system, Steam Deck and older Linux.** `--engine FILE` ships that binary instead of the one
bundling: the release download for Windows, macOS or Linux, so one machine bundles for all three.
It must be the same version (a binary that runs here is asked with `--version`; another system's is
taken with a note, so check it yourself). For Linux, `bundle` prints the oldest glibc the shipped
binary starts on. A binary built on a new distribution needs that distribution's glibc and may not
start on SteamOS or older systems. The Linux release binary is built on Ubuntu 22.04 and needs glibc
2.35 (Ubuntu 22.04, Debian 12 and newer); for systems older than that, such as Debian 11 (2.31, the
base of Steam's sniper runtime), build gay-engine on one of them and bundle with that binary:

```bash
gay-engine bundle games/pong --out pong-linux.zip --engine ~/Downloads/gay-engine-0.3.0-linux-x86_64/gay-engine
```

Both kinds carry `LICENSE.txt` (GAY Engine's MIT license), `THIRD_PARTY_NOTICES.txt` and the same
list as data in `THIRD_PARTY_NOTICES.yaml` (see [Third-party notices](#third-party-notices)).

### When something goes wrong

- **A YS error** pauses the game with the error on screen, and fixing the code (or the
  scene file) and saving picks it up again. In a desktop bundle, which players run, the
  screen speaks to the player instead ("THE GAME STOPPED", Esc quits) and the error goes
  to `crash.log` next to its saves in the player's data folder (the path is on the
  screen). The web player page shows a crash screen with
  **Save crash log**.
- **A crash in the engine** (a Rust panic) doesn't close the window: it shows a crash
  screen, and `crash.log` (message, place, backtrace, engine and OS) goes next to a
  bundle's saves in the player's data folder, else in the game's folder (for `edit`, the
  folder being edited), or the temp folder when that can't be written. `GAY_ENGINE_CRASH_TEST=N` panics at tick N,
  to try it. Errors before the game runs, like no display or no usable GPU, say what to
  do and are logged the same way.
- **Games can't quit the engine.** `System/exit` and YS's `exit` stop the game with an
  error instead (they would close the editor or a host too); quit with `{"quit" true}`.
- **An endless loop** stops the game after 5 s (20 s for a load or a hot reload) with
  "stopped after 5 s: this kept running (an endless loop?)", instead of freezing the window
  or the browser tab. Very deep recursion stops with a "stack overflow" error.
- **A runaway allocation** stops the game the same way once its memory goes past the
  limit, 1024 MB unless `config` sets `memory-limit` (in MB): "stopped: the game's memory
  went over its limit of 1024 MB (a runaway allocation?)", instead of the operating system
  killing the engine (or the editor, with unsaved work) or the browser crashing the tab.
  In the browser the page's game and the games it hosts share one limit.

[docs/troubleshooting.md](docs/troubleshooting.md) covers problems before the game runs:
building, no window, no GPU, no sound, and the browser.

## Sample games

- **`games/delve`**: a turn-based dungeon crawl with sound effects and looping music
  (M turns the music off, V lowers the volume; both are saved). Levels are written as YAML text blocks.
  `config()` sets `tick-rate: 0`, so `update` runs once per key press.
  `games/delve/demo.jsonl` is a recorded playthrough:
  `gay-engine replay games/delve games/delve/demo.jsonl`.
- **`games/pong`**: real-time at 60 ticks/s, with a computer-controlled opponent, or a second
  player online (`--net`). Its sounds pan to the side they come from.
- **`games/sprites`**: a sprite sheet with named regions, a run animation, flipping and a pivot, and one HD image drawn with `filter: nearest` and `filter: linear` side by side.
- **`games/easel`**: a [canvas](#canvases). Paint a 16x16 picture with the mouse; the view draws
  it into a canvas image that shows as a big sprite, as a tilemap's sheet and as a turning cube's texture.
- **`games/skyline`**: parallax, nine-slice and repeating sprites: a scene camera scrolls over
  image layers that repeat forever, each at its own `parallax`, and a ui panel and buttons are
  drawn from one small sheet whose regions carry a `slice`.
- **`games/juice`**: screen shake, flash, hitstop, slow-mo and a following camera from the
  [juice](docs/prelude/juice.md) prelude module, fired as [effect files](docs/vfx.md) (`vfx/*.yaml`):
  sparks off each wall, a big hit with a ring of embers, a swelling glow and a post-shader punch,
  and a trail that follows the ball. Its HUD pops and slides with [tweens](docs/prelude/tween.md).
- **`games/glow`**: shaders written with `defshader`: a plasma background, CRT-style text and pulsing glows.
- **`games/lava`**: a lava lamp raymarched in 3D: wax blobs as a signed distance field, drawn by one
  `defshader` with helper functions, loops and an array parameter. Up and Down change how many
  blobs there are; the mouse moves the light.
- **`games/keepsake`**: a small garden whose save follows you, with the
  [cloud-save](docs/packages/cloud-save.md) package and `backend/cloud-saves` (run with
  `gay-server dev backend/cloud-saves`): sign up, link a second machine with a code, and pick
  which garden to keep when both changed.
- **`games/putty`**: 2D shapes as data from the [sdf](docs/packages/sdf.md) package: a ball you
  drag, a turning box and a triangle melt together, and a nut has a hole cut out. The shapes are
  drawn by generated shaders and measured on the CPU, so hovering and dragging match the pixels.
  Up and Down change how much they melt.
- **`games/lantern`**: [2D lights](#2d-lights) from a scene file: a dark cellar, a lantern
  that follows the hero, flickering torches and a sweeping searchlight cone. Space toggles
  the daylight. Open it in the editor to see and drag the light gizmos.
- **`games/relief`**: [normal maps](#normal-maps) on 2D lights: a brick wall and two
  shields (one turning, one flipped) whose bumps catch a lamp you move with the mouse.
  W and S raise and lower it, N switches the normal maps off to compare.
- **`games/umbra`**: [shadows](#shadows) on 2D lights: a crypt whose walls (a tilemap
  layer), pillars, crates, statue and railing cast shadows from your lantern, a wide
  hanging lamp with soft shadows and a sweeping searchlight. H switches shadows off to compare.
- **`games/typeset`**: TTF text at any size, wrapped to fit a box with `text-wrap` and `text-height`.
- **`games/polyglot`**: one screen in five languages from `lang/*.yaml` string tables, with a
  language menu (saved), placeholders and plural forms; `--locale fr` starts it in French.
- **`games/dialogue`**: a conversation in a [Yarn-compatible](docs/packages/yarn.md) script
  (`dialogue/intro.yarn`): options that need enough coins, variables, a `<<once>>` option and
  a `<<shake>>` command, drawn with [rich text](docs/prelude/rich.md): colours, bold and
  italic, inline icons, the bound key, wave and shake and a typewriter, in English and
  Spanish (L switches).
- **`games/avg-tutorial`**: avgc's tutorial "The Workshop", a story written in Typst and
  verified by [avgc](docs/packages/avg.md), played from `story/tutorial.ir.json`: lessons
  on a hub menu, rich text with bold, italic, shaky and quiet words, a quiz, three endings
  and a dice roll that is the game's own mode.
- **`games/inputs`**: every kind of input on one screen: mouse buttons, the wheel, a gamepad's
  stick and buttons, and a text box that uses `type-into`.
- **`games/pixels`**: the window options. A 160x90 pixel-art scene at a whole-number zoom
  (`scale: integer`) in a resizable window that shows more of the world as it grows, with a CRT
  `post` shader over the whole frame. C toggles the CRT, F fullscreen.
- **`games/timeline`**: keyframe clips from the [timeline](docs/prelude/timeline.md) prelude module, played
  on scene entities (`anim: {clip: ...}` in `scenes/main.yaml`, clips in `animations/`): a platform that
  slides and fires events, a bobbing coin, a sign that steps through words and a one-shot pop.
  [docs/animation.md](docs/animation.md) shows how clip files, scenes, the editor's Timeline panel and its
  commands fit together.
- **`games/sparks`**: particles two ways: a fountain from the [particle](docs/prelude/particle.md) module, kept in the state, and a fire, embers and fireworks from [particle files](docs/prelude/particle-file.md) drawn with `{particles ...}`.
- **`games/maze`**: a tilemap with atlas regions, sliding along walls with `tilemap-move`, and
  two ghosts that share one flow field (`tilemap-flow`) where mud costs 3. Click a cell to see
  the cheapest smoothed path (`scene-path`). The level is a scene file with a tilemap layer:
  paint it with `gay-engine edit games/maze` (the Tiles tool). Its grass is a terrain of
  `tilesets/ground.yaml`, so each grass cell draws the edge or corner tile that fits its neighbours.
- **`games/ldtk-demo`**: a top-down world of three rooms made in [LDtk](https://ldtk.io) (its
  "Typical TopDown" sample) and imported with the editor's `ldtk-import` tool: IntGrid walls for
  `tilemap-move`, doors that need a key or a button (LDtk fields and entity references), items,
  and walking off a room's edge into its LDtk neighbour. See [docs/ldtk.md](docs/ldtk.md).
- **`games/aseprite-demo`**: a hero drawn as an [Aseprite](https://www.aseprite.org) sprite sheet
  and imported with the editor's `aseprite-import` tool: a clip per tag (ping-pong idle, run,
  a reversed moonwalk, a one-shot attack), pivots from a slice at its feet, and a panel and
  button from 9-patch slices. See [docs/aseprite.md](docs/aseprite.md).
- **`games/widgets`**: a title menu and a settings page built from the [ui](docs/prelude/ui.md)
  widgets: sliders, toggles, a text field and buttons, with the mouse, keys or a gamepad. Its
  Layout page shows split panes, panels, tabs and a scroll view ([ui-layout](docs/prelude/ui-layout.md)),
  and its Accessibility page a text size and a high-contrast theme ([accessibility](docs/accessibility.md)).
- **`games/inspector`**: an entity inspector built from the [ui fields](docs/prelude/ui-fields.md):
  number fields you drag or type into, vector fields, a dropdown, a colour picker and a text area.
- **`games/outliner`**: a level outline built from the [ui lists](docs/prelude/ui-lists.md) widgets:
  a tree with drag and drop, a colour grid, a context menu, dialogs, toasts, undo and shortcuts.
- **`games/tumble`**: 2D physics. A character runs and jumps (`phys-move`), pushes crates, crosses
  a bridge of hinged planks under a pendulum, aims a ray at the mouse, drops crates and balls
  with a click and blasts them with a right click (an area query).
  `gay-engine replay games/tumble games/tumble/demo.jsonl` plays a recording.
- **`games/rig`**: parent and child entities. A tank (a physics body) carries a turret that
  aims at the mouse, a muzzle that fires, wheels, a plow that pushes crates (a kinematic child
  body) and a name tag that follows without turning; click a gem to attach it to the turret,
  right click to drop them all. An arm reaches for the gem with inverse kinematics (`scene-ik`),
  X plays a clip whose `target:` tracks swing the arm and ram the plow, and a shot that hits the
  rival flashes its `tint`, children and all. A second tank comes from `prefabs/tank.yaml` with
  its children.
- **`games/dominoes`**: 3D physics. A spiral of dominoes drawn as meshes straight from the
  bodies' positions and quaternions; space tips the first one, a click throws a ball.
- **`games/cubes`**: 3D. A glTF robot walks a yard of OBJ crates (pushed out with `box3-push`)
  collecting gems, with a drone of six meshes posed by nested 3D `group`s, a following orbit camera, a HUD label projected over the nearest gem,
  and click-to-zap picking with `cam3-ray` and `ray3-sphere`.
- **`games/mesh-terrain`**: a 3D mesh made at run time. A heightfield becomes a `mesh-make` effect
  (`mesh-heightfield`), drawn by name with a grass texture under an orbiting camera, with
  `billboard` trees standing on it; space raises a hill and makes the same name again, which
  replaces the mesh.
- **`games/lamps`**: 3D point lights and fog. A dark hall lit by four flickering lamps on posts
  and a drone that carries its own lamp in a 3D group; fog fades the far walls. F toggles the fog,
  L the lamps.
- **`games/lines`**: concave `poly` shapes (a star, an L, an arrow) and `polyline` with each joint
  and cap, a closed line and a rope with a color per point; hover to see picking follow the shapes.
- **`games/hexes`**: the optional [hex package](docs/packages/hex.md) on a small walled map:
  point at a hex to see the way there, click to walk it, Tab switches pointy and flat tops.
- **`games/swarm`**: the [spatial hash](docs/spatial.md) native plugin (`requires: [spatial]`):
  a thousand dots, every touching pair from `grid-pairs` each tick, and the dots by the mouse
  from `grid-near`.
- **`games/terrace`**: a [WebAssembly plugin](docs/plugins.md#webassembly-plugins) written in
  Rust (`plugins/terra`, source in `plugin-src`): land drawn from its fractal noise, 2304 calls a
  frame, and the convex hull of the flags you plant, worked out from YS data.
- **`games/horde`**: the [pathfinding](docs/pathfinding.md) native plugin (`requires: [nav]`):
  three hundred chasers on one flow field find their way to you around walls and mud. Point at
  a cell to see the path there, click to build or knock down a wall.
- **`games/sfxlab`**: the [synth](docs/synth.md) native plugin (`requires: [synth]`): sound
  effects on the number keys (coin, laser, explosion, ...), each new press a new one of that kind,
  `m` to nudge it into a cousin, and a little looping tune of synth notes and drums, with no sound files.
- **`games/terminal`**: a terminal-style dashboard drawn with ratatui's widgets by the
  [tui](docs/tui.md) native plugin (`requires: [tui]`): keys, clicks and the wheel pick a job,
  enter or a double click opens a popup with a note field.
- **`games/picking`**: draw commands with an `id` and the `pick` effect: hover and click shapes,
  text, a spinning group and 3D cubes to see which ids are under the mouse, topmost first.
- **`games/clipping`**: `group` with `clip`: a scrolling list cut to its panel, and four 3D
  thumbnails, each with its own camera, light and depth, over the view's own 3D scene.
- **`games/leaderboard`**: the `http` effect. Mash space for five seconds, then send the
  score to a leaderboard and show its top ten: `scripts/mock-leaderboard.py`, or the
  [Cloudflare Worker template](docs/leaderboard.md) under `npx wrangler dev`. Sending is
  a [task](docs/prelude/task.md): post, wait for the answer, fetch the board again.
- **`games/logtail`**: a process source ([docs/plugins.md](docs/plugins.md#process-sources)):
  a Python program in `plugins/tail/` reads `log.txt` and streams each line added to it
  (`echo hi >> games/logtail/log.txt`), answered in later inputs, so recordings replay it.
  Desktop only; `shot`, `test` and the browser show sample lines.
- **`games/studio`**: hosted games. Tumble, Sprites and Picking run beside it in viewports, each
  in its own process; play, pause, step, keep and recall Tumble, zoom it, and pick through it.

## The game API

### A game in several files

A bigger game can split its code into `src/*.ys` next to `main.ys`. They load
after the prelude and **before** `main.ys`, in file-name order (`src/10-world.ys`
before `src/20-ui.ys`), so `main.ys` can call anything in them and a file can use
the ones before it. Each file starts with its own `!ys-0` line. Errors name the
file and its own line numbers; when YAMLScript gives no line (an unclosed
paren), the engine finds the file by compiling the ones changed since the last
good load. Hot reload watches every file, including new and deleted ones, and
`test`, `shot`, `bench` and `bundle` take them along. The browser loads them
from a `sources.json` list that `web/serve.py`, `web/build-artifact.sh` and
`bundle --web` write; its editor still edits `main.ys`.

### Plugins

Folders in a game's `plugins/` are plugins: their `*.ys` files load with
`src/*.ys`, by file name, so a library plugin numbered `05-` is there for
`src/10-world.ys`. `plugins()` and `plugin?(name)` say which a game has. An
optional `plugins/<name>/plugin.yaml` manifest gives its version, the engine
and other plugins it needs (`plugin-info(name)` reads it), and config's
`plugins:` holds each plugin's settings (`plugin-config(name)`). The editor's
own plugins (`editor/plugins/`) can add tools to it. `gay-engine pkg add <game>
<source>` installs a plugin from a git repository, an archive or a folder and pins
it in `plugins.lock` ([Packages](docs/plugins.md#packages)). A plugin's own art, sounds and
data files are named by address, `pack://<plugin>/<path>` ([Package
assets](docs/plugins.md#package-assets)). A plugin can also be a WebAssembly module, built
from Rust or another language, whose functions YS calls (`kind: wasm`, [WebAssembly
plugins](docs/plugins.md#webassembly-plugins)). See [docs/plugins.md](docs/plugins.md).

Optional packages ship with the engine in `packages/`, shaped like plugins:
[hex](docs/packages/hex.md) has hex grid coordinates, lines, rings and paths, and
[procgen](docs/packages/procgen.md) makes seeded caves, rooms, random walks and
Poisson-disc points, and [yarn](docs/packages/yarn.md) plays branching dialogue written in
Yarn Spinner's script language from a game's `dialogue/*.yarn` files, and
[avg](docs/packages/avg.md) plays adventure stories built and verified by avgc from
`story/*.ir.json`, [template](docs/packages/template.md) fills text with data from
`{{ }}` templates, [html](docs/packages/html.md) writes HTML as YAML data, Pug-style
(both also in gay-server apps), and [sdf](docs/packages/sdf.md) draws 2D shapes kept as data
(signed distance fields, smoothly joined) and measures them for hit tests, and
[credits](docs/packages/credits.md) is a credits screen listing every third-party part the
game ships with and its licence, and [cloud-save](docs/packages/cloud-save.md) keeps save slots
on a server too (the gay-server app `backend/cloud-saves`), so progress follows the player to
another device. Copy one into a game's `plugins/` to use it.

### `config()` (optional)

```yaml
defn config()::
  title: My Game
  width: 640         # logical canvas size; the window letterboxes to keep the aspect ratio
  height: 480
  tick-rate: 60      # updates per second; 0 = turn-based (update only on key/mouse/pad press)
  wake: [mouse-move] # optional: a turn-based game also updates when the mouse moves
  background: '#101018'
  fonts: [outfit]    # optional: TTF fonts the browser should load, and fallbacks (see Text and fonts)
  # Window options, all optional:
  scale: fit         # fit (default) | integer | stretch, see below
  filter: nearest    # nearest (default, sharp pixels) | linear (smooth): how sprites and tilemaps are sampled
  resizable: false   # true: the logical size follows the window (see input.screen)
  fullscreen: false  # start in borderless fullscreen
  zoom: 1            # the window starts at width x height times this; auto: the biggest whole zoom that fits the screen
  icon: icon         # optional: assets/icon.png is the window icon (the page's favicon in the browser)
  relay: wss://...   # optional: start in this relay's lobby (see docs/multiplayer.md)
  netcode: rollback  # optional: online play by rollback instead of lockstep (ysc; docs/multiplayer.md#rollback)
  rollback-window: 8 # optional: ticks a rollback game may run on guessed inputs before it waits
  seats: open        # optional: online rooms take players in and let them go while the game runs (docs/multiplayer.md#open-seats)
  max-players: 8     # optional, with seats: open: the most players a room takes (8)
  http: [api.example.com] # optional: hosts the http effect may reach; requests are off without it (docs/prelude/http.md)
  secrets: passkey      # optional: in the browser, the secret effect's secrets unlock with a passkey (WebAuthn PRF) once per page load (docs/prelude/http.md)
  engine: "0.1"      # optional: the GAY Engine version the game was made for
  requires: [physics] # optional: capabilities the game can't run without, see below
  memory-limit: 1024 # optional: MB the game may use before it stops with an error (ysc)
  default-locale: en # optional: the language of lang/*.yaml every key has (docs/prelude/lang.md)
  plugins: {trail: {length: 16}} # optional: each plugin's settings, read with plugin-config (docs/plugins.md)
  assets: {override: {pack://ui/blue: my-blue}}  # optional: package files replaced by the game's own (docs/plugins.md)
  vfx-quality: 1     # optional: the share of cosmetic particles drawn, 0 to 1 (docs/prelude/particle-file.md#quality)
  history: 600       # optional: states `run` keeps for F2 time travel, 0 for none (docs/performance.md#time-travel-history)
```

A key the engine doesn't know, or a value of the wrong type, gives one warning when the
game loads (`warning: config: unknown key "tick_rate": did you mean "tick-rate"?`) and is
otherwise ignored, so a game made for a newer engine still runs. `zoom`, `relay`, `netcode`, `rollback-window`, `seats` and `max-players` are read
when the game starts: changing them during a hot reload warns that a restart is needed.

`engine` makes a game fail with a clear error on an engine older than it needs
(`this game needs GAY Engine 0.2 or newer, but this is 0.1.0`), and warn on one from a
newer release line, which may have changed what it uses. `gay-engine --version` prints
the running version, and `init` sees it as `env.engine` (and `env.platform` is `"desktop"` or `"web"`). What each release promises is in
[docs/stability.md](docs/stability.md).

`requires` lists what the game can't run without. The engine checks it before the game
starts, and a missing one stops the game with a message that says why (`this game needs
webgpu (drawing with WebGL2), which this browser doesn't have`) instead of playing without
it. A name this engine doesn't know is an error too, since it means a newer engine. The
desktop engine has every capability (sound, gamepads and the clipboard unless it was built
without their cargo features); a browser may not:

| Capability | What it is | In the browser |
|---|---|---|
| `webgpu` | the wgpu renderer on WebGPU (or a native GPU API) | WebGPU, not WebGL2 |
| `shaders` | `defshader` effects | always (WebGPU or WebGL2) |
| `3d` | meshes, `camera3d`, `light3d` | always (WebGPU or WebGL2) |
| `physics` | the `physics` effect | `web/physics` built |
| `net` | online multiplayer | always |
| `http` | the `http` effect | always |
| `audio` | sound | Web Audio |
| `gamepad` | gamepads | the Gamepad API |
| `clipboard` | the clipboard effects | the clipboard API (https pages) |

The renderer itself is the player's choice (`?renderer=` in the browser), never the game's:
`requires` only refuses to start where the game can't work.

`requires` also names the **built-in packages** a game uses, such as `requires: [hex]`:
optional modules that ship with the engine (in `packages/`) but load only into games that
ask for them, so their names don't fill every game's namespace. Write the list on one line
so the engine sees it before running the game. See
[docs/plugins.md](docs/plugins.md#built-in-packages).

It names the **native plugins** a game calls too, such as `requires: [spatial]`: functions
written in Rust and built into the engine, which YS calls like any other and which answer in
the same tick ([docs/plugins.md](docs/plugins.md#native-plugins)). They run on ysc, the
engine's YS runtime.

How the canvas fills the window:

- `fit` scales it as large as fits, keeping the aspect ratio (black bars on the sides).
- `integer` (also `pixel-perfect`) scales by the largest whole number that fits, so every
  canvas pixel is the same size on screen. Good for pixel art. A window smaller than the
  canvas falls back to `fit`.
- `stretch` fills the window and ignores the aspect ratio.

With `resizable: true` the canvas has no fixed size: the game draws to whatever the window
holds, and `update` gets the current size as `input.screen` (`{"width" w "height" h}`, in
logical pixels). With `scale: integer`, `width`/`height` are the least the game shows: the
window is divided by the largest whole zoom that still fits them, and the remainder becomes
extra canvas. Otherwise one logical pixel is one display point. `init` sees the configured
size, and the first `update` brings the real one. Turn-based resizable games also get an
update when the size changes. The size is part of the recorded input, so `replay` and `shot`
draw at the recorded sizes, whatever the replay window is.

`zoom` only sets the window's first size on the desktop (the browser fits the page). A small
pixel-art canvas such as 480 x 270 opens a 480 x 270 window at `zoom: 1`; `zoom: auto` opens it
at the biggest whole zoom that fits the screen with room for the window's frame (3 on a
1920 x 1080 screen, 2 on a 1440 x 900 laptop), so it looks the same size on any display.

F11 or Alt+Enter toggles fullscreen in any game; the game does not see those keys.

### `init(env)`

`env` holds `seed` (an integer), `width` and `height`, `engine` (the engine version,
like `"0.1.0"`), plus:

- `mode`: how the game is running. `"run"` for `run`, `edit`, a bundle and the browser;
  `"replay"` for `replay`; `"shot"` for `shot`, `movie` and `vfx-strip`; `"test"` for `test`.
  A game that reads the outside world through a native plugin (a clock, `/proc`, a sensor),
  which recordings don't keep, can use recorded or sample data when it isn't `"run"`, so
  shots, tests and replays come out the same every time.

- `saves`: the game's save slots, `{slot: data}` (see the `save` effect).
- `data`: every `data/<name>.json`, `data/<name>.yaml` and `data/<name>.yml` in the game folder,
  `{name: data}`. YAML is for tables a designer edits by hand (waves, items, prices): comments are
  kept in the file, and map keys become strings, as in scene files. A bad file is an error the game
  shows, and so is one name in two files (`cards.json` and `cards.yaml`). Other files in `data/` are
  left alone. This is where game data that isn't a scene or a prefab belongs; the scene editor
  keeps unknown top-level keys of a scene file when it saves, but not its comments.
- `scenes` and `prefabs`: every `scenes/<name>.yaml` and `prefabs/<name>.yaml`,
  `{name: data}` (see [Scene files](#scene-files)).
- `edit`: only for the editor game under `gay-engine edit <dir>`: `{"dir" "<dir>"}`,
  the folder its [fs](docs/prelude/fs.md) effects work in.

It returns the initial state: any JSON-able data (maps, vectors, strings,
numbers, booleans, nil). The [save](docs/prelude/save.md) helpers read both.

### Scene files

A game can keep its levels as data instead of code: `scenes/<name>.yaml` for
each scene, `prefabs/<name>.yaml` for shared entity defaults,
`animations/<name>.yaml` for animation clips, `tilesets/<name>.yaml` for
tilesets with terrains (autotiling), `particles/<name>.yaml` for particle
systems and `vfx/<name>.yaml` for effects (`.yml` works too). They are plain
YAML, not YAMLScript, so a scene editor can write them. `init` gets them as
`env.scenes`, `env.prefabs`, `env.animations`, `env.tilesets`, `env.particles` and `env.vfx`, as written (prefabs are not
merged in); map keys are always strings. The engine never looks inside them;
the [scene](docs/prelude/scene.md), [sprite](docs/prelude/sprite.md),
[terrain](docs/prelude/terrain.md), [particle file](docs/prelude/particle-file.md) and [vfx](docs/prelude/vfx.md) prelude modules read them, and
`gay-engine edit <dir>` opens them in the [scene editor](docs/editor.md). The
format is an `entities` list (each with an `id`, an optional
`prefab`, `parent`, `pos`, `rot`, `scale`, `look`, `body`, `tags` and `props`), plus
`layers`, `joints`, `camera` and `size`.

`input.yaml` at the game's root holds its [input actions](docs/prelude/input.md#the-input-actions-file)
(`format`, `deadzone`, `actions`, and on-screen [touch controls](docs/prelude/input.md#touch-controls) as `touch`) and reaches `init` as `env.input` (`{}` without one);
`input-binds(env)` turns it, with the player's saved rebinds, into a binding map.

A file may say which format it is written in with a top-level `format: 1`; a file
without one is format 1. A file in a newer format than the engine reads stops the game
with an error that names it, and the editor won't open it, so an old engine never
half-loads or downgrades a newer file. See [docs/stability.md](docs/stability.md#file-formats).

While `run` is going, saving a scene, prefab, clip, tileset, particle or effect file applies it to the
running game without a restart. The next update's input carries what changed:

```json
"scene-edit": {"scenes": {"level1": {...}}, "prefabs": {"crate": null}, "animations": {}, "tilesets": {}, "particles": {}, "vfx": {}}
```

Only the changed files are there; `null` means the file was deleted. A change to
`input.yaml` adds `"input"`, the whole new file (`{}` when deleted). Before
`update`, the engine calls `scene-edited(state edit)`, which can return the
new state or `fx(state effect...)`. The [scene](docs/prelude/scene.md)
prelude module has a default that applies the change to the entities it
spawned; define your own `scene-edited` to do something else. Without one,
the state stays as it is. A restart (`init` again) always sees the files as
they are. A file that fails to parse pauses the game with an error until it
is fixed. Online games ignore local file changes.

`scene-edit` is part of the input, so `--record` writes it and `replay` and
`shot` apply it at the same tick. A recording also notes a hash of the scene
files it started from, and `replay` and `shot` warn when today's files differ.
`bundle` takes the files along (the web export joins them into one
`scenes.json`), and the browser reads them too; the browser does not watch
them for changes yet.

### `update(state input)`

```json
{"dt": 0.0167, "tick": 42,
 "keys":     {"left": true, "mouse-right": true},  // keys and buttons held now
 "pressed":  {"space": true},       // pressed since the last update
 "released": {},
 "repeated": {},                    // keys the OS auto-repeated (held down)
 "mouse": {"x": 120, "y": 80, "down": false, "pressed": false, "released": false,
           "wheel": 0, "wheel-x": 0, "clicks": 0, "dx": 0, "dy": 0, "locked": false},
 "text": "",                        // characters typed since the last update
 "paste": "...",                    // only after Ctrl+V / Cmd+V: the clipboard's text
 "woke": "timer",                   // turn-based, only on an update-again ("again") or wake-in ("timer") update
 "preedit": {"text": "ni", "cursor": [0 2]},  // only while an IME is composing, see Text
 "close": true,                     // only when the window was closed after an ask-close effect
 "music": {"name" "waltz" "pos" 3.42 "playing" true},  // only while music is set, see below
 "pads": [],                        // connected gamepads, see below
 "touches": []}                     // fingers on the screen, see below
```

Key names: `left right up down space enter escape tab backspace delete home end
pageup pagedown insert shift ctrl alt`, `f1`–`f12`, `a`–`z`, `0`–`9` and the punctuation keys
`, . / - = [ ] ; '`, the backtick and the backslash.
The engine keeps F1 (overlay), F2 (pause) and F11 (fullscreen) on the
desktop, so games do not see those there; PageUp/PageDown scroll the overlay while it is open.
In the browser games see every F key, but F5, F11 and F12 also keep their browser meaning
(reload, fullscreen, developer tools). Punctuation names the physical key, so Shift+`,` is still `,`.

- **Mouse.** Coordinates are in logical canvas pixels. `down`/`pressed`/`released`
  are the left button. Every button is also a key name, `mouse-left`, `mouse-right`,
  `mouse-middle`, `mouse-back` and `mouse-forward`, in `keys`, `pressed` and `released`.
  `wheel` is how far the wheel turned since the last update, in lines, positive
  toward you (scrolling down); `wheel-x` is sideways. Each turn also presses
  `wheel-up`/`wheel-down` (or `wheel-left`/`wheel-right`), which only ever appear in `pressed`.
  `clicks` is 1, 2 or 3 in the update where a button went down as a single, double or
  triple click (presses of that button within 500 ms and 4 pixels), and 0 otherwise.
  `dx`/`dy` is how far the mouse moved since the last update, in canvas pixels.
  `{"cursor" "lock"}` hides the pointer and holds it in the window for mouse look:
  `locked` is true once it took hold, and then `x`/`y` stay put while `dx`/`dy` keep
  coming at the window's edge. Any other `cursor` effect lets it go. On the desktop it
  is let go while another window has the focus; in the browser it takes hold only after
  a click (the next click on the canvas, if the effect came at another time), and
  Escape lets it go until the next click. `games/cubes` has mouse look on right click.
- **Text.** `text` holds the characters typed since the last update, after the
  keyboard layout and shift are applied. Backspace and enter stay keys; when a key
  is held down its repeats show up in `repeated` (and in `text`).
  The prelude's `type-into(s in)` edits a string with both. Ctrl+V (Cmd+V on a Mac)
  puts the clipboard's text in `paste` and still presses `v`; the `copy` effect writes it.
  **IME (desktop).** Text an input method commits (Chinese, Japanese, Korean) arrives in `text` like
  typed text. What it is still composing is `preedit`, `{"text" "..." "cursor" [from to]}` (`cursor`
  is the cursor or selection as character indexes, or nil), present only while composing; it stays
  until the IME changes it, is recorded like the rest of the input, and is not shared online. The
  IME is off until the game asks for it with the `ime` effect; `ui-text-field` and `ui-text-area` do
  that while they have the focus, draw the preedit at the caret and put the candidate window by it.
  The browser does the same through a hidden text area at the caret while the `ime` effect is on.
- **Music.** `input.music` is `{"name" "waltz" "pos" 3.42 "playing" true}` while a `music` effect
  has set a track, and absent otherwise: `pos` is the seconds into the track (after its loop),
  `playing` is false while the track waits (the browser's first click or key press) or has
  not begun. A crossfade reports the new track from its start. It is recorded with the rest of the
  input, so `--record`, replays and rollback get the same values (a replay uses the recorded
  one, not the live audio). Where the engine has no audio (`--mute`, `replay`, `shot`, no
  audio device, a build without the `audio` feature) `pos` is the update time since the music
  was set (the sum of the updates' `dt`, with `playing` true and no loop wrap), so a turn-based
  game with `dt` 0 sees 0. On a device the desktop reads it from the playing track (what the audio
  thread has taken, a few milliseconds ahead of the speakers) and the browser from the
  AudioContext clock. Not part of online input: each machine hears its own. See [sound](docs/prelude/sound.md#where-the-music-is).
- **Gamepads.** `gilrs` on the desktop and the Gamepad API in the browser. Each pad is
  `{"id" 0 "name" "..." "buttons" {...} "pressed" {...} "released" {...} "axes" {...}}`.
  Buttons use the browser's standard layout: `a b x y` (bottom, right, left, top),
  `lb rb lt rt`, `back start guide`, `l3 r3` (stick clicks) and `up down left right`
  (the d-pad). A stick pushed past halfway also holds `lstick-left`, `rstick-down`
  and so on. Axes are `lx ly rx ry` from -1 to 1 (y is positive down) and the
  triggers `lt rt` from 0 to 1. Buttons of every pad are also key names with a `pad-`
  prefix (`pad-a`, `pad-start`, `pad-lstick-up`), so action bindings can use them;
  `input-stick` and `input-trigger` read the analog values.
  The `rumble` effect shakes a pad (gilrs force feedback on the desktop, the
  Gamepad API's `vibrationActuator` in the browser); pads that can't rumble ignore it.
  On Linux the `gamepad` feature needs libudev (`libudev-dev` to build); build with
  `--no-default-features --features audio` to leave it out.
  On the desktop, pads named in `SDL_GAMECONTROLLER_IGNORE_DEVICES` (`0xVID/0xPID` pairs split by
  commas, or `@FILE`), or left out of `SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT`, are hidden, as SDL
  games hide them. Steam sets the first to the controllers Steam Input stands in for, so a Steam Deck
  or a pad configured in Steam shows up once, as Steam's virtual pad; the engine prints the pads it
  hides.

- **Touch.** `touches` lists the fingers on the screen, sorted by `id`:
  `{"id" 0 "x" 120 "y" 80 "pressed" false "released" false}`, in logical canvas pixels
  like the mouse. `pressed` is true in the update the finger went down; a finger that
  came up (or that the OS cancelled) shows once more with `released` true, then is gone,
  and a quick tap can have both. Ids are small (the lowest one free when the finger went
  down) and stay the same while the finger is down. Desktop touch screens go through
  winit, the browser through pointer events (the canvas sets `touch-action: none`, so
  a finger drags in the game instead of scrolling the page). Mouse UIs keep working: on
  the desktop the first finger down also moves the mouse and holds `mouse-left`; in the
  browser the browser's own emulation clicks the mouse on a tap. Hosted games get the
  fingers over their canvas, in their own coordinates. On-screen buttons and sticks
  (`touch-<name>` keys) come from `input.yaml`, see
  [touch controls](docs/prelude/input.md#touch-controls).
All of this is part of the input map, so `--record` writes it and `replay` and
`shot` feed it back exactly. Turn-based games (`tick-rate: 0`) update on any press,
repeat, typed text, paste, wheel turn or finger going down or up; with `wake: [mouse-move]`
in `config()` also when the mouse or a finger moves (at most once a frame) or a mouse button
is let go. A `tick-rate` effect
switches between the two while the game runs, say to go real-time while dragging.

`close` is only there after the game returned `{"ask-close" true}` (unsaved work) and
the player then closed the window: the game can ask what to do and quit with
`{"quit" true}`, or keep going. A game that is stopped by an error, paused in the
devtools, online, or replaying closes at once, and so does a second close before the
game has updated. The browser can't ask the game, so there `ask-close` makes the page
show its own "leave site?" prompt instead.

`update` returns the next state. To ask the engine to do something, return
`fx(state effect...)` instead:

| Effect | Meaning |
|---|---|
| `{"sound" "hit"}` | play `assets/hit.wav`, `.ogg` or `.mp3` once; optional `"volume"` (1), `"pitch"` (1; 2 is an octave up), `"pan"` (-1 left .. 1 right) and `"at"` (start that many seconds after the tick's nominal time, for sequencers: see [sound](docs/prelude/sound.md#timing-a-sound-within-its-tick)) |
| `{"sound-make" "blip" "rate" 22050 "samples" [0 0.3 0.6 ...]}` | make a sound from samples (-1 to 1; `"channels" 2` for interleaved stereo; `"rate"` 44100 by default): `{"sound" "blip"}` then plays it, as a one-shot or a voice, instead of a file. Also honoured from `init`. See [sound](docs/prelude/sound.md#sounds-from-samples) |
| `{"sound" "engine" "id" "car" "loop" true}` | a voice: plays (`"loop"` loops it) until it ends or is stopped; the same `"id"` again changes its volume, pitch and pan live; `"fade"` fades it in or ramps a change (seconds). A loop without an id is its own id. A restart stops every voice. See [sound](docs/prelude/sound.md#voices) |
| `{"sound-stop" "car" "fade" 0.3}` | stop a voice, fading out over `"fade"` seconds; `nil` stops every voice; `"at"` times it like a sound's |
| `{"music" "theme"}` | loop `assets/theme.*` as music, with optional `"volume"`; the same track again only changes the volume, `nil` stops it. `"fade"` (seconds) crossfades from the track playing, fades out on `nil` or ramps the volume |
| `{"volume" {"master" 0.8 "music" 0.5 "sound" 1}}` | the player's volume settings, each 0 to 1 (1 at start): they scale every later sound and the music at once; a level left out stays. Also honoured from `init`. See [sound](docs/prelude/sound.md#volume-settings) |
| `{"log" "text"}` | print to the console |
| `{"title" "text"}` | set the window title |
| `{"fullscreen" true}` | enter (`true`) or leave (`false`) fullscreen, or toggle it (`"toggle"`). In the browser this works only right after a key press or click |
| `{"physics" "add" "id" "ball" ...}` | change the physics world: add, move, push or remove bodies, join them, cast rays. See [Physics](#physics) |
| `{"save" data "slot" "main"}` | write a save slot (`"main"` when `slot` is left out); `nil` data deletes it. Slots that start with `_` are kept for the engine and the prelude (`_save` writes those) |
| `{"load" "world"}` | read a save slot back while running: the next update's `input.load` is `{"world" data}` (`nil` when empty). Off in online games. See [save](docs/prelude/save.md#loading-while-the-game-runs) |
| `{"lobby" "list"}` | in a relay's lobby: list, join or leave rooms. See [lobby](docs/prelude/lobby.md) |
| `{"pick" [x y] "tag" "hover"}` | which draw `id`s are under a canvas point; the next update gets `input.picks` = `{"hover" [id ...]}`, topmost first. See [pick](docs/prelude/pick.md) |
| `{"pick" "mesh" "mesh" "robot" "tag" "robot"}` | a 3D mesh's animation clips and their lengths in seconds, and its bounds: `input.picks` = `{"robot" {"anims" {name seconds} "bounds" [lo hi]}}`. See [Animated meshes](#animated-meshes) |
| `{"tick-rate" 60}` | change the update rate until the next `init`; 0 is turn-based. Each input records its `dt`, so replays still match |
| `{"update-again" true}` | a turn-based game: one more update straight away, with `input.woke` `"again"` and nothing pressed. For widgets built before this update changed the state (the ui prelude asks for it itself after a frame with ui events). A game that asks every time runs at most about 60 of them a second. Not online |
| `{"wake-in" 1.0}` | a turn-based game: one more update after that many seconds, with `input.woke` `"timer"`; a later one replaces it, `null` cancels it. An app that changes once a second can stay turn-based. Not online |
| `{"mesh-make" "chunk" "positions" [x y z ...] "indices" [...]}` | make a 3D mesh from vertex data and draw it by name afterwards (also `normals`, `uvs`, `colors`; `{"mesh-free" "chunk"}` removes it). See [Meshes made at run time](#meshes-made-at-run-time) |
| `{"copy" "text"}` | put text on the system clipboard (the browser's Clipboard API) |
| `{"open" "https://example.com"}` | open a web address in the player's browser (`http`, `https`) or a `mailto:` address in their mail app, through the system's opener (`xdg-open`, macOS `open`, Windows' URL handler); in the browser a new tab, then or on the player's next click or key press if the browser blocked it. For links in notes, credits, "report a bug" and store pages. Other schemes (files, `javascript:`) are refused with a log line. Replays, `shot` and hosted games only print `[open] address`; online games drop it, since every machine runs every player's update |
| `{"content-scale" 1.5}` | zoom a resizable game (0.5 to 4, 1 is normal): its canvas becomes the window divided by this, so text, widgets and the mouse scale together. Also honoured from `init`. Fixed-size and `scale: integer` games ignore it. See [accessibility](docs/accessibility.md#zoom-resizable-games) |
| `{"font-fallback" "auto"}` | draw the CJK characters a font lacks with a font the player has installed instead of the missing glyph (the browser uses its own fonts). The value picks the style, since Han characters look different in Chinese, Japanese and Korean: `auto` (the player's language), `zh-hans`, `zh-hant`, `ja`, `ko`, or `off`. They measure one em either way (see [text](docs/prelude/text.md)). What it draws depends on the player's fonts, so use it for tools and debug text, not for a game's own art; the editor turns it on. Also honoured from `init` |
| `{"cursor" "pointer"}` | the mouse cursor over the game: `default pointer text move grab grabbing crosshair ew-resize ns-resize not-allowed`, `none` (hidden), `lock` (hidden and held in the window for mouse look, see input.mouse), or an image, `{"image" "hand" "hot" [4 2]}` (`assets/hand.png`, pointing from the pixel `hot`) |
| `{"rumble" 0 "strong" 0.8 "weak" 0.3 "secs" 0.2}` | shake gamepad `0` (its `id`; `"all"` for every pad): `strong` is the big low motor and `weak` the small high one, each 0 to 1, for `secs` (0.2; at most 5). A new rumble replaces the one playing; `"secs" 0` stops it. Output only, like sound |
| `{"fs" "read" "id" "lvl" "path" "scenes/a.yaml" "as" "yaml"}` | list, read, write, rename, copy, delete files in the game's folder, or in the player's own folder for paths that start with `user://` (`engine://notices.yaml` reads the engine's license list, `engine://packages.yaml` its built-in packages); the next update gets `input.fs` = `{"lvl" answer}`. `save-as`, `offer` and `open-file` ask the player for a file of their own, through a save or open dialog (a download or file picker in the browser), and answer once they chose. See [fs](docs/prelude/fs.md) |
| `{"http" "get" "id" "top" "url" "https://api.example.com/top"}` | a GET (or `"post"` with a JSON `"body"`) to a host listed in `config` `http`; an input after the response came back gets `input.http` = `{"top" {"ok" true "status" 200 "body" data}}`. Recorded, so replays need no server. Online it is sent once its tick is settled, by player `"from"` (default 0) only, and its answer is not delivered. A header value `{"secret" "github"}` is filled in from the stored secrets as the request goes out. With `"as" "image" "name" n` the response is a PNG or JPEG that sprites, tilemaps and meshes draw by name `n` (answer `{"ok" true "status" 200 "image" n "size" [w h]}`). See [http](docs/prelude/http.md) |
| `{"image-drop" "tile-5-3-12"}` | forget an image fetched with `"as" "image"` (a tile cache stays bounded). See [http](docs/prelude/http.md#images) |
| `{"source" "sysstat" "call" "sample" "id" "cpu"}` | asks a plugin's source (one the game `requires:`) to read the outside world; a later input gets `input.sources` = `{"cpu" {"ok" true "value" data}}`. `"open"` instead of `"call"` starts a stream whose events come in each input that has some, until `{"source" nil "close" "cpu"}`. Recorded, so replays, `shot` and `test` never call it; off online and in hosted games. See [source](docs/prelude/source.md) and [docs/plugins.md](docs/plugins.md#sources) |
| `{"secret" "set" "name" "github" "value" v}` | keep an API token the player gave out of the state, saves and recordings (the player's data folder on the desktop, page storage in the browser; nil forgets it), for `http` headers to name. Only an interactive run keeps it. See [http](docs/prelude/http.md#secrets-api-tokens) |
| `{"game" "open" "id" "edit" "dir" "games/tumble"}` | run another game beside this one (open, restart, play, pause, step, keep, recall, state, close); the next update gets `input.games`. See [host](docs/prelude/host.md) |
| `{"ime" {"x" 10 "y" 20 "w" 2 "h" 16}}` | allow the IME (input method) while a text box has the focus, its candidate window by the caret at that canvas rect; `false` turns it off. See input.preedit. `ui-text-field` and `ui-text-area` send it themselves |
| `{"screen-keyboard" true}` | open the system's on-screen keyboard; `false` closes it. Only Steam's is wired up: under Steam's gamepad UI (Steam Deck Game Mode) the desktop engine opens `steam://open/keyboard`, which needs no Steamworks; elsewhere it does nothing. `GAY_ENGINE_SCREEN_KEYBOARD=steam` forces it on (desktop Big Picture), `off` turns it off. `ui-text-field` and `ui-text-area` send it themselves when tapped or pressed with pad-a (not when the focus only moves to them), and false when they lose the focus |
| `{"quit" true}` | exit |
| `{"ask-close" true}` | there is unsaved work: on the desktop, closing the window doesn't quit but gives the next update `input.close` (ask, then return `quit`); in the browser, leaving the page asks first. `false` turns it off |

Save slots go to `<game>/saves/<slot>.json` under `run`, to the player's data folder
(`~/.local/share/<game>/saves/` on Linux) in a desktop bundle, and to `localStorage` in
the browser. Online games start with none (every machine's `init` sees the same), but
their saves go to the same slots, so the next offline start sees them. `run --record` stores the slots the game started with in the
recording, and `replay` and `shot` start from those and never write, so replays
stay deterministic. See [docs/prelude/save.md](docs/prelude/save.md).

Sound is output only, so it never affects record/replay. `replay`, `shot` and
`run --mute` stay silent and print `[sound] name` instead, and so does `run` when
there is no audio device (a voice prints `[sound] name id=car loop` when it starts and
`[sound-stop] car` when stopped). The [sound](docs/prelude/sound.md) prelude module has
helpers: `play-sound` (a list of names plays one of them, picked by `fx` with the
state's seed), `stop-sound`, `play-sound-at` (pans and fades by the scene camera),
`play-music`, `stop-music`, `sound-pan`, `sound-falloff` and `roll-pitch`.

Rumble, the cursor and the window icon are output only too. `shot` and hosted games
print `[rumble] pad 0 strong 0.8 weak 0.3 secs 0.2` instead of rumbling, and so does
`run` without gamepad support (built without `gamepad`, or no udev).

### `view(state)`

This returns a list of draw commands. Coordinates are logical pixels with the origin
at the top left. Colors can be `"#rgb"`, `"#rrggbb"` or `"#rrggbbaa"`, a few names
(`white`, `red`, ...), or `[r g b a]` in 0..1.

| Command | Fields |
|---|---|
| `rect: [x y w h]` | `color`, `fill` (default true), `line` (outline width), `rot` (radians) |
| `circle: [cx cy r]` | `color`, `fill`, `line` |
| `rects: [x y w h ...]`, `circles: [cx cy r ...]` | many shapes in one command (a flat list, 4 or 3 numbers each): `color`, or `colors` with one color per shape, `fill`, `line`, `rot` or `rots` (rects, one per rect, each around its own centre). Much cheaper than a map per shape; see [performance](docs/performance.md#batch-commands-for-many-shapes) |
| `line: [x1 y1 x2 y2]` | `color`, `width` |
| `poly: [[x y] ...]` or `[x0 y0 x1 y1 ...]` | any simple polygon, convex or not: `color`, `fill` (default true), `line` (outline width). The points are pairs or one flat list of numbers (a list whose first item is a number), as for `polyline` and `polylines` too: a flat list is one vector for the whole shape, far less memory for shapes a game keeps in its state |
| `polyline: [[x y] ...]` or `[x0 y0 x1 y1 ...]` | a thick line through the points, without gaps or overlaps at the corners: `color`, or `colors` with one color per point (blended along each segment), `width` (default 2), `joint` (`miter`, the default, `round` or `bevel`; a miter longer than 4 half widths becomes a bevel), `cap` at the two ends (`butt`, the default, `square` or `round`), `closed: true` (joins the last point back to the first, no caps). See below |
| `polylines: [[x0 y0 x1 y1 ...] ...]` | many polylines of one style in one command (rivers, borders, graph edges): `color`, or `colors` with one color per line, and the shared `width`, `joint`, `cap` and `closed` of `polyline` |
| `text: "..."` | `x`, `y` (top left), `size` (multiples of the 8px font, default 2), `color`, `align` (`left`/`center`/`right`), `font` (see below), `outline: [width color]`, `shadow: [dx dy color]`, `bold`, `italic` (see below) |
| `sprite: name` | loads `assets/<name>.png`; `x`, `y`, `w`, `h`, `rot`, `color` (tint and alpha), `region`, `flip-x`, `flip-y`, `pivot` (see below); `fit: true` fits the image (or region) inside `w` x `h` keeping its shape, centred, with `x` `y` the box's top left; `filter: nearest\|linear` overrides the game's `config` filter (see below); `normal: name` gives it a normal map for [2D lights](#normal-maps); `slice: [l t r b]` (+ `slice-mode: tile`) and `repeat: true \| x \| y` (+ `offset: [u v]`), see [Nine-slice and repeating sprites](#nine-slice-and-repeating-sprites) |
| `sprites: [x y w h ...]` | many copies of one image in one command (4 numbers each, placed like a plain `sprite`): `sprite` (the image name), `color` or `colors` (one per sprite), `rot` or `rots`, `region` or `regions`, and shared `pivot`, `flip-x`, `flip-y`, `filter`, `normal`. No `fit`, `slice` or `repeat`. For particles, bullets, crowds |
| `particles: name` | a [particle file](docs/prelude/particle-file.md#drawing-a-system) system worked out at `t` seconds: `seed`, `x`, `y`, `rot`, `scale`, `with` (params), `burst`, `rate`, `until`, `path`. Draws as one batch per output block. Effect files (`vfx-view`) make these for you |
| `tilemap: [[cell ...] ...]` | rows of cells from one sheet, drawn as one batch: `sheet`, `tile` (tile size in the sheet), `size` (drawn cell size, default `tile`), `x`, `y`, `color`, `filter`; cells can be flipped (see below) |
| `group: [cmd ...]` | draws its commands moved by `x`, `y`, scaled by `scale` (a number or `[sx sy]`) and rotated by `rot` around `origin: [ox oy]` (default `[0 0]`), and cut to `clip: [x y w h]` if given (see below). Groups nest. A group with `pos: [x y z]`, `matrix`, a `scale` of three numbers or a `rot` list is a 3D group, which moves the meshes and billboards inside it instead: see [3D groups](#3d-groups). |
| `light2d: [x y]` | a 2D light in a lit group: `radius` (default 100), `color`, `energy` (default 1), `cone` (its width in radians; without one, a point light), `rot` (the way a cone points), `soft` (0..1, how much of the cone's edge fades, default 0.2), `height` (how far above the canvas it is, for [normal maps](#normal-maps); default a quarter of `radius`), `shadows: false` (ignore the group's occluders), `penumbra` (how wide the lamp is, in pixels: wider casts softer [shadows](#shadows); default 0). See [2D lights](#2d-lights) |
| `mesh: name`, `camera3d: [x y z]`, `light3d: [dx dy dz]` (or a point light, with `pos`) | 3D, see [3D](#3d) below |
| `canvas: name` | draws `draw: [cmd ...]` into an image of `size: [w h]` pixels over `background` (default clear) that later commands name like a PNG: `sprite`, `sprites`, a tilemap `sheet`, a `mesh` `texture`, a `billboard`. Draws nothing where it stands. See [Canvases](#canvases) |
| `viewport: id` | a hosted game's last view in `rect: [x y w h]`, with `camera` `{x y zoom}`, `camera3d`, `cut-y`, `full-bright` and `input`. See [host](docs/prelude/host.md) |

Any command may carry `blend: add`: its colour is added to what is under it (scaled by its
alpha) instead of covering it, for glows, fire, sparks and light. `blend: alpha` is the
default. On a `group` it is the blend of every command inside that doesn't name its own.
Shapes, text, sprites, tilemaps and `defshader` shaders all take it. The renderer adds in
linear light, so a stack of dim adds is a little brighter than the same adds done in sRGB
(as CSS's `lighter` does).

Any command may also carry `id: "name"`. Drawing ignores it; the `pick` effect
uses it to say what is under a point (see [pick](docs/prelude/pick.md)). On a
batch command the id covers the outline around all of its shapes, so give
pickable things their own commands.

A `group` is how cameras and screen shake work: a child point `p` lands at
`(x, y) + origin + rotate(rot, scale * (p - origin))`. The
[juice](docs/prelude/juice.md) prelude module builds these for you
(`camera-view`, `juice-view`).

`poly` fills any polygon whose edges don't cross: it is cut into triangles by ear
clipping (a convex one gets the fan from its first point it always had). A polygon
that crosses itself still fills, though not by the even-odd or nonzero rule.
`polyline` is for paths, ropes, graphs and outlines with clean corners: a
`line` per segment leaves gaps or overlaps at the joints. A translucent polyline
can still darken where a sharp corner's segments overlap on its inside. In the
browser the wgpu renderer draws both as on the desktop.

`clip: [x y w h]` on a group draws its commands only inside that rect, given in
the group's parent coordinates (the same space as its `x`, `y`), so a scroll view
moves its children with `y` and keeps `clip` still. Under a rotated or scaled
parent the clip is the screen box around the turned rect; nested clips
intersect. `pick` ignores what is clipped away. A clipped group that holds 3D
commands gets its own 3D view: see [3D](#3d).

### Sprite sheets

A sheet is `assets/<name>.png` plus `assets/<name>.atlas.json`, which names
parts of the image:

```json
{"regions": {
  "idle":   {"rect": [0, 0, 16, 16], "pivot": [0.5, 1]},
  "run-1":  {"rect": [16, 0, 16, 16], "pivot": [0.5, 1]},
  "coin-1": [0, 16, 16, 16]
}}
```

A region is `[x y w h]` in pixels of the image, or a map with `rect`, an
optional `pivot` and an optional `slice` (see below). Draw one with `region:`:

```yaml
- sprite: sheet
  region: run-1
  x:: s.x          # where the pivot lands
  y:: s.y
  w: 64            # default: the region's size
  h: 64
  flip-x:: s.facing < 0
```

- `pivot: [px py]` is a point in 0..1 of the drawn size: `[0.5, 1]` is the
  bottom centre. With a pivot, `x y` is where that point lands and `rot` turns
  around it. A command's `pivot` overrides the region's. Without either,
  `x y` is the top-left corner and `rot` turns around the centre, as before.
- `flip-x` / `flip-y` mirror the image around its pivot, so the pivot stays on
  the same pixel of the art (a character turning around keeps its feet in place).
- Without `region`, the whole image is drawn.
- **Filtering.** Sprites are sampled with nearest filtering by default, so pixel
  art stays sharp when scaled. Hand-drawn or high-resolution art that is scaled
  down or rotated looks better smooth: `filter: linear` in `config()` makes it
  the game's default, and `filter: linear` or `filter: nearest` on a `sprite` or
  `tilemap` command (or a scene look or tilemap layer) chooses for that one
  draw. Linear sampling is bilinear between pixels and blends between mipmaps
  (half-size copies made when the image is first drawn smooth), so a big image
  drawn small doesn't shimmer. Transparent pixels take their neighbours'
  colour in the smooth copy, so edges don't get a dark fringe. In a sheet,
  smooth sampling can pick up a little of the next region at a region's edge,
  more so when drawn much smaller; leave a pixel or two of space between
  regions that are drawn smooth. Text and shapes are not affected.
- The desktop engine reads changed PNG and atlas files again when `main.ys`
  hot-reloads. The browser keeps the ones it loaded until the game is reopened.
- The prelude's [sprite](docs/prelude/sprite.md) module plays frame animations
  over regions, written in code or kept as clip files (`animations/<name>.yaml`)
  that scene entities can play from their `look`. `games/sprites` shows all of this.
- The scene editor's Assets tool slices a sheet into regions and sets their
  pivots (grid or hand-drawn), and `gay-engine edit <dir> --cmd` has the same
  as the `slice` command: see [docs/editor.md](docs/editor.md#slicing-a-sprite-sheet).

### Canvases

A `canvas` command draws other commands into an image at run time, which any command that
takes an image name can then use: paint a skin and see it on a model, draw a minimap once and
show it as a sprite, build a tileset in code. `games/easel` paints one and shows it as a
sprite, as a tilemap's sheet and on a turning cube.

```yaml
- canvas: skin             # the image's name, used like assets/skin.png
  size: [32, 32]           # in pixels, 1 to 4096 a side
  background: '#ffffff'    # default: clear
  draw:                    # any 2D or 3D commands, with (0, 0) the image's top left
  - rects: [0, 0, 1, 1,  1, 0, 1, 1]
    colors: ['#e05a47', '#3f6fd8']
- mesh: cube
  texture: skin
```

- The picture comes from the game's state, as the rest of the view does: keep the strokes or
  cells in the state and draw them into the canvas each frame. The engine keeps the image on
  the GPU and draws it again only when the canvas's `draw`, `size` or `background` change, so
  a still picture costs a hash of its commands per frame. Saves, replays, rollback, `shot` and
  `movie` need nothing more.
- Put the canvas before the commands that use it. A frame whose view has no `canvas` of that
  name no longer has the image, so a sprite naming it then looks for `assets/<name>.png`.
- A canvas may use other canvases drawn before it, but not itself, and `post` passes don't run
  inside one. Shaders that move with `time` are drawn at the time the canvas last changed.
- Over a clear background, soft edges (smooth text, `filter: linear` sprites) come out a little
  darker where they are partly clear; give it a `background` when that shows.
- In a hosted game's `viewport`, canvas names are the hosted game's own, as asset names are.

### Nine-slice and repeating sprites

A sprite can be drawn at any size without stretching its corners, or repeat
across its box instead of stretching:

```yaml
- sprite: ui
  region: panel
  slice: [8, 8, 8, 8]   # left top right bottom, in pixels of the region
  x: 20
  y: 20
  w: 200                # the box the sprite fills
  h: 120
- sprite: hills
  repeat: x             # true (both ways), x or y
  offset:: [s.scroll * 0.5, 0]
  x: 0
  y: 150
  w: 480
  h: 72
```

- `slice: [left top right bottom]` keeps those borders of the image (or region) at
  their pixel size: the corners never scale, the edges stretch along their length
  and the middle stretches both ways. `slice-mode: tile` repeats the edges and the
  middle at their own size instead of stretching them (the last copy is cut off).
  When the box is narrower or shorter than the two borders, they shrink together.
- An atlas region can carry its slice, `{"rect": [0, 0, 24, 24], "slice": [8, 8, 8, 8]}`,
  so every draw of that region is sliced; a command's `slice` overrides it
  (`[0, 0, 0, 0]` turns it off).
- `repeat: true` tiles the image (or region) across `w` x `h` at its own pixel size,
  cut off at the box's edges; `repeat: x` or `y` repeats along one axis and stretches
  along the other. `offset: [u v]` is the image pixel that the box's top left shows,
  so a growing offset scrolls the image left (or up) and wraps around: a scrolling
  background is one command. In scene files, image layers with `repeat` and
  `parallax` do this for you (see [docs/prelude/scene.md](docs/prelude/scene.md#parallax-and-image-layers)).
- `flip-x`, `flip-y`, `rot`, `pivot`, `color` and `fit` work as for any sprite (a flip
  mirrors the whole sliced image). A sprite is drawn as one quad per piece; one command
  may draw at most 16384 pieces (a 1 px image repeated over a big box is an error).
- The ui kit's theme can draw panels and buttons this way (`"panel-sprite"` and
  `"button-sprite"`, see [docs/prelude/ui.md](docs/prelude/ui.md#theme)).
  `games/skyline` shows all of this.

### Tilemaps

A `tilemap` command draws a whole grid of tiles from one sheet in a single
batch, which is much cheaper than a sprite per cell:

```yaml
- tilemap: [[1, 1, 1], [1, 0, 2]]
  sheet: tiles       # assets/tiles.png
  tile: 16           # tiles in the sheet are 16x16 (or [w h])
  size: 32           # each cell is drawn 32x32 (default: the tile size)
  x: 0
  y: 0
```

- A cell is an index into the sheet, counting `tile`-sized tiles left to right,
  then top to bottom; or `[col row]`, the tile at that column and row of the
  sheet (also needs `tile`); or the name of a region in `assets/<sheet>.atlas.json`
  (then `tile` is optional); or `nil`, a negative number or `""` for an empty cell.
- `[col row flip]` and `{region: name, flip: n}` draw a cell mirrored: `flip` is
  0 (none), 1 (in X), 2 (in Y) or 3 (both), the same bits as LDtk's `f`.
- `filter: linear` (or `nearest`) samples the sheet smoothly or not, as for a
  sprite; the default is the game's `config` filter.
- The [tilemap](docs/prelude/tilemap.md) prelude module parses text grids into
  rows, builds this command with `tilemap-view`, and does tile collision and A*
  pathfinding. The [terrain](docs/prelude/terrain.md) module picks edge and
  corner tiles for terrains (autotiling) from a tileset file.

### Text and fonts

Text uses the built-in 8px bitmap font unless the command names a font:

```yaml
- text: Game over
  font: outfit       # assets/outfit.ttf (or .otf)
  size: 32           # the font size in pixels (em size, like CSS font-size); default 16
  x: 320
  y: 40              # the top of the first line
  align: center
```

- Any TTF or OTF file in the game's `assets/` folder is a font, named by its file name.
  A CJK character the font lacks takes one em and draws as the missing glyph, or with an
  installed font after a `font-fallback` effect (see Effects).
- **Fallback fonts.** An entry of the config's `fonts` list can name a font's fallbacks:
  `fonts: [huninn, {name: mono, fallback: [huninn, noto-kr]}]`. A character `mono` lacks
  then comes from the first of those fonts that has it, with that font's advance, on
  `mono`'s baseline, and `text-width` measures it the same way. So `綠茶` in a monospace
  code span draws in the CJK font, and the rest of the span stays monospace. A character
  none of them has falls back as above. The browser loads the fallback fonts too.
  Glyphs are rasterized on first use at the window's real pixel size, so text stays sharp
  when the window is scaled.
- Lines are the font's line height apart. Kerning and ligatures are not applied, so widths
  are the sum of the glyph advances, which is what `text-width` adds up.
- To measure, wrap or center text in `update` or `view`, use the prelude's
  [text helpers](docs/prelude/text.md): `text-width`, `text-height`, `text-line-height`
  and `text-wrap`. They know each font's metrics because the engine hands them to the
  prelude when `main.ys` loads.
- **Outline and shadow.** `outline: [width color]` draws a border `width` pixels wide
  around every glyph, and `shadow: [dx dy color]` a copy of the text (with its outline,
  if any) moved by `dx dy`, under it. The colour may be left out (black). The whole
  shadow is drawn first, then the whole outline, then the text, so outlines don't cover
  the next letter. They don't change `text-width` or where the text goes, and they
  don't widen the box `pick` uses. In a TTF font the outline is the glyph grown by
  `width` (anti-aliased, at most 32 screen pixels); the bitmap font draws it as copies of
  the text offset around it. A translucent outline colour shows darker where two
  letters' outlines overlap.

  ```yaml
  - text: SCORE 120
    x: 16
    y: 16
    font: outfit
    size: 28
    outline: [3, '#1b1030']
    shadow: [2, 3, '#00000080']
  ```

  In a flow list, YAML needs commas: `[3, '#1b1030']`, not `[3 '#1b1030']`.
- **Bold and italic.** `bold: true` draws each glyph a second time a little to the right
  (one font pixel in the bitmap font, `size / 16` in a TTF font), and `italic: true` slants
  the glyphs about the baseline (0.2 pixels right per pixel up, about 11 degrees). Both are
  faked from the one font, so neither changes `text-width`; for real bold or italic, add
  the font file (`outfit-bold.ttf`) and name it. They work with outlines and shadows, and
  the same on desktop and in the browser.
- **Rich text.** For several colours, styles, icons or effects in one string, the
  [rich](docs/prelude/rich.md) prelude module reads BBCode-style tags,
  `"Press [key jump] to [color=gold]jump[/color]"`, and builds the text commands.
- In the browser the wgpu renderer draws TTF text as natively. A page can't list a folder, so the
  browser loads only the fonts named in `config()` under `fonts:`. Native runs load every
  font in `assets/` either way.

### 2D lights

A `group` with `ambient: color` is a lit group: everything it draws is multiplied by the
ambient colour plus the `light2d` lights inside it, so the dark parts of a level stay dark
and lamps light up their surroundings. Draw the HUD after the group and it stays unlit.

```yaml
- group:
  - rect: [0, 0, 640, 360]       # the floor, lit
    color: '#8a7a68'
  - light2d: [120, 230]          # a lantern: a point light
    radius: 150
    color: '#ffd59a'
  - light2d: [600, 200]          # a searchlight: a cone pointing left
    radius: 320
    cone: 0.6
    rot: 3.14
    color: '#a8ccff'
  - circle: [60, 300, 5]         # a flame isn't darkened
    color: '#ffc061'
    unlit: true
  ambient: '#262630'
- text: HUD                      # after the group: unlit
```

- A light fades from full at its centre to nothing at `radius`. A cone is lit inside
  `cone` radians around `rot`, its edge fading over `soft` of its half width. Lights add up
  in linear light; `energy` above 1 (or several lights) can brighten past the colour drawn.
- The group's `x`, `y`, `scale` and `rot` move, size and turn its lights with the rest, so a
  camera group with `ambient` lights the world and not the HUD. A light lights only its own
  lit group (the innermost group with `ambient` it is in); a `light2d` outside any is an error.
- `unlit: true` on a command (or a group) inside a lit group draws it unlit. Shapes, text,
  sprites, tilemaps, particles and `defshader` shaders are all lit (a shader's colour is lit
  after it runs); `post` passes, 3D meshes and hosted viewports are not. Particles in a lit
  group are worked out on the CPU.
- A frame can hold up to 128 lights. Every pixel of a lit group adds up all of its group's
  lights, so many big lights over a full screen cost GPU time; WebGPU, WebGL2 and the desktop
  draw them the same.
- Scene files light their entities with light looks and a scene `ambient`: see
  [scene](docs/prelude/scene.md#lights). `games/lantern` is a lit cellar.

#### Normal maps

A sprite, `sprites` or `tilemap` in a lit group can name a normal map: a second image,
laid out like its own (same size or same proportions, same regions and tiles), whose
colours say which way each pixel's surface faces. Lights then shade its bumps, rims and
bricks from the side they shine from, and the shading turns as the light moves.

```yaml
- group:
  - tilemap: [[0, 1, 0], [1, 0, 1]]
    sheet: bricks
    tile: 32
    normal: bricks-n               # assets/bricks-n.png, laid out like bricks.png
  - sprite: shield
    normal: shield-n
    x: 200
    y: 180
    flip-x: true                   # the normals flip with it
  - light2d: [320, 90]
    radius: 300
    height: 60                     # lower: light rakes across the bumps
  ambient: '#1c1c26'
```

- The map is OpenGL style (also called Y+): red is how much the surface faces right,
  green up and blue out of the screen, each 0..255 for -1..1, so a flat pixel is
  `#8080ff`. Tools such as Laigter and SpriteIlluminator make one from a sprite; pick
  OpenGL, or flip the green channel of a DirectX (Y-) map.
  `scripts/normal-map.py HEIGHT.png OUT.png` makes one from a grey height map.
- A normal-mapped pixel takes each light times how much it faces it: the light sits
  `height` pixels above the canvas (default a quarter of its `radius`), so a surface
  facing the viewer is lit a little less than the same sprite without a normal map,
  except right under the light. The ambient is the same either way.
- Normals turn with the sprite: `rot`, `flip-x`, `flip-y`, regions, tile flips and the
  groups around it all turn or mirror them.
- It is opt-in: a sprite without `normal`, and anything outside a lit group, draws as it
  always did. Sprites with different normal maps (or none) don't share a draw batch,
  and each normal-mapped pixel reads one more texel and does one more dot product per
  light. WebGPU, WebGL2 and the desktop draw them the same.
- Scene files take `normal` on sprite looks, image layers and tilemap layers, and
  `height` on light looks ([scene](docs/prelude/scene.md#lights)). `games/relief` is a
  brick hall with two shields and a lamp you carry.

#### Shadows

`occluder: true` on a shape, sprite or tilemap in a lit group makes it block its group's
lights: past it, away from each light, there is only the ambient (and the lights it doesn't
block).

```yaml
- group:
  - tilemap: [[1, 1, 1], [1, null, null]]
    sheet: tiles
    tile: 32
    occluder: true                 # a wall: each tile a box, touching tiles one outline
  - circle: [200, 120, 14]         # a pillar
    occluder: true
  - rect: [300, 200, 40, 40]
    color: [0, 0, 0, 0]            # an invisible occluder
    occluder: true
  - light2d: [320, 90]
    radius: 300
    penumbra: 16                   # a wide lamp: soft shadow edges
  ambient: '#16141c'
```

- What blocks is the command's outline: a `poly`'s points (it may be concave), a `rect`'s
  or `circle`'s shape (`rects` and `circles` each item's), an open `polyline` or a `line`
  as a thin wall that blocks from both sides (a `closed: true` polyline as a polygon), and
  the box each sprite or tile is drawn in for `sprite`, `sprites` and `tilemap` (transparent
  pixels block too). Boxes of a `rects`, `sprites` or `tilemap` that touch share no edge,
  so a wall of tiles is one outline. Groups move, scale and turn occluders as they draw them;
  `occluder: true` on a group is an error (put it on its children).
- An occluder's own body stays lit: its shadow starts at its far side. So a lamp lights the
  faces of the walls and pillars around it, and the floor behind them is dark. A light
  inside a closed occluder lights only that inside.
- An occluder blocks every light of its lit group, those before it in the view too; outside
  a lit group `occluder` does nothing. `shadows: false` on a light lets it shine through.
- `penumbra` on a light is how wide the lamp is, in pixels (default 0, sharp shadows): the
  shadow's edges soften the farther they are from the occluder, as a wide lamp's do.
- Shadows are worked out on the GPU once a frame: each light with occluders gets a ring of
  1024 distances (how far it reaches each way), from up to 4096 occluder edges a frame. They
  cost little per pixel (one or two reads per light, nine more with a `penumbra`), so
  WebGPU, WebGL2 and the desktop draw them the same.
- Scene files take `occluder: true` on rect, circle, poly, polyline, line and sprite looks
  and on tilemap layers, and `shadows` and `penumbra` on light looks
  ([scene](docs/prelude/scene.md#lights)). `games/umbra` is a crypt full of shadows.

### Shaders: `defshader`

A draw command can use a fragment shader that the game writes in plain YAMLScript.
The prelude turns the shader into WGSL when `main.ys` loads, and again on hot reload.

```yaml
defshader glow(uv color):
  d =: distance(uv [0.5 0.5])
  pulse =: 0.75 + (0.25 * sin(time * speed))
  a =: if((d > 0.5) 0 (glow-amt * pulse * pow((1 - (d * 2)) 2)))
  =>: vec4(color.rgb a)

defn view(s)::
- rect: [60, 230, 120, 120]
  shader: glow
  color: '#ff6a3d'
  params: {glow-amt: 1.0, speed: 3}
```

- **Inputs.**
  - The two arguments name the texture coordinate and the vertex color (the command's `color:`).
  - `xy` is the canvas position in logical pixels.
  - `size` is the canvas size.
  - `time` is game time in seconds, computed as `tick / tick-rate`. It advances once per update, not per frame, so `shot` and `replay` give identical pixels. In turn-based games (`tick-rate: 0`) it stays 0.
  - `uv` runs 0..1 across a rect, and across the bounding box of a circle, polygon or outline. Text and sprites keep their texture coordinates.
- **Parameters.** Any other free name, here `glow-amt` and `speed`, is a float parameter set per draw command in `params:`. A missing or unknown parameter is reported, so a typo in a name shows up.
  - `name =: param(vec2)` (or `vec3`, `vec4`) declares a vector parameter, given as a list: `params: {sun: [0.5, 0.8, -0.6]}`.
  - `name =: param(vec3 8)` declares an array of up to 8 values (or `param(float 8)` for numbers), given as a list of lists: `params: {balls: [[0, 0, 1], [1, 0, 0.5]]}`. A shorter list leaves the rest 0, so pass the count as another parameter. Index it with `balls.0`, `balls.$i` or `get(balls i)`; an index outside the array reads the nearest end. `count(balls)` is its declared length.
  - Parameters share 56 floats. A float or vector takes its own size (a `vec3` takes 4 unless a float fits after it); each array element takes 4, and a float array 4 per 4 numbers. Too many is reported when the shader loads.
- **Expressions.**
  - Arithmetic and comparisons: `+ - * /` (also unary), `== != < > <= >=` (chains like `0 < x < 1` work), `&& || not`, `%`, `mod`, `inc`, `dec`.
  - Vectors: `[a b]` literals (2–4 values) and swizzles like `c.rgb` or `v.0`.
  - Local bindings with `=:` (a name can be rebound).
  - `if(c a b)` and `cond` with an `else`.
  - `sample(uv)` reads the draw's texture. On plain shapes it returns white.
  - `Math/sin`, `Math/PI` and so on.
  - Any WGSL built-in function: `sin`, `mix`, `smoothstep`, `distance`, ...
  - Helper functions defined with `defshader-fn` (below).
  - Loops of a fixed count, written as `reduce` over `range` (below).
- **Limitations.**
  - `if` and `cond` become WGSL `select`, so both branches are always evaluated and must have the same type (except at the end of a loop body, below).
  - Strings, maps and recursion are not supported.
  - WGSL's derivative functions (`fwidth`, `dpdx`, `dpdy`) can't run inside a loop that may stop early.
  - Inside call arguments, parenthesize infix expressions: `vec4((a * b) 1)`.
- **Errors.** A shader that fails to convert or to validate (with naga) is reported on the console, and its draw commands fall back to the built-in shader.

#### Helper functions and loops

`defshader-fn` defines a helper that any shader can call. It is written like `defn`, and
each call is inlined, so one helper works on floats and on vectors alike. Define it before
the shaders that use it. A helper sees only its arguments and the built-in inputs (`xy`,
`time`, `size`); an array parameter can be passed to it by name.

`reduce(fn([acc i] ...) start range(n))` is a loop that runs `n` times (at most 1024;
`range(a b)` works too, both whole numbers). `i` counts up as a float, and the body's
result is the next `acc`. When the body ends in `if` or `cond`, only the branch taken
runs, and `reduced(x)` there stops the loop with `x`. That makes raymarching a
3D signed distance field possible:

```yaml
defshader-fn smin(a b k):
  h =: clamp((0.5 + (0.5 * ((b - a) / k))) 0 1)
  =>: mix(b a h) - (k * h * (1 - h))

# The scene's distance: the floor, smoothly joined to n balls [x y z radius].
defshader-fn scene(p balls n):
  =>:
    reduce _ (p.y + 1) range(8):
      fn(d i):
        b =: balls.$i
        =>: if((i < n) smin(d (length(p - b.xyz) - b.w) 0.4) d)

defshader march(uv color):
  balls =: param(vec4 8)
  q =: (xy - (size * 0.5)) / size.y
  ro =: vec3(0 0 -4)
  rd =: normalize(vec3(q.x (- q.y) 1.5))
  t =:
    reduce _ 0 range(96):
      fn(t i):
        d =: scene((ro + (rd * t)) balls n)
        if (d < 0.001):
          reduced: t
          else: t + d
  =>: vec4((color.rgb * clamp((1 - (t / 8)) 0 1)) 1)

defn view(s)::
- rect: [0, 0, 320, 200]
  shader: march
  color: '#ff7a59'
  params:
    n: 2
    balls: [[-0.6, 0, 0, 0.5], [0.6, 0.2, 0, 0.6]]
```

#### Post-processing

A `post` command runs a shader over the whole finished frame:

```yaml
- post: crt
  params: {bend: 0.15}
```

The engine draws the view into an offscreen texture at the canvas's on-screen size, then
draws one canvas-sized quad with the shader, where `sample(uv)` reads the frame and `uv`
runs 0..1 across it. `post` commands can appear anywhere in the view; they run after
everything else is drawn, in view order, each one reading the previous one's output. The F1
overlay and error messages are drawn after them. See `games/pixels` for a CRT effect. In the
browser the wgpu renderer runs `post` too.

### 3D

Views can draw 3D meshes with a depth buffer, a perspective camera and a sun. Meshes load
once from `assets/` and stay on the GPU, so each frame the view only sends where things are:

```yaml
- rect: [0, 0, 480, 320]       # 2D before the first 3D command: behind the scene (a sky)
  color: '#203048'
- camera3d: [3, 3, 5]          # where the camera is
  target: [0, 0, 0]            # what it looks at
- light3d: [-1, -2, -1]        # the direction the sunlight travels
  ambient: '#404050'
- mesh: cube                   # built-in, or assets/<name>.glb / .gltf / .obj
  pos: [0, 0.5, 0]
  rot: 0.8                     # yaw; or [x y z] radians; or a quaternion [x y z w]
  scale: 1                     # or [sx sy sz]
  color: red                   # tint, multiplied into the mesh's own colours
- text: 2D after it is a HUD   # drawn on top of the 3D scene
  x: 10
  y: 10
```

| Command | Fields |
|---|---|
| `camera3d: [x y z]` | `target` (default `[0 0 0]`), `up` (default `[0 1 0]`), `fov` (vertical, degrees, default 60), `near` (0.1), `far` (1000), `ortho` (orthographic, showing this many world units vertically), `fog: {color near far}` (linear fog by distance from the camera; see [Point lights and fog](#point-lights-and-fog)). Default camera: at `[0 2 6]` looking at the origin. |
| `light3d: [dx dy dz]` | the direction the sun shines in; `color` (default white), `ambient` (default `[0.25 0.25 0.25]`). |
| `light3d: true` with `pos: [x y z]` | a point light at `pos` (moved by enclosing 3D groups): `color` (default white), `range` (default 5; it lights nothing farther), `energy` (default 1, multiplies `color`). Up to 8 per scene, the nearest to the camera. See [Point lights and fog](#point-lights-and-fog). |
| `group: [cmd ...]` (3D) | moves, turns and scales the meshes and billboards inside it: `pos: [x y z]`, `rot`, `scale` and `matrix` as on a `mesh`. See [3D groups](#3d-groups). |
| `mesh: name` | `pos: [x y z]`, `rot`, `scale`, `color`, `unlit: true` (ignore the light), or `matrix` (16 numbers, column major) in place of `pos`/`rot`/`scale`. `texture: image` draws an image (named like a sprite's) over the mesh's uvs, with `region` (an atlas region) and `filter` (`nearest` or `linear`) as on a sprite, and `repeat: true \| x \| y` (uvs outside 0..1 wrap around the image, so it tiles) and `offset: [u v]` (image pixels added to the uvs: a growing offset scrolls the image), spelled as on a sprite. `anim: clip` with `time` (seconds) poses an animated glTF file at that time of its clip (`loop: false` stops at the clip's end instead of wrapping), `anim: [[clip time weight loop] ...]` blends clips (`loop` optional, per clip), `morph: {target: weight}` sets morph targets (blend shapes) by name, and `attach: {node: [commands]}` draws commands on its nodes (bones); see [Animated meshes](#animated-meshes). |
| `billboard: image` | a sprite in 3D that faces the camera: `pos: [x y z]`, `w` and `h` in world units (default `w` 1, `h` from the image's shape), `region`, `color`, `unlit: true`, `flip-x`, `filter`, `repeat` and `offset` (as on a `mesh`), `pivot: [px py]` (the part of the image at `pos`, from its top left; default `[0.5 0.5]`, `[0.5 1]` stands it on the ground), `lock: y` (turn about the vertical only, so it stays upright). |
| `meshes: [x y z ...]` | many copies of one `mesh: name` in one command, at the positions in the flat list. Per item, all optional: `rots` (a flat list with a yaw each, or three numbers `[x y z]` each, or four, a quaternion, each), `scales` (a number each, or three each) and `colors`; without them every item takes the command's `rot`, `scale` and `color`. `texture`, `region`, `filter`, `repeat`, `offset`, `unlit` and `id` are shared. No `pos` or `matrix` (a 3D group moves the whole batch). See [Many objects](#many-objects). |
| `billboards: [x y z ...]` | many billboards of one `billboard: image` in one command, at the positions in the flat list. Per item: `ws`, `hs`, `colors` and `regions`, else the command's `w`, `h`, `color` and `region`. `pivot`, `lock`, `flip-x`, `filter`, `repeat`, `offset` and `unlit` are shared. |

- Space is right-handed with +Y up, and the camera looks down its -Z. `rot: [x y z]` is
  applied as yaw (y), then pitch (x), then roll (z): `R = Ry * Rx * Rz`. The prelude's
  [3d module](docs/prelude/3d.md) does the same math in YAMLScript, for picking,
  collisions and putting HUD labels over 3D objects.
- Built-in shapes, all one unit across and centred on the origin: `cube`, `sphere`, `plane`
  (on XZ, facing +Y) and `cylinder` (along Y). These names win over files of the same name.
- Files: glTF 2.0 (`.glb`, or `.gltf` with embedded data or `.bin` files beside it) draws
  the default scene with its node transforms and each material's base colour and vertex
  colours; a file's own textures are not drawn (a `mesh` command's `texture` is). Its skins
  and animations play with `anim` (see [Animated meshes](#animated-meshes)). Wavefront `.obj` uses `v`/`vt`/`vn`/`f` and the diffuse colour (`Kd`, `d`) from
  its `.mtl`. glTF `TEXCOORD_0` and OBJ `vt` are the uvs, with v running down like image rows. `mesh: ship` tries `ship.glb`,
  `ship.gltf`, then `ship.obj`; `mesh: ship.obj` names one file. Faces without normals are
  shaded flat. Both sides of every triangle are drawn.
- Textures: a `mesh` draws one image, `texture: grass`, over the mesh's uvs (from glTF, OBJ,
  `mesh-make` or the built-in shapes), multiplied by `color` and lit like any colour; `unlit`
  skips the light. The image is a PNG asset named as for a sprite (`assets/grass.png`), uvs
  outside 0..1 repeat the edge pixels (with a `region`, they reach into the rest of the sheet), and there are no materials, normal maps or second textures.
- Repeating textures: with `repeat: true` uvs outside 0..1 wrap around, so a mesh whose uvs run
  0..8 shows the image 8 times over without a vertex per tile (`mesh-heightfield`'s `uv-scale`
  makes such uvs for terrain); `repeat: x` or `y` wraps only u or only v. `offset: [u v]` is in
  the image's pixels (as on a sprite) and moves the image across the mesh, wrapping where it
  repeats: a growing offset gives scrolling water or a conveyor without moving the mesh. A
  billboard's uvs run 0..1, so on a billboard `repeat` matters with an `offset`. An atlas
  `region` can't repeat (the wrap would show its neighbours): a draw with both is drawn without
  `repeat` and reports an error, so give an image that tiles a file of its own. `offset` works
  with a region, counted in the region's pixels.
  Clear texels (alpha under 1%) are cut out, and the rest blends. A `billboard` is the same on a
  quad that turns to face the camera each frame; it is drawn with the depth test (a wall hides it)
  after the meshes, farthest first, so soft edges blend over what is behind. Billboards do not
  have `id`s for picking yet.
- Lighting is per pixel: `color * (ambient + sun * max(0, n . -dir) + point lights)`, in linear colour
  (point lights and fog: [below](#point-lights-and-fog)).
  Alpha in `color` blends: meshes that are see-through (alpha under 1 in `color` or in the
  mesh's own colours, a texture with texels between clear and opaque, or clear texels drawn
  with `filter: linear`) are drawn after the opaque ones, in command order but not sorted
  among themselves, so draw them back to front.
- 2D commands before the first 3D command (`camera3d`, `light3d`, `mesh`, `billboard` or a batch of them) draw behind
  the scene; everything after it draws on top. `post` shaders run over both. A 2D
  `group`'s `x`, `y`, `rot` and `scale` do not move meshes; a 3D group does (below).
- A `group` with `clip` that holds 3D commands gets its own 3D view in its clip rect: its
  own camera (default `[0 2 6]` looking at the origin), light and depth buffer, with the
  projection's aspect taken from the rect. It draws where its first 3D command is, between
  the 2D before and after it, like the view's own scene. 3D commands outside any clipped
  group make up the view's own scene as before. This is how thumbnails and several 3D
  views in one frame work.
- In the browser the wgpu renderer draws 3D on WebGPU and WebGL2, as on the desktop.

#### Many objects

Level geometry and props (walls, rocks, trees by a track) are many copies of a few things.
`meshes` and `billboards` draw all the copies of one mesh or one image with one command and a
flat list of positions, instead of a map each:

```yaml
- meshes: [0, 0, 0,  4, 0, 0,  8, 0, 2]   # x y z per item
  mesh: cube
  rots: [0, 0.4, 1.2]                      # optional: a yaw each ([x y z] or [x y z w] each work too)
  colors: ['#8a7a66', '#7a6a56', '#8a7a66']
- billboards: [3, 0, 5,  -2, 0, 9]
  billboard: cactus
  ws: [1.5, 2]                             # optional: a width each
  pivot: [0.5, 1]
  lock: y
```

- A batch draws exactly what the same single commands would. Its list can be built once and
  kept in the state: the game hands over three numbers an item rather than a map.
- The engine leaves out of every frame each mesh and billboard (single or batched) whose
  bounding box is wholly outside the camera's view: behind it, off to the side or past `far`.
  So a game can send its whole level each frame, and setting `far` on `camera3d` to how far
  the player should see also saves the GPU the work past it. This is only drawing: picking
  still sees every mesh with an `id`, and a mesh's pixels are the same either way.
- Opaque meshes are drawn nearest first, so the depth test skips the pixels they hide; a
  batch stays together and draws as one instanced call. Single commands of the same mesh and
  image that end up next to each other share a call too, and so do billboards of one image
  next to each other in their far-to-near order. The F1 overlay's command count drops
  from one per item to one per batch. Faces of two opaque meshes at the very same depth (a
  decal laid flat on a floor) no longer win by command order: lift the one on top a little.
- A `meshes` batch with an `id` is picked as that id wherever any of its items is drawn.

#### Point lights and fog

An indoor level is lit by lamps, not the sun. A `light3d` with a `pos` is a point light, lit per
pixel like the sun, so a lamp halfway along a long wall makes a bright spot on it and a pool of
light on the floor; `fog` on the camera fades what is far away into a colour:

```yaml
- camera3d: [0, 4, 10]
  fog: {color: '#0a0c14', near: 6, far: 20}   # clear up to 6 units away, all fog from 20
- light3d: [0, -1, 0]                         # the sun, dimmed for indoors
  color: black
  ambient: '#101218'
- light3d: true                               # a lamp
  pos: [-4, 1.6, -4]
  color: '#ffb060'
  range: 6                                    # lights nothing farther than this
  energy: 1.5                                 # times color: flicker it, or flash it for a muzzle flash
```

- A point light adds `color * energy * (1 - d / range)^2 * max(0, n . l)` at distance `d` (`l` the
  direction to the light): full `color * energy` at the light, fading smoothly to nothing at
  `range`. It is added to the ambient and the sun before the surface's colour multiplies it, as
  the sun is, so a light brighter than 1 can wash a surface out to white.
- Up to 8 point lights light a scene (a clipped group's 3D view has its own 8). With more, the
  engine uses the 8 nearest the camera (lights the same distance away go by command order), so a
  level can send every lamp it has.
- `pos` is moved by enclosing 3D groups, as a mesh is, so a lamp can be a part of a model (a
  drone's light, a torch in a hand); `range` is in world units and is not scaled by the group.
  The direction `light3d` (the sun) is not moved by groups, and a scene has one: the last wins.
- `fog: {color near far}` on `camera3d` mixes each mesh's and billboard's pixel, lit or `unlit`,
  toward `color`, linearly with its distance from the camera: none up to `near` (default 0), all
  fog from `far` (default the camera's `far`), `color` default black. It does not cover the 2D
  drawn behind the scene, so give the background (or a sky `rect`) the fog colour.
- `unlit` meshes and billboards ignore point lights as they ignore the sun. A lit billboard is lit
  as a flat card facing the camera, by the sun and the point lights alike.
- Scenes without point lights or fog draw exactly as before. Lights and fog are only drawing:
  they are not in picking or the game's state, and `shot`, `test` and replays draw them the same.
- `games/lamps` is a hall lit by flickering lamps and a drone that carries its own; F switches the
  fog, L the lamps.

#### 3D groups

A model made of parts (a body, a head, eyes, a backpack) is one 3D `group` with the parts
in the model's own space, so moving or turning the model is one transform, worked out by
the engine, instead of a matrix product per part in YS:

```yaml
- group:
  - mesh: cube                 # body
    scale: [0.5, 0.25, 0.4]
  - mesh: sphere               # an eye
    pos: [-0.12, 0.02, 0.2]
    scale: 0.09
  - group:                     # a rotor that spins on top
    - mesh: cube
      scale: [0.8, 0.03, 0.08]
    pos: [0, 0.3, 0]
    rot: 2.4
  pos: [3, 1.5, -2]            # where the model is
  rot: 0.8                     # which way it faces
```

- A `group` is 3D when it has a `matrix`, a `pos` or `scale` of three numbers, or a `rot`
  of three numbers (`[x y z]`) or four (a quaternion). Then its `pos`, `rot`, `scale` and
  `matrix` mean what they mean on a `mesh`: a number `rot` is a yaw and a number `scale`
  scales all three axes, and the group's transform is `T * R * S` (or `matrix`). A
  turning model that has no other 3D key needs `pos` (`[0 0 0]` will do) to be 3D. Every
  other group is 2D, exactly as before: `rot: 0.5` or `scale: 2` alone, and `x`, `y` and
  `origin`, are 2D keys.
- It moves every `mesh` and `billboard` (and `meshes` and `billboards` batch) inside it, through nested groups too; 3D groups
  inside it compose (`outer * inner * part`). A mesh's `id` is picked where it is drawn.
- A billboard's position moves with the group and it still faces the camera; its `w` and
  `h` scale by the group's x and y scale (the lengths of the transform's first two
  columns), and the group's rotation does not turn it.
- `camera3d` and the sun (`light3d` without `pos`) are not moved; a point light's `pos` is. 2D commands inside a 3D group are drawn as if
  the group had no transform (its `x`, `y` and `origin` are not read); `clip`, `blend`,
  `ambient`, `unlit` and `id` work as on any group.
- `m4-mul(m4-compose(pos rot scale) part-matrix)` (the [3d module](docs/prelude/3d.md))
  is where such a group draws a part, for when the game needs to know where a part is.

#### Animated meshes

A glTF file with animations (a rigged character, a door with a hinge) is posed by its draw
command: `anim` names the clip and `time` says where in it, in seconds. The game keeps the
time in its state and moves it on each update, as with sprite clips, so replays, rewinding
and `shot` show the same pose.

```yaml
- mesh: robot                  # assets/robot.glb, with clips Idle, Walking, Running, ...
  pos: [0, 0, 0]
  rot: 1.57
  anim: Walking                # a clip of the file
  time: 0.4                    # seconds into it; wraps around the clip's length
- mesh: robot
  pos: [2, 0, 0]
  anim: [[Walking, 0.4, 0.75], [Punch, 0.1, 0.25, false]]   # [clip time weight loop?] each: a blend
  loop: true                   # the default; false stops times at each clip's end instead of wrapping
```

- What plays: node translation, rotation and scale channels (STEP, LINEAR and
  CUBICSPLINE), so parts hung on bones move with them, and skins (`JOINTS_0`/`WEIGHTS_0`,
  four joints a vertex), and morph target weights (a clip's `weights` channels). A
  file with skins draws its bind pose when there is no `anim`.
- `morph: {Angry: 1, Sad: 0.3}` sets morph targets (blend shapes: a face's expressions) by
  name, with or without `anim`: each weight given wins over the clip's, the others keep the
  clip's (or the file's default weights). Names are the file's `extras.targetNames`
  (`target-<index>` without them; `morphs` in the pick answer). The offsets (positions, and
  normals when every target has them) are added before skinning, on the CPU like the rest
  of the pose; a file with morph targets but no clips or skins can be drawn with `morph`
  too. An unknown name is an error that lists them.
- A blend mixes up to 8 clips by weight (shared out over their sum): crossfade by moving the
  weight from the old clip to the new over a few tenths of a second. Each clip keeps its own
  time, and a fourth item, `true` or `false`, gives it its own `loop`: a walk that wraps
  under a punch that holds its last frame.
- `{"pick" "mesh" "mesh" "robot" "tag" "robot"}` asks for the clips: the next update gets
  `input.picks` = `{"robot" {"anims" {"Idle" 10 "Walking" 1.0833 ...} "bounds" [[x y z] [x y z]] "nodes" ["Root" "Hand.R" ...] "morphs" ["Angry" ...]}}`,
  each clip's length in seconds, the rest pose's bounds, the node names and the morph target names. Add `"joints"
  ["Hand.R"]` with `"anim"`, `"time"` (and `"loop"`) as on a draw, and the answer has
  `"joints" {"Hand.R" [16 numbers]}`, each node's matrix (column major, without scale, as
  `attach` uses it) in the mesh's own space at that pose: `m4-mul(m4-compose(pos rot scale) matrix)` puts it in the world, for a hitbox
  on a fist. In the browser a mesh file
  that is still loading answers `{"error" ...}`: ask again a moment later. Without a GPU the
  engine reads the file itself and answers the same, and in `gay-engine test`
  `test-picks(s effects)` gives the answers for the next `test-input` (see
  [testing](docs/testing.md)).
- The engine skins on the CPU and uploads the posed vertices each frame they change (about
  0.1 ms for a 7,000-vertex character on the desktop), the same on WebGPU and WebGL2.
  `attach` costs one more walk of the node tree, not another skinning.
  Draws with the same clip, time and weight share one posed copy. A `meshes` batch does not
  take `anim`; draw each animated mesh with its own `mesh` command.
- An unknown clip is an error that names the file's clips; `anim` on a mesh without
  animations is an error too.
- `attach: {node: [commands]}` hangs draw commands on nodes (bones) of the posed mesh: each
  list draws as in a 3D group placed where that node is now, so a sword follows the hand
  through every clip and blend. It takes the node's place and turn but not its scale
  (Blender rigs often scale the armature by 100), so the commands keep their own size.
  Node names are the file's (`nodes` in the pick answer below;
  `node-<index>` for unnamed ones). Only animated or skinned glTF files have nodes to attach
  to; an unknown node is an error that lists them. In scene files a child entity hangs on a
  bone with `bone: <node>` ([scene](docs/prelude/scene.md), "Parent and child entities").

  ```yaml
  - mesh: robot
    anim: Punch
    time: 0.3
    attach:
      Hand.R: [{mesh: sword, pos: [0, 0.1, 0], rot: [1.57, 0, 0], scale: 0.4}]
  ```
- In scene files a look `{mesh: robot, anim: Idle, fade: 0.2}` plays the clip on the
  entity's `anim` player, and `scene-anim-play` crossfades to another (see
  [scene](docs/prelude/scene.md), "Animated mesh looks").

#### Meshes made at run time

A voxel chunk or a generated terrain is built in YS, so the `mesh-make` effect uploads it
once under a name; `{"mesh" name}` then draws it like a mesh from a file (picking bounds
included). The same name again replaces the mesh, which is how a chunk changes when a block
does. `{"mesh-free" name}` drops it.

```yaml
- mesh-make: chunk_3_-2                      # the name; 1 to 128 bytes
  positions: [0, 0, 0,  1, 0, 0,  1, 1, 0]   # x y z per vertex, flat
  indices: [0, 1, 2]                         # three per triangle; none: every 3 vertices
  normals: [...]                             # optional, x y z per vertex; else flat normals
  colors: [...]                              # optional, r g b a per vertex (0 to 1, sRGB)
  uvs: [...]                                 # optional, u v per vertex, v down like image rows (draw with `texture`)
```

- The vertex data is an effect, not state: it is not in the game's state or its history, and
  replays, `shot` and `test` make the same meshes because they run the same updates. Keep
  the data you rebuild it from (heights, blocks) in the state, and return the effect from
  `init` or `update`. `mesh-heightfield(name heights w cell uv-scale?)` ([3d module](docs/prelude/3d.md))
  makes the effect for a grid of heights (uvs 0..`uv-scale`, for a texture drawn with `repeat`);
  `games/mesh-terrain` uses it.
- Checked as outside input: lengths must agree (`positions` and `normals` multiples of 3,
  `uvs` of 2, `colors` of 4, each for the same vertex count), numbers finite, every index
  below the vertex count, whole triangles, at most 1,048,576 vertices and 3,145,728
  indices. Bad data is reported and the old mesh stays.
- Without `normals` each triangle is shaded flat and its vertices are not shared, so
  `indices` give the same triangles but the mesh uploads one vertex per index.
- Online, a rollback game makes the mesh once the tick is confirmed (as with `save`), from
  the tick's last run, so a guessed tick never leaves a wrong mesh drawn; the mesh shows up
  a few ticks after the state that made it.
- A made mesh survives changed asset files and code reloads (the state, which made it,
  survives them too). In the browser it goes when another game replaces this one.
  Hosted games (`game` effect) cannot make meshes yet. Rewinding with time travel does not
  rewind the mesh (it is renderer state, not game state).

### Physics

Rigid bodies with [Rapier](https://rapier.rs), in 2D or 3D: boxes, balls, capsules, polygons
and line terrain, joints (hinges, sliders, ropes, springs, welds), ray casts, area queries and
a character mover for platformers. The world lives in the engine, keyed by ids you choose;
`physics` effects change it, and each `update` gets what moved as `input.physics`:

```yaml
defn init(env):
  world =: phys-world({"gravity" [0 900] "unit" 32})
  floor =: phys-add("floor" {"type" "fixed" "pos" [320 340] "shape" "box" "size" [640 20]})
  ball =: phys-add("ball" {"pos" [320 0] "shape" "ball" "radius" 12 "density" 0.002})
  =>: fx({"seed" env.seed} world floor ball)

defn update(s in):
  s =: phys-sync(s in)                  # input.physics into the state
  =>: if(in.pressed.space fx(s phys-impulse("ball" [0 -400])) s)

defn view(s):
  b =: phys-body(s "ball")              # {"x" "y" "rot" "vx" "vy" "spin"}
  =>: if(b vector(phys-circle(b 12)) [])
```

- The engine applies a call's `physics` effects right after it, then steps the world by
  `input.dt` before the next `update`. Queries (rays, areas) are answered in that next update.
- The world is a deterministic function of the effects and the `dt`s (Rapier's
  enhanced-determinism), so recordings, `shot` and the browser give the same bodies, and F2
  time travel restores the world with the state.
- The [physics](docs/prelude/physics.md) prelude module has the helpers and every option.
  `games/tumble` (2D) and `games/dominoes` (3D) use them.
- In the browser the same Rust code runs as wasm: build it with `scripts/build-web.sh physics`.

### Prelude helpers

Every game gets the prelude modules in `src/prelude/` (see its README for how
modules are put together). Each module has a page in [`docs/prelude/`](docs/prelude/), and
[the prelude by task](docs/prelude/README.md) lists what to use for common jobs (a toast, undo,
a timer as text, steering) before you write your own:

- [core](docs/prelude/core.md): `fx`, `roll`, `clamp`, `hit?`
- [coll](docs/prelude/coll.md): list chores: `where`, `find-index`, `find-first`, `remove-at`, `insert-at`, `update-at`, `update-where`, `push-capped`, `index-by`, `sum-by`, `min-by`, `max-by`, `nearest`, `within`
- [math](docs/prelude/math.md): `lerp`, `approach`, `wrap`, `remap`, `flash`, and `v-*` 2D vectors
- [det](docs/prelude/det.md): `det-sin`, `det-cos`, `det-atan2`, `det-exp`, `det-log`, `det-pow`: math with the same bits on every machine, for online games
- [fmt](docs/prelude/fmt.md): numbers and times as text: `fmt-time` (1:23), `fmt-int` (12,345), `fmt-fixed`, `fmt-pad`, `fmt-percent`, `fmt-signed`, `fmt-compact` (12.5K), `fmt-ordinal`
- [ease](docs/prelude/ease.md): easing curves (`ease`, `ease-out-quad`, ...) and tweens kept in the state
- [collide](docs/prelude/collide.md): point, rect and circle overlap
- [geom](docs/prelude/geom.md): segments, rays and polygons: `seg-hit`, `seg-closest`, `ray-seg`, `ray-rect`, `ray-circle`, `point-in-poly?`, `poly-area`, `poly-transform`, `convex-hull`, `polys-hit?`, `polys-push`, and `v-dot`, `v-cross`, `v-rotate`
- [curve](docs/prelude/curve.md): Bézier and Catmull-Rom curves measured by distance (`curve-bezier-points`, `curve-catmull-points`, `curve-bake`, `curve-at`, `curve-length`); `path-follow` walks a baked curve
- [move](docs/prelude/move.md): smooth followers and springs (`smooth-damp`, `spring-step`), angles (`angle-diff`, `angle-approach`, `angle-to`) and steering (`steer-seek`, `steer-arrive`, `steer-separate`, `steer-wander`, `v-steer`)
- [noise](docs/prelude/noise.md): smooth random values for terrain, caves, clouds and wobble (`noise1`, `noise2`, `noise3`, `noise-fbm`, `noise-grid`), the same bits on every machine
- [rng](docs/prelude/rng.md): `roll-int`, `roll-range`, `roll-pick`, `roll-chance?`, `roll-shuffle`, `roll-weighted`, `roll-normal`, `roll-dice`, `roll-in-circle`, `roll-in-rect`, shuffle bags (`bag-draw`, `bag-left`) and separate streams (`roll-on`)
- [physics](docs/prelude/physics.md): Rapier rigid bodies, joints and queries (`phys-world`, `phys-add`, `phys-impulse`, `phys-joint`, `phys-ray`, `phys-move`, `phys-sync`, `phys-body`)
- [pick](docs/prelude/pick.md): which draw commands (by `id`) are under a point (`pick-at`, `pick-mouse`, `picked`, `picked-top`)
- [input](docs/prelude/input.md): named actions mapped to rebindable keys, mouse and gamepad buttons (`input-actions`, `input-axis`, `bind-key`), the `input.yaml` actions file with saved rebinds (`input-binds`, `input-save-binds`), analog strength and held repeat (`action-strength`), labels and a rebinding menu (`key-label`, `ui-rebind-list`), on-screen touch buttons and sticks (`touch-controls-view`, `touch-control-at`), analog sticks (`input-stick`, `input-move`) and typing (`type-into`)
- [timer](docs/prelude/timer.md): timers and cooldowns kept in the state (`timer-start`, `timers-tick`, `cooldown-try`)
- [events](docs/prelude/events.md): a queue of named events in the state and handlers by name (`emit`, `events-add`, `events-run`)
- [fsm](docs/prelude/fsm.md): state machines as plain data, by hand or with a transition table and timeouts (`fsm-new`, `fsm-go`, `fsm-send`, `fsm-step`, `fsm-entered?`)
- [input](docs/prelude/input.md): named actions mapped to rebindable keys, mouse and gamepad buttons (`input-actions`, `input-axis`, `bind-key`), the `input.yaml` actions file with saved rebinds (`input-binds`, `input-save-binds`), analog strength and held repeat (`action-strength`), jump buffers and combos (`action-buffered?`, `input-combo?`), labels and a rebinding menu (`key-label`, `ui-rebind-list`), on-screen touch buttons and sticks (`touch-controls-view`, `touch-control-at`), analog sticks (`input-stick`, `input-move`) and typing (`type-into`)
- [timer](docs/prelude/timer.md): timers and cooldowns kept in the state (`timer-start`, `timers-tick`, `cooldown-try`), and coyote time (`grace-tick`, `grace?`)
- [scene](docs/prelude/scene.md): route `update` and `view` by the current scene (`scene-go`, `scene-update`, `scene-view`), pause menus over the game (`scene-push`, `scene-pop`) and fades between scenes (`scene-fade-to`), and scene files from `scenes/*.yaml` (`scene-file`, `scene-spawn`, `scene-draw`, `scene-find`, `scene-edited`), parent and child entities (`scene-posed`, `scene-attach`, `scene-to-world`, `scene-remove`) and prefabs with children (`scene-instance`)
- [ik](docs/prelude/ik.md): inverse kinematics: arms and legs that reach for a point (`ik-two-bone`, with the elbow or knee on the side you pick), longer chains like tails (`ik-chain`, FABRIK), and parent and child entities posed by either (`scene-ik`)
- [particle](docs/prelude/particle.md): emitters kept in the state (`particle-emitter`, `particle-step`, `particle-burst`, `particle-view`)
- [particle file](docs/prelude/particle-file.md): particle systems as files, `particles/<name>.yaml`, in stages of blocks (`particle-system`, `particle-stages`, `particle-check`), drawn with `{particles: name, t, seed, x, y}`
- [vfx](docs/prelude/vfx.md): effect files, `vfx/<name>.yaml`: particles, sprites, sounds, shake, flash, hitstop, slow-mo, rumble and post shaders as one timeline (`vfx-init`, `vfx-play`, `vfx-step`, `vfx-view`, `vfx-move`, `vfx-param`, `vfx-stop`, `particle-play`, `vfx-check`); scene entities wear them as looks (`look: {vfx: torch}`) and timeline clip events play them (`vfx: dust`); the whole workflow is in [docs/vfx.md](docs/vfx.md)
- [juice](docs/prelude/juice.md): screen shake, flash, hitstop, slow-mo, and a camera (`camera-view`, `camera-follow`)
- [camera](docs/prelude/camera.md): a 2D camera with a dead zone, smoothing, limits, trauma shake and pixel snap (`camera-step`, `camera-shake`), and a scene file's `camera:` (`scene-camera-init`, `scene-camera-step`, `scene-camera-view`, `camera-mouse`)
- [sprite](docs/prelude/sprite.md): frame animation over atlas regions (`anim-play`, `anim-step`, `anim-region`)
- [timeline](docs/prelude/timeline.md): keyframe clips that animate an entity's `pos`, `rot`, `scale`, `look` and `props`, with eases, colours and events (`tl-sample`, `tl-apply`, `tl-events`, `tl-done?`)
- [task](docs/prelude/task.md): step lists that wait across ticks, the engine's async/await: waits, request answers, keys, signals and tweens, side by side or in turn, kept in the state (`task-run`, `tasks-step`, `task-wait`, `task-await`, `task-until`, `task-all`, `task-any`)
- [tween](docs/prelude/tween.md): one-line tweens of entity fields and state values, with sequences, parallel steps, delays, loops, yoyo and events (`tween-to`, `tween-run`, `tween-seq`, `tween-par`, `tweens-step`)
- [save](docs/prelude/save.md): save slots and data files (`save-game`, `load-save`, `game-data`)
- [fs](docs/prelude/fs.md): list, read and write files in the game's folder, YAML included (`fs-list`, `fs-read`, `fs-write`, `fs-answer`)
- [http](docs/prelude/http.md): GET and POST JSON to the game's own backend, such as a leaderboard (`http-get`, `http-post`, `http-body`, `http-error`)
- [sound](docs/prelude/sound.md): sound, voice and music effects (`play-sound`, `stop-sound`, `play-sound-at`, `play-music`, `sound-pan`, `roll-pitch`)
- [grid](docs/prelude/grid.md): cell grid chores: neighbours, flood fill and regions, Bresenham lines, field of view, match-3 runs, falling values, turns and flips (`grid-flood`, `grid-regions`, `grid-line`, `grid-fov`, `grid-runs`, `grid-drop`, `grid-rotate`)
- [tilemap](docs/prelude/tilemap.md): text grids, `tile-at`, `world-to-cell`, solid-tile collision (`tilemap-move`) and A* paths (`tilemap-path`)
- [path](docs/prelude/tilemap.md#paths-in-world-points): weighted paths (`"cost"`), layers at an `"origin"`, smoothed world points (`tilemap-path-points`), flow fields for many chasers (`tilemap-flow`, `flow-step`), `grid-path`, waypoint graphs (`graph-path`), `path-follow` and `scene-path`
- [terrain](docs/prelude/terrain.md): tilesets (`tilesets/<name>.yaml`) and autotiling: grids keep terrain names and drawing picks the edge and corner tiles (`terrain-resolve`, `terrain-resolve-at`, `terrain-mask`, `tileset-check`)
- [text](docs/prelude/text.md): measure and wrap text in the bitmap font or a TTF font (`text-width`, `text-height`, `text-wrap`)
- [rich](docs/prelude/rich.md): rich text with BBCode-style tags, `[b]`, `[i]`, `[color=gold]`, `[icon coin]`, `[key jump]`, `[wave]`, `[shake]` and the game's own tags, wrapped and with a typewriter (`rich-text`, `rich-layout`, `rich-parse`, `rich-length`, `rich-escape`)
- [lang](docs/prelude/lang.md): translations from string tables in `lang/<locale>.yaml`, with placeholders and plural forms, in the player's language (`tr`, `locale`, `locales`, `locale-name`, `set-locale`, `lang-missing`)
- [ui](docs/prelude/ui.md): immediate-mode widgets for mouse, keyboard and gamepad (`ui-button`, `ui-toggle`, `ui-slider`, `ui-menu`, `ui-text-field`), with a text scale (`ui-em`) and a high-contrast theme (`ui-theme-high-contrast`)
- [ui-layout](docs/prelude/ui-layout.md): rect cutting (`ui-rows`, `ui-cols`, `ui-cut`), split panes, panels, tabs, scroll views and a status bar
- [ui fields](docs/prelude/ui-fields.md): editor fields for the ui widgets (`ui-number`, `ui-vector`, `ui-color`, `ui-dropdown`, `ui-text-area`)
- [ui lists](docs/prelude/ui-lists.md): lists, trees and thumbnail grids, context menus, dialogs, tooltips, toasts, drag and drop, undo history (`undo-`) and shortcut tables
- [net](docs/prelude/net.md): online multiplayer, each player's input (`net-input`, `net-inputs`), who you are (`net-me`), `net-online?`
- [lobby](docs/prelude/lobby.md): the relay's room browser: list, join and open rooms (`lobby-list`, `lobby-join`, `lobby-create`, `lobby-leave`) and a ready-made lobby screen (`lobby-new`, `lobby-update`, `lobby-view`)
- [host](docs/prelude/host.md): run another game in a viewport (`host-open`, `host-play`, `host-step`, `host-keep`, `host-recall`, `host-viewport`, `host-status`, `host-to-game`)
- [3d](docs/prelude/3d.md): `v3-*` vectors, `m4-*` matrices, `quat-*` quaternions, cameras (`cam3-orbit`, `cam3-follow`, `cam3-project`, `cam3-ray`) and ray/box/sphere collision

`defshader` is described above.

`gay-engine doc` turns the comments in these modules (and in your game) into a
searchable HTML reference with every definition, its signature and a link to
its source; see [docs/doc-comments.md](docs/doc-comments.md).

## Purity and determinism

Games never read the clock or an outside random source. Time comes in as
`input.dt`/`input.tick`, and randomness comes from the seed in the state. So the
same seed plus the same inputs always gives the same game. That is what makes
`--record`/`replay`, headless `shot` runs and the replay test in `src/game.rs`
work. Saves keep this: a game only sees them through `env` at `init`, and a
recording carries the slots it started with. Scene file edits arrive as
input (`input.scene-edit`), so they replay too, and so do the answers to `http`
requests (`input.http`): only a live `run` sends them. Physics keeps it as well: the world only changes
through effects and `input.dt`, so replaying the inputs rebuilds it.

## How the engine runs YS

The engine has its own YS runtime, ysc: `crates/ys-front` compiles YS to Clojure (a Rust
port of YAMLScript 0.3.7's compiler) and `crates/ysc` runs it, in the engine's process on
the desktop and, built to wasm, on the page in the browser. The engine loads
`prelude + main.ys + driver` once (and again on hot reload). The state never leaves the
runtime: `src/driver.ys` keeps it in an atom, `engine-current`. Each tick the engine calls
the driver's `engine-tick` with the input and gets back the view and the effects, so a
tick costs about the same whatever the size of the state.

The renderer reads draw commands straight from the runtime's values, with no JSON in
between (in the browser, as packed bytes; see src/packed.rs). The engine reads the state
back only when it needs it (`shot --state`, the F1 overlay). Every game gets its own
instance, so a game an editor hosts can't see the editor's names. A pong tick takes about
0.07 ms and the prelude loads in about 50 ms; [docs/performance.md](docs/performance.md)
has the measurements. Runtime errors name the function they happened in and the line of
its `defn`. Where ysc differs from stock YAMLScript (maps keep insertion order at every
size, about 1,000 calls of recursion, no Java or Go interop, a tick stops after 5 s) is in
[crates/ysc/README.md](crates/ysc/README.md).

### libys (removed in 0.3.0)

Until 0.3.0 the engine could also run games on libys, the stock YAMLScript shared library
(`--runtime libys`, `GAY_ENGINE_RUNTIME=libys`, `?runtime=libys` with ys.wasm in the browser,
`bundle --libys` and `bundle --web --wasm`). 0.2.0 was the last release with it. Those flags now
stop with a message that says so (`?runtime=libys` only logs a warning). What ysc does
differently from libys, and what to change, is in [crates/ysc/README.md](crates/ysc/README.md)
("Semantics, and where they differ from libys"). The tools that compared ysc with libys (`scripts/parity.sh`, `get-libys.sh`) are gone too.

## YAMLScript tips (things that bit me while writing the samples)

`gay-engine lint` (and the editor and the LSP) flags the traps below that compile without a word: mixed
operators, `%` in `\(...)`, core `update`, `clojure.string/...` and others ([docs/lint.md](docs/lint.md)).

- Use `==` / `!=` / `&&` / `||` infix. Inside `( )` paren forms, `=` and `not=`
  are not valid (`(not= 1 1)` misbehaves).
- There is no operator precedence. Parenthesize mixed operators: `(a * 2) + 1`.
  Negate with `(- x)`.
- In code mode use `vector(...)` instead of `[ ]`. Flow maps such as `{"x" 1}` work inside
  call parentheses: `merge(s {"x" 1})`.
- Data mode (`::`) is the most readable way to build maps and lists:
  `merge s::` with `x:: s.x + 1` lines, or `defn view(s)::` returning a `- rect:: ...` list.
- A function body can't end with a bare expression line. Write `=>: expr` or
  use the `name: args` call form.
- Multi-line `if` branches need `then:` / `else:`.
- In a short function `\(...)`, the argument is `_` (or `_1`, `_2`), not Clojure's `%`:
  `mapv(\(drop-coin(_ dt)) s.coins)`. A `%` there is the remainder operator.
- Don't use `update` (Clojure's) inside a game: the game's `update` shadows it.
  Use `assoc`, `assoc-in` or `update-in`.
- Use `clojure::math/sin`, `clojure::math/sqrt`, `clojure::math/PI` and so on (or YS's own
  `floor`, `sqrt`, `pow`, `abs`). The JVM-style `Math/sin` gives the same answers, but in the
  browser each `Math/...` costs about 170 µs, against 2 µs for `clojure::math/...` (see
  [docs/performance.md](docs/performance.md)). Inside `defshader`, `Math/sin` is fine.
  Keys that come from JSON or data mode are strings, and `s.x` works on them.

## Known limits

- **Platforms.** Developed and tested on Linux x86_64 (X11 and Wayland). winit and wgpu
  also support macOS and Windows, so the engine should build there, but nobody checks it
  yet and there are no prebuilt binaries. `bundle` makes a desktop bundle for the platform
  you run it on. The browser build needs only WebAssembly and WebGL2 or WebGPU, so it
  should work in any current browser; it is tested in Chromium.
- **How many things move at once.** Each tick runs your `update` and `view` in the YS
  runtime. In a cloud container (no GPU), 1000 moving entities take about 2.5 ms per tick
  and 5000 about 14 ms, against 16.7 ms for a frame at 60 ticks per second; drawing
  them with batch commands (`rects`, `circles`) instead of a map per shape keeps the view
  cheap. A few thousand simple entities at 60 ticks per second is a comfortable budget;
  past that, use a lower `tick-rate` or physics bodies, which run in Rust.
- **Recursion** stops at about 1,000 calls deep with a catchable "stack overflow"
  error. Loop with `reduce`, `loop`/`recur` or `iterate` instead.
- **A tick that runs past 5 s**, or a game whose memory goes past 1024 MB (`memory-limit`
  in `config`), stops the game (see [When something goes
  wrong](#when-something-goes-wrong)).
- **No interop.** Games can't call Java, Go or the operating system (files go through
  the `fs` effect, in the game's own folder or the player's `user://` folder, and the
  network through the `http` effect, to the hosts `config` lists).
- **Online play** goes through a relay, by lockstep, or by [rollback](docs/multiplayer.md#rollback)
  for a real-time game on ysc that opts in. There is no authoritative server and no public relay; run your own
  (`gay-engine serve`, or [on Cloudflare](docs/cloudflare.md)).
- **Window icon.** `config` `icon` sets the icon of the running window (X11 and Windows;
  Wayland and macOS take the icon from the desktop file or app bundle, so it doesn't show
  there) and the browser page's favicon. The desktop bundle's binary keeps the generic icon
  in file managers.
- **Text.** The bitmap font is ASCII. TTF fonts draw any script, but `text-width` only
  measures Latin text exactly, so wrapping and centring CJK text is off.

## Documentation

| Guide | What it covers |
|---|---|
| [docs/getting-started.md](docs/getting-started.md) | A first game from an empty folder: drawing, input, state, sound, tests, sharing |
| [docs/troubleshooting.md](docs/troubleshooting.md) | Build errors, no window or GPU, no sound, browser problems, game errors |
| [docs/editor.md](docs/editor.md) | The scene editor: tools, scene and prefab files, commands for agents |
| [docs/accessibility.md](docs/accessibility.md) | Text size, high contrast, zoom and key rebinding for players (and the editor's own) |
| [docs/prelude/](docs/prelude/README.md) | The prelude's helpers, by task and one page per module (`gay-engine doc` makes them browsable) |
| [docs/animation.md](docs/animation.md) | Sprite animation clips and the timeline |
| [docs/testing.md](docs/testing.md) | `gay-engine test` and the test helpers |
| [docs/multiplayer.md](docs/multiplayer.md), [docs/cloudflare.md](docs/cloudflare.md) | Online play, the relay, the lobby, accounts, hosting on Cloudflare |
| [docs/leaderboard.md](docs/leaderboard.md) | A leaderboard Worker to deploy yourself, for the `http` effect |
| [docs/server.md](docs/server.md) | `gay-server`: HTTP APIs written in YS (routes as data, middleware, asks, tests) |
| [docs/performance.md](docs/performance.md) | Measurements, `--profile`, flame graphs, traces, the JSON profile report, the regression check, soak tests |
| [docs/plugins.md](docs/plugins.md), [docs/ldtk.md](docs/ldtk.md), [docs/aseprite.md](docs/aseprite.md), [docs/blender.md](docs/blender.md) | Editor plugins, the LDtk, Aseprite and Blender importers |
| [docs/packages/hex.md](docs/packages/hex.md), [docs/packages/procgen.md](docs/packages/procgen.md), [docs/packages/yarn.md](docs/packages/yarn.md), [docs/packages/avg.md](docs/packages/avg.md), [docs/packages/template.md](docs/packages/template.md), [docs/packages/html.md](docs/packages/html.md), [docs/packages/sdf.md](docs/packages/sdf.md), [docs/packages/credits.md](docs/packages/credits.md), [docs/packages/cloud-save.md](docs/packages/cloud-save.md) | Built-in packages in `packages/`, which a game loads with `requires: [name]`: hex grids, procedural levels, Yarn-compatible dialogue, stories verified by avgc, text templates, HTML as data, signed distance field shapes, a credits screen, cloud saves |
| [docs/spatial.md](docs/spatial.md) | The spatial hash, a native plugin (`requires: [spatial]`): what is near a point, and which pairs are near each other |
| [docs/pathfinding.md](docs/pathfinding.md) | Pathfinding, a native plugin (`requires: [nav]`): A* paths, flow fields and reachable cells on square and hex grids |
| [docs/synth.md](docs/synth.md) | Sound from numbers, a native plugin (`requires: [synth]`): sfxr-style effects, notes with envelopes and filters, mixing and echo, played with `make-sound` |
| [docs/tui.md](docs/tui.md) | Terminal-style UIs with ratatui's widgets and layouts, drawn with draw commands, a native plugin (`requires: [tui]`) |
| [docs/table.md](docs/table.md) | Tables, a native plugin (`requires: [table]`): CSV reading, filters, sorting, statistics, grouping and histograms for data tools |
| [docs/markdown.md](docs/markdown.md) | Markdown with pulldown-cmark, a native plugin (`requires: [markdown]`): blocks of styled spans to draw, search across notes, outline, word counts, HTML export |
| [docs/lsp.md](docs/lsp.md), [docs/lint.md](docs/lint.md), [docs/doc-comments.md](docs/doc-comments.md) | Editor support (LSP, VS Code), the lint and its rules, doc comments |
| [docs/stability.md](docs/stability.md) | What each version promises, file formats |
| [CONTRIBUTING.md](CONTRIBUTING.md) | Working on the engine: checks, tests, the changelog |

## Roadmap

Later: macOS and Windows builds and bundles. Relay limits, volume groups,
CJK text measuring, localization, rollback netcode ([#161](https://github.com/Bogay/ysengine/issues/161))
and removing libys are done.
Ideas and their status are tracked in the [issues](https://github.com/Bogay/ysengine/issues).

## License

GAY Engine is released under the [MIT License](LICENSE). The four Rust crates (`gay-engine`,
`web/physics`, `web/engine`, `relay/cloudflare`) declare `license = "MIT"` in their `Cargo.toml`.

Third-party code keeps its own license:

- `web/vendor/js-yaml.mjs` is MIT (see `web/vendor/js-yaml.LICENSE`).
- Rust dependencies are permissive (MIT, Apache-2.0, BSD, ISC, Zlib, Unicode-3.0 and similar),
  except the Symphonia audio decoders pulled in by `rodio`, which are MPL-2.0. MPL-2.0 is
  file-level copyleft: it does not affect this crate's license, but a shipped binary must say
  where the Symphonia source can be found. Rapier, parry, nalgebra and winit are Apache-2.0,
  which asks for their notices to travel with binaries.

### Third-party notices

The engine carries its own notices, in `notices.yaml` at the repo root: one entry per crate or
asset with its name, version, SPDX license, repository and the license files the crate ships (each
text once, in `texts`). Crates that ship no license file get the standard text from `licenses/`.
The `native` list is the binary's crates and the editor's fonts; the `web` list is a web
export's: the `web/engine` and `web/physics` wasm crates and js-yaml. The file is
generated at release time (`scripts/notices.sh`, run by `scripts/release.sh`; `--check` fails when it
is stale), so `cargo install --git` needs no `cargo metadata`. Every build renders the text lists
from it (`build/notices.rs`).

The native plugins compiled in are listed too, under `plugins:` (and "Native plugins compiled in"
in the text), each with its version, SPDX licence and any notice it ships (`NativePlugin`'s
`version`, `license` and `notice`). An engine built with an app's own native plugins
(`GAY_PLUGINS`, [docs/plugins.md](docs/plugins.md#a-plugin-of-your-own)) makes its notices again
while it builds, from the lockfile it builds with, so the app's plugin crates and everything they
pull in are listed with the rest; so does the browser module (`scripts/build-web.sh`).

- `gay-engine licenses` prints the notices for this binary, `--web` the ones for a web export,
  and `--self` GAY Engine's own license. `--yaml` prints `notices.yaml` (with `--web`, only the
  web export's part).
- `gay-engine bundle` puts `LICENSE.txt`, `THIRD_PARTY_NOTICES.txt` and `THIRD_PARTY_NOTICES.yaml`
  in every bundle, desktop or web.
- A game can read the data with `{"fs" "read" "path" "engine://notices.yaml" "as" "yaml"}`, in
  `run`, bundles and the browser (see [fs](docs/prelude/fs.md#the-engines-own-files-engine)).
  The [credits package](docs/packages/credits.md) shows it as a credits screen in one call,
  and the editor's Aa menu has the same view (**Third-party notices**).

A game's own assets (fonts, images, sounds) are the game author's to credit. The sample games
credit theirs next to them: the Outfit font (`outfit-OFL.txt`) and, for `games/ldtk-demo`, LDtk's
sample level and tileset (MIT, `games/ldtk-demo/assets/LDtk-LICENSE.txt`).
