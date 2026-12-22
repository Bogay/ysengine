# vfx: effect files played as one thing

Effect files: `vfx/<name>.yaml` in the game folder. An effect is a short
timeline of **cues** (particles, a flipbook sprite, a nested effect, a sound, a
camera shake, a flash, hitstop, slow-mo, a gamepad rumble, a post shader) that
plays as one thing: code says `vfx-play(s "hit" x y)` and gets all of it.
[docs/vfx.md](../vfx.md) walks through the whole workflow, from particle files
to effects to the game; this page is the reference.
The code is in [`crates/gay-core/prelude/84-vfx.ys`](../../crates/gay-core/prelude/84-vfx.ys).

```yaml
# vfx/hit.yaml
format: 1
length: 0.6            # optional; default: until every cue and particle is done
params:                # defaults a play can override
  color: '#ffffff'     # fed to the system's init below, so fixed at play time
  glow: {value: 1, live: true}   # live: vfx-param may change it while playing
cues:
- {t: 0,    particles: sparks, burst: [12, 18], color: $color, alpha: $glow}
- {t: 0,    sprite: fx, anim: ring, blend: add, scale: [{t: 0, v: 0.5}, {t: 0.2, v: 1.4, ease: out-quad}]}
- {t: 0,    sound: [hit1, hit2, hit3], pitch: [0.92, 1.08]}
- {t: 0,    shake: 0.35}               # trauma on s["camera"], else juice-shake
- {t: 0,    hitstop: 0.04}
- {t: 0,    flash: '#ffffff', secs: 0.08, alpha: 0.4}
- {t: 0.05, particles: smoke, burst: 4}
events:
- {t: 0.1, name: damage}               # handed back to the game by vfx-step
```

`examples/games/juice/vfx/` has four: `bounce` (sparks, shake, hitstop, rumble),
`big-hit` (flash, ring of embers, a swelling glow, a post shader, a nested
`bounce` and an event), `slowmo` (on the real clock) and `trail` (a stream with
a live param).

## Playing effects from code

```yaml
defn init(env):
  vfx-init: hash-map("seed" env.seed) env      # keeps env.vfx, env.particles, env.animations

defn update(s in):
  s =: if(hit vfx-play(s "hit" ex ey {"params" {"color" "#ff4040"} "rot" angle}) s)
  r =: vfx-step(s in.dt)             # [s events effects]
  s =: reduce(on-vfx-event r.0 r.1)  # {"vfx" "hit" "id" "vfx/3" "name" "damage"}, then "end"
  =>: apply(fx s r.2)                # the sounds and rumbles of the cues that fired

defn view(s):
  concat: camera-view(s.cam W H concat(world(s) vfx-view(s "world"))) vfx-view(s "screen")
```

