# particle file (`src/prelude/56-particle-file.ys`)

Particle systems as files: `particles/<name>.yaml` in the game folder. A system
is built like Unity's VFX Graph or Unreal's Niagara, without the node graph:
**stages**, each an ordered list of **blocks**. Read it top to bottom as "how
many, where they start, what happens to them, how they look".

This is the file format and its checks. **Nothing draws particle files yet**:
the renderer that works every particle out from its age (closed form, in Rust)
comes next, then effect files (`vfx/`) that play them. Until then the
[particle](particle.md) module's emitters, kept in the state, are what draws
particles. The whole plan is in the VFX design (`vfx/design.md` in the project files).

```yaml
# particles/fire.yaml
format: 1
capacity: 300                # past this many, the earliest spawned go first
space: world                 # world | local (particles follow the emitter)
spawn:
- rate: 40
init:
- position: {box: [30, 6]}
- velocity: {angle: -1.5708, spread: 0.7, speed: [30, 70]}   # radians, as everywhere
- life: [0.6, 1]
- size: 16
- color: '#fff3b0'
- spin: [-2, 2]
update:
- gravity: [0, -60]
- drag: 1
- noise: {strength: 6, freq: 2}
- size-over-life: {stops: [1, 0.25], ease: out-quad}     # multiplies the init size
- color-over-life: ['#fff3b0', '#ff9a3d', '#e2321c', '#40101000']
output:
- sprite: {image: smoke, anim: puff, blend: add}
```

`games/sparks/particles/` has three: `fire` (stages), `embers` (a custom
attribute) and `boom` (flat shorthand).

## Files

- `init` gets every file as `env.particles`, `{name system}`, as written.
- While `run` is going, a saved or deleted file reaches the game as
  `input.scene-edit` under `"particles"` (`{name system-or-null}`), like the
  other scene files; the editor's live overrides cover them too. They are not
  in the state, so a game that wants the latest keeps them itself.
- `gay-engine bundle` carries `particles/` (in `scenes.json`, as for scenes).
- A file may say `format: 1`; a newer format stops the game with an error that
  names the file (docs/stability.md).
- An empty or missing `particles/` folder leaves recordings' scene hash as it
  was, so recordings made before particle files still replay.

## Stages and blocks

| Stage | Runs | Blocks in this version | Planned |
|---|---|---|---|
| `spawn` | decides when particles are born | `rate`, `burst`, `for` | `per-distance` |
| `init` | once per new particle | `position`, `velocity`, `life`, `size`, `color`, `rotation`, `spin`, `set` | |
| `update` | per particle, as a function of its age | `gravity`, `force`, `drag`, `orbit`, `noise`, `<attr>-over-life`, `<attr>-over`, `rate-of`, `kill` | `collide`, `attract`, `speed-limit` (need a stepped path) |
| `output` | when drawn | `shape`, `sprite`, `line` | `trail` |
| `events` | when a particle dies | none yet | `on: death` sub-emitters |

Each block is one line, `- name: arguments`. `off: true` next to it turns it
off without deleting it: `- {drag: 1, off: true}`. Several `output` blocks draw
the same particles more than once (a glow under a sharp sprite).

Every particle has these attributes: `pos`, `vel`, `age`, `life`, `size`,
`color`, `rot`, `spin`, `seed` (and `alpha` and `speed` to read).

### Values

- A number, or a `[lo hi]` range that each particle picks its own value in.
- In `update` and `output`, also a list of keys over the particle's life,
  `[{t: 0, v: 1}, {t: 1, v: 0, ease: out-quad}]`, with `t` from 0 to 1 and the
  same ease names as timeline clips (and `step`).
- `$name` reads a param (below).
- Colours are any colour the engine draws: `'#rgb'`, `'#rrggbbaa'`, a name such as
  `red`, or `[r g b a]` from 0 to 1. A colour range is two colours.

### spawn

| Block | Arguments |
|---|---|
| `rate` | particles a second |
| `burst` | a count, or `{count, at, repeat, every}`: `count` at `at` seconds, `repeat` times, `every` seconds apart |
| `for` | stop the rate after this many seconds |

### init

| Block | Arguments |
|---|---|
| `position` | one of `point: [x y]`, `box: [w h]`, `circle: r` (inside), `ring: r` (on the edge; a range for a thick ring), `line: [x1 y1 x2 y2]`, around the emitter |
| `velocity` | `{angle, spread, speed}` (radians; `spread` is the whole width of the cone around `angle`), or `{radial: speed}` out from the emitter |
| `life` | seconds |
| `size` | pixels across |
| `color` | a colour, or a `[from to]` pair picked between |
| `rotation`, `spin` | radians, radians a second |
| `set` | `{attr: value}` for the file's own attributes |

### update

Every block is one formula of the particle's age, so a particle can be worked
out without the ones before it.

