# Commands and dev tools

Everything the `gay` command (package gay-engine) does, the dev tools in a game's window, playing
online and in a browser, and what happens when a game fails. The game API itself is in
[game-api.md](game-api.md).

## Commands

| Command | What it does |
|---|---|
| `gay --version` | Print the engine version and the file formats it reads. |
| `gay run <dir> [--seed N] [--record FILE] [--mute] [--profile] [--history N] [--profile-out F.json] [--flame F.svg] [--trace F.json] [--vfx-quality Q]` | Play. `--history N` keeps N states for F2 time travel (default 600, `0` turns it off; the game's config's `run: history` sets the same). `--vfx-quality 0.5` draws half the [particle file](prelude/particle-file.md#quality) particles. `--record` writes every input to a replay file ([replaying it in `shot`](testing.md#input-recordings-run---record-shot---input)). `--mute` turns sound off. `--profile` prints [where the time went](performance.md#which-functions-take-the-time---profile) and [what takes the memory](performance.md#what-takes-the-memory) when the window closes; `--flame` writes a flame graph, `--trace` a timeline for Perfetto and `--profile-out` a JSON report ([docs](performance.md#where-the-time-goes-call-by-call---flame-and---trace)). |
| `gay run <dir> --net ws://HOST:7878/ROOM [--players N] [--delay N] [--netcode rollback] [--name N] [--meta JSON] [--watch]` (or `wss://`) | Play online with the other players in ROOM, or with `--watch`, [watch](multiplayer.md#spectators) their game without a seat. `--netcode` overrides the game's [netcode](multiplayer.md#rollback). `--name` and `--meta` tell the others who you are ([player meta](multiplayer.md#player-meta); they work with `--relay` too). See [Online multiplayer](#online-multiplayer). |
| `gay run <dir> --remote ws://PC:7781/?token=T` | Link to an editor on another machine for debugging: its debugger, profiler, live state and log work on this game, which runs here with its own window and input. See [Remote debugging](#remote-debugging). |
| `gay run <dir> --relay ws://HOST:7878` | Start in the relay's lobby, where the game lists open rooms and joins or opens one. See [The lobby](multiplayer.md#the-lobby). |
| `gay run <dir> --server NAME=URL` | Point one of the game's [servers](prelude/http.md#servers) (config's `http: servers`) at another address, such as a deployed copy: `env.servers` has it, and `http` may reach it. Repeat for more. Any command that opens a game takes it. In the browser: `?server.NAME=URL`. |
| `gay run <dir> --param NAME=VALUE` | Give the game a [start parameter](game-api.md#start-parameters), a short text it finds in `env.params`. Repeat for more. Any command that opens a game takes it. In the browser: `?param.NAME=VALUE`. |
| `gay run <dir> --sandboxed [--allow all,capture,net,notify,open,secrets,http-local,http=HOST]` | Run a game someone else made (a [game package](sharing.md#game-packages) a launcher downloaded) with nothing it wasn't given: no sources, a read-only folder, its saves and `user://` files in a folder of its own, `http` only to the `http=` hosts and never to this machine or its network, and `open`, `notify`, the OS keychain, online play and pictures of its screen only when allowed. See [Sandboxed runs](sharing.md#sandboxed-runs). |
| `gay run <dir> --wallpaper [--screen NAME] [--fps N] [--scale N] [--mouse] [--sound] [--always]` | Play the game as the desktop's wallpaper, below every window, on a Linux desktop with Wayland (not GNOME). See [wallpaper.md](wallpaper.md). |
| `gay token keygen \| new --id ID --name NAME --key KEY \| check TOKEN` | Make signing keys and login tokens for a relay with accounts. The relay itself is a gay-server app: `gay-server run examples/server/relay` ([hosting a relay](multiplayer.md#hosting-a-relay)). |
| `gay edit <dir> [--editor DIR] [--cmd CMDS\|-] [--profile] [--profile-out F.json] [--flame F.svg] [--trace F.json]` | Open the [scene editor](editor.md) on the game in `<dir>`. `--profile` and the three files after it time the editor itself, as they do for `gay run`, and report when its window closes (a `--cmd` run opens no window and ignores them). `--editor` runs the editor game from DIR instead of the built-in one (to work on the editor itself). `--cmd CMDS` (or `--cmd -` for stdin) runs [editor commands](editor.md#commands-for-agents-and-scripts) without a window, for agents and scripts. |
| `gay vfx-strip <dir> <system> --out F.png [--times 0,0.5,1] [--seed N] [--with JSON] [--burst N]` | Headless: a contact sheet of a [particle file](prelude/particle-file.md#contact-sheets) at several ages, each cell with its age and live particle count. |
| `gay replay <dir> <FILE>` | Play back a recording in a window. |
| `gay bundle <dir> --out DIR\|F.zip [--web] [--engine FILE]`<br>`gay bundle <dir> --out F.gay [--sign [--migrates-from V] [--yank V]]` | Package the game to share: a runnable desktop folder, or a static web export. See [Sharing a game](sharing.md#sharing-a-game). With `--out F.gay`, a game package for launchers ([Game packages](sharing.md#game-packages)); `--sign` signs it and writes its [release statement](release-statements.md) beside it. |
| `gay shot <dir> --out F.png [--input FILE] [--ticks N] [--at 10,50] [--state S.json] [--saves DIR] [--scale N] [--profile] [--profile-out F.json] [--flame F.svg] [--trace F.json]` | Headless: run the game on recorded input and save PNG frames and the final state. The frames are the game's size; `--scale 3` draws them three times as big, as a window that size shows the game (shapes, TTF text and 3D at full resolution, sprites scaled with the game's `filter`). `--saves` starts from the save slots in DIR (read only). Exits non-zero when the game fails (the picture, with the error, is still saved). `--profile` prints [the time per function](performance.md#which-functions-take-the-time---profile) and [the memory](performance.md#what-takes-the-memory); `--flame`, `--trace` and `--profile-out` write it to files, as with `run`. |
| `gay movie <dir> --input FILE --out DIR\|F.gif\|F.mp4 [--from S] [--to S] [--fps N] [--scale N] [--mute]` | Headless: play a recording and save it as a movie: PNG frames in DIR (`frame-00000.png`, ...), an animated GIF, or, when `ffmpeg` is on the PATH, a video (`.mp4`, `.webm`, `.mov`, `.mkv`). The replay is exact, in the recording's languages (or `--locale`), so every frame is what the player saw. `--from`/`--to` cut it to that span of game time, in seconds (`--to` is needed without `--input`); `--fps` defaults to the tick rate (30 for a GIF; 2 for a turn-based game, GIF or not, where each update is a frame); `--scale 2` draws it twice as big and `0.5` half as big, as a window that size shows the game, as `shot --scale` does (shapes, TTF text and 3D at full resolution, sprites scaled with the game's `filter`), so a 1080p or 4K trailer of a small game stays sharp. Sound and music are mixed offline in step with the frames (to the sample, however slow the render): a video gets them as its sound track, PNG frames get `audio.wav` (48 kHz stereo) beside them; a GIF has none, and `--mute` leaves them out. Desktop only. |
| `gay test <dir> [NAME] [--coverage] [--jobs N] [--limit SECONDS]` | Headless: run the game's `tests/*.ys` (only the file called NAME, or those whose name contains it, if given) and exit non-zero on a failure. `--coverage` also lists the functions no test calls. `--jobs` runs N files at once, and `--limit` is how long one may run (60). See [testing.md](testing.md). |
| `gay test <dir> --web [--input FILE] [--ticks N] [--seed N] [--renderer webgl\|webgpu] [--settle SECONDS] [--out DIR]` | Open the game's browser build in Chrome, play a recording there and on the desktop, and exit non-zero when the two states differ or the page logs an error. See [In a browser](testing.md#in-a-browser). |
| `gay script [--test\|--record] FILE.ys [ARGS..]` | Run a YS file as a command-line tool: its `main` gets the arguments, and it reads and writes files, reads stdin, prints and fetches through asks, then exits with a status; it runs other programs with `run`, `sh` and `spawn`. `--test FILE.ys [NAME]` runs `FILE.test.yaml`'s tests with scripted answers, and `--record FILE.ys [ARGS..]` runs it and adds the run there as a test. See [scripts.md](scripts.md). |
| `gay fmt <dir\|file.ys>... [--check]` | Lay out a game's YS (`main.ys`, `src/`, `plugins/`, `tests/`) or the named files without changing what it means: remove trailing whitespace (not inside `\|`/`>` text blocks), turn CRLF into LF, end each file with one newline. A change is kept only when the file compiles to the same code. `--check` changes nothing and exits 1 when a file would change. See [lsp.md](lsp.md#gay-fmt). |
| `gay yarn tag <dir> [--check]`<br>`gay yarn strings <dir>` | Line ids and the string table for a game's `dialogue/*.yarn`. `tag` adds a `#line:<file>_<n>` tag to every line and option that has no `#line:` or `#shadow:` tag, in place, and prints `file: N ids added`; `--check` changes nothing and exits 1 when a line has no id. `strings` prints the `dialogue:` section of a string table (`dialogue.<file>.<id>` keys with the lines' text) to paste into `lang/<default>.yaml`. See [plugins/yarn.md](plugins/yarn.md#translations). |
| `gay lint <dir\|script.ys>... [-D\|-W\|-A RULE] [--max-line N] [--no-layout] [--strict] [--json]` | Check games' YS without running them, with the same checks as the editor and `lsp` plus layout ones (trailing whitespace, line ends, the final newline, lines over `--max-line`), at the levels in the game's `lint.yaml`. One line per problem; exits 1 on an error (on any problem with `--strict`), for CI. `--rules` lists the rules, `--explain RULE` describes one. See [lint.md](lint.md). |
| `gay lsp` | Run a Language Server Protocol server on stdin and stdout, so VS Code, Neovim, Helix and other editors check YS as you type, complete names, go to definitions and find references. See [lsp.md](lsp.md). |
| `gay doc [<dir>\|<plugin>...] [--out DIR] [--private] [--no-prelude] [--no-builtin] [--missing] [--json]` | Write an HTML reference, like rustdoc, for the prelude, the built-in and native plugins, and the given game or plugin folders (default `out/doc/index.html`), from the `#` comments above each definition and each plugin's `plugin.yaml` and README.md; `--json` prints what it read instead. See [doc-comments.md](doc-comments.md). |
| `gay fuzz <dir> [--time SECONDS] [--depth TICKS] [--input FILE] [--seed N] [--fuzz-seed N] [--keys NAME,..] [--saves DIR] [--out DIR] [--step-limit MS] [--memory MB] [--shrink SECONDS] [--json]` | Headless: play the game on random input until `--time` is up, looking for errors, endless updates, NaN in the state, engine panics and what the game's `fuzz-check(state)` reports. The game's `fuzz-key(state)` and `--input FILE` (a recording played first) let runs start farther into the game. Each problem that happens again from a fresh start is shortened and saved in `--out` (default `out/fuzz/<game>`) as a recording for `gay replay`; exits 1 when one was found. `--json` prints JSON lines. See [Random input](testing.md#random-input-gay-fuzz). |
| `gay mutate <dir> [--only FILE] [--input FILE]... [--time SECONDS] [--jobs N] [--json]` | Headless: change one place of the game's code at a time (in memory) and run the tests that reach it. Lists the changes no test notices, those that change how the game plays first, and the functions no test reaches. See [What no test notices](testing.md#what-no-test-notices-gay-mutate). |
| `gay mcp [<dir>] [--seed N] [--read-only] [--live] [--window \| --listen [PORT] [--address HOST]]` | An MCP server on stdin and stdout with which an AI agent plays the game, sees its pictures, reads its state and saves recordings. The agent starts it. See [mcp.md](mcp.md). |
| `gay bench [--only NAME,..] [--against ENGINE]` | Headless: time every game in `examples/games/`, and with `--against` compare with another `gay`, measured in the same run; exits non-zero on a slowdown. `just perf` builds and runs it. See [performance.md](performance.md#regression-check). |
| `gay bench --rollback [--games DIR] [--input FILE] [--only NAME,..]` | What a [rollback](performance.md#what-rollback-costs-bench---rollback) costs: time every game folder in DIR (default `games`; a single game folder works too), on `--input FILE` or the game's `bench.jsonl`/`demo.jsonl`. No baseline. |
| `gay sbom <game-dir>\|--engine [--web] [--out FILE]` | A CycloneDX SBOM of a game (its plugins, with purls and hashes, and the engine's parts) or of the engine alone. Bundles carry the game's as `sbom.cdx.json`. See [SBOM](plugins.md#sbom). |
| `gay pkg add\|update\|install\|verify\|list\|remove <dir> ...`<br>`gay pkg allow --editor [NAME] ...`<br>`gay pkg pack\|publish <plugin-dir>`, `gay pkg show\|search\|login\|yank\|key ...` | A game's (or, with `--editor`, the editor's) packages: add plugins and asset packs from a folder, a `.gay` file, a URL, GitHub, git or a registry, pinned in `plugins.lock`, then update, fetch, check, list or remove them; pack a plugin into a `.gay` file (`--sign`), publish it to a registry, and the registry's search, login and yank. `gay pkg` alone prints every form. See [Packages](plugins.md#packages). |
| `gay send <dir> NAME=VALUE...` | Tell a running game something from a terminal, a script or a shortcut of the desktop: `gay send eaveline scene=night`. The game reads it with the [inbox](plugins/inbox.md) plugin. |
| `gay secrets [list]`<br>`gay secrets forget <dir\|id>` | List the games that keep [secrets](prelude/http.md#secrets-api-tokens) (the `secret` effect's store), or remove one game's secrets file and its keychain key. |
| `gay server <args..>` | The commands of `gay-server`, built in (`gay server dev <app>` is `gay-server dev <app>`; `gay server static <folder>` [serves a folder's files](server.md#serving-a-folder)). Only `gay server build <app>` needs the `gay-server` program: it looks for `$GAY_SERVER`, then `gay-server` next to `gay`, then `gay-server` on PATH. See [server.md](server.md). |
| `gay licenses [--self \| --web] [--yaml]` | Print the third-party notices for this binary (`--web`: for a web export; `--self`: GAY Engine's own licence). See [Third-party notices](notices.md#third-party-notices). |
| `gay dump <dir> [--seed N]` | Print, as JSON, what the engine hands its YS runtime for the game: the prelude, the joined game source with its plugins and the driver, the `env` `init` gets, font metrics, language and tick rate, and the WGSL made from its shaders. For debugging the engine. |

While `run` is going, saving `main.ys` (or any `src/*.ys`) hot-reloads it and keeps the current state.
On ysc, when `init` changed, the keys a fresh `init(env)` returns that the state lacks are added to it,
so a new field starts with its init value; only a changed macro starts the game over.
Saving a file in `data/` runs `init(env)` again with the new `env.data` in the same way: the state
is kept and gets the keys it lacks, and `init`'s effects are dropped. A table the game keeps outside its
state (an `atom` that `init` fills) changes at once; one copied into the state changes on the next
start. An online game takes it on the next start.
A YS error pauses the game and shows an error overlay until the file is fixed.

## Dev tools: overlay and time travel

In a `run` or `replay` window:

- **F1** shows an overlay with FPS, update time, the time spent inside YS, the GPU time
  per frame (where the GPU has timestamp queries; see docs/performance.md), updates per
  second, the draw-command count, a graph of the last 600 ticks' times (a line at one
  tick's budget, spikes in red; see docs/performance.md) and the current state,
  pretty-printed (PgUp/PgDn scroll it). A game in the browser has the same overlay.
- **F2** pauses. The engine keeps the last 600 states (10 seconds at 60 ticks per second, or 600
  turns), fewer when they hold more than about 64 MB together. While paused, Left/Right step back
  and forward through them (Shift: 10 at a time, Home/End: oldest and newest, `[`/`]`: the
  previous/next spike, marked red on the timeline) and Up/Down scroll the state view. F2 again
  resumes from the state on screen; the states after it are dropped. Pausing, editing `main.ys` and
  resuming is a good way to try a fix on the moment that went wrong.

Recordings stay replayable: with `--record`, resuming from an earlier state cuts the file back
to that state, and in `replay` the inputs after it are played again. Save slots are not rewound.

## Remote debugging

To debug a game on another machine on the same network (a Steam Deck, a second PC), a game on your
PC listens for it (the `listen` game effect, [host](prelude/host.md#games-on-another-device)) and
shows an address with a token it made when it started listening (listening again makes a new one).
Run the game on the other machine with it:

```bash
gay run examples/games/pong --remote ws://192.168.1.20:7781/?token=abcd2345efgh
```

In a browser, `?remote=` on the page does the same (the editor serves the game's browser build
for a phone on the same port, with a QR code: [the editor](editor.md#the-game-on-another-machine)).
The game starts at once and dials the PC, again every few seconds while it can't. Once linked,
the PC can pause it, step it (on the device's input, or on input the PC sends), read and set its
state, use the Console, the debugger and the profiler, see its `log` lines, ask for its picture,
and send it the text files you change on the PC, which it reloads as it would its own; the game
draws, hears and takes input on its own machine.
When the PC stops listening the game plays on. Only machines on the local network with the
current token can link, one at a time. A bundled game takes no command line, so it never
links. A build without the `remote` cargo feature refuses `--remote` and says why.

## Online multiplayer

```bash
gay-server run examples/server/relay              # the relay, on port 7878
gay run examples/games/pong --net ws://localhost:7878/pong # on each player's machine
# or in a browser: web/play.html?net=ws://localhost:7878/pong#pong
gay run examples/games/pong --relay ws://localhost:7878     # or pick a room in the lobby
# in a browser: web/play.html?relay=ws://localhost:7878#pong
```

Every machine runs the same game on the same inputs (lockstep): `update` gets `input.players`, every
player's input in player order, and `init` gets `env.net` (`{"me" 0 "players" 2}`). The relay only
forwards inputs; it never runs a game. Messages are KYAML maps (strict flow-style YAML; JSON works
too, see multiplayer.md). Native and browser players can share a room. The [net](prelude/net.md)
prelude module reads it all, and the same game still runs alone. With `--relay` (or `relay:` in
`config()`), the game starts in the relay's lobby instead: the [lobby](prelude/lobby.md) prelude
module has a ready-made room browser built with the ui widgets, and `examples/games/pong` uses it. A
player who drops out mid-match (lost network, closed window or tab) has 30 seconds to come back: the
engine reconnects by itself, and starting it again with the same `--net` URL (or reloading the page)
takes the seat back and replays the match up to now. See [Rejoining](multiplayer.md#rejoining). See
[multiplayer.md](multiplayer.md), and [cloudflare.md](cloudflare.md) to run the relay on Cloudflare
Workers and host the game on Cloudflare Pages.

## In the browser

```bash
scripts/build-web.sh && python3 web/serve.py   # open http://localhost:8000/web/edit.html#pong
```

The browser engine runs the same games, on ysc built to wasm, in any current browser: it draws with
the engine's own wgpu renderer on WebGPU or WebGL2 (a browser with neither gets a message saying so
instead of the game), plays sound with WebAudio, saves to `localStorage` and plays online with
desktop players. Three pages: `web/edit.html` (the studio: the [scene editor](editor.md) as a whole
page, with its Code tool, Console and Log, and a **Games** dialog that opens the other games, your
copies of them, a folder by URL or a zip, and downloads the open one as a zip), `web/sketch.html`
(the sketch, below) and `web/play.html` (the player alone, what `bundle --web` ships). A game's
other windows open as popups or as frames on the page; `?windows=desk` or `?windows=popup` picks one
(see [Windows](game-api.md#windows)).

`scripts/build-web.sh` (`just web`) builds the engine's wasm module (the game core, ysc,
the physics and the wgpu renderer in one, which every page needs), installing the wasm32 target
and the matching `wasm-bindgen-cli` when they are missing. The first run takes a few minutes; later runs only rebuild what changed. The modules it writes
carry no function names, which saves 6% of the engine's download; `GAY_WASM_NAMES=1
scripts/build-web.sh` keeps them, so a browser profile or a crash's stack names the Rust
functions.

`web/play.html?remote=ws://PC:7781/?token=...#game` links the game to an editor for
[remote debugging](#remote-debugging), as `gay run --remote` does; the editor serves such a
page itself for phones. A web bundle leaves the link out, so a published game's page can't be
linked.

Open the pages through `serve.py` or another web server, not as `file://`. See
[web/README.md](../web/README.md) for the studio and how the pages work.

**The sketch** (`web/sketch.html`, `apps/sketch/main.ys`) is the small way in, like pyxel's web
editor: one `main.ys` on the left, the game running on the right. **Run** (F5 or ctrl+enter) starts
it afresh from the code; with **Live** on, a pause in typing loads the change into the running game,
keeping its state (after an error it starts afresh). Click the game to play it, the code to type
again. The code is kept in the browser; **Share** puts it in the address (`#code=`, compressed) and
copies the link, which opens the same code. **Export** saves `main.ys` where you choose. **Assets**
adds an image (`.png`) or a sound (`.wav`, `.ogg`, `.mp3`) you pick to the game's `assets/`, and the
game uses it by name (`sprite: hero`, `{"sound" "zap"}`); a file of the same name is replaced. In
the browser they are kept with the code (IndexedDB); on the desktop they go in
`apps/sketch/play/assets/`. **Draw** puts a pixel art editor where the code was (the [pixel
plugin](plugins/pixel.md), as the editor's Pixel art tool): Save writes `assets/<name>.png` (the
frames side by side, with an `.atlas.json` naming them `<name>-1` ...) and `<name>.pixel.yaml` to
open again, and the game draws the new picture at once. **Sound** puts a sound effect editor there
(the [sfx plugin](plugins/sfx.md), as the editor's Sound effects tool): Save writes the effects as
numbers to the game's `data/sfx.yaml`, and a game with `requires: [sfx, synth]` makes them into
sounds with `sfx/sounds(env)` in `init` and plays one by name. It is a GAY Engine game itself (it
hosts the game with its code in memory: [host](prelude/host.md)), so `gay run apps/sketch` runs
it on the desktop too, keeping the code in its save slot.

## When something goes wrong

- **A YS error** pauses the game with the error on screen, and fixing the code (or the
  scene file) and saving picks it up again. In a desktop bundle, which players run, the
  screen speaks to the player instead ("THE GAME STOPPED", Esc quits) and the error goes
  to `crash.log` next to its saves in the player's data folder (the path is on the
  screen). The web player page shows a crash screen with
  **Save crash log**.
- **A crash in the engine** (a Rust panic) doesn't close the window: it shows a crash screen, and
  `crash.log` (message, place, backtrace, engine and OS) goes next to a bundle's saves in the
  player's data folder, else in the game's folder (for `edit`, the folder being edited), or the temp
  folder when that can't be written. `GAY_ENGINE_CRASH_TEST=N` panics at tick N, to try it. Errors
  before the game runs, like no display or no usable GPU, say what to do and are logged the same
  way.
- **Games can't quit the engine.** `System/exit` and YS's `exit` stop the game with an
  error instead (they would close the editor or a host too); quit with `{"quit" true}`.
- **An endless loop** stops the game after 5 s (20 s for a load or a hot reload) with
  "stopped after 5 s: this kept running (an endless loop?)", instead of freezing the window
  or the browser tab. Very deep recursion stops with a "stack overflow" error.
- **A runaway allocation** stops the game the same way once its memory goes past the
  limit, 1024 MB unless config's `run` sets `memory-limit` (in MB): "stopped: the game's memory
  went over its limit of 1024 MB (a runaway allocation?)", instead of the operating system
  killing the engine (or the editor, with unsaved work) or the browser crashing the tab.
  In the browser the page's game and the games it hosts share one limit.

[troubleshooting.md](troubleshooting.md) covers problems before the game runs:
building, no window, no GPU, no sound, and the browser.
