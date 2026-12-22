# Animation

How the pieces fit together: clip files, the timeline module, playing clips
on scene entities, the editor's Timeline panel, and the editor commands an
agent or script uses. Each piece has its own page with the details; this
one walks through them in the order you meet them.

| Piece | Where | Details |
|---|---|---|
| Clip files | `animations/<name>.yaml` | below, [sprite](prelude/sprite.md#clip-files), [timeline](prelude/timeline.md#clips) |
| Frame clips (sprite regions) | `crates/gay-core/prelude/70-sprite.ys` | [sprite](prelude/sprite.md) |
| Timeline clips (keyframes, events) | `crates/gay-core/prelude/72-timeline.ys` | [timeline](prelude/timeline.md) |
| Playing clips on scene entities | `crates/gay-core/prelude/45-scene.ys` | [scene](prelude/scene.md#scene-files) |
| Authoring by hand | the Timeline panel | [editor](editor.md#timeline) |
| Motion decided at run time (tweens) | `crates/gay-core/prelude/74-tween.ys` | [tween](prelude/tween.md) |
| Authoring by an agent | `gay edit <dir> --cmd` | [editor commands](editor.md#commands-for-agents-and-scripts) |

`examples/games/timeline` uses all of it: a platform that slides and fires a `bump`
event at each end, a coin that bobs and flashes, a sign that steps through
words, and a box that plays a one-shot clip when you press space.

## 1. Clip files

A game keeps its clips in `animations/`, one clip per file, next to
`scenes/` and `prefabs/`. `init` gets them all as `env.animations`
(`{name clip}`). There are two kinds, told apart by their keys:

```yaml
# animations/run.yaml - a frame clip: sprite regions in turn
frames: [run-0, run-1, run-2, run-3]
fps: 10
sheet: hero            # the sprite the regions come from (for tools)
```

```yaml
# animations/bob.yaml - a timeline clip: tracks of keys, and events
length: 1.2
loop: true
tracks:
- path: pos
  add: true            # added to the entity's own pos, so it bobs where it stands
  keys:
  - {t: 0, v: [0, 0]}
  - {t: 0.6, v: [0, -14], ease: out-quad}
  - {t: 1.2, v: [0, 0], ease: in-quad}
- path: look.color
  keys: [{t: 0, v: '#ffd23f'}, {t: 0.6, v: '#ffffff'}, {t: 0.8, v: '#ffd23f'}]
events:
- {t: 0.6, name: top}
- {t: 0.6, name: sparkle, vfx: {name: glint, at: [0, -10]}}   # plays vfx/glint.yaml there
```

A timeline track writes one `path` of the entity: `pos`, `rot`, `scale`,
`look.<field>` or `props.<field>`. Numbers and number lists interpolate,
colours blend, everything else steps. A key's `ease` shapes the segment that
ends at it (any [ease](prelude/ease.md) curve, or `step`); `in` and `out`
handles (`[dt, dv]`) on number keys make the segment a Bézier curve
instead, for overshoots and hand-shaped motion. A `look.anim`
track can start a frame clip, so one timeline can switch a sprite from
`idle` to `run` and move it at the same time. The [timeline](prelude/timeline.md)
page has the full format.

Saving a clip file while the game runs (from a text editor or the editor)
reaches the game at once, like a scene or prefab file, and a bundle carries
`animations/` with the rest.

## 2. Playing clips on scene entities

In a scene file, an entity plays a timeline clip with `anim`:

```yaml
# scenes/main.yaml
entities:
- id: coin
  pos: [80, 110]
  anim: {clip: bob}          # optional: t (start part way), speed, paused
  look: {circle: 10, color: '#ffd23f'}
```

A look plays a frame clip with its own `anim` (`look: {sprite: hero, anim: run}`).

The game steps every player in `update`, and draws as usual:

```yaml
defn update(s in):
  r =: scene-animate(s in.dt)       # [s events]
  # r.1: the events the step passed, each with "id", "clip" and "at", and
  # {"id" id "name" "end" "clip" name} when a one-shot clip ends.
  =>: r.0

defn view(s): scene-draw(s)          # each entity posed by its clip
```

- `scene-posed(s id)` is the entity as drawn now: use it for collisions and
  game logic. `scene-entity(s id)` keeps the authored values.
- An event with `vfx` plays an effect at the entity (footstep dust, a
  muzzle flash: Unreal calls these anim notifies). The game calls `vfx-step`
  in `update` for them; see [docs/vfx.md](vfx.md#effects-in-scenes).
- `scene-anim-play(s id name)` switches an entity to another clip (a timeline
  or a frame clip); `scene-anim-restart(s id name)` plays one again from 0.
- Everything is arithmetic on the `dt` the game already gets, so replays,
  `shot`, F2 time travel and online play stay exact.

A game without scene files can call the timeline module directly:
`tl-apply(entity clip t)` poses an entity and `tl-events(clip t0 t1)` gives the
events between two times ([timeline](prelude/timeline.md#playing-clips-in-a-game)).

Motion that the game decides while it runs (slide to where the player
clicked, pop the counter that just changed) is a tween instead:
`tween-to(s "door" "pos" [320 96] 0.4 "out-quad")` writes the stored entity
over time, with sequences, loops and events. See [tween](prelude/tween.md),
including "tween or timeline clip?".

## 3. Authoring in the editor

`gay edit <dir>` (or `web/edit.html#<game>` in a browser) has a
**Timeline** toggle in the toolbar. Selecting an entity whose `anim` plays a
timeline clip opens the panel on that clip; **New** makes one.

- The panel has a row per track and one for events. Click or drag the ruler
  to scrub: the selected entity is shown held at the playhead in the game in
  the view, without changing the scene. **Play** runs it.
- With **Rec** on, moving the selected entity, or changing a field in the
  inspector, puts a key at the playhead instead of changing the scene, so
  you animate by posing: scrub to 0.6 s, drag the coin up, scrub to 1.2 s,
  drag it back.
- Click a key to drag it in time, give it an ease, or delete it (its
  **Del** button, or the delete key while the key is selected). **+ Event**
  adds an event at the playhead.
- **Curves** shows a number track as a graph: drag keys up and down, and
  drag the selected key's handles to bend the motion (an overshoot, a slow
  start) beyond what an ease gives. **Smooth** and **Corner** set or drop a
  key's handles.
- **Save** writes `animations/<name>.yaml`; to make an entity play the clip,
  give it `anim: {clip: <name>}` (Rec does that for you).

Frame clips (sprite regions in turn) have their own place: the Assets
tool's **Clips** tab previews and plays each one, edits its frames, fps or
durations and loop, and makes a new one from regions picked in **Files**
(**Clip**). Drag a clip into the view for an entity that plays it. See
[editor](editor.md#assets-and-prefabs).

See [editor](editor.md#timeline) for every control.

## 4. Authoring from an agent or a script

The same edits work without a window, through `gay edit <dir> --cmd`.
The commands go through the panel's own functions, so the YAML is the same
as a person would get. This makes the coin above, from nothing:

```bash
gay edit examples/games/mygame --cmd '[
  {cmd: anim-new, clip: bob, length: 1.2, loop: true},
  {cmd: anim-key, path: pos, add: true, keys: [{t: 0, v: [0, 0]}, {t: 0.6, v: [0, -14], ease: out-quad}, {t: 1.2, v: [0, 0], ease: in-quad}]},
  {cmd: anim-key, path: look.color, keys: [{t: 0, v: "#ffd23f"}, {t: 0.6, v: "#ffffff"}, {t: 0.8, v: "#ffd23f"}]},
  {cmd: anim-event, t: 0.6, name: top},
  {cmd: anim-save},
  {cmd: set, id: coin, path: anim, value: {clip: bob}},
  {cmd: save},
  {cmd: anim-scrub, id: coin, t: 0.6},
  {cmd: shot, out: out/coin-at-top.png}
]'
```

- Each anim command works on `clip` (or, left out, the clip the panel shows,
  which is the last one a command used) and replies with the clip as
  edited (`anim`), whether it is unsaved (`clip-dirty`), and anything wrong
  in it (`problems`).
- A change that would make the clip wrong (a path that can't animate, an
  unknown ease, a key past the length) is refused and changes nothing.
- `anim-scrub` replies `posed`, the entity as drawn at `t`, so an agent can
  check values without a shot; the `shot` after it shows the frame.
- Clips are written only by `anim-save`, as scenes are only by `save`. A run
  that ends with unsaved clips names them on stderr.
- `undo` and `redo` take back the last edit, the clip's or the scene's,
  as ctrl+z does.

The [command table](editor.md#commands-for-agents-and-scripts) lists every
command and its fields.

Frame clips have one command, `frame-clip`:
`{cmd: frame-clip, clip: run, set: {frames: [run-1, run-2, run-3], fps: 12}, save: true}`
makes or changes one and writes it ([editor](editor.md#commands-for-agents-and-scripts)).

## Not yet

- No built-in rules for when to switch clips: the game decides, or the optional
  [anim-graph](plugins/anim-graph.md) package does it from a state machine in `animations/`.
  Clips do mix by weight once something gives the weights: `tl-mix` and players with `layers`
  ([timeline](prelude/timeline.md#mixing-clips), [scene](prelude/scene.md)).
- Clips don't move physics bodies: animating `pos` of an entity with a body
  moves only its look.
- The camera and tilemap layers can't be animated.
