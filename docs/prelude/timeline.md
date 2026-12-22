# timeline: keyframe clips that animate an entity's fields

Keyframe clips that animate an entity's fields over time: move a platform, bob
a coin, flash a colour, swap sprite regions, and fire events such as
`footstep` or `spawn` at set times. The module is pure: you pass it a clip, an
entity and a time, and it gives back values. `examples/games/timeline` shows it working.
The code is in
[`crates/gay-core/prelude/72-timeline.ys`](../../crates/gay-core/prelude/72-timeline.ys).

## Clips

A clip is a map, usually a file in `animations/` (one clip per file). A file
with `tracks` is a timeline clip; a file with `frames` is a frame clip for the
[sprite](sprite.md) module.

```yaml
# animations/platform-loop.yaml
length: 2.0            # seconds (or turns in a turn-based game)
loop: true             # default false; a non-looping clip holds its last values
tracks:
- path: pos            # what it changes on the entity
  add: true            # add to the entity's own pos, so the clip works anywhere
  keys:
  - {t: 0,   v: [0, 0]}
  - {t: 1.0, v: [120, 0], ease: in-out-sine}
  - {t: 2.0, v: [0, 0]}
- path: look.color
  keys: [{t: 0, v: '#ffffff'}, {t: 0.1, v: '#ff4040'}, {t: 0.3, v: '#ffffff'}]
- path: look.region    # strings step, so this is a frame animation as a track
  keys: [{t: 0, v: idle}, {t: 1.0, v: run-1}]
events:
- {t: 0.5, name: footstep}
- {t: 1.5, name: spawn, data: {what: coin}}
```

- **`length`**: seconds for one pass. Without it, the last key or event time.
- **`loop`**: default `false`. A looping clip wraps its time; the others hold
  their first values before 0 and their last values after the end.
- **`path`**: where the track writes on the entity: `pos`, `rot`, `scale`,
  `tint` (see [scene](scene.md), "Parent and child entities"), `look.<field>` or `props.<field>` (deeper paths such as `props.a.b` work
  too). Anything else throws an error that names the path. A `look.anim`
  track switches the look's frame clip (from the [sprite](sprite.md) module).
- **`keys`**: `{t, v}` pairs. They are sorted by `t`, so their order in the
  file doesn't matter. A track without keys is skipped.
- **Values**: numbers and lists of numbers (of the same length) interpolate.
  Colours (`'#rrggbb'`, `'#rgb'`, with alpha, or a name like `red`) blend in
  RGB and come out as `"#rrggbb"` (a colour written as an `[r g b a]` list
  in 0..1 blends with one written as a string); at a key's own time you get the value
  exactly as written. Anything else (other strings, booleans, maps) holds
  until the next key.
- **`ease`** on a key shapes the segment that *ends* at that key. Any curve
  name from the [ease](ease.md) module (`in-out-sine`, `out-quad`, ...), or
  `step` to hold the previous value until the key. Default `linear`.