| Function | What it does |
|---|---|
| `vfx-init(s env)` | Keeps `env.vfx`, `env.particles` and `env.animations` in `s["vfx"]`, checked (a wrong file is reported when it is played). Call it in `init`. Playing instances and the seed counter already there stay. |
| `vfx-play(s name x y [opts])` | Adds an instance of `vfx/<name>.yaml` at x, y and returns `s`. `opts`: `"params"` (`{name value}` in place of the file's defaults; a name the file doesn't declare is an error), `"rot"` and `"scale"` (fixed for the play: they turn and grow the whole effect), `"layer"` (`"world"`, the default, `"screen"`, or a name of the game's own, such as `"under"` for a trail drawn under the player), `"z"` (draw order among effects), `"id"` (else `"vfx/<n>"`; playing an id that is playing replaces it), `"clock"` (`"game"` or `"real"`) and `"follow"` (a scene entity id: x, y is then a point in the entity's own space, and the effect moves with the entity until it is gone, when it stops as `vfx-stop` with a fade does). A missing or wrong file, or following an entity that isn't there, is an error that names it. |
| `vfx-play-3d(s name pos [opts])` | Plays `vfx/<name>.yaml` in the 3D scene at `pos`, `[x y z]` (see [3D effects](#3d-effects)). `opts` as `vfx-play`'s, but `"layer"` is `"3d"` unless given and there is no `"follow"`. |
| `vfx-step(s dt)` | Advances every instance by `dt` (pass `in.dt`) and fires the cues whose time came. Returns `[s events effects]`: events are `{"vfx" name "id" id "name" ev}` for the file's `events` and `"end"` when an instance is done (it is then removed); effects are the sounds and rumbles of the cues that fired, to return with `fx`. Call it once per update. |
| `vfx-view(s [layer])` | Draw commands for one layer's instances: `"world"` (put it inside the camera), `"screen"` (draw it outside; it also draws every `post` cue), `"3d"` (the 3D effects: put it after `camera3d` among the 3D commands) or a layer of the game's own; no layer draws everything. Instances draw by `z`, then in play order. |
| `vfx-move(s id x y)`, `vfx-move-3d(s id pos)` | Moves an instance (see [moving emitters](#moving-emitters)); `vfx-move-3d` moves a 3D one to `[x y z]`. |
| `vfx-param(s id key value)` | Changes a `live` param while the effect plays. A param that isn't live is an error (see [the latch rule](#params-and-the-latch-rule)). |
| `vfx-stop(s id [fade])` | Stops an instance and the effects it started. With no fade it goes at once. With a fade (seconds) no more cues fire, its particles stop spawning and play out, its sprites fade out over `fade`, and it ends (with an `"end"` event) when the last is gone. |
| `vfx-alive?(s id)`, `vfx-ids(s)` | Whether an instance is playing; the ids playing, oldest first. |
| `particle-play(s name x y n [opts])` | One burst of `n` particles of `particles/<name>.yaml`, as a one-cue effect: the one-liner for a lone burst. `opts` as `vfx-play`'s; its `"params"` go to the system. `particle-play-3d(s name pos n [opts])` is the same for a `3d: true` system at `[x y z]`. |
| `vfx-edited(s edit)` | Takes the `vfx`, `particles` and `animations` of a live edit (`input.scene-edit`) into `s["vfx"]`. The prelude's `scene-edited` calls it, so a game gets live edits without doing anything; a game that defines its own `scene-edited` calls it there. |
| `vfx-check(file)`, `vfx-check-with(file known)` | What is wrong with an effect file, as a list of messages (`[]` when nothing). Unknown keys are warnings: messages that start with `warning: ` (`check-warning?`, `check-errors`), which don't stop the effect. `known` (`{"particles" ... "animations" ... "vfx" ... "images" [...]}`, a key left out skips that check) also checks names, the params a cue passes, nested effects that play themselves and the latch rule. |
| `vfx-params(file)` | The declared params, `{name {"value" v "live" bool}}`. |
| `vfx-cue-kinds` | The kinds of cue this version has. |
| `vfx-look?(look)`, `vfx-look-draws(v look p)` | Whether a scene look is an effect look (`{vfx: name}` or `{particles: name}`), and its draw commands for an entity posed in the world (`scene-draw` calls it; see [scene](scene.md), "Effect looks"). |

## Cues

Every cue has a `t` (seconds into the effect, 0 when left out) and one kind:

| Cue | Does | Other keys |
|---|---|---|
| `particles: name` | plays a system from `particles/` | `burst` (n at the cue's start), `rate` (n a second), `for` (stop spawning after this many seconds), `at: [dx dy]`, `blend`; any other key is a param of the system (`color: $color`; one it doesn't declare is a warning) |
| `sprite: image` | draws a still (`region`) or a frame clip (`anim`, from `animations/`) centred on the effect | `for` (seconds; without it, one pass of the clip), `at`, `w`, `h`, `scale`, `rot`, `alpha`, `color` (a tint), `blend`, `flip-x`, `flip-y` |
| `vfx: name` | plays another effect from `vfx/` at the cue's place | `at`; any other key is a param of that effect |
| `sound: name` or `[names]` | plays a sound, or one of a list (picked with the instance's seed) | `volume`, `pitch`, `pan`, `range`. With `s["camera"]` (a scene camera), a world-layer sound is placed by it (`play-sound-at`) |
| `shake: trauma` | adds trauma to `s["camera"]` (`camera-shake`); without one, `juice-shake` of `20 * trauma` pixels for `secs` (default `trauma` seconds). `shake: {px, secs}` is always `juice-shake` | `secs` |
| `flash: colour` | `juice-flash` | `secs` (0.1), `alpha` (1) |
| `hitstop: secs` | `juice-hitstop` | |
| `slowmo: [factor secs]` | `juice-slowmo` | |
| `rumble: {pad, strong, weak, secs}` | a gamepad rumble effect (`input-rumble`); `pad` is `all` when left out | |
| `post: shader` | a `post` command with a `defshader` shader (or the built-in [`bloom`](../drawing.md#bloom)) while the cue runs | `for` (needed), `params: {name value}` |
| `light` | reserved for 2D lights, not built yet | |

**Values.** Any number field can be a number, a `$param`, a `[lo hi]` range
(picked once per play with the instance's seed, so it doesn't flicker) or a list
of `{t, v, ease}` keys over the cue's own time, as in timeline clips. Colours
take keys too. Keys matter for cues that last (a sprite's `scale` and `alpha`, a
post shader's params); a cue that fires once reads them at its start.

**Post stacking.** Two `post` cues of the same shader running at once: the one
that started later wins (by when the cue started, not when its effect was
played). Different shaders run in the order their cues started,
after any `post` the game draws itself. Hosted games (the editor's game view) skip
`post`, as they do for the game's own.

**Time and order.** A cue at `t` fires in the step that passes `t` (cues at 0
fire on the first step, even when that step has no time in it). Shake, flash,
hitstop and slow-mo write the state at once; sounds and rumbles come back as
effects. A nested effect starts in the same step, and its own cues at 0 fire
there too. An instance ends at `length`, else when its last cue, particle and
event are done; a `particles` cue whose system streams (a `rate` with no `for`)
plays until the effect is stopped.

## Params and the latch rule

A file's `params` are defaults a play can override; `$name` reads one. Values a
particle system's `spawn` and `init` read are fixed when the effect plays (they
decide how many particles there are and how each starts, and every particle is
worked out again each frame, so changing one later would make them all jump).
So only params marked `live: true` may change, with `vfx-param`, and a cue may
feed a live param only to a system param that `update` or `output` reads.
`vfx-check` reports a live param fed to `spawn` or `init`, and one in a
particles cue's own `burst`, `rate` or `for` (they set when particles spawn).

```yaml
# vfx/torch.yaml
params:
  glow: {value: 0.5, live: true}
cues:
- {t: 0, particles: fire, glow: $glow}    # particles/fire.yaml reads $glow in output
```
```yaml
s =: vfx-param(s "torch-1" "glow" mana-ratio)
```

`rot` and `scale` are fixed at play too.

## Clocks and turn games

Instances run on **game time** by default: `vfx-step` moves them by
`juice-dt(s dt)`, so hitstop and slow-mo freeze or slow them with the world.
`clock: real` (in the file, or `"clock" "real"` in `vfx-play`) runs one on
`dt` itself, for UI effects or the flash of a slow-mo. Hitstop and slow-mo cues
count down in `juice-tick`, so a game that uses them calls `juice-tick(s in.dt)`
in `update`, as `examples/games/juice` does.

Games with `tick-rate: 0` (turn games, tools) update with `dt` 0. When
`vfx-step` sees that while an effect plays, it returns `{"tick-rate" 60}` so the
effect runs smoothly, and `{"tick-rate" 0}` once the last one is done; a turn
game's effects run on the real clock. Each input records its `dt`, so replays
still match.

## Moving emitters

`vfx-move(s id x y)` moves an instance. Particles of a system with
`space: local` move with it. World-space ones (the default) stay where they
were born: the instance keeps the path it moved on, a sample every 1/15 s and 64
at most, and each particle starts where the path was when it spawned. So a
trail costs the state a few numbers a sample, not one per particle or per tick.
For many small movers (bullets with exhaust) prefer `space: local`.

## 3D effects

`vfx-play-3d(s "nova" [x y z])` plays an effect file in the 3D scene (y up,
world units). The same file format works, with these differences:

- `particles` cues play [3D systems](particle-file.md#3d-systems)
  (`3d: true`); the command gets `pos` in place of `x` and `y`. An effect plays
  either 2D or 3D systems, nested effects included: playing a 2D system with
  `vfx-play-3d`, or a 3D one with `vfx-play`, is an error that names it.
- `sprite` cues draw as unlit billboards facing the camera: `w` (default 1) and
  `h` (default from the image's shape) in world units, times `scale`;
  `region`, `anim`, `color`, `alpha`, `blend` and `flip-x` as in 2D. `rot` and
  `flip-y` aren't drawn.
- A cue's `at` is `[dx dy dz]` (`[dx dy]` means dz 0). The play's `rot` is a yaw,
  a turn about y, as a mesh's yaw and a 3D system's `rot` turn.
- Nested `vfx` cues play 3D too, at their cue's place.
- Sounds are not placed (`play-sound-at` is 2D); shake, flash, hitstop, slow-mo,
  rumble and post cues work as in 2D.
- There is no `follow`: move an instance with `vfx-move-3d(s id [x y z])`. A
  world-space system's path then has `[t x y z]` samples.

Draw the `"3d"` layer among the 3D commands, inside any 3D group that should
move it:

```yaml
defn view(s):
  concat: vector({"camera3d" [0 4 8]}) world(s) vfx-view(s "3d") vfx-view(s "screen")
```

## Seeds, replays and online play

Every instance gets its seed from a counter in `s["vfx"]`, never from `roll`,
so adding a spark to a hit doesn't change the game's own random numbers (level
generation, loot) or what an old recording replays to. Particles are seeded
from the effect's name, the counter and the cue. Instances, their params and
paths are plain data in the state, and the particles are worked out from them
when drawn, so replays, `shot`, F2 rewind, rejoins and the online desync check
see the same thing on every machine. `vfx-quality` only thins what is drawn.

## Files

- `init` gets every file as `env.vfx`, `{name effect}`; `vfx-init` keeps them.
- Saving or deleting a file while `run` goes reaches the game as
  `input.scene-edit` under `"vfx"`; the editor's live overrides cover them.
- `gay bundle` carries `vfx/`; files take `format: 1`; an empty `vfx/`
  folder leaves recordings' scene hash as it was.
- A key the engine doesn't know (at the top of the file, on a cue, in a `shake`
  or `rumble` map, or a param a `particles` or `vfx` cue passes that the system
  or effect doesn't declare) is a warning, not an error: the effect plays
  without it. It may be a typo or a key a newer engine added (docs/stability.md,
  rule 4). `vfx-check` lists it, the engine prints it when it loads or reloads the
  file (`warning: vfx/hit.yaml: unknown key "loop" ...`, in the browser's
  console on the web) and `s["vfx"]["warnings"]` keeps them, `{name [messages]}`. A cue of a kind the
  engine doesn't know is still an error.

## Scenes

Scene entities can wear an effect as a look (`look: {vfx: torch}` or
`{particles: fire}`), and timeline clip events can play one (`vfx: dust`);
`scene-draw` draws the `world` layer's instances in its `z` sort, so a game
with scene files doesn't call `vfx-view` for that layer. See
[scene](scene.md), "Effect looks" and "Effects from clip events", and
[docs/vfx.md](../vfx.md#effects-in-scenes).

## Not in this version

The editor's Effects tab (preview, block cards, cue strip) comes next.
