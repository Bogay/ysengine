# host: run another game beside this one

Run another game beside this one and show it in a rect: the scene editor's
viewport, a launcher with live previews, a level select that plays the level.
`examples/games/studio` hosts three games at once.
The code is in [`crates/gay-core/prelude/88-host.ys`](../../crates/gay-core/prelude/88-host.ys).

```yaml
defn init(env):
  fx({} host-open("edit" "examples/games/tumble") host-play("edit"))

defn update(s in):
  assoc: s "status" host-status(in "edit")

defn view(s):
  vector: host-viewport("edit" [20 20 400 225] {"input" true})
```

The hosted game is an ordinary game folder, run as it is: its own `init`,
`update` and `view`, its own assets, shaders, physics and sounds. It runs in a
process of its own (`gay host <dir>`), so the two games' names can't
clash. In the browser it runs in its own ysc instance. Its draw commands go straight to
the renderer: they never pass through your game's YS.

## Effects

Each names the game by an `id` you pick.

| Function | What it does |
| --- | --- |
| `host-open(id dir [opts])` | Starts the game in folder `dir`, **paused**: see [Opening a game](#opening-a-game). Opening an id again replaces it. |
| `host-open-pack(id hash [allow opts])` | Opens a game package your game downloaded, in place of a folder: see [Games from game packages](#games-from-game-packages). |
| `host-confirm(id)` | Keeps a new version opened with `"trial" true`: see [Trying a new version](#trying-a-new-version). |
| `launch(id hash [allow opts])` | Opens one in a window of its own instead (`"display" "window"`): it keeps its own clock and input, and `host-send`, `host-pause`, `host-play`, `host-state` and `host-close` reach it. See [Launching games](../sharing.md#launching-games). |
| `host-restart(id [opts])` | Runs its `init` again: see [Restarting](#restarting). |
| `host-play(id)`, `host-pause(id)` | Plays or pauses it: see [Playing](#playing). |
| `host-step(id [n input])` | Runs `n` updates (default 1) right away, with no input, paused or not. `input` is what the first of them gets, such as `{"keys" {"right" true} "pressed" {"right" true}}`; the rest keep its keys and mouse buttons held, with nothing newly pressed. A game on [another device](#games-on-another-device) steps on its own input unless the step sends one. |
| `host-watch(id n parts)` | Runs `n` updates as `host-step` does and answers with those parts of its state after each one: see [Playing a recording](#playing-a-recording). Desktop only. |
| `host-keep(id [name])`, `host-recall(id [name])` | Keeps its state (and physics world and tick) as `name`, and goes back to it. That is Play and Stop: keep before playing, recall to stop, and the edit-time state is back. The meshes it had made come back too (on the desktop). |
| `host-state(id [parts])` | Asks for its state, which the next input carries. `host-state(id {name path ...})` asks for only those parts, answered as `{name value}` (each `get-in` of the state): the editor reads one entity and its body ten times a second this way, without the whole state crossing. |
| `host-set-state(id state)` | Replaces its state (and redraws it). |
| `host-scene-edit(id edit)` | Hands it `input.scene-edit` (`{"scenes" {name scene-or-nil} "prefabs" {...}}`) on its next update: its `scene-edited` hook applies the change while it plays. |
| `host-movie(id out [opts])` | Renders a movie of what it played: see [Movies](#movies). Desktop only. |
| `host-send(id msg)` | Gives `msg` (any value) to its next update: see [Messages and shared state](#messages-and-shared-state). |
| `host-close(id)` | Stops it. |

The effects are maps (`{"game" "open" "id" ... "dir" ...}` and so on), so you
can also write them by hand. `init` may return them too.

### Opening a game

`dir` is relative to your game's own folder (as your `fs` paths are). It may go up with `..`
(`"../tumble"` for a game beside yours) but not out of the root folder (the current directory under
`run`, the page's root in the browser) and your game's folder. Under `gay edit` it is relative to
the edited folder, with no `..`. Until 0.3 a `dir` not found in your game's folder but found in the
root folder is taken from there, with a warning: move the folder, or name it from your game's
folder.

| Key | Default | Meaning |
| --- | --- | --- |
| `"scenes"`, `"prefabs"` | | `{name data}`, used in place of its files of the same names (an editor's unsaved scene: see [scene](scene.md)). |
| `"seed"` | your game's seed | The hosted game's seed. |
| `"mute"` | false | No sound from it. |
| `"replay"` | | A recording for it to play: see [Playing a recording](#playing-a-recording). Desktop only. |
| `"files"` | | `{path text}`: the hosted game's source in memory (see below). |
| `"time-limit"` | 1000 | How many milliseconds one update (and a restart's init) may take before it stops with an error, at most 5000 (ysc's own limit). |

`"files"` paths are relative to the game's folder (`"main.ys"`, `"src/10-bot.ys"`, a
`plugins/<name>/` file, a `data/` or `scenes/` file; the browser takes only code: `main.ys`, `src/`
and `plugins/`), with no `..`. They lie over the folder's own files, which show through where
`files` has none, and the folder need not exist, so a game can run text a player typed even where
it can't write a file (a desktop bundle, a static web export). Code is checked and loaded like the
folder's: a YS error is `host-error`, with the file and line. At most 16 MB.

A game past its `"time-limit"` stops: `host-error` says it "kept running (an endless loop?)" with
the file and line, and the game stays stopped until a `host-restart`. On the desktop your game
never freezes meanwhile; in the browser hosted games run on the page, so it stalls for up to the
limit.

### Restarting

`host-restart` runs `init` again with new `"scenes"` / `"prefabs"` if `opts` has them (else the
last ones). New `"files"` replace the ones it had and run as a fresh program (its kept states go);
a runaway player program is fixed that way. It stays paused or playing. It runs the game's code as
it is now on disk; if that has a YS error, the error stays (`host-error`) and the game doesn't
start until the code is fixed.

### Playing

A playing game runs at its own tick rate, by your game's `dt`: one of your updates at 60 per second
runs a 30-per-second game every other time. Your game must be real time for this; a turn-based one
(tick rate 0) has `dt` 0, so its hosted games move only by `host-step`; switch to real time while
playing with a `{"tick-rate" 60}` effect.

A hosted game that is turn-based itself updates once when it starts to play, then when its input has
an event (a key, a click, a message, an answer), and when it asked with `update-again` or `wake-in`,
as it does in a window. Its `wake-in` counts your game's time (`dt`), as its ticks do, so a
recording of your game wakes it at the same updates; under a turn-based host only `update-again`
wakes it.

### Playing a recording

`"replay"` names a recording (`gay run --record`, or a saved take) and the hosted game plays it: a
film, a replay theatre, or a ghost run beside the player's. It is found as `dir` is, from your
game's folder. The game starts as the recording did, with its seed, saves, languages and start
parameters, and each update takes its input from the recording, whether the game plays or steps.

```yaml
# Learn where the hero goes in the whole run, then show it with a camera that follows.
defn init(env):
  fx: hash-map("path" [] "n" 0)
    host-open("run" "../skerrywind" {"replay" "run.jsonl" "mute" true})
    host-keep("run" "start")
    host-watch("run" 600 {"hero" ["hero" "pos"]})
    host-recall("run" "start")
    host-play("run")

defn update(s in):
  seen =: first(host-watch-of(in "run"))
  =>: if(seen assoc(s "path" (seen.values).hero) s)
```

- Which input comes next follows from the game's tick, so `host-recall` and `host-restart` go
  back in the recording too. It keeps no history for `host-scrub`; keep a state every few
  seconds and recall the nearest.
- At the end it pauses, and a step does nothing. `host-replay-of(in id)` tells how long the
  recording is.
- Your input, messages and scene edits don't reach it. It saves nothing and sends nothing.
- A recording of an online game (`--net`) can't play this way; its viewport says so.
- `host-watch` runs its updates in one go, at most 10,000, and draws only the last two. A game
  that takes over 2 seconds for them says so on its viewport, so ask for a long run in pieces.
- A `"seed"` beside `"replay"` is left out: the recording's counts. When the game's code
  changed since, the replay may differ, and the engine prints a warning.

### Movies

`host-movie` renders what the game played since it was opened or restarted (back to the tick a
`host-scrub` left it at): the same updates replayed from the start in a fresh copy of the game, with
the same files in memory and scene overrides, as `gay movie` renders a recording (frame by frame,
with the sound mixed in). `out` is relative to its folder: a `.mp4`/`.webm`/... video when `ffmpeg`
is on the PATH (else a folder of PNG frames of that name, with `audio.wav`), a `.gif`, or a folder.
`opts` may give `"fps"`, `"scale"`, `"from"`, `"to"` (seconds of its game time) and `"mute"`.

It renders on a thread of the game's process, so the game plays on meanwhile;
`host-movie-of(in id)` tells how far it got. A `host-recall` or a reload of its main.ys ends the
take until the next restart. A movie never overwrites one already there: a name in use gets `-2`,
`-3`, ... added. The editor's **Movie** button is this.

## What the next input says

`input.games` = `{id: {"status" s "tick" n "config" {...} "error" msg "state"
st "busy" true}}`, for every open game, from the first game effect on:

| Function | What it does |
| --- | --- |
| `host-status(in id)` | That map, or nil before the game is open. |
| `host-playing?(in id)`, `host-tick(in id)` | Is it playing, and its tick. |
| `host-error(in id)` | Its error, or nil when it is fine. |
| `host-config(in id)` | What its `config()` returned (`{}` until it loaded). |
| `host-state-of(in id)` | The state (or the parts) a `host-state` request asked for, in the first input after it answers. |
| `host-watch-of(in id)` | What `host-watch` saw, in the first input after it answers: a list of `{"from" tick "values" {name [value ...]}}`, one for each `host-watch`, with the values after update `from`, the next one and so on (`[]` when nothing came). |
| `host-replay-of(in id)` | `{"ticks" n "done" bool}` for a game that plays a recording: its length in updates, and whether it is at the end. Otherwise nil. |
| `host-movie-of(in id)` | The last movie's progress: `{"status" "rendering"\|"done"\|"error" "frames" k "of" n "out" path "error" msg}`. |
| `host-busy?(in id)` | True while it has not answered its last request: it is loading, or an update is slow or stuck. |
| `host-messages-of(in id)` | The list of its `to-host` messages that came since your last input, oldest first (`[]` when none did). |

`"status"` is `"paused"`, `"playing"` or `"error"` (its YS failed, or its
folder has no game); the error is fixed by fixing its source, which it hot
reloads like `run` does.

## Messages and shared state

A hub game that opens other games as worlds, in its own window, and keeps
what they share (where the player has been, the items they carry) talks to
them with messages: any value, both ways.

- The host sends with `host-send(id msg)`. The hosted game's next update
  gets the messages sent since its last one as `input.from-host` (prelude
  `from-host(in)`, `[]` when there are none). A paused game gets them when it
  plays or steps; a turn-based one (tick rate 0) updates when one comes.
- The hosted game answers with the effect `to-host(msg)` (`{"to-host"
  msg}`) from `update`. The host's next input after that update has them in
  `input.games`, as `host-messages-of(in id)`, oldest first; a turn-based
  host updates when one comes. A game that runs on its own (not hosted) drops
  them, so a world can be played by itself too. (The browser studio's page,
  `web/edit.html`, is the scene editor's host in this sense: it takes the
  editor's `to-host` asks and answers in `input.from-host`; see
  [the editor](../editor.md#in-the-browser).)

The host keeps the shared state in its own state (and its saves: a hosted
folder's saves stay in memory; a [game package](#games-from-game-packages)
keeps its own on disk). A pattern that works: the host sends the whole
shared map to a world when it opens or comes back (`host-send("forest"
{"globals" g})`), the world keeps it in its state and asks for changes
(`to-host({"set" {"key" true}})`), and the host merges each change and
sends the new map to the worlds that are open. A world that asks to leave
(`to-host({"go" "cave"})`) lets the host pause it (`host-pause`) and show
another: a paused world keeps its state, so going back picks up where the
player left it.

```yaml
# The hub (hosting game): merge each {"set" {...}} a world asks for, and
# send the world the new globals when they changed.
defn hub-heard(g m): if(map?(m) merge(g get(m "set" {})) g)

defn update(s in):
  g =: reduce(hub-heard s.globals host-messages-of(in s.world))
  if (g == s.globals):
    then: s
    else: fx(assoc(s "globals" g) host-send(s.world hash-map("globals" g)))

# A world (hosted game): keep the newest globals it was sent, and ask for
# a change.
defn heard(s m): if((map?(m) && get(m "globals")) assoc(s "globals" m.globals) s)

defn update(s in):
  s2 =: reduce(heard s from-host(in))
  if get(get(in "pressed" {}) "z"):
    then: fx(s2 to-host(hash-map("set" hash-map("has-key" true))))
    else: s2
```

`examples/games/waypost` is a whole hub with two worlds built this way.

Messages are part of the input on both sides, so recordings and replays
keep them.

## What a hosted game may do

A hosted game runs its own `update` in its own process, so it makes its
own requests. While your game runs live (`gay run`), its `http` requests
go out, its `source` calls run and its `notify` effects show, within its
sandbox (see below) and its own config's `http: hosts`. Their answers come
in a later input, as when it runs by itself: `input.http`, `input.sources`,
`input.notify`. Its `fs` and `load` requests are answered the same way, by its own process and its
own rules, and come in `input.fs` and `input.load`; a watched folder's changes (`fs` `watch`) don't
reach a hosted game yet. In the browser a hosted game's `fs` and `load` requests are not answered.

On their way they pass through your game: each one is in your next input
as `input.games.<id>.answers` (`{"http" {...} "sources" {...} "notify"
{...} "fs" {...} "load" {...}}`), and the hosted game gets it in its update after that. A
recording of your game keeps them there, so a replay, `shot` or `test`
gives the hosted game the same answers at the same update and sends
nothing. Under `gay edit` hosted games send nothing.

Not yet: `http` `"as" "image"` and `"as" "pack"` (the picture or pack would
be the hosted process's own, which your renderer can't draw), secrets, and
saves on disk for folders (a hosted folder's saves stay in memory; keep what
lasts in your own state and saves, and hand it over with `host-send`; a
game package keeps its own, see
[Games from game packages](#games-from-game-packages)). Effects that
act on the window (`open`, `title`, `cursor`, `quit`...) are yours alone:
a hosted game's are dropped. Desktop only for now.

## Games from game packages

A hub can host worlds it downloads, not only folders of its own: get the
package with `http` (`"as" "pack" "game" true`, see
[http](http.md#game-packages)), then open it by the answer's hash.

```yaml
defn init(env):
  fx:
    hash-map("globals" hash-map("items" vector()))
    hash-map("http" "get" "id" "forest" "url" "https://shelf.example.org/forest.gay" "as" "pack" "name" "forest" "game" true)

defn update(s in):
  a =: http-answer(in "forest")
  if http-ok?(in "forest"):
    then: fx(s host-open-pack("forest" a.hash vector("http=api.example.org"))
             host-send("forest" hash-map("globals" s.globals)) host-play("forest"))
    else: s
```

- Only a game package this game loaded can be opened this way (kept on this
  machine), never a path: the same rule as
  [`launch`](../sharing.md#launching-games), which runs one in a window of
  its own instead.
- Its process runs [sandboxed](../sharing.md#sandboxed-runs)
  (`gay host <kept folder> --sandboxed --allow ...`) with only what
  `allow` lists: `["net" "notify" "http=HOST"]` words, or `"all"`. Nothing
  by default.
- Its saves last: its `save` slots go to disk, in the same storage as the
  same package run in a window or by itself (keyed by its signer and id,
  else its hash; see [sandboxed runs](../sharing.md#sandboxed-runs)), and
  its `init` finds them in `env.saves` next time. The slots it started from
  are in your next input once, as `host-status(in id).saves`, so a recording
  keeps them: a replay (and `shot`, `test`) reads and writes nothing, and
  opens the package one update later from the slots its input gives (none:
  no slots). Effects for it in between (`host-send`, `host-play`) wait and
  go with it.
- `pack-forget` keeps a package that a hosted game still runs from: forget
  it once the game is closed.
- A sandboxed game can't open game packages, and the games it hosts from
  its own folder run in its sandbox too (their processes get the same
  `--sandboxed --allow`).
- In the browser the package is kept in the page's memory (until the page
  closes) and the hosted game runs from there: its text files in memory, its
  pictures and sounds as blob URLs. A hosted game in the browser sends no
  requests and starts no sources at all, so `allow` grants nothing there.

### Trying a new version

A signed package's saves only go forward: once a version has run, an older
one can't open them. So a new version of a world is tried first, beside the
one that plays, and kept only once it works. Open it with `"trial" true`,
hand it over, then confirm it:

```yaml
defn update(s in):
  cond:
    (s.step == "try"):
      fx(assoc(s "step" "wait") host-open-pack("forest-2" s.new nil hash-map("trial" true)))
    ((s.step == "wait") && seq(host-config(in "forest-2"))):
      fx(assoc(s "step" "keep") host-pause("forest") host-confirm("forest-2") host-play("forest-2"))
    ((s.step == "keep") && get(host-status(in "forest-2") "confirm")):
      fx(assoc(s "step" "done" "world" "forest-2") host-close("forest"))
    else: s
```

- A version being tried is checked (the same signer and key, not older) but
  is not yet the floor: if it fails to load or the player turns it down,
  close it, and the old version still opens next time.
- Its `env.saves` are the old version's slots as they were when it opened.
  It writes its own copy of them; the old version keeps writing its own
  slots meanwhile, so the two never overwrite each other.
- `host-confirm(id)` keeps it: each slot it saved or deleted replaces the
  old version's, the others keep what the old version saved last, and its
  version becomes the floor. Its slots go to the game's own folder from then
  on. Pause the old version first, so nothing it saves after is lost. The
  next input says how it went, once, as `host-status(in id).confirm`:
  `{"ok" true}` or `{"error" why}`.
- Closing a version being tried without confirming it drops its copy of the
  slots.
- The slots from before the update are kept: opening the previous version
  with `"rollback" true` brings them back and makes it the floor again. It
  works once, for the version before the last confirmed update only, and
  what was saved since the update is lost.
- A replay reads and writes nothing, as above: the `confirm` answer comes
  from its input. A game in a window (`launch`) and the browser don't try
  versions yet: `"trial"` is a viewport's, on the desktop.
- What to tell a new version about the old one's state (`host-state`, then
  `host-send` once it opened) is up to the hub and the world. The
  [world-update](../plugins/world-update.md) plugin does all of this, from reading the world's
  release statement to keeping the new version, with a handover convention for the world.

### Slow and stuck games

Your game never waits for a hosted game. Effects go out at once, and their
answers (a new view and tick, a `state`) come in the first input after the
game has them. Opening a game takes a moment while it loads, so its viewport
stays empty and `host-busy?` is true until then. A game with shaders the
graphics driver hasn't seen can take a few seconds more on the desktop: they
are built while your game goes on, and the viewport stays empty until those of
its first picture are ready. So draw the game's card or a loading picture
under the viewport, and leave it there. A game whose update is slow
keeps the input and time that come meanwhile, up to 5 of its updates' worth,
and gets them in its next update. A game stuck in an endless loop keeps its
last view, and after 2 seconds its viewport says it is not answering
(opening gets 30 seconds). Closing it ends its process at once, and
restarting it starts a new process (its kept states go with the old one).

A turn-based hosting game (`tick-rate: 0`, like the editor) also updates
when a hosted game answers, so its `input.games` and what it draws around
the viewport catch up without waiting for the next key or click.

Replays, shots and `--record` runs do wait for every answer, so hosted games
advance the same way each time and a recording replays them as they were.

## The viewport

`host-viewport(id rect [opts])` is the draw command `{"viewport" id "rect"
[x y w h] ...}`. It draws the game's last view in the rect, fitted like a
window (its `config` size and `scale`: fit, integer, stretch), over its
background colour.

| Key | Default | Meaning |
| --- | --- | --- |
| `"camera"` | `{"x" 0 "y" 0 "zoom" 1}` | Pan (in the game's pixels) and zoom around the rect's centre, on top of the fit. |
| `"camera3d"` | | A `camera3d` command (or a bare `[x y z]`) used in place of the game's own, where the game puts its own (an editor's orbit camera). Picks through the viewport see the game through it too. |
| `"cut-y"` | | The game's 3D is not drawn above this world height (each pixel above it is left out, so a wall through the cut shows its lower part), and picks through the viewport skip meshes wholly above it: an editor's view of an indoor level without its ceiling. |
| `"full-bright"` | false | The game in plain light: see below. |
| `"between"` | 1 | Draws a moment between its last two updates, from 0 (the one before) to 1: see [Between two updates](#between-two-updates). |
| `"hud"` | true | `false` leaves out the 2D drawn after the game's last 3D command. Its posts stay, and a game without 3D keeps its whole picture. |
| `"light3d"` | | A `light3d` command (or a bare direction `[x y z]`) used in place of the game's sun. Its point lights stay. |
| `"with"` | | A list of your own commands drawn in the game's 3D scene, after its last 3D command and under its overlay: see [Your own things in its scene](#your-own-things-in-its-scene). |
| `"input"` | false | While it plays, it gets your keys and text, and the mouse in its own canvas coordinates (the buttons and the wheel only while the mouse is inside the rect). You still get your own input too. |
| `"id"` | | An id for your own picks of the viewport. |

`"full-bright" true` draws every `color` tint white (its alpha kept; a `blend: add` draw keeps its
colour, so a dark glow stays dark), shades each face grey by which
way it turns (up lightest, then x, z, down) and lighter higher up (from y 0 to about y 1.7), in
place of the game's `light3d`, and leaves out point lights and fog, so a dark level shows and a
box's top stands out from the floor. A lit 2D `group` (`ambient`, `light2d`) shows as it was drawn,
with no darkness and no lights. The game itself never sees `cut-y` or `full-bright`; without
them the pixels are the same as before.

The viewport draws as a `group` with `clip: rect`, so nothing of the game shows outside the rect,
and a 3D game gets a 3D pass of its own: it projects into the game's canvas as fitted (and moved by
`camera`), as in a window, and the rect cuts it (see `clip` in [the game
API](../game-api.md#viewstate)). Its shaders see your game's time, and a hosted game can't host
games itself.
The meshes it makes (`mesh-make`) are made in your renderer under its own names, so they never
meet yours, and go when the game is closed or another opens under its id.

A hosted game whose view has a `post`, or a group drawn `into` an image, is drawn into a frame of
its own first, laid out on its own canvas, and that frame is then drawn in the rect. Its posts run
over its own picture and not over your frame, and its images are its own, so their names never meet
yours. The frame has as many pixels as yours, and its colours are HDR only when your game's are
(`graphics: {hdr: true}` in your `config()`): a hosted game that counts on HDR for its bloom glows less in a host
without it. A pick through the viewport walks the view in place, as it did.

### Between two updates

A film in slow motion, or a replay at a fifth of the speed, shows each update of the hosted game
several times. `"between"` draws the steps in between: `0.25` is a quarter of the way from the
update before to the last one. Step the game and move `"between"` in turns:

```yaml
# A fifth of the speed: one update of the game to five of this one.
defn update(s in):
  n =: s.n + 1
  s =: assoc(s "n" n)
  if ((n % 5) == 0): fx(s host-step("run")) s

defn view(s):
  vector: host-viewport("run" [0 0 640 360] {"between" ((s.n % 5) / 5.0) "hud" false})
```

- The commands of the two views pair up by what they draw (a mesh, an image, a rect), by `id` and
  in order. Their numbers mix: places, sizes, colours given as lists, a clip's `time`. A `rot`
  turns the short way round.
- Text, names, regions, tiles and colours given as strings stay those of the update before.
- When the game draws more or fewer of one thing, those commands stay as they were until the next
  update, and a clip that starts over holds its last pose.
- After `host-open`, `host-restart`, `host-recall`, `host-scrub` and `host-set-state` there is no
  update before, so the last view shows as it is.
- A thing that jumps to another place, or an `offset` that wraps round, slides there for that one
  step. An `id` on things that come and go keeps them apart.
- A hosted game's answer comes one of your updates later in a window, so there the picture may
  trail by an update. `gay movie` waits for each answer.

### Your own things in its scene

`"with"` puts your own meshes, billboards and lights beside the game's, behind and in front of its
things as the depth says:

```yaml
defn view(s):
  shot =::
    camera3d: {camera3d: [35, 4, 49], target: [6, 12, 38]}
    light3d: {light3d: [1, -0.3, 0], color: '#ffb070'}
    with:
    - {mesh: title, pos: [6, 12, 38]}
  =>: vector(host-viewport("run" [0 0 640 360] shot))
```

Names in it are your game's (`host-asset` names the hosted game's). Its 2D commands are laid out on
the game's canvas. A viewport can't stand in it, and its ids are not picked.

## Picking and gizmos

| Function | What it does |
| --- | --- |
| `host-pick-at(id x y [tag])` | A `pick` effect that picks among the hosted game's draw ids, at a point of your canvas: the next input answers it in `input.picks` under the tag, like [pick](pick.md) (`picked(in tag)`). Outside the rect the answer is `[]`. |
| `host-asset(id name)` | The name of the hosted game's asset `name` (a sprite sheet, a font, a mesh) in your own draw commands: `"id:name"`. The spelling only means this while game `id` is open; otherwise the name is used as it is. |
| `host-particles(id tag name [opts])` | Asks the engine about the hosted game's particle system `name`: see [Counting particles](#counting-particles). |
| `host-to-game(cmd config [x y])`, `host-from-game(cmd config [x y])` | A point of your canvas in the hosted game's canvas, for the viewport command `cmd` and the game's config (`host-config`), and the other way, to draw gizmos over the game's things. Both assume the viewport is not inside a moved group. |

A hosted game's own picks are answered in its own input: points among its own draw ids, `preload`,
and questions about its own meshes (`{"pick" "mesh"}`, which the [vrm](../plugins/vrm.md) plugin
asks) and particle systems (`{"pick" "particles"}`).

Your own plain picks see the viewport command (and its `id`), never the hosted game's ids. An
editor draws a palette or thumbnails of the game's art with `host-asset`, as in
`{"sprite" host-asset("game" "tiles") "region" "wall" "x" 0 "y" 0}`.

### Counting particles

`host-particles` asks about `particles/<name>.yaml`: how many particles are alive at `opts` `"t"`
(default 0) and at each of `opts` `"times"`, the most of those, and what working it out once costs.
`opts` also take what a `particles` command does (`"seed"`, `"with"`, `"burst"`, `"rate"`,
`"until"`). The next input answers under the tag: `host-particles-of(in tag)` is
`{"live" n "counts" [n ...] "peak" n "outputs" n "gpu" [fit ...] "gpu-used" bool "ms" cost}`
(`"ms"` is missing in the browser) or `{"error" why}`.

`"gpu"` has one entry per output block: whether a GPU draw takes it at `"t"` and every one of
`"times"`, as `{"ok" true "runs" n "slots" n "radial" n "path" n "words" n "limits" {"runs" 64
"slots" 16 "radial" 4 "path" 64 "words" 2048}}` (the most each of those needs) or `{"ok" false
"why" reason}` (trail outputs, on-death events, a cutting `capacity`, several spawn blocks under
alpha blending (an output's own `blend`, else the one in opts), or a limit passed). `"gpu-used"`
says whether this renderer draws particles on the GPU at all: not on a software adapter (lavapipe,
SwiftShader), nor before the editor's first frame. The editor's Effects tab counts with it. It goes
unanswered online.

## Console and log

A host can run YS in the game it hosts, as a REPL, and read its log lines.
The scene editor's Code tool has a Console and a Log tab built on these.

| Function | What it does |
| --- | --- |
| `host-eval(id code opts)` | Runs `code` in its runtime: a program body (the lines after `!ys-0`) with `S` bound to its state, so `"=>: S.score"` answers its score and a `defn` replaces its own (until its code reloads). `opts`: `"set" true` (code is an expression whose value becomes its state, as `host-set-state` would), `"n"` (any value; the answer carries it back, to match answers to asks). |
| `host-eval-of(in id)` | The answer, in the one input that brings it: `{"n" n "value" v}` or `{"n" n "error" msg}` (a `set` answers nil). |
| `host-logs-of(in id)` | Its log lines since the last input: `[{"tick" t "text" s} ...]`, from its `{"log" ...}` effects (and in the browser the engine's warnings about it), at most 1000 between inputs. They still print as before. |

```yaml
ui =: ui-text-field(ui "repl" [8 500 400 28] s.typed)
fx =: if(ui-submitted?(ui "repl") [host-eval("g" s.typed {"n" s.asks})] [])
s =: if(host-eval-of(in "g") assoc(s "answer" host-eval-of(in "g")) s)
```

## Debugger and profiler (ysc)

A host can debug and profile the game it hosts.
The scene editor's Code tool is built on these; any game can use them.

| Function | What it does |
| --- | --- |
| `host-debug(id opts)` | Turns its debugger on or changes it, with [the options below](#debugger-options). |
| `host-debug-step(id how)` | Steps through the recording: see below. |
| `host-debug-of(in id)` | Its state while the debugger is on: `{"on" true "paused" bool "breakpoints" [...] "stop" {...}}` (see below). |
| `host-debug-paused?(in id)` | Is it paused? |
| `host-debug-value-of(in id)` | The answer to a `"value"` request (`{"name" "path" "value"}`). |
| `host-profile(id [on])` | Turns its profiler on (`host-profile(id false)` off). |
| `host-profile-take(id [report])` | Asks for what the profiler counted since; with `true`, the whole report too. |
| `host-profile-of(in id)` | A list of `{"name" "file" "line" "calls" "total-ms" "self-ms"}`, most self time first (see [docs/performance.md](../performance.md#which-functions-take-the-time---profile)). |
| `host-memory-of(in id)` | Its memory: state, heap and history bytes, the state's largest parts and a growth warning (the `memory` section in [docs/performance.md](../performance.md#for-agents-the-memory-section)). |
| `host-frames-of(in id)` | Each update's times since the profiler was turned on: the `frames` section of the profile report (`"ticks"` `[{"tick" "tick-ms" "ys-ms"}]`, `"summary"`, `"spikes"`; see [docs/performance.md](../performance.md#for-agents)). |
| `host-profile-report-of(in id)` | The whole report (the call tree too), the same object `run --profile-out` writes ([docs/performance.md](../performance.md#the-report-for-tools-and-agents); in the browser too, without `memory`). |
| `host-gpu-ms-of(in id)` | While the profiler is on, the GPU time of your window's latest frame in ms (the hosted game draws inside it; see [docs/performance.md](../performance.md#gpu-time)), `false` when the GPU can't time frames (WebGL2, some drivers), and nil until a frame is timed. |

The `-of` readers of the profiler answer in the input after a `host-profile-take`.

### Debugger options

| Key | Meaning |
| --- | --- |
| `"breakpoints"` | `[{"file" "main.ys" "line" 12} ...]`: lines of the hosted game's own files. |
| `"break-next"` | True stops at the start of its next tick. |
| `"step"` | A step, as `host-debug-step` takes it. |
| `"value"` | `{"name" "s" "path" ["player" "x"]}` asks for a local's whole value. |
| `"on"` | False turns the debugger off. |

### Stepping

- When a tick reaches a line with a breakpoint, the game **pauses** after
  that tick: its updates do nothing until you step on. The debugger recorded
  what the tick did from that line on, and you step through the recording:
  `host-debug-step(id how)` with `"into"` (the next line, into calls),
  `"over"` (the next line here, or where this function returns to), `"out"`
  (the next line after this function returns), `"back"` (the line before,
  stepping over calls) or `"continue"` (the next breakpoint in the
  recording). Past the end of the recording the game plays on; a step (not a
  continue) stops again at the start of the next tick. `"pause"` while it
  plays stops at the start of its next tick.
- A line stops when its first call runs (and again when a loop comes back to
  it). A breakpoint on a line without a call (a comment, a blank line, a
  `defn` or `cond:` header, `x: 1`) stops on the next line of its file that
  has one; with none after it, it can't stop. Lines of the prelude and the
  engine's driver are recorded but stepping skips them.

In `host-debug-of`, each breakpoint is `{"file" "line" "at"}`, where `at` is the line it stops on
(nil when it can't stop). `stop` (while paused) has the `file`, `line` and function (`func`) of the
line, its `kind` (`"line"`, or `"return"` with the `value` returned), `hit` (a breakpoint is on
it), the `locals` in scope (`[{"name" "value"}]`, values printed and cut to 160 characters), the
call `stack` (`[{"name" "file" "line"}]`, innermost first), and `index`/`count` in the recording.

Both are off until asked for, and while off they cost only a flag check per
call. While the debugger is on
the hosted game runs a few times slower (it tracks every call).

## Games on another device

A host can also debug a game that runs on another machine on the same network
(a Steam Deck, a second PC): the game dials the host, and the debugger,
profiler, live state, Console and log above work on it.

- `host-listen(id dir opts)` (the effect `{"game" "listen" "id" id "dir"
  d "port" p "web" b}`) waits for a remote game on port `p` (default 7781;
  `0` takes any free port). `dir`, optional, is the game's folder on this
  machine. Listening again with the same id makes a new token.
- `host-status(in id)` then says `"status" "waiting"`, and
  `host-remote-of(in id)` is `{"port" p "token" t "urls" [...] "linked" bool
  "from" ip "refused" why}`. The first url is for another device and the last
  is this machine's own (`ws://127.0.0.1:...`). `refused` says why the last
  game was turned away (a wrong or old token, another game already linked).
- With `"web" true` (and a `dir`), a browser on the network can play the
  game linked, from the listening machine itself: `"play"` is the page's
  address (`http://PC:7781/TOKEN/?remote=...`, the browser build `gay bundle
  --web` makes, served on the same port under the token) and `"qr"` its QR
  code, one string per row with `#` for a dark square, for a phone's camera.
  The page draws with WebGL2 there (WebGPU wants https), and the export needs
  the browser's wasm packages (`scripts/build-web.sh`, or this release's,
  downloaded).
- On the device, run the game with that url: `gay run <game> --remote
  ws://PC:7781/?token=...` (see [commands](../commands.md#remote-debugging)).
  Once it links, its status is `"playing"` or `"paused"`, with its `tick`,
  `config` and `logs`, as for a hosted game.
- `host-play`, `host-pause` and `host-step` (any number of ticks, up to 600 at a
  time) go to the game, which runs its own updates with its own input and
  clock. A `host-step` with an `input` runs on that input in place of the
  device's own, as a hosted game's does, and the effect's `"inputs"` (a list,
  one input an update, as the lines of a recording) runs one update on each:
  a test or a script plays the game that way. An update on a sent input gets
  the answers the game is owed (`fs`, picks, `http`) as its own would. `host-state`,
  `host-set-state`, the Console (`eval`), `host-debug`, `host-profile` and
  scene edits work as above. Restart, scrub, keep, recall, send and movie
  don't (the game is not running here); a [script](../scripts.md#playing-a-game-from-a-script)
  on the link restarts the game from a seed with its `restart` request.
- `host-shot(id)` (the effect `{"game" "shot" "id" id}`) asks the game for its
  picture now: it draws a frame at most 640 pixels wide (`host-shot(id width)`
  asks for another width, up to the game's own), and the host's
  viewport shows it as a still sprite, the game's size, until the next one.
  Nothing else is drawn here; the moving picture stays on its device.
- With a `dir`, the files you change in it go to the linked game: text files
  only (code, scenes, data, yaml, json, csv and the like, not pictures or
  sounds, not hidden folders, `target`, `out`, `movies`, `saves` or
  `node_modules`, and never a plugin's `plugin.yaml`, which can name a program
  for the device to run), every one changed since it started listening, each
  time one changes and when a game links, so edits made while none was linked
  reach it. The game lays them over its own files and reloads as it does when
  its files change on disk: new code keeps the state, scene edits apply, and
  changed data starts it again. Deleting a file there does nothing on the
  game.
- Only a machine on the local network (a private, link-local or loopback
  address) with the current token can link, one at a time. When the link
  drops, or brings nothing for 8 seconds, the status goes back to
  `"waiting"` and the game plays on; it dials again every 3 seconds.
  `host-close` stops listening.

The engine needs its `remote` feature (on unless built without default
features); without it, the status says so as an error.

## Determinism

Hosted games advance inside your updates, so `run --record` and `replay`
cover them: every input a hosted game gets follows from your inputs, and
`input.games` is recorded like any input (a replay keeps the recorded one).
Folders' saves start empty and stay in memory (game packages: from the
recorded `saves`, see above), and their own picks are answered
by the engine like yours. Online games (`--net`) can't host games.
