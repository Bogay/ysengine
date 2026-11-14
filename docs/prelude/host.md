# host (`src/prelude/88-host.ys`)

Run another game beside this one and show it in a rect: the scene editor's
viewport, a launcher with live previews, a level select that plays the level.
`games/studio` hosts three games at once.

```yaml
defn init(env):
  fx({} host-open("edit" "games/tumble") host-play("edit"))

defn update(s in):
  assoc: s "status" host-status(in "edit")

defn view(s):
  vector: host-viewport("edit" [20 20 400 225] {"input" true})
```

The hosted game is an ordinary game folder, run as it is: its own `init`,
`update` and `view`, its own assets, shaders, physics and sounds. It runs in a
process of its own (`gay-engine host <dir>`), because libys has one YAMLScript
namespace per process, so the two games' names can't clash. In the browser it
runs in a second worker with its own ys.wasm. Its draw commands go straight to
the renderer: they never pass through your game's YS.

## Effects

Each names the game by an `id` you pick.

- `host-open(id dir [opts])` starts the game in folder `dir`, **paused**. `dir`
  is relative to the root folder (the current directory under `run`; the
  editor's folder under `gay-engine edit`), with no `..`. `opts` may hold
  `"scenes"` and `"prefabs"` (`{name data}`), used in place of its files of
  the same names (an editor's unsaved scene: see [scene](scene.md)), and a
  `"seed"` (default: your game's seed). Opening an id again replaces it.
- `host-restart(id [opts])` runs its `init` again, with new `"scenes"` /
  `"prefabs"` if `opts` has them (else the last ones). It stays paused or
  playing.
- `host-play(id)` and `host-pause(id)`. A playing game runs at its own tick
  rate, by your game's `dt`: one of your updates at 60 per second runs a
  30-per-second game every other time. Your game must be real time for this;
  a turn-based one (tick rate 0) has `dt` 0, so its hosted games move only by
  `host-step`.
- `host-step(id [n])` runs `n` updates (default 1) right away, with no input,
  paused or not.
- `host-keep(id [name])` keeps its state (and physics world and tick) as
  `name`; `host-recall(id [name])` goes back to it. That is Play and Stop:
  keep before playing, recall to stop, and the edit-time state is back.
- `host-state(id)` asks for its state, which the next input carries;
  `host-set-state(id state)` replaces it (and redraws it).
- `host-scene-edit(id edit)` hands it `input.scene-edit` (`{"scenes" {name
  scene-or-nil} "prefabs" {...}}`) on its next update: its `scene-edited`
  hook applies the change while it plays.
- `host-close(id)` stops it.

The effects are maps (`{"game" "open" "id" ... "dir" ...}` and so on), so you
can also write them by hand. `init` may return them too.

## What the next input says

`input.games` = `{id: {"status" s "tick" n "config" {...} "error" msg "state"
st}}`, for every open game, from the first game effect on:

- `host-status(in id)` is that map, or nil before the game is open.
- `host-playing?(in id)`, `host-tick(in id)`, `host-error(in id)` (nil when
  it is fine).
- `host-config(in id)` is what its `config()` returned (`{}` until it loaded).
- `host-state-of(in id)` is the state a `host-state` request asked for, in the
  input right after it.

`"status"` is `"paused"`, `"playing"` or `"error"` (its YS failed, or its
folder has no game); the error is fixed by fixing its source, which it hot
reloads like `run` does.

## The viewport

`host-viewport(id rect [opts])` is the draw command `{"viewport" id "rect"
[x y w h] ...}`. It draws the game's last view in the rect, fitted like a
window (its `config` size and `scale`: fit, integer, stretch), over its
background colour. `opts`:

- `"camera" {"x" 0 "y" 0 "zoom" 1}`: pan (in the game's pixels) and zoom
  around the rect's centre, on top of the fit.
- `"camera3d"`: a `camera3d` command (or just `[x y z]`) used in place of the
  game's own (an editor's orbit camera).
- `"input" true`: while it plays, it gets your keys and text, and the mouse in
  its own canvas coordinates (the buttons and the wheel only while the mouse is
  inside the rect). You still get your own input too.
- `"id"`: an id for your own picks of the viewport.

What lies outside the rect is clipped once `group` gets `clip` (the viewport
draws as a `group` with `clip: rect`), and a 3D game gets a 3D pass of its own
in the rect the same way. Until then a zoomed game can draw past its rect, and
a 3D game's meshes are drawn across your whole canvas. A hosted game's `post`
passes are left out (they would cover your whole frame), its shaders see your
game's time, and a hosted game can't host games itself.

## Picking and gizmos

- `host-pick-at(id x y [tag])` is a `pick` effect that picks among the hosted
  game's draw ids, at a point of your canvas: the next input answers it in
  `input.picks` under the tag, like [pick](pick.md) (`picked(in tag)`).
  Outside the rect the answer is `[]`. Your own plain picks see the viewport
  command (and its `id`), never the hosted game's ids.
- `host-to-game(cmd config [x y])` turns a point of your canvas into the
  hosted game's canvas, for the viewport command `cmd` and the game's config
  (`host-config`); `host-from-game(cmd config [x y])` goes the other way, to
  draw gizmos over the game's things. Both assume the viewport is not inside a
  moved group.

## Determinism

Hosted games advance inside your updates, so `run --record` and `replay`
cover them: every input a hosted game gets follows from your inputs, and
`input.games` is recorded like any input (a replay keeps the recorded one).
Their saves start empty and stay in memory, and their own picks are answered
by the engine like yours. Online games (`--net`) can't host games.