| Block | Arguments |
|---|---|
| `gravity` | a number (down) or `[x y]`, pixels a second², the same over life |
| `force` | `[x y]`, the same over life |
| `drag` | slows by `exp(-drag)` a second |
| `orbit` | a speed, or `{speed}`: turns the particle around where the emitter was when it was born, radians a second |
| `noise` | `{strength, freq}`: a smooth wobble around its path, up to `strength` pixels |
| `<attr>-over-life` | stops spread over life, `{stops, ease}`, or keys; for `size`, `color`, `alpha`, `rot` or the file's own attrs. `size` and `alpha` multiply what `init` gave; `color` replaces it |
| `<attr>-over` | `{by, stops, ease, range}`: stops over another value, `by` one of `age`, `life`, `size`, `speed` or a number attr, over `range` (`[0 1]` if left out) |
| `rate-of` | `{attr: change a second}` |
| `kill` | `{attr: value}`: the particle dies when the attr gets there (it needs a `rate-of` on it) |

Motion blocks (`velocity`, `gravity`, `force`, `drag`) make one solved motion,
so their order doesn't matter. Offsets (`orbit`, `noise`) come after the motion,
and attribute blocks after those, each in list order.

### output

| Block | Arguments |
|---|---|
| `shape` | `circle` or `rect`, or `{kind, blend, z, alpha, size}` |
| `sprite` | an image name, or `{image, region or anim, facing, blend, z, alpha, size}`; `anim` names a frame clip in `animations/`; `facing: velocity` turns it along its path |
| `line` | `{width, stretch, blend, z, alpha}`: a line along the velocity, `stretch` seconds of travel long |

`blend` is `alpha` (the default) or `add` (`multiply` and `screen` are planned).
`alpha`, `size` and `width` can be a number, keys over life, a `$param` or the
name of a number attr (`alpha: heat`).

## Custom attributes

```yaml
# particles/ember.yaml
attrs: {heat: 1.0}
init:
- set: {heat: [0.7, 1.0]}                       # random per particle
update:
- rate-of: {heat: -0.8}                         # heat(a) = heat0 - 0.8 a
- color-over: {by: heat, stops: ['#40101000', '#e2321c', '#fff3b0']}
- size-over: {by: heat, stops: [2, 6]}
- kill: {heat: 0}                               # dies when heat reaches 0
output:
- sprite: {image: spark, blend: add, alpha: heat}
```

An attribute starts as a number, an `[x y]` pair or a colour, can't take a
built-in name, and changes only by `rate-of` and over-life rules in this
version. It belongs to its particle; nothing reads another particle's.

## Params and the latch rule

```yaml
params:
  color: '#ffffff'                 # a default a play can override
  glow: {value: 1, live: true}     # may change while an effect plays
init:
- color: $color
output:
- shape: {kind: circle, alpha: $glow}
```

Everything `spawn` and `init` read is fixed when an effect plays: rates, burst
counts, speeds, start colours and sizes. Changing one later would make every
live particle jump. So only params marked `live: true` may change while it
plays, and only `update` and `output` blocks may read them. `particle-check`
reports a live param read in `spawn` or `init`.

## Flat shorthand

A file without any stage key is read as the settings
[`particle-emitter`](particle.md#settings) takes, with the same defaults, so a
two-line file stays two lines:

```yaml
# particles/boom.yaml
speed: [40, 160]
gravity: 120
```

`particle-stages` turns it into stages: `rate` into `spawn` (unless `on` is
false), `duration` into `for`, `area` into a `position` box, `angle`/`spread`/
`speed` into `velocity`, `gravity` (down) and `drag` into `update`, size and
colour stops into `size-over-life` (on an init size of 1) and
`color-over-life`, `shape` (or `sprite`, with `blend`) into `output`, `max` into `capacity`. Position and
seed come from where and how an effect plays, so `x`, `y` and `seed` are left
out. The editor will save the stage form.

## Functions

| Function | What it does |
|---|---|
| `particle-system(src name)` | The system `name` from `src` (env, or a map with `"particles"`), in the stage form; an error that names the file when it is missing or `particle-check` finds problems. |
| `particle-stages(sys)` | `sys` in the stage form: flat shorthand turned into stages, or a staged system with every stage there. |
| `particle-staged?(sys)` | True when `sys` has a stage key, false for flat shorthand. |
| `particle-check(sys)` | What is wrong, as a list of messages (`[]` when nothing): unknown keys and blocks, a block in the wrong stage or not built yet, bad values and colours, undeclared params and attrs, `kill` without `rate-of`, nothing to draw, and the latch rule. |
| `particle-check-with(sys known)` | The same, also checking names against `known`: `"animations"` (clips, such as `env.animations`), `"images"` (image names) and `"live"` (more live params, such as an effect's). A key left out skips that check. |
| `particle-params(sys)` | The declared params, `{name {"value" v "live" bool}}`. |
| `particle-blocks` | The blocks each stage has in this version, `{stage [names]}`. |