- **`in` and `out`** on a key are Bézier handles, as on the nodes of a
  [path](scene.md#paths): `out: [dt, dv]` shapes the segment after the key
  and `in: [dt, dv]` the one before it, relative to the key (`dt` in clip
  time, `in`'s 0 or less and `out`'s 0 or more; `dv` in the value's units,
  a list as long as the value for a list, one curve per item). A segment
  between two numbers (or two number lists as long) with a handle at either
  end is a cubic curve in time and value; a missing handle is a third of
  the straight line, so a segment with no handles is linear, and a handle
  reaches at most to the other key in time. The curve wins over the key's
  `ease`. `{t: 0, v: 0, out: [0.4, 0]}` then `{t: 1, v: 10, in: [-0.4, 0]}`
  starts and stops slowly; a tall `dv` overshoots.

  ```yaml
  - path: rot
    keys:
    - {t: 0, v: 0, out: [0.3, 0]}
    - {t: 0.8, v: 1.6, in: [-0.2, 0.6]}   # comes in from above: overshoots, then settles
  ```
- **`add: true`** adds the track's value to the entity's own value instead of
  replacing it. `pos` defaults to `[0 0]`, `rot` to 0 and `scale` to 1 when the
  entity doesn't set them; a number added to a list is added to each item.
  Adding needs numbers, so `add` on a colour or a string throws.
- **`target`** on a track makes it write on another entity: a descendant of
  the entity that plays the clip, named by its id (or, for a
  [prefab child](scene.md#prefab-children), by its name in the prefab). One
  clip on a tank can then recoil its turret. See [scene](scene.md),
  "Timeline targets". `tl-apply` and `tl-sample` leave these tracks out;
  `tl-apply-target` applies only them.
- **`events`**: `{t, name}` plus anything else you like (`data`, ...). On a
  scene entity, `vfx: name` (or `vfx: {name, at: [dx dy], params, z, follow}`)
  also plays that effect at the entity when `scene-animate` passes the event
  ([scene](scene.md), "Effects from clip events"); `tl-check` checks those
  fields.

## Functions

| Function | What it does |
|---|---|
| `tl-sample(clip t)` | `{path value}` for every track at time `t`. |
| `tl-apply(entity clip t)` | The entity with the sampled values written in (honours `add`). Tracks with a `target` are left out. |
| `tl-apply-target(entity clip t names)` | The entity with only the tracks whose `target` is in the set `names` written in. The scene module uses it to pose children. |
| `tl-targets?(clip)` | True when some track has a `target`. |
| `tl-mix(entity layers clips)` | The entity posed by several clips at once, by weight (a crossfade). `layers` is `[[clip time weight loop] ...]` (`loop` optional, it overrides the clip's), the list an animation graph gives; `clips` the game's animations. See "Mixing clips" below. |
| `tl-mix-target(entity layers clips names)` | `tl-mix` with only the tracks whose `target` is in `names`, as `tl-apply-target`. |
| `tl-events(clip t0 t1)` | Events with `t0 < t <= t1`, in time order, each with `"at"`, the time it happened. A looping clip fires them on every pass (at most 1000 passes per call). Pass `nil` as `t0` when the clip starts so events at `t: 0` fire too. |
| `tl-done?(clip t)` | True once a non-looping clip has finished (`t >= length`). |
| `tl-length(clip)` | Seconds for one pass. |
| `tl-time(clip t)` | The clip time `t` lands on: wrapped when looping, else held in `0..length`. |
| `tl-path(path)` | The entity keys a path writes (`"look.color"` gives `["look" "color"]`), or an error. |
| `tl-clip?(clip)` | True for a timeline clip (a map with `tracks`); frame clips have `frames`. |
| `tl-check(clip)` | What is wrong with a clip, as a list of messages (`[]` when nothing is). Scene files check the clips their entities play with it. |

Time is whatever you step it by: seconds of game time (`input.dt`), or 1 per
turn in a turn-based game. The player map from the [sprite](sprite.md) module
(`{"name" "t"}` with `anim-play` and `anim-step`) works for timeline clips too.

## Playing clips in a game

In a game with scene files, give the entity `anim: {clip: <name>}` and let the
[scene](scene.md#scene-files) module play it: `scene-animate` steps every
player and returns the events, `scene-draw` draws entities posed, and
`scene-posed(s id)` gives one posed entity. `examples/games/timeline` works this way.

Without scene files, keep the authored entity as it is and pose a copy when you need it, so the
clip always starts from the same place:

```yaml
defn update(s in):
  t1 =: s.t + in.dt
  bumps =: tl-events(CLIPS.slide s.t t1)
  # a sound for each event (or spawn something, using get(ev "data"))
  apply fx: assoc(s "t" t1) map(\(play-sound(get(_ "name"))) bumps)

defn view(s):
  platform =: tl-apply(PLATFORM CLIPS.slide s.t)
  # draw from platform's pos and look, or pass posed entities to scene-draw:
  =>: scene-draw(hash-map("entities" hash-map("platform" platform)))
```

To play a one-shot clip again, set its time back to 0; `tl-done?` says when it
has finished.

## Mixing clips

`tl-mix` crossfades timeline clips, for example a cutout rig from idle to walk:

```yaml
rig =: tl-mix(RIG [["idle" s.t 0.25] ["walk" s.t 0.75]] env.animations)
```

It poses the entity with each clip on its own (`tl-apply`, so `add` tracks work as usual), then
mixes the poses:

- Numbers, number lists and colours mix by weight. Weights are shares of their sum.
- Strings, booleans and maps come from the heaviest layer whose clip has the track (the earlier
  layer on a tie).
- A clip with no track for a path gives the entity's own value there, so a track only some
  clips have mixes with it. When the entity has no value there, only the clips with the track
  count.
- Layers whose clip isn't a timeline clip of `clips` (a mesh's glTF clips, frame clips) and
  layers of weight 0 are left out. With one layer left, it is `tl-apply`.

Scene entities get this from a player with `layers` ([scene](scene.md), "Several clips at once").

## Determinism

Everything is plain arithmetic on the times you pass in, plus the ease curves,
which use the [det](det.md) functions. Events come back from a function your
`update` calls, so recordings, `shot`, time travel and online play give the
same results everywhere.

## Editing clips

The editor's Timeline panel ([editor](../editor.md#timeline)) edits clips:
scrub, play, keys and recording, and the `anim-*`
[editor commands](../editor.md#commands-for-agents-and-scripts) do the same for
agents and scripts. [Animation](../animation.md) walks through all of it.

## Limits

Clips don't move physics bodies: animating `pos` of an entity with a body only changes what you
draw from the returned entity (and where `scene-draw` draws its look).
