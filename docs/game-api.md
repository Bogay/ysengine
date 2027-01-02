# The game API

A game is a folder holding `main.ys` (plus optional `src/`, `assets/`, `scenes/` and other
folders), written as pure functions in the Elm style:

```text
config()             -> settings          (optional)
init(env)            -> state
update(state input)  -> state   or   fx(state effect...)
view(state)          -> [draw commands]
```

This page covers each of them, the effects `update` can ask for and the draw commands `view`
returns. Sprites, text, tilemaps, 2D lights and shaders are in [drawing.md](drawing.md), 3D in
[3d.md](3d.md) and physics in [physics.md](physics.md).

## A game in several files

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

## Plugins

Folders in a game's `plugins/` are plugins, and config `requires:` turns them on: a folder nothing
requires doesn't load ([Turning plugins on](plugins.md#turning-plugins-on)). A required plugin's
`*.ys` files load before `src/*.ys`, each plugin after the plugins it requires ([Load
order](plugins.md#load-order)). `plugins()` and `plugin?(name)` say which a game loads. An optional
`plugins/<name>/plugin.yaml` manifest gives its version, the engine and other plugins it needs
(`plugin-info(name)` reads it), and config's `plugins:` holds each plugin's settings
(`plugin-config(name)`). The editor's own plugins (`editor/plugins/`) can add tools to it. `gay pkg
add <game> <source>` installs a plugin from a git repository, an archive or a folder, pins it in
`plugins.lock` and adds it to `requires:` ([Packages](plugins.md#packages)). A plugin's own art,
sounds and data files are named by address, `pack://<plugin>/<path>` ([Plugin
assets](plugins.md#plugin-assets)). A plugin can also be a WebAssembly module, built from Rust or
another language, whose functions YS calls (`kind: wasm`, [WebAssembly
plugins](plugins.md#webassembly-plugins)). See [plugins.md](plugins.md).

Built-in plugins ship with the engine in `plugins/`: [hex](plugins/hex.md) has hex grid coordinates,
lines, rings and paths, and [procgen](plugins/procgen.md) makes seeded caves, rooms, random walks
and Poisson-disc points, and [yarn](plugins/yarn.md) plays branching dialogue written in Yarn
Spinner's script language from a game's `dialogue/*.yarn` files, and [avg](plugins/avg.md) plays
adventure stories built and verified by avgc from `story/*.ir.json`, [template](plugins/template.md)
fills text with data from `{{ }}` templates, [html](plugins/html.md) writes HTML as YAML data,
Pug-style (both also in gay-server apps), [anim-graph](plugins/anim-graph.md) runs animation state
machines written as data, with crossfades, for mesh, timeline and frame clips,
[agent](plugins/agent.md) offers the AI agents that play a game tools of its own,
[gesture](plugins/gesture.md) names the shape of a stroke drawn with the mouse or a finger (circle,
star, zigzag, or shapes of your own), [couch](plugins/couch.md) seats several players on one computer,
each with their own gamepad or set of keys, [inbox](plugins/inbox.md) reads what `gay send` tells a
running game, and [sdf](plugins/sdf.md) draws 2D shapes kept as data (signed
distance fields, smoothly joined) and measures them for hit tests, and [pixel](plugins/pixel.md) is
a small pixel art editor as a ui widget (the sketch's Draw and the editor's Pixel art tool), and
[sfx](plugins/sfx.md) keeps sound effects as numbers in `data/sfx.yaml` and makes them into sounds,
with an editor widget for them (the sketch's Sound and the editor's Sound effects tool), and
[credits](plugins/credits.md) is a credits screen listing every third-party part the game ships with
and its licence, and [windows](plugins/windows.md) has helpers for games with several windows (boxes
on the desktop, overlaps, shrinking windows), and [world-update](plugins/world-update.md) keeps the
signed worlds a hub hosts up to date while the player is in them, and [cloud-save](plugins/cloud-save.md) keeps save
slots on a server too (the gay-server app `apps/gaymeroom`), so progress follows the
player to another device, and [cart](plugins/cart.md) plays a [cartridge](cartridges.md) loaded from
a URL, [chunk](plugins/chunk.md) says which chunks of a big world to make and drop around the
player, [toon](plugins/toon.md) draws 3D models cel-shaded, with outlines, [vrm](plugins/vrm.md)
reads VRM avatars (expressions, borrowed clips, look-at, spring bones),
[share](plugins/share.md) sends clips and bug reports from inside a game to Discord, and
[model](plugins/model.md) builds 3D geometry from solids of flat faces, with meshes, collision and a
`.glb` export. Copy one into a
game's `plugins/` to use it.

## `config()` (optional)

```yaml
defn config()::
  title: My Game
  about: 'Arrow keys move.' # optional: a sentence or two on the game, shown in game lists (the browser studio's)
  width: 640         # logical canvas size; the window letterboxes to keep the aspect ratio
  height: 480
  scale: fit         # fit (default) | integer | stretch, see below
  tick-rate: 60      # updates per second; 0 = turn-based (update only on key/mouse/pad press)
  wake: [mouse-move] # optional: a turn-based game also updates when the mouse moves
  background: '#101018'
  fonts: [outfit]    # optional: TTF fonts the browser should load, and fallbacks (see Text and fonts)
  engine: "0.1"      # optional: the GAY Engine version the game was made for
  requires: [physics] # optional: capabilities the game can't run without, see below
  default-locale: en # optional: the language of lang/*.yaml every key has (docs/prelude/lang.md)
  buses: {voice: {parent: sound}} # optional: audio buses, each with a parent, volume, effects, duck, sends and meter (docs/prelude/sound.md#buses)
  plugins: {trail: {length: 16}} # optional: each plugin's settings, read with plugin-config (docs/plugins.md)
  assets: {override: {pack://ui/blue: my-blue}}  # optional: plugin files replaced by the game's own (docs/plugins.md)
  secrets: passkey   # optional: in the browser, the secret effect's secrets unlock with a passkey (WebAuthn PRF) once per page load (docs/prelude/http.md)
  # The groups, and every key in them, are optional too.
  window:            # the desktop window
    zoom: 1          # it starts at width x height times this; auto: the biggest whole zoom that fits the screen
    icon: icon       # assets/icon.png is its icon (the page's favicon in the browser)
    resizable: false # true: the logical size follows the window (see input.screen)
    fullscreen: false # true: start in borderless fullscreen
    transparent: false # true: the window is see-through where the frame is clear (see Window looks)
    decorations: true # false: no title bar or border (drag the window with the window-drag effect)
    always-on-top: false # true: the window stays above other windows
    click-through: false # true: clicks go through the window to the desktop or app under it
    moves: false     # true: the game reads and places its windows on the desktop (see Windows)
    floating: false  # true: a small window above the others that places itself, for a desktop pet (see Floating windows)
  graphics:          # how the picture is drawn
    filter: nearest  # nearest (default, sharp pixels) | linear (smooth): how sprites and tilemaps are sampled
    hdr: false       # true: draw in 16-bit float colour, keeping colours past white for bloom and post: tonemap (drawing.md, "HDR")
    vfx-quality: 1   # the share of cosmetic particles drawn, 0 to 1 (docs/prelude/particle-file.md#quality)
  online:            # online play (docs/multiplayer.md)
    relay: wss://... # start in this relay's lobby
    netcode: rollback # online play by rollback instead of lockstep (ysc; docs/multiplayer.md#rollback)
    rollback-window: 8 # ticks a rollback game may run on guessed inputs before it waits
    seats: open      # rooms take players in and let them go while the game runs (docs/multiplayer.md#open-seats)
    max-players: 8   # with seats: open, the most players a room takes (8)
  http:              # what the http effect may reach; requests are off without it (docs/prelude/http.md)
    hosts: [api.example.com]
    servers: {hall: "http://localhost:8787"} # the game's servers by name (env.servers); see "Servers" in docs/prelude/http.md
  package:           # the game's name for packages and the system
    id: example.dev/mygame # the game's full name, <domain>/<name>; signs its game package (docs/sharing.md#game-packages)
    version: "1.0.0" # the game's own version, for game packages
    app-id: dev.example.mygame # the system's name for the game, which its notifications come from (see Notifications); made from id when not given
    shared: [items]  # a hosted world's shared-state keys it asks its hub to write (docs/plugins/world-update.md)
  run:               # limits and records of a run
    memory-limit: 1024 # MB the game may use before it stops with an error (ysc)
    history: 600     # states `run` keeps for F2 time travel, 0 for none (docs/performance.md#time-travel-history)
    take: true       # a desktop run keeps its inputs since the start, for the take effect (docs/takes.md)
    performance-record: true # the game may read engine://performance.json, how it ran on the player's machine (docs/performance.md#a-record-from-a-player)
```

A key the engine doesn't know, or a value of the wrong type, gives one warning when the game loads
(`warning: config: unknown key "tick_rate": did you mean "tick-rate"?`) and is otherwise ignored, so
a game made for a newer engine still runs. Every key of `online`, the `zoom`, `transparent` and
`moves` and `floating` of `window`, and `run`'s `take` are read when the game starts: changing them during a hot
reload warns that a restart is needed.

Before the groups, their keys stood at the top level. A key still written there stops the game with
an error that says what to write instead (`config(): zoom moved: write window: {zoom: 2}`), because
an engine that ignored it would start the game without its netcode or its hosts. During a hot
reload the running game keeps the config it has until the error is fixed. `window-moves` is `moves`
in `window` now, and the list that was `http` is its `hosts`.

`engine` makes a game fail with a clear error on an engine older than it needs (`this game needs GAY
Engine 0.2 or newer, but this is 0.1.0`), and warn on one from a newer release line, which may have
changed what it uses. `gay --version` prints the running version, and `init` sees it as `env.engine`
(and `env.platform` is `"desktop"` or `"web"`). What each release promises is in
[stability.md](stability.md).

`requires` lists what the game can't run without. The engine checks it before the game
starts, and a missing one stops the game with a message that says why (`this game needs
webgpu (drawing with WebGL2), which this browser doesn't have`) instead of playing without
it. A name this engine doesn't know is an error too, since it means a newer engine. The
desktop engine has every capability (sound, gamepads and the clipboard unless it was built
without their cargo features); a browser may not:

| Capability | What it is | In the browser |
|---|---|---|
| `webgpu` | the wgpu renderer on WebGPU (or a native GPU API) | WebGPU, not WebGL2 |
| `shaders` | `defshader` and `defshader-glsl` effects | always (WebGPU or WebGL2) |
| `3d` | meshes, `camera3d`, `light3d` | always (WebGPU or WebGL2) |
| `physics` | the `physics` effect | always |
| `net` | online multiplayer | always |
| `http` | the `http` effect | always |
| `audio` | sound | Web Audio |
| `gamepad` | gamepads | the Gamepad API |
| `clipboard` | the clipboard effects | the clipboard API (https pages) |

The renderer itself is the player's choice (`?renderer=` in the browser), never the game's:
`requires` only refuses to start where the game can't work.

`requires` also names the **built-in plugins** a game uses, such as `requires: [hex]`:
optional modules that ship with the engine (in `plugins/`) but load only into games that
ask for them, so their names don't fill every game's namespace. Write the list on one line
so the engine sees it before running the game. See
[plugins.md](plugins.md#built-in-plugins).

It names the **native plugins** a game calls too, such as `requires: [spatial]`: functions
written in Rust and built into the engine, which YS calls like any other and which answer in
the same tick ([plugins.md](plugins.md#native-plugins)). They run on ysc, the
engine's YS runtime.

How the canvas fills the window:

- `fit` scales it as large as fits, keeping the aspect ratio (black bars on the sides).
- `integer` (also `pixel-perfect`) scales by the largest whole number that fits, so every
  canvas pixel is the same size on screen. Good for pixel art. A window smaller than the
  canvas falls back to `fit`.
- `stretch` fills the window and ignores the aspect ratio.

With `window: {resizable: true}` the canvas has no fixed size: the game draws to whatever the window
holds, and `update` gets the current size as `input.screen` (`{"width" w "height" h}`, in
logical pixels). With `scale: integer`, `width`/`height` are the least the game shows: the
window is divided by the largest whole zoom that still fits them, and the remainder becomes
extra canvas. Otherwise one logical pixel is one display point. `init` sees the configured
size, and the first `update` brings the real one. Turn-based resizable games also get an
update when the size changes. The size is part of the recorded input, so `replay` and `shot`
draw at the recorded sizes, whatever the replay window is.

`window: {zoom: ..}` only sets the window's first size on the desktop (the browser fits the page). A small
pixel-art canvas such as 480 x 270 opens a 480 x 270 window at `zoom: 1`; `window: {zoom: auto}` opens it
at the biggest whole zoom that fits the screen with room for the window's frame (3 on a
1920 x 1080 screen, 2 on a 1440 x 900 laptop), so it looks the same size on any display.

F11 or Alt+Enter toggles fullscreen in any game; the game does not see those keys.

### Windows

A game can open more windows with the `window` effect. Each shows one of the view's
[canvases](drawing.md#canvases), stretched over it, so there is still one state and one view:
draw a canvas per window and name it. The game opens up to 16, moves, sizes and retitles them
with more `window` effects (`id` `main` places the main window) and closes them with
`window-close`. Keys, mouse buttons and the wheel reach the game from any of its windows.

Once a game has opened a window, or with `window: {moves: true}` in its config from the first
update, its input also has:

```json
"windows": {"main": {"xy": [620, 227], "size": [360, 260], "focused": true},
            "pond": {"xy": [200, 300], "size": [240, 180], "focused": false, "canvas": "pond"}},
"monitors": [{"xy": [0, 0], "size": [1920, 1080], "scale": 1, "primary": true}],
"window-moves": true,      // positions can be read and set here
"window-closed": ["pond"], // only in the update after the player closed windows
"mouse": {"window": "pond", "x": 40, "y": 22, ...}  // the window under the mouse, in its canvas's pixels
```

`xy` and `size` are desktop pixels: the screen's pixels over the main window's scale factor, the
units `window` effects take. A window's `xy` is where its inside starts, below any title bar.
`window-moves` is false where windows can't be placed: on Linux under Wayland, which has no
way to tell a window where it is. There `xy` is left out and `window` effects' `xy` does
nothing, so a game should still play when the windows sit wherever the desktop puts them. A
game with `window: {moves: true}` in its config runs through X11 (XWayland) on a Wayland desktop
that has it, so it can place windows. A window move, resize, focus change or close wakes a
turn-based game. The window data is part of the recorded input, so replays and online play
see the same windows; `shot` opens no other windows (its input has no `windows`).
`examples/games/portholes` shows one small world through three windows, with the
[windows](plugins/windows.md) plugin's helpers.

In a browser each window is a popup when the browser lets the page open one (most do only
just after a click or key, so open windows from an update that reads a press), and otherwise a
frame on the page itself, with a title bar to drag and a close button: the page's viewport is
then the desktop (one monitor, the viewport's size) and `xy` is a place on the page. The
first window a page opens decides which; `?windows=desk` or `?windows=popup` on the page's
address picks one. Desktop pixels are the page's CSS pixels, so the main window's `size` is
its canvas as the page shows it, and `id: main` changes only the page's title. A frame takes
`decorations`, `always-on-top` (above the other frames), `click-through` and `transparent`
(see-through where its canvas is clear); popups keep the browser's frame. `window-drag` drags a
frame. A window's canvas is copied back from the GPU each frame, so it lags its view by a
frame or two.

### Window looks

These keys go in config's `window`. `transparent: true` makes the window see-through where the frame is clear: give `background`
an alpha below 1 (`'#00000000'` for none) and the desktop shows through it and through the
letterbox, while what the view draws keeps its own alpha. It is read when the window opens.
`decorations: false` takes the title bar and border off; such a window can be moved with the
`window-drag` effect from a mouse press (`fx(s {"window-drag" true})` while a button is held).
`always-on-top: true` keeps the window above others, and `click-through: true` passes every
click through it to what is under it (a game that sets it gets no mouse buttons, so it suits an
overlay that only shows things).

On the desktop transparency needs a compositor: macOS and Windows have one, and on Linux Wayland
does, as do X11 desktops that run one. On Windows the engine presents through DirectComposition on
DX12 for it; a driver that can only draw opaque windows gives a one-line warning and an opaque
window. In the browser the canvas is see-through on WebGPU, so the page shows behind it; WebGL2
canvases are opaque (a one-line note in the log). `shot` of a transparent game saves a PNG with
alpha.

### Floating windows

`floating: true` in config's `window` is for a desktop pet or a small panel: a window without a frame
that stays above the others and that the game walks around the desktop. With `transparent: true` only
what the view draws shows:

```yaml
defn config()::
  title: Walker
  width: 160
  height: 160
  background: '#00000000'
  window: {transparent: true, floating: true}

defn init(env): hash-map("x" 0)

defn update(s in):
  s =: assoc(s "x" (s.x + 1))
  =>: fx(s {"window" {"id" "main" "xy" [s.x 400]}})

defn view(s)::
- circle: [80, 80, 60]
  color: '#8d97a6'
```

It stands for `decorations: false`, `always-on-top: true` and `moves: true` in one, so `input.windows`
and `input.monitors` say where the window and the screen are ([Windows](#windows)), and a
`window-drag` effect lets the mouse carry it. On a Wayland desktop with `wlr-layer-shell` (Hyprland,
Sway, COSMIC, KDE Plasma) it is drawn the way a panel is, which an ordinary window can't do there:

- It is on every workspace, below fullscreen windows, and no tiling moves it.
- It stays on the desktop's first screen, the only one in `input.monitors`.
- It gets the mouse and no keys or gamepads, so give the player a way to close it with the mouse.
- The game's other windows don't open.
- All of it takes the mouse, clear parts too. `{"window" {"id" "main" "mouse-area" [90 100 100 88]}}`
  leaves that part only, `[x y w h]` in desktop pixels from its corner, and the rest goes to the window under it.
- A compositor may animate a change of its size (Hyprland does). A pet that sometimes says something
  keeps one size with room for that, and moves its `mouse-area`.
- Below a fullscreen window the game draws about 4 frames a second, so it can still notice
  something and show a [notification](#notifications).

Elsewhere it is an ordinary window with those three settings. `examples/games/pebble` is a pet to
drag around.

## `init(env)`

`env` holds `seed` (an integer), `width` and `height`, `engine` (the engine version,
like `"0.1.0"`), plus:

- `mode`: how the game is running. `"run"` for `run`, `edit`, a bundle and the browser;
  `"replay"` for `replay`; `"shot"` for `shot`, `movie` and `vfx-strip`; `"test"` for `test`.
  A game that reads the outside world through a native plugin (a clock, `/proc`, a sensor),
  which recordings don't keep, can use recorded or sample data when it isn't `"run"`, so
  shots, tests and replays come out the same every time.

- `servers`: config's `http: servers`, with any `--server NAME=URL` (desktop) or `?server.NAME=URL`
  (browser) in place: `{"hall" "https://hall.example.dev"}`. Only there when config lists
  servers. See [Servers](prelude/http.md#servers).
- `params`: the game's start parameters, `{name: text}`, from `--param NAME=VALUE` (desktop) or
  `?param.NAME=VALUE` in the page's address (browser). Only there when some are given, and never
  online. See [Start parameters](#start-parameters).
- `saves`: the game's save slots, `{slot: data}` (see the `save` effect).
- `data`: every `data/<name>.json`, `data/<name>.yaml` and `data/<name>.yml` in the game folder,
  `{name: data}`. YAML is for tables a designer edits by hand (waves, items, prices): comments are
  kept in the file, and map keys become strings, as in scene files. Maps keep the file's key order,
  so `keys`, `map` and `for` go through a table as it is written. A bad file is an error the game
  shows, and so is one name in two files (`cards.json` and `cards.yaml`). Other files in `data/` are
  left alone. Saving one while the game runs [reloads it](commands.md#commands). This is where game
  data that isn't a scene or a prefab belongs; the scene editor
  keeps unknown top-level keys of a scene file when it saves, but not its comments.
- `scenes` and `prefabs`: every `scenes/<name>.yaml` and `prefabs/<name>.yaml`,
  `{name: data}` (see [Scene files](#scene-files)).
- `edit`: only for the editor game under `gay edit <dir>`: `{"dir" "<dir>"}`,
  the folder its [fs](prelude/fs.md) effects work in. In the browser studio (`web/edit.html`)
  it also has `"studio"`, the page's game list and this game.

It returns the initial state: any JSON-able data (maps, vectors, strings,
numbers, booleans, nil). The [save](prelude/save.md) helpers read both.

## Start parameters

A link can lead into a game: to a level, a puzzle or a friend's town. The page's address gives
the game short texts by name, and `init` gets them as `env.params`:

```yaml
defn init(env)::
  level:: get({"cave" 3, "tower" 7} get-in(env ["params" "level"]) 1)
```

`https://example.dev/my-game/?param.level=cave` starts this one at level 3, and so does
`gay run my-game --param level=cave` on the desktop.

- Whoever wrote the link chose the text, so a game checks it like any text from outside, and asks
  the player before a link replaces something they made.
- A value is always text. A name has up to 32 of `a-z`, `0-9` and `-`, a value up to 2,000
  characters without control characters, and a game takes 16 at most. The engine leaves out any
  other, with a warning.
- A restart sees them again, and a recording keeps them.
- Hosted games don't get the parameters of the game that hosts them.

## Scene files

A game can keep its levels as data instead of code: `scenes/<name>.yaml` for each scene,
`prefabs/<name>.yaml` for shared entity defaults, `animations/<name>.yaml` for animation clips,
`tilesets/<name>.yaml` for tilesets with terrains (autotiling), `particles/<name>.yaml` for particle
systems and `vfx/<name>.yaml` for effects (`.yml` works too). They are plain YAML, not YAMLScript,
so a scene editor can write them. `init` gets them as `env.scenes`, `env.prefabs`, `env.animations`,
`env.tilesets`, `env.particles` and `env.vfx`, as written (prefabs are not merged in); map keys are
always strings. The engine never looks inside them; the [scene](prelude/scene.md),
[sprite](prelude/sprite.md), [terrain](prelude/terrain.md), [particle
file](prelude/particle-file.md) and [vfx](prelude/vfx.md) prelude modules read them, and `gay edit
<dir>` opens them in the [scene editor](editor.md). The format is an `entities` list (each with an
`id`, an optional `prefab`, `parent`, `pos`, `rot`, `scale`, `look`, `body`, `tags` and `props`),
plus `layers`, `joints`, `camera` and `size`, and for a 3D scene `sun`, `sky` and `fog`
([3D scenes](prelude/scene.md#3d-scenes-cameras-lights-sun-and-sky)).

`input.yaml` at the game's root holds its [input actions](prelude/input.md#the-input-actions-file)
(`format`, `deadzone`, `actions`, and on-screen [touch controls](prelude/input.md#touch-controls) as
`touch`) and reaches `init` as `env.input` (`{}` without one); `input-binds(env)` turns it, with the
player's saved rebinds, into a binding map.

A file may say which format it is written in with a top-level `format: 1`; a file
without one is format 1. A file in a newer format than the engine reads stops the game
with an error that names it, and the editor won't open it, so an old engine never
half-loads or downgrades a newer file. See [stability.md](stability.md#file-formats).

While `run` is going, saving a scene, prefab, clip, tileset, particle or effect file applies it to the
running game without a restart. The next update's input carries what changed:

```json
"scene-edit": {"scenes": {"level1": {...}}, "prefabs": {"crate": null}, "animations": {}, "tilesets": {}, "particles": {}, "vfx": {}}
```

Only the changed files are there; `null` means the file was deleted. A change to
`input.yaml` adds `"input"`, the whole new file (`{}` when deleted). Before
`update`, the engine calls `scene-edited(state edit)`, which can return the
new state or `fx(state effect...)`. The [scene](prelude/scene.md)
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

## `update(state input)`

```json
{"dt": 0.0167, "tick": 42,
 "keys":     {"left": true, "mouse-right": true},  // keys and buttons held now
 "pressed":  {"space": true},       // pressed since the last update
 "released": {},
 "repeated": {},                    // keys the OS auto-repeated (held down)
 "press-times": {"space": 0.0071},  // only with presses: when each came, in seconds, see below
 "mouse": {"x": 120, "y": 80, "down": false, "pressed": false, "released": false,
           "wheel": 0, "wheel-x": 0, "clicks": 0, "dx": 0, "dy": 0, "locked": false},
 "text": "",                        // characters typed since the last update
 "paste": "...",                    // only after Ctrl+V / Cmd+V: the clipboard's text
 "woke": "timer",                   // turn-based, only on an update-again ("again") or wake-in ("timer") update
 "preedit": {"text": "ni", "cursor": [0 2]},  // only while an IME is composing, see Text
 "close": true,                     // only when the window was closed after an ask-close effect
 "from-host": [{"globals": {}}],     // only in a hosted game, after its host's host-send, see prelude/host.md
 "notify": {"allowed": true, "schedule": "running"},  // only after a notify ask effect, see Notifications
 "music": {"name" "waltz" "pos" 3.42 "playing" true},  // only while music is set, see below
 "audio": {"levels": {"drums": {"peak": 0.71, "rms": 0.32}}},  // only with metered buses, see prelude/sound.md
 "videos": {"intro": {"time": 1.5, "length": 12.0, "playing": true}},  // only while videos play, see video.md
 "pads": [],                        // connected gamepads, see below
 "touches": []}                     // fingers on the screen, see below
```

A game with several windows (see [Windows](#windows)) also gets `windows`, `monitors`,
`window-moves`, `window-closed` and `mouse.window`.

Key names: `left right up down space enter escape tab backspace delete home end
pageup pagedown insert shift ctrl alt`, `f1`–`f12`, `a`–`z`, `0`–`9` and the punctuation keys
`, . / - = [ ] ; '`, the backtick and the backslash.
The engine keeps F1 (overlay), F2 (pause) and F11 (fullscreen) on the
desktop, so games do not see those there; PageUp/PageDown scroll the overlay while it is open.
In the browser it keeps F1 and those two the same way. Games see the other F keys there, but F5, F11
and F12 also keep their browser meaning (reload, fullscreen, developer tools). Punctuation names the physical key, so Shift+`,` is still `,`.

- **Quick taps.** A key or button pressed and let go between two updates is in both: the
  first update has it in `keys` and `pressed`, the next has it in `released`. Several quick
  presses of a key take as many updates. What is pressed and typed after that waits too, so its
  order stays; the mouse's position, the wheel and `touches` don't wait.

- **When a press came.** `press-times` has the time of each press of a key, a mouse button or a
  gamepad button in `pressed`, in seconds since the time this update's `dt` covers began. A
  rhythm game judges with it finer than a tick: the press came at `(in.tick * in.dt) + time` in
  game time, where `in.pressed` alone only says which update it was.
  Most values are between 0 and `dt`. One is more when the game catches up with several updates
  at once, and less than 0 when the press waited for this update (see quick taps). It is recorded
  with the rest of the input, so a replay judges the same. It is absent in turn-based games,
  online, and in recordings made before it, so read it with a default:
  `get-in(in ["press-times" "space"] in.dt)`. The wheel, touches and typed text have no time
  (the first finger's is `mouse-left`'s). On the desktop it is the time the window told the
  engine, which is late when the press came while a frame was being drawn.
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
  Escape lets it go until the next click. `examples/games/cubes` has mouse look on right click.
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
  `playing` is false while the track waits (the browser's first click or key press) or has not
  begun. A crossfade reports the new track from its start. It is recorded with the rest of the
  input, so `--record`, replays and rollback get the same values (a replay uses the recorded one,
  not the live audio). Where the engine has no audio (`--mute`, `replay`, `shot`, no audio device, a
  build without the `audio` feature) `pos` is the update time since the music was set (the sum of
  the updates' `dt`, with `playing` true and no loop wrap), so a turn-based game with `dt` 0 sees 0.
  On a device the desktop reads it from the playing track (what the audio thread has taken, a few
  milliseconds ahead of the speakers) and the browser from the AudioContext clock. A track made with
  `sound-make` has its length known at once, so `pos` wraps exactly at the loop from the first tick,
  even in a build with no device. Not part of online input: each machine hears its own. See
  [sound](prelude/sound.md#where-the-music-is).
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
  a finger drags in the game instead of scrolling the page). Mouse UIs keep working:
  the first finger down also moves the mouse and holds `mouse-left` until it lifts, so a tap
  clicks and a finger drags. Hosted games get the
  fingers over their canvas, in their own coordinates. On-screen buttons and sticks
  (`touch-<name>` keys) come from `input.yaml`, see
  [touch controls](prelude/input.md#touch-controls).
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
`fx(state effect...)` instead. `init` can return effects the same way: the ones that need the
window, the sound or the page (`title`, `window`, `music`, ...) come out with the first update's,
ahead of its own, so a turn-based game's wait until it first updates.

An effect does one thing. A map with two effects' names (`{"title" "Delve" "copy" "text"}`) does
one of them, and the console names the other, so return a map for each: `fx(state {"title" "Delve"}
{"copy" "text"})`. Beside an effect the game core does itself (`save`, `load`, `fs`, `http`,
`secret`, `physics`, `pick`, `tick-rate`) the other is left out without a word. The console also names an effect the engine doesn't know, such as a typo.

| Effect | Meaning |
|---|---|
| `{"sound" "hit"}` | play `assets/hit.wav`, `.ogg` or `.mp3` once (a name ending `.webm` plays that video's Opus track: desktop builds need `--features video`); optional `"volume"` (1), `"pitch"` (1; 2 is an octave up), `"pan"` (-1 left .. 1 right), `"at"` (start that many seconds after the tick's nominal time, for sequencers: see [sound](prelude/sound.md#timing-a-sound-within-its-tick)) and `"from"` (start that many seconds into the file; a loop goes round to its start) |
| `{"sound-make" "blip" "rate" 22050 "samples" [0 0.3 0.6 ...]}` | make a sound from samples (-1 to 1; `"channels" 2` for interleaved stereo; `"rate"` 44100 by default): `{"sound" "blip"}` then plays it, as a one-shot or a voice, instead of a file. See [sound](prelude/sound.md#sounds-from-samples) |
| `{"sound" "engine" "id" "car" "loop" true}` | a voice: plays (`"loop"` loops it) until it ends or is stopped; the same `"id"` again changes its volume, pitch and pan live; `"fade"` fades it in or ramps a change (seconds). A loop without an id is its own id. A restart stops every voice. See [sound](prelude/sound.md#voices) |
| `{"sound-stop" "car" "fade" 0.3}` | stop a voice, fading out over `"fade"` seconds; `nil` stops every voice; `"at"` times it like a sound's |
| `{"music" "theme"}` | loop a sound made with `sound-make` of that name, else `assets/theme.*`, as music, with optional `"volume"`; the same track again only changes the volume, `nil` stops it. `"fade"` (seconds) crossfades from the track playing, fades out on `nil` or ramps the volume |
| `{"sound" "fire" "pos" [3 0 -2]}` | a sound in the world (`pos` is `[x y z]` or `[x y]`), heard from the `listener`: full volume within `"near"` (1), then `near / distance`, fading to silence at `"range"` (50), and panned by which side of the listener it is on (added to its own `"pan"`). A voice with `pos` follows when the listener moves; send it again with a new `pos` to move it. See [sound](prelude/sound.md#sounds-in-the-world) |
| `{"listener" [0 1.7 4] "target" [0 1 0]}` | who hears the sounds with `pos`: where it stands, with `"target"` and `"up"` as on `camera3d` (by default it faces -z with +y up, as a 2D screen does). Usually the camera: `sound-listener(cam)` |
| `{"volume" {"master" 0.8 "music" 0.5 "sound" 1}}` | the player's volume settings, each 0 to 1 (1 at start): each is its bus's level, so what plays changes at once; a game's own bus from `buses:` may be named too; a level left out stays. See [sound](prelude/sound.md#volume-settings) |
| `{"bus" "world" "lowpass" 600 "fade" 0.4}` | change an audio bus live (one of config's `buses:`, or `master`, `music` or `sound`): its `"volume"` and its effects (`"lowpass"`, `"highpass"`, `"compressor"`, `"delay"`, `"reverb"`; `nil` takes one out), and its `"sends"` to other buses (`{"room" 0.5}`), ramped over `"fade"` seconds; `"at"` as a sound's. A `sound` or `music` effect plays on a bus with `"bus" "voice"`. See [sound](prelude/sound.md#buses) |
| `{"log" "text"}` | print to the console |
| `{"title" "text"}` | set the window title |
| `{"fullscreen" true}` | enter (`true`) or leave (`false`) fullscreen, or toggle it (`"toggle"`). In the browser this works only right after a key press or click |
| `{"window-drag" true}` | on the desktop, while a mouse button is held: the window under the mouse (or the one named, `{"window-drag" "pond"}`) follows it until the button is let go, for a window with `decorations: false`. In a browser it drags a window that is a frame on the page, not a popup or the main window |
| `{"window" {"id" "pond" "canvas" "pond" "xy" [900 300] "size" [240 180]}}` | open another window showing the canvas `pond`, or change one that is open: `canvas`, `xy`, `size`, `title`, `focus`, and the [window looks](#window-looks) (`transparent` only when it opens). `id` `main` moves or sizes the main window. See [Windows](#windows) |
| `{"window-close" "pond"}` | close one of the game's other windows |
| `{"physics" "add" "id" "ball" ...}` | change the physics world: add, move, push or remove bodies, join them, cast rays. See [Physics](physics.md#physics) |
| `{"save" data "slot" "main"}` | write a save slot (`"main"` when `slot` is left out); `nil` data deletes it. Slots that start with `_` are kept for the engine and the prelude (`_save` writes those) |
| `{"load" "world"}` | read a save slot back while running: the next update's `input.load` is `{"world" data}` (`nil` when empty). Off in online games. See [save](prelude/save.md#loading-while-the-game-runs) |
| `{"lobby" "list"}` | in a relay's lobby: list, join or leave rooms. See [lobby](prelude/lobby.md) |
| `{"pick" [x y] "tag" "hover"}` | which draw `id`s are under a canvas point; the next update gets `input.picks` = `{"hover" [id ...]}`, topmost first. See [pick](prelude/pick.md) |
| `{"pick" "mesh" "mesh" "robot" "tag" "robot"}` | a 3D mesh's animation clips and their lengths in seconds, and its bounds: `input.picks` = `{"robot" {"anims" {name seconds} "bounds" [lo hi]}}`; with `"geometry" true` also its triangles as `mesh-make` takes them. See [Animated meshes](3d.md#animated-meshes) and [A mesh's triangles](3d.md#a-meshs-triangles) |
| `{"pick" "preload" "meshes" ["tree"] "images" ["bark"] "tag" "ruin"}` | load meshes and images before the view draws them: `input.picks` = `{"ruin" {"ready" false "done" 1 "total" 2 "failed" {}}}`; ask each update until it is `ready`. See [Loading ahead and freeing](3d.md#loading-ahead-and-freeing) |
| `{"take" "save" "id" "bug" "out" "user://bug.jsonl.gz"}` | with `run: {take: true}` in `config()`: save every input since the game started as a recording, for a bug report; `{"take" "movie" "out" "user://clip.mp4" "last" 20}` renders the last seconds as a video in the background. The next update's `input.take` is `{"bug" {"status" "done" "out" path "updates" n "size" bytes}}`. A live desktop `run` only. See [takes](takes.md) |
| `{"tick-rate" 60}` | change the update rate until the next `init`; 0 is turn-based. Each input records its `dt`, so replays still match |
| `{"update-again" true}` | a turn-based game: one more update straight away, with `input.woke` `"again"` and nothing pressed. For widgets built before this update changed the state (the ui prelude asks for it itself after a frame with ui events). A game that asks every time runs at most about 60 of them a second. Not online |
| `{"wake-in" 1.0}` | a turn-based game: one more update after that many seconds, with `input.woke` `"timer"`; a later one replaces it, `null` cancels it. An app that changes once a second can stay turn-based. Not online |
| `{"mesh-make" "chunk" "positions" [x y z ...] "indices" [...]}` | make a 3D mesh from vertex data and draw it by name afterwards (also `normals`, `uvs`, `colors`; `{"mesh-free" "chunk"}` removes it, or a mesh loaded from a file). See [Meshes made at run time](3d.md#meshes-made-at-run-time) |
| `{"copy" "text"}` | put text on the system clipboard (the browser's Clipboard API) |
| `{"open" "https://example.com"}` | open a web address in the player's browser (`http`, `https`) or a `mailto:` address in their mail app, through the system's opener (`xdg-open`, macOS `open`, Windows' URL handler); in the browser a new tab, then or on the player's next click or key press if the browser blocked it. For links in notes, credits, "report a bug" and store pages. Other schemes (files, `javascript:`) are refused with a log line. Replays, `shot` and hosted games only print `[open] address`; online games drop it, since every machine runs every player's update |
| `{"notify" "show" "id" "crops" "title" "Farm" "body" "Your crops are ready" "in" 3600}` | a system notification (a toast), now or `"in"` that many seconds (at most a year and a day); the same `"id"` again replaces it. `{"notify" "cancel" "id" "crops"}` cancels one (no id: all), `{"notify" "ask"}` gives a later input `input.notify` = `{"allowed" true "schedule" "running"}`, and `{"notify" "login" "on" true}` lets ones waiting when the computer restarts show from the next login (Linux). Only a live `run` (and the games it hosts) and the browser show them; replays, `shot` and `test` print `[notify] ...`; online games drop it. See [Notifications](#notifications) |
| `{"content-scale" 1.5}` | zoom a resizable game (0.5 to 4, 1 is normal): its canvas becomes the window divided by this, so text, widgets and the mouse scale together. Fixed-size and `scale: integer` games ignore it. See [accessibility](accessibility.md#zoom-resizable-games) |
| `{"font-fallback" "auto"}` | draw the CJK characters a font lacks with a font the player has installed instead of the missing glyph (the browser uses its own fonts). The value picks the style, since Han characters look different in Chinese, Japanese and Korean: `auto` (the player's language), `zh-hans`, `zh-hant`, `ja`, `ko`, or `off`. They measure one em either way (see [text](prelude/text.md)). What it draws depends on the player's fonts, so use it for tools and debug text, not for a game's own art; the editor turns it on |
| `{"cursor" "pointer"}` | the mouse cursor over the game: `default pointer text move grab grabbing crosshair ew-resize ns-resize not-allowed`, `none` (hidden), `lock` (hidden and held in the window for mouse look, see input.mouse), or an image, `{"image" "hand" "hot" [4 2]}` (`assets/hand.png`, pointing from the pixel `hot`) |
| `{"rumble" 0 "strong" 0.8 "weak" 0.3 "secs" 0.2}` | shake gamepad `0` (its `id`; `"all"` for every pad): `strong` is the big low motor and `weak` the small high one, each 0 to 1, for `secs` (0.2; at most 5). A new rumble replaces the one playing; `"secs" 0` stops it. Output only, like sound |
| `{"fs" "read" "id" "lvl" "path" "scenes/a.yaml" "as" "yaml"}` | list, read, write, rename, copy, delete files in the game's folder, or in the player's own folder for paths that start with `user://` (`engine://notices.yaml` reads the engine's license list, `engine://packages.yaml` its built-in plugins, `engine://performance.json` how the game ran, `engine://system.yaml` and `engine://log.txt` the machine and the log for a bug report; `"bytes"` writes and `"as" "bytes"` reads binary files, as base64; `"screen" true` writes the whole picture as a PNG, `"sound" {"secs" 16}` records an audio bus as a WAV file, and `handle` lets an http upload send a file under `user://`); the next update gets `input.fs` = `{"lvl" answer}`. `save-as`, `offer` and `open-file` ask the player for a file of their own, through a save or open dialog (a download or file picker in the browser), and answer once they chose. See [fs](prelude/fs.md) |
| `{"http" "get" "id" "top" "url" "https://api.example.com/top"}` | a GET (or `"post"` or `"put"` with a JSON `"body"`) to a host listed in config's `http: hosts`; an input after the response came back gets `input.http` = `{"top" {"ok" true "status" 200 "body" data}}`. Recorded, so replays need no server. Online it is sent once its tick is settled, by player `"from"` (default 0) only, and its answer is not delivered. A header value `{"secret" "github"}` is filled in from the stored secrets as the request goes out. With `"as" "image" "name" n` the response is a PNG or JPEG that sprites, tilemaps and meshes draw by name `n` (answer `{"ok" true "status" 200 "image" n "size" [w h]}`). With `"as" "pack" "name" n` it is a `kind: assets` `.gay` whose files `pack://n/...` addresses then use (answer `{"ok" true "pack" n "hash" h "files" [...] "data" {path data}}`, the YAML files read); add `"game" true` for a whole game package (`gay bundle --out FILE.gay`, up to 512 MB, kept on disk, its signature verified; `input.http-progress` counts the bytes while it comes). See [http](prelude/http.md) |
| `{"pack-forget" "sha256-..."}` | remove a pack kept on disk (`http` `"as" "pack"`) by its hash: this game stops using it, and its files go unless another game running here (or opened from here in a window and still running) still uses it. Replays only show it; a [sandboxed](sharing.md#sandboxed-runs) game can't. See [http](prelude/http.md#game-packages) |
| `{"image-make" "sticker" "bytes" b64}` | draw a PNG or JPEG, given as base64, by the name `sticker` afterwards, like an image of `assets/`. See [Pictures from bytes](drawing.md#pictures-from-bytes) |
| `{"image-drop" "tile-5-3-12"}` | forget an image fetched with `"as" "image"` or made with `image-make` (a tile cache stays bounded). See [http](prelude/http.md#images) |
| `{"source" "sysstat" "call" "sample" "id" "cpu"}` | asks a plugin's source (one the game `requires:`) to read the outside world; a later input gets `input.sources` = `{"cpu" {"ok" true "value" data}}`. `"open"` instead of `"call"` starts a stream whose events come in each input that has some, until `{"source" nil "close" "cpu"}`. Recorded, so replays, `shot` and `test` never call it; off online. A hosted game calls it in a live `run` (see [host](prelude/host.md#what-a-hosted-game-may-do)). See [source](prelude/source.md) and [plugins.md](plugins.md#sources) |
| `{"video" "intro" "file" "videos/intro.webm"}` | play `assets/videos/intro.webm` (AV1 in WebM; the id and `.webm` when no `"file"`) under the id `intro`, on the tick clock: `sprite: intro` (or any image name) draws its current frame and `input.videos.intro` is `{"time" "length" "playing" "paused" "ended" "loop" "size"}`. `"loop" true` starts over at the end; its sound (a file beside it, `videos/intro.ogg`, or else its own Opus track) plays with it unless `"sound" false`, at `"volume"` on the bus `"bus"` names, and starts again at the video's time after a pause, a seek or a loop. `{"video" "intro" "pause" true}` pauses (`false` plays on), `"seek" 4.5` jumps, `"stop" true` stops it. Needs the video plugin (`requires: [video]`, a desktop build `--features video`). See [video.md](video.md) and [video](prelude/video.md) |
| `{"secret" "set" "name" "github" "value" v}` | keep an API token the player gave out of the state, saves and recordings (the player's data folder on the desktop, page storage in the browser; nil forgets it), for `http` headers to name. `"hosts" ["api.github.com"]` keeps it from going to [any other host](prelude/http.md#keeping-a-secret-to-its-own-host). Only an interactive run keeps it. See [http](prelude/http.md#secrets-api-tokens) |
| `{"secret" "make" "name" "key"}` | keep a random secret made by the engine (64 hex digits) under a name, unless the game keeps one there already. The game never sees it, so it is in no state, save or recording; `http` headers name it. Takes `"hosts"` as `set` does. See [http](prelude/http.md#a-key-the-game-never-sees) |
| `{"game" "open" "id" "edit" "dir" "examples/games/tumble"}` | run another game beside this one (open, restart, play, pause, step, keep, recall, state, send, close); `"replay" file` plays a recording in it; `"pack" hash` opens a downloaded game package, sandboxed with `"allow"`, in a viewport or with `"display" "window"` in a window of its own (`launch`, [Launching games](sharing.md#launching-games)); the next update gets `input.games`. See [host](prelude/host.md) |
| `{"to-host" {"got" "key"}}` | a hosted game's message to the game that hosts it, which gets it in `input.games` (`host-messages-of`); messages the other way come as `input.from-host`. A game that runs on its own drops it (the browser studio's page takes the scene editor's: [editor](editor.md#in-the-browser)). See [host](prelude/host.md#messages-and-shared-state) |
| `{"ime" {"x" 10 "y" 20 "w" 2 "h" 16}}` | allow the IME (input method) while a text box has the focus, its candidate window by the caret at that canvas rect; `false` turns it off. See input.preedit. `ui-text-field` and `ui-text-area` send it themselves |
| `{"screen-keyboard" true}` | open the system's on-screen keyboard; `false` closes it. Only Steam's is wired up: under Steam's gamepad UI (Steam Deck Game Mode) the desktop engine opens `steam://open/keyboard`, which needs no Steamworks; elsewhere it does nothing. `GAY_ENGINE_SCREEN_KEYBOARD=steam` forces it on (desktop Big Picture), `off` turns it off. `ui-text-field` and `ui-text-area` send it themselves when tapped or pressed with pad-a (not when the focus only moves to them), and false when they lose the focus |
| `{"quit" true}` | exit |
| `{"ask-close" true}` | there is unsaved work: on the desktop, closing the window doesn't quit but gives the next update `input.close` (ask, then return `quit`); in the browser, leaving the page asks first. `false` turns it off |

Save slots go to `<game>/saves/<slot>.json` under `run`, to the player's data folder
(`~/.local/share/<game>/saves/` on Linux) in a desktop bundle, and to `localStorage` in the browser.
Online games start with none (every machine's `init` sees the same), but their saves go to the same
slots, so the next offline start sees them. `run --record` stores the slots the game started with in
the recording, and `replay` and `shot` start from those and never write, so replays stay
deterministic. See [prelude/save.md](prelude/save.md).

While you debug, `say`, `out` and `println` in game code print a line too, as the `log` effect
does: to the terminal (stderr) on the desktop, to the console in the browser. They are not
effects, so a hosting game or a remote log never sees them; ship the `log` effect.

Sound is output only, so it never affects record/replay. `replay`, `shot` and `run --mute` stay
silent and print `[sound] name` instead, and so does `run` when there is no audio device (a voice
prints `[sound] name id=car loop` when it starts and `[sound-stop] car` when stopped). The
[sound](prelude/sound.md) prelude module has helpers: `play-sound` (a list of names plays one of
them, picked by `fx` with the state's seed), `stop-sound`, `play-sound-at` (pans and fades by the
scene camera), `sound-listener` (hear `"pos"` sounds from a camera3d), `play-music`, `stop-music`,
`sound-pan`, `sound-falloff` and `roll-pitch`.

### Notifications

`{"notify" "show" ...}` shows a notification from the system (a toast in a corner of the screen),
for a game that wants to tell the player something while they look at another window: crops that are
ready, a turn that came round. It has a `"title"` and a `"body"` (at most 200 and 2000 characters);
the system shows the game's title as the sender (the browser shows the site). `"id"` (default
`notify`, at most 200 characters) names it: showing the same id again replaces the one shown or
waiting. `"in"` waits that many seconds first, so a game can say "back in an hour" without updating
meanwhile. `{"notify" "cancel" "id" "crops"}` takes one back, the waiting one and, where the system
allows it, the one on the screen; without an id it cancels them all. At most 64 wait at once;
another is dropped (with a line on stderr). Waiting ones outlast a restart of the game (one that
runs `init` again): send the same ids again, or `cancel` them all from `init`.

A game whose notes matter after a restart (a crop that is ready tomorrow) can let them
show from the player's next login: `{"notify" "login" "on" true}`, from `init` or when the
player turns that on in the game's settings, and `{"notify" "login" "on" false}` to stop.
Each run starts with it off: an entry from the last run stays until the game first shows a
note with `in` or sends `login`, so send it from `init` while it should be on (keep the
player's choice in a save). On Linux and the BSDs it adds an autostart entry,
`$XDG_CONFIG_HOME/autostart/gay-engine-notify-<app-id>.desktop` (else `~/.config/autostart`),
while notes wait, and takes it away once none do or it is turned off. Inside Flatpak the
daemon asks the Background portal instead, which may ask the player; a refusal goes in the
daemon's log (`<app-id>.log` beside the schedule file, or the system journal for a daemon
started at login). The portal keeps one login entry per Flatpak, so a Flatpak should hold
one game. A game whose path is not UTF-8 or has
a `%` in it can't be started at login (desktops don't start such a path), which is printed
too. Windows and macOS show the waiting ones after a restart anyway, and the browser never
does, so there it changes nothing. Tell players it does
this, as the convention is for anything that starts at login.

Players often turn notifications off, and some systems ask them first, so a game asks
before it relies on them: `{"notify" "ask"}`, and a later input has `input.notify`:

- `"allowed"`: the system shows them (false where notifications are off or missing, as in
  a container with no notification service).
- `"schedule"`: how `"in"` works here. `"running"`: the engine waits, so one still waiting
  when the game closes is not shown. `"system"`: the system waits, and shows it after the
  game has closed. `"none"`: notifications are off.

Where it is shown:

- Linux and the BSDs: the desktop's notification service (D-Bus
  `org.freedesktop.Notifications`, which GNOME, KDE, dunst and mako carry out, on Wayland
  too). The service has no schedule, so an `"in"` of a second or more goes to a file,
  `~/.local/state/gay-engine/notify/<app-id>.json` (`$XDG_STATE_HOME` instead of
  `~/.local/state` where it is set), and the game starts a small process of its own program,
  `gay notify-daemon <app-id>`, with no window, which shows each one at its time and stops
  once none wait (`"schedule" "system"`). It shows them after the game has closed, while
  the player stays logged in; after a logout or a restart the ones still waiting show once the
  game has run again and used notifications and their time has come, and one more than a
  day late is dropped. `cancel` takes back the ones it showed too. One under a second, or
  any without a home folder, waits while the game runs (`"schedule" "running"` without a
  home folder). With `login` on (below) the daemon also starts at the player's next login
  while notes wait, so they show after a restart without the game.
- The browser: the Notification API. The first `ask` shows the browser's own prompt, which
  a browser allows only soon after a click or key press, so ask from the update that
  handles the player's "turn on notifications" button; the answer comes once they chose.
  After that `ask` answers at once, and a player who said no is not asked again (they can
  change it in the site's settings). `"in"` waits while the page is open
  (`"schedule" "running"`): a closed tab shows nothing. The browser names the site as the
  sender, not the game, and uses the game's title only for a note without one. A player
  who leaves the prompt open gets `"allowed" false` after 30 seconds (and a later input
  says `true` if they allow it after all, unless the game restarted meanwhile: then ask
  again). Chrome on Android allows them but shows nothing
  from a page, so the first `show` there turns them off and `ask` then answers `false`.
- Windows: a toast, which stays in the notification centre after it fades. `"in"` of 3
  seconds or more is kept by Windows itself (`"schedule" "system"`), so it shows after the
  game has closed (a shorter one waits in the game); Windows drops one that comes due while
  the PC is off and is turned on more than a few minutes late. The toast and the Settings
  page that turns it off show the game's title. `"allowed"` is false where the player turned
  the game's notifications off there.
- macOS, from the game's `.app` (what [`gay bundle`](sharing.md) makes for macOS): the
  notification centre. The first `ask` or `show` (one with `"in"` too) asks the player to
  allow them (`ask`'s answer comes once they chose, or `false` after 15 seconds, and a later
  `ask` says if they allowed them after all). `"in"` of a second or more is kept by macOS
  (`"schedule" "system"`), so it shows after the game has closed. The notification and the
  page in System Settings that turns it off show the game's title. macOS lets only an app
  bundle use the notification centre. A game run with `gay run` from a terminal, or one
  whose request macOS refuses outright, shows them with `osascript` instead: they come from
  Script Editor, `cancel` can't take one back from the screen, and `"in"` waits while the
  game runs (`"schedule" "running"`). A request macOS turns down like a player's no answers
  `"allowed" false`.
- Built without the `notify` feature: off, like a system without them.

The system knows the game by `app-id` in config's `package`, a reverse-DNS name such as
`dev.example.farm` (letters, digits and `-` in parts joined by dots, at most 128 characters).
Without one it comes from the game's `id`: the domain backwards, then the name, with `_` and
`.` in it as `-` (`id: bogay.github.io/my_farm` is `io.github.bogay.my-farm`). Without either it
is `gay-engine.game.` and the title in lowercase with dashes (a title with no
ASCII letters or digits gets a hash of it instead). Give `app-id` only when the made one won't
do; the lint's `app-id-domain` warns when it doesn't start with the `id`'s domain backwards (a
fork that changed `id` but not `app-id`). Pick one before the first release and
keep it: Windows files the player's notification setting under it, and a macOS bundle's
`CFBundleIdentifier` is it, so macOS asks the player again when it changes.

Only a live `run` (and a desktop bundle) and the browser show them; `init` may `ask` too. `replay`,
`shot`, `test` and hosted games print `[notify] crops in 3600s: Farm | Your crops are
ready` instead, and the answer to `ask` is recorded like other input, so replays need no
notification service (`shot` without a recording answers
`{"allowed" false "schedule" "none" "off" true}` at once). Online games drop the effect,
`cancel` included, since every machine runs every player's update: cancel before going
online what shouldn't show during a match. Some runs never answer `ask` (a hosted
game, a test, a replay recorded before the answer came), and a system that doesn't answer
within 30 seconds counts as `"allowed" false`, so keep playing while the answer is out
rather than wait for it.

Rumble, the cursor and the window icon are output only too. `shot` and hosted games
print `[rumble] pad 0 strong 0.8 weak 0.3 secs 0.2` instead of rumbling, and so does
`run` without gamepad support (built without `gamepad`, or no udev).

## `view(state)`

This returns a list of draw commands. Coordinates are logical pixels with the origin
at the top left. Colours can be `"#rgb"`, `"#rrggbb"` or `"#rrggbbaa"`, a few names
(`white`, `red`, ...), or `[r g b a]` in 0..1.

`view` runs after an update, but not after every one: in a browser that shows fewer frames than
there are ticks, and in online games with rollback, only a state that is drawn gets a view. So
`view` only reads the state, and an error in it can show a few ticks after the update that led to
it, with the state of that later tick.

| Command | Fields |
|---|---|
| `rect: [x y w h]` | `color`, `fill` (default true), `line` (outline width), `rot` (radians) |
| `circle: [cx cy r]` | `color`, `fill`, `line`, `arc: [from to]` (only that part of the circle, see [Arcs and dashes](#arcs-and-dashes)) |
| `rects: [x y w h ...]`, `circles: [cx cy r ...]` | many shapes in one command (a flat list, 4 or 3 numbers each): `color`, or `colors` with one colour per shape, `fill`, `line`, `rot` or `rots` (rects, one per rect, each around its own centre), `arc` or `arcs` (circles, `[from to from to ...]`, a pair per circle). Much cheaper than a map per shape; see [performance](performance.md#batch-commands-for-many-shapes) |
| `line: [x1 y1 x2 y2]` | `color`, `width` (default 2), `cap` at the two ends (`butt`, the default, `square` or `round`), `dash` and `dash-offset` (see [Arcs and dashes](#arcs-and-dashes)) |
| `poly: [[x y] ...]` or `[x0 y0 x1 y1 ...]` | any simple polygon, convex or not: `color`, `fill` (default true), `line` (outline width; its corners are `polyline`'s `miter`). The points are pairs or one flat list of numbers (a list whose first item is a number), as for `polyline` and `polylines` too: a flat list is one vector for the whole shape, far less memory for shapes a game keeps in its state |
| `polyline: [[x y] ...]` or `[x0 y0 x1 y1 ...]` | a thick line through the points, without gaps or overlaps at the corners: `color`, or `colors` with one colour per point (blended along each segment), `width` (default 2), `joint` (`miter`, the default, `round` or `bevel`; a miter longer than 4 half widths becomes a bevel), `cap` at the two ends (`butt`, the default, `square` or `round`), `closed: true` (joins the last point back to the first, no caps). See below |
| `polylines: [[x0 y0 x1 y1 ...] ...]` | many polylines of one style in one command (rivers, borders, graph edges): `color`, or `colors` with one colour per line, and the shared `width`, `joint`, `cap` and `closed` of `polyline` |
| `text: "..."` | `x`, `y` (top left), `size` (multiples of the 8px font, default 2), `color`, `align` (`left`/`center`/`right`), `font` (see [Text and fonts](drawing.md#text-and-fonts)), `features: ["liga" "-kern"]` (OpenType features for a TTF font), `outline: [width color]`, `shadow: [dx dy color]`, `bold`, `italic` (see [Text and fonts](drawing.md#text-and-fonts)) |
| `sprite: name` | loads `assets/<name>.png`; `x`, `y`, `w`, `h`, `rot`, `color` (tint and alpha), `region`, `flip-x`, `flip-y`, `pivot` (see [Sprite sheets](drawing.md#sprite-sheets)); `fit: true` fits the image (or region) inside `w` x `h` keeping its shape, centred, with `x` `y` the box's top left; `filter: nearest\|linear` overrides the game's `config` filter (see [Sprite sheets](drawing.md#sprite-sheets)); `normal: name` gives it a normal map for [2D lights](drawing.md#normal-maps); `slice: [l t r b]` (+ `slice-mode: tile`) and `repeat: true \| x \| y` (+ `offset: [u v]`), see [Nine-slice and repeating sprites](drawing.md#nine-slice-and-repeating-sprites) |
| `sprites: [x y w h ...]` | many copies of one image in one command (4 numbers each, placed like a plain `sprite`): `sprite` (the image name), `color` or `colors` (one per sprite), `rot` or `rots`, `region` or `regions`, and shared `pivot`, `flip-x`, `flip-y`, `filter`, `normal`. No `fit`, `slice` or `repeat`. For particles, bullets, crowds |
| `riders: [[start stop ...] ...]` | many copies of one image moving along paths, placed by the engine: a list of riders for each of `paths: [[x y x y ...] ...]`. At `now` a rider is `(now - start) * speed` along its path, no farther than its `stop`, so only `now` changes while they move. `sprite`, `size` (a number or `[w h]`; default the region's), `speed` or `speeds` (one per path), `turn: true` (face along the path), `color` or `colors` and `region` or `regions` (lists shaped like `riders`), `rot`, `pivot`, `flip-x`, `flip-y`, `filter`, `normal`. See [Moving many sprites along paths](drawing.md#moving-many-sprites-along-paths) |
| `particles: name` | a [particle file](prelude/particle-file.md#drawing-a-system) system worked out at `t` seconds: `seed`, `x`, `y`, `rot`, `scale`, `with` (params), `burst`, `rate`, `until`, `path`. Draws as one batch per output block. Effect files (`vfx-view`) make these for you |
| `tilemap: [[cell ...] ...]` | rows of cells from one sheet, drawn as one batch: `sheet`, `tile` (tile size in the sheet), `size` (drawn cell size, default `tile`), `x`, `y`, `color`, `filter`, `shape` (`square`, `isometric` or `staggered` diamonds); cells can be flipped (see [Tilemaps](drawing.md#tilemaps)) |
| `group: [cmd ...]` | draws its commands moved by `x`, `y`, scaled by `scale` (a number or `[sx sy]`) and rotated by `rot` around `origin: [ox oy]` (default `[0 0]`), and cut to `clip: [x y w h]` if given (see below; `scissor: [x y w h]` cuts the same way but leaves its 3D projected as without the box: see [3D](3d.md)). Groups nest. `y-sort: true` draws its children sorted by their `feet` (else `y`), so nearer things cover farther ones (see [Y-sorting](drawing.md#y-sorting)). With `into: name` it is drawn into an image that later commands draw by that name instead (see [Draw a group into an image](drawing.md#draw-a-group-into-an-image)); shaders read such images with `image("name" uv)`. A group with `pos: [x y z]`, `matrix`, a `scale` of three numbers or a `rot` list is a 3D group, which moves the meshes and billboards inside it instead: see [3D groups](3d.md#3d-groups). `alpha: 0..1` (default 1) fades the whole group as one layer (see below). |
| `light2d: [x y]` | a 2D light in a lit group: `radius` (default 100), `color`, `energy` (default 1), `cone` (its width in radians; without one, a point light), `rot` (the way a cone points), `soft` (0..1, how much of the cone's edge fades, default 0.2), `height` (how far above the canvas it is, for [normal maps](drawing.md#normal-maps); default a quarter of `radius`), `shadows: false` (ignore the group's occluders), `penumbra` (how wide the lamp is, in pixels: wider casts softer [shadows](drawing.md#shadows); default 0). See [2D lights](drawing.md#2d-lights) |
| `mesh: name`, `camera3d: [x y z]`, `light3d: [dx dy dz]` (or a point light, with `pos`) | 3D, see [3d.md](3d.md) |
| `canvas: name` | draws `draw: [cmd ...]` into an image of `size: [w h]` pixels over `background` (default clear) that later commands name like a PNG: `sprite`, `sprites`, a tilemap `sheet`, a `mesh` `texture`, a `billboard`. Draws nothing where it stands. See [Canvases](drawing.md#canvases) |
| `viewport: id` | a hosted game's last view in `rect: [x y w h]`, with `camera` `{x y zoom}`, `camera3d`, `light3d`, `with`, `hud`, `between`, `cut-y`, `full-bright` and `input`. See [host](prelude/host.md) |

Any command may carry `blend: add`: its colour is added to what is under it (scaled by its
alpha) instead of covering it, for glows, fire, sparks and light. `blend: alpha` is the
default. On a `group` it is the blend of every command inside that doesn't name its own.
Shapes, text, sprites, tilemaps and `defshader` shaders all take it. The renderer adds in
linear light, so a stack of dim adds is a little brighter than the same adds done in sRGB
(as CSS's `lighter` does).

A `group` may carry `alpha: 0.5` (a number from 0, clear, to 1, the default; a larger or smaller
number is clamped, anything else is an error). The group is drawn into a frame of its own, as a
group with a `post` is, and that frame is shown at the alpha: shapes inside don't show through each
other, and shapes, text, sprites (tinted or not), outlines, shadows, shaders, nested groups and
viewports all fade as one picture. (3D does not: see the fallback below.) Nested alphas multiply
(`0.5` in `0.5` is `0.25`). How it meets the group's other keys:

- `alpha: 1`, or none, draws in place, with no frame. `alpha: 0` (or less) draws nothing and skips
  the group's commands, so a `canvas` or `light2d` inside it is not made either. Picking still
  sees its `id` areas, as it does a shape drawn clear.
- `x`, `y`, `scale`, `rot` and `origin` move what is inside, as always. `clip` cuts the faded
  frame. `blend: add` adds the faded frame instead of covering with it.
- With a `post`, the posts run on the frame first, then the alpha applies.
- With `into: name` the alpha is ignored altogether (even a bad one): the image is drawn at full
  strength, and a command that draws it can fade it with its own `color` alpha.
- Where a frame would be wrong or isn't there, the alpha is multiplied into the colours of what is
  inside instead (the fallback), so shapes that overlap do show through each other. That is the case
  in a hosted game's view that has no `post` and no group drawn `into` an image (it is drawn in
  place, without a frame of its own); in or under a lit group (lights don't reach into a frame, and `unlit:
  true` doesn't change that); in a group that holds `mesh`, `meshes`, `billboard`, `billboards`,
  `ribbon`, `camera3d`, `light3d` or a `particles` played with `pos` (as 3D systems are; a 3D system
  played without `pos` isn't seen, so give it one) of its own scene, at any depth in nested groups
  (a frame has none of the scene's depth or sky; a `canvas` or an `into` group inside has a scene of
  its own and doesn't count); and in a group of one plain `rect` or `circle` (no `shader`, `blend`,
  `fill`, `line` and the like), where one shape has nothing to overlap. The fallback scales the
  alpha of vertex colours and 3D tints: a `defshader` shape whose shader ignores `color` doesn't
  fade, and GPU particles keep their own alpha.
- Cost: each faded group in a frame is a full-canvas frame and a full-screen composite, so many
  at once add up. To fade one shape, give it a `color` alpha instead; that costs nothing extra.

Any command may also carry `id: "name"`. Drawing ignores it; the `pick` effect
uses it to say what is under a point (see [pick](prelude/pick.md)). On a
batch command the id covers the outline around all of its shapes, so give
pickable things their own commands.

A `group` is how cameras and screen shake work: a child point `p` lands at
`(x, y) + origin + rotate(rot, scale * (p - origin))`. The
[juice](prelude/juice.md) prelude module builds these for you
(`camera-view`, `juice-view`).

`poly` fills any polygon whose edges don't cross: it is cut into triangles by ear
clipping (a convex one gets the fan from its first point it always had). A polygon
that crosses itself still fills, though not by the even-odd or nonzero rule.
`polyline` is for paths, ropes, graphs and outlines with clean corners: a
`line` per segment leaves gaps or overlaps at the joints. A translucent polyline
can still darken where a sharp corner's segments overlap on its inside. In the
browser the wgpu renderer draws both as on the desktop.

A line or outline thinner than one pixel of the window, on its own or in a group scaled
down, is drawn one pixel wide and as much fainter: 0.25 pixels wide becomes a quarter of its
`color`'s alpha. So a map's borders fade when it is zoomed out, and don't break into dots.

### Arcs and dashes

`arc: [from to]` on a `circle` or `circles` keeps the part between two angles, in radians, 0
to the right and growing clockwise, as `rot` does. Filled it is a pie, which fits a cooldown;
with `fill: false` it is a band `line` wide, which fits a ring gauge, and `cap` (`butt`, `square`
or `round`) says how its ends look:

```yaml
# Fills clockwise from the top as k goes from 0 to 1.
defn cooldown(x y k):
  top =: -1.5708
  =>: hash-map("circle" vector(x y 16) "arc" vector(top (top + (6.2832 * k))) "color" "#7cc4ff")

defn health(x y k):
  =>: hash-map("circle" vector(x y 34) "arc" vector(2.4 (2.4 + (4.6 * k))) "fill" false "line" 12 "cap" "round" "color" "#ffd23d")
```

A `to` below `from` goes the other way round, equal angles draw nothing, and a whole turn or more
is the whole circle.

`dash: [on off]` cuts a line into dashes `on` long with gaps of `off`, on `line`, `polyline`,
`polylines` and the outline (`fill: false`) of the other shapes. The lengths are in the units of
the line's width and scale with its group. `dash-offset` moves the dashes on along the line, so
one that grows with time makes them flow:

```yaml
defn aim(s):
  =>: hash-map("polyline" s.path "width" 2 "dash" [8 6] "dash-offset" (s.t * 30) "color" "#ffe9a0")

# Dots: dashes of no length with round ends.
defn dots(a b):
  =>: hash-map("line" vector(a.0 a.1 b.0 b.1) "width" 4 "dash" [0 9] "cap" "round")
```

- A dash runs on round a corner, and `cap` adds to each of its ends, so a round one looks as much
  longer as the line is wide.
- On a closed line or outline the lengths change a little, so that whole dashes fit round it.
- `pick` and the shadow of an `occluder` see a dashed line as a whole one, and an arc as the part
  that is drawn.
- More than 4096 dashes on one line is an error.

`examples/games/gauges` has all of these on one screen. A dashed line in 3D is a `ribbon` with a
texture: see [Dashed ribbons](3d.md#dashed-ribbons).

`clip: [x y w h]` on a group draws its commands only inside that rect, given in
the group's parent coordinates (the same space as its `x`, `y`), so a scroll view
moves its children with `y` and keeps `clip` still. Under a rotated or scaled
parent the clip is the screen box around the turned rect; nested clips
intersect. `pick` ignores what is clipped away. A clipped group that holds 3D
commands gets its own 3D view: see [3D](3d.md#3d).

## Prelude helpers

Every game gets the prelude modules in `crates/gay-core/prelude/` (see its README for how
modules are put together). Each module has a page in [`docs/prelude/`](prelude/), and
[the prelude by task](prelude/README.md) lists what to use for common jobs (a toast, undo,
a timer as text, steering) before you write your own:

- [core](prelude/core.md): `fx`, `roll`, `clamp`, `hit?`
- [coll](prelude/coll.md): list chores: `where`, `find-index`, `find-first`, `remove-at`,
  `insert-at`, `update-at`, `update-where`, `push-capped`, `index-by`, `sum-by`, `min-by`, `max-by`,
  `nearest`, `within`
- [math](prelude/math.md): `lerp`, `approach`, `wrap`, `remap`, `flash`, and `v-*` 2D vectors
- [det](prelude/det.md): `det-sin`, `det-cos`, `det-atan2`, `det-exp`, `det-log`, `det-pow`: math
  with the same bits on every machine, for online games
- [fmt](prelude/fmt.md): numbers and times as text: `fmt-time` (1:23), `fmt-int` (12,345),
  `fmt-fixed`, `fmt-pad`, `fmt-percent`, `fmt-signed`, `fmt-compact` (12.5K), `fmt-ordinal`
- [ease](prelude/ease.md): easing curves (`ease`, `ease-out-quad`, ...) and tweens kept in the state
- [collide](prelude/collide.md): point, rect and circle overlap
- [geom](prelude/geom.md): segments, rays and polygons: `seg-hit`, `seg-closest`, `ray-seg`,
  `ray-rect`, `ray-circle`, `point-in-poly?`, `poly-area`, `poly-transform`, `convex-hull`,
  `polys-hit?`, `polys-push`, and `v-dot`, `v-cross`, `v-rotate`
- [curve](prelude/curve.md): Bézier and Catmull-Rom curves measured by distance
  (`curve-bezier-points`, `curve-catmull-points`, `curve-bake`, `curve-at`, `curve-length`,
  `curve-nearest`); `path-follow` walks a baked curve; a scene entity's `path:` is baked by
  `scene-curve`
- [move](prelude/move.md): smooth followers and springs (`smooth-damp`, `spring-step`), angles
  (`angle-diff`, `angle-approach`, `angle-to`) and steering (`steer-seek`, `steer-arrive`,
  `steer-separate`, `steer-wander`, `v-steer`)
- [noise](prelude/noise.md): smooth random values for terrain, caves, clouds and wobble (`noise1`,
  `noise2`, `noise3`, `noise-fbm`, `noise-grid`), the same bits on every machine
- [rng](prelude/rng.md): `roll-int`, `roll-range`, `roll-pick`, `roll-chance?`, `roll-shuffle`,
  `roll-weighted`, `roll-normal`, `roll-dice`, `roll-in-circle`, `roll-in-rect`, shuffle bags
  (`bag-draw`, `bag-left`) and separate streams (`roll-on`)
- [physics](prelude/physics.md): Rapier rigid bodies, joints and queries (`phys-world`, `phys-add`,
  `phys-impulse`, `phys-joint`, `phys-ray`, `phys-move`, `phys-time`, `phys-freeze`, `phys-rewind`,
  `phys-sync`, `phys-body`)
- [pick](prelude/pick.md): which draw commands (by `id`) are under a point (`pick-at`, `pick-mouse`,
  `picked`, `picked-top`)
- [input](prelude/input.md): named actions mapped to rebindable keys, mouse and gamepad buttons
  (`input-actions`, `input-axis`, `bind-key`), the `input.yaml` actions file with saved rebinds
  (`input-binds`, `input-save-binds`), analog strength and held repeat (`action-strength`), labels
  and a rebinding menu (`key-label`, `ui-rebind-list`), on-screen touch buttons and sticks
  (`touch-controls-view`, `touch-control-at`), analog sticks (`input-stick`, `input-move`) and
  typing (`type-into`)
- [timer](prelude/timer.md): timers and cooldowns kept in the state (`timer-start`, `timers-tick`,
  `cooldown-try`)
- [events](prelude/events.md): a queue of named events in the state and handlers by name (`emit`,
  `events-add`, `events-run`)
- [fsm](prelude/fsm.md): state machines as plain data, by hand or with a transition table and
  timeouts (`fsm-new`, `fsm-go`, `fsm-send`, `fsm-step`, `fsm-entered?`)
- [input](prelude/input.md): named actions mapped to rebindable keys, mouse and gamepad buttons
  (`input-actions`, `input-axis`, `bind-key`), the `input.yaml` actions file with saved rebinds
  (`input-binds`, `input-save-binds`), analog strength and held repeat (`action-strength`), jump
  buffers and combos (`action-buffered?`, `input-combo?`), labels and a rebinding menu (`key-label`,
  `ui-rebind-list`), on-screen touch buttons and sticks (`touch-controls-view`, `touch-control-at`),
  analog sticks (`input-stick`, `input-move`) and typing (`type-into`)
- [timer](prelude/timer.md): timers and cooldowns kept in the state (`timer-start`, `timers-tick`,
  `cooldown-try`), and coyote time (`grace-tick`, `grace?`)
- [scene](prelude/scene.md): route `update` and `view` by the current scene (`scene-go`,
  `scene-update`, `scene-view`), pause menus over the game (`scene-push`, `scene-pop`) and fades
  between scenes (`scene-fade-to`), and scene files from `scenes/*.yaml` (`scene-file`,
  `scene-spawn`, `scene-draw`, `scene-find`, `scene-edited`), parent and child entities
  (`scene-posed`, `scene-attach`, `scene-to-world`, `scene-remove`) and prefabs with children
  (`scene-instance`)
- [script](prelude/script.md): scripts on entities, declared with props and hooks in one place
  (`defscript`), run over a frozen state (`scripts-step`, `scripts-step-tree`), events between
  entities by `to` or the receiver's `listens` (`scripts-deliver`, `listen`), a pass in a given
  order (`scene-scan`) and `update` as named stages (`tick-run`)
- [ik](prelude/ik.md): inverse kinematics: arms and legs that reach for a point (`ik-two-bone`, with
  the elbow or knee on the side you pick; `ik-two-bone-3d` in 3D), longer chains like tails
  (`ik-chain`, FABRIK), and parent and child entities posed by either (`scene-ik`)
- [particle](prelude/particle.md): emitters kept in the state (`particle-emitter`, `particle-step`,
  `particle-burst`, `particle-view`)
- [particle file](prelude/particle-file.md): particle systems as files, `particles/<name>.yaml`, in
  stages of blocks (`particle-system`, `particle-stages`, `particle-check`), drawn with `{particles:
  name, t, seed, x, y}`
- [vfx](prelude/vfx.md): effect files, `vfx/<name>.yaml`: particles, sprites, sounds, shake, flash,
  hitstop, slow-mo, rumble and post shaders as one timeline (`vfx-init`, `vfx-play`, `vfx-step`,
  `vfx-view`, `vfx-move`, `vfx-param`, `vfx-stop`, `particle-play`, `vfx-check`); scene entities
  wear them as looks (`look: {vfx: torch}`) and timeline clip events play them (`vfx: dust`); the
  whole workflow is in [vfx.md](vfx.md)
- [juice](prelude/juice.md): screen shake, flash, hitstop, slow-mo, and a camera (`camera-view`,
  `camera-follow`)
- [camera](prelude/camera.md): a 2D camera with a dead zone, smoothing, limits, trauma shake and
  pixel snap (`camera-step`, `camera-shake`), and a scene file's `camera:` (`scene-camera-init`,
  `scene-camera-step`, `scene-camera-view`, `camera-mouse`)
- [sprite](prelude/sprite.md): frame animation over atlas regions (`anim-play`, `anim-step`, `anim-region`)
- [timeline](prelude/timeline.md): keyframe clips that animate an entity's `pos`, `rot`, `scale`,
  `look` and `props`, with eases, colours and events (`tl-sample`, `tl-apply`, `tl-events`,
  `tl-done?`)
- [task](prelude/task.md): step lists that wait across ticks, the engine's async/await: waits,
  request answers, keys, signals and tweens, side by side or in turn, kept in the state (`task-run`,
  `tasks-step`, `task-wait`, `task-await`, `task-until`, `task-all`, `task-any`)
- [tween](prelude/tween.md): one-line tweens of entity fields and state values, with sequences,
  parallel steps, delays, loops, yoyo and events (`tween-to`, `tween-run`, `tween-seq`, `tween-par`,
  `tweens-step`)
- [save](prelude/save.md): save slots and data files (`save-game`, `load-save`, `game-data`)
- [fs](prelude/fs.md): list, read and write files in the game's folder, YAML included (`fs-list`,
  `fs-read`, `fs-write`, `fs-answer`)
- [http](prelude/http.md): GET and POST JSON to the game's own backend, such as a leaderboard
  (`http-get`, `http-post`, `http-body`, `http-error`)
- [sound](prelude/sound.md): sound, voice and music effects (`play-sound`, `stop-sound`,
  `play-sound-at`, `sound-listener`, `play-music`, `set-bus`, `sound-pan`, `roll-pitch`)
- [video](prelude/video.md): video effects and drawing (`play-video`, `pause-video`, `seek-video`,
  `stop-video`, `video-state`, `video-time`, `video-ended?`, `video-fit`)
- [grid](prelude/grid.md): cell grid chores: neighbours, flood fill and regions, Bresenham lines,
  field of view, match-3 runs, falling values, turns and flips (`grid-flood`, `grid-regions`,
  `grid-line`, `grid-fov`, `grid-runs`, `grid-drop`, `grid-rotate`)
- [tilemap](prelude/tilemap.md): text grids, `tile-at`, `world-to-cell` (square, isometric and
  staggered cells), solid-tile collision (`tilemap-move`) and A* paths (`tilemap-path`)
- [path](prelude/tilemap.md#paths-in-world-points): weighted paths (`"cost"`), layers at an `"origin"`, smoothed world points (`tilemap-path-points`), flow fields for many chasers (`tilemap-flow`, `flow-step`), `grid-path`, waypoint graphs (`graph-path`), `path-follow` and `scene-path`
- [terrain](prelude/terrain.md): tilesets (`tilesets/<name>.yaml`) and autotiling: grids keep
  terrain names and drawing picks the edge and corner tiles (`terrain-resolve`,
  `terrain-resolve-at`, `terrain-mask`, `tileset-check`)
- [text](prelude/text.md): measure and wrap text in the bitmap font or a TTF font (`text-width`,
  `text-height`, `text-wrap`)
- [rich](prelude/rich.md): rich text with BBCode-style tags, `[b]`, `[i]`, `[color=gold]`, `[icon
  coin]`, `[key jump]`, `[wave]`, `[shake]` and the game's own tags, wrapped and with a typewriter
  (`rich-text`, `rich-layout`, `rich-parse`, `rich-length`, `rich-escape`)
- [lang](prelude/lang.md): translations from string tables in `lang/<locale>.yaml`, with
  placeholders and plural forms, in the player's language (`tr`, `locale`, `locales`, `locale-name`,
  `set-locale`, `lang-missing`)
- [ui](prelude/ui.md): immediate-mode widgets for mouse, keyboard and gamepad (`ui-button`,
  `ui-toggle`, `ui-slider`, `ui-menu`, `ui-text-field`), with a text scale (`ui-em`) and a
  high-contrast theme (`ui-theme-high-contrast`)
- [ui-layout](prelude/ui-layout.md): rect cutting (`ui-rows`, `ui-cols`, `ui-cut`), split panes,
  panels, tabs, scroll views and a status bar
- [ui-measure](prelude/ui-measure.md): layout sized by its content (`ui-layout`): text that wraps,
  least and greatest sizes, and whether it all fits
- [ui fields](prelude/ui-fields.md): editor fields for the ui widgets (`ui-number`, `ui-vector`,
  `ui-color`, `ui-dropdown`, `ui-text-area`)
- [ui lists](prelude/ui-lists.md): lists, trees and thumbnail grids, context menus, dialogs,
  tooltips, toasts, drag and drop, undo history (`undo-`) and shortcut tables
- [net](prelude/net.md): online multiplayer, each player's input (`net-input`, `net-inputs`), who
  you are (`net-me`), `net-online?`
- [lobby](prelude/lobby.md): the relay's room browser: list, join and open rooms (`lobby-list`,
  `lobby-join`, `lobby-create`, `lobby-leave`) and a ready-made lobby screen (`lobby-new`,
  `lobby-update`, `lobby-view`)
- [host](prelude/host.md): run another game in a viewport (`host-open`, `host-play`, `host-step`,
  `host-keep`, `host-recall`, `host-viewport`, `host-status`, `host-to-game`)
- [3d](prelude/3d.md): `v3-*` vectors, `m4-*` matrices, `quat-*` quaternions, cameras (`cam3-orbit`,
  `cam3-follow`, `cam3-project`, `cam3-ray`) and ray/box/sphere collision

`defshader` is in [drawing.md](drawing.md#shaders-defshader), and `defshader-glsl`, for a shader
written in GLSL, is in [drawing.md](drawing.md#shaders-in-glsl-defshader-glsl).

`gay doc` turns the comments in these modules (and in your game) into a
searchable HTML reference with every definition, its signature and a link to
its source; see [doc-comments.md](doc-comments.md).

## Purity and determinism

Games never read the clock or an outside random source. Time comes in as
`input.dt`/`input.tick`, and randomness comes from the seed in the state. So the
same seed plus the same inputs always gives the same game. That is what makes
`--record`/`replay`, headless `shot` runs and the replay test in `crates/gay-core/src/game/`
work. Saves keep this: a game only sees them through `env` at `init`, and a
recording carries the slots it started with. Scene file edits arrive as
input (`input.scene-edit`), so they replay too, and so do the answers to `http`
requests (`input.http`): only a live `run` sends them. Physics keeps it as well: the world only changes
through effects and `input.dt`, so replaying the inputs rebuilds it.
