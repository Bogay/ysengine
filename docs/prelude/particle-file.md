# particle-file: particle systems as files

Particle systems as files: `particles/<name>.yaml` in the game folder. A system
is built like Unity's VFX Graph or Unreal's Niagara, without the node graph:
**stages**, each an ordered list of **blocks**. Read it top to bottom as "how
many, where they start, what happens to them, how they look".
The code is in
[`crates/gay-core/prelude/56-particle-file.ys`](../../crates/gay-core/prelude/56-particle-file.ys).

This page is the file format, its checks and how a view draws a system with
`{particles ...}`. Every particle is worked out from its age (closed form, in
Rust), so nothing about the particles is kept in the state. Most games play
systems through [effect files](vfx.md) (`vfx/`), which make these commands for
them; [docs/vfx.md](../vfx.md) shows the whole workflow. The [particle](particle.md) module's
emitters, kept in the state, are still the way to make particles game code reads
or moves. The whole plan is in the VFX design (`vfx/design.md` in the project files).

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

`examples/games/sparks/particles/` has three: `fire` (stages), `embers` (a custom
attribute) and `boom` (flat shorthand).

## Files

- `init` gets every file as `env.particles`, `{name system}`, as written.
- While `run` is going, a saved or deleted file reaches the game as
  `input.scene-edit` under `"particles"` (`{name system-or-null}`), like the
  other scene files; the editor's live overrides cover them too. They are not
  in the state, so a game that wants the latest keeps them itself.
- `gay bundle` carries `particles/` (in `scenes.json`, as for scenes).
- A file may say `format: 1`; a newer format stops the game with an error that
  names the file (docs/stability.md).
- A key the engine doesn't know (at the top of the file, in a block's settings or
  in a param) is a warning, not an error: the system plays without it. It may be
  a typo or a key a newer engine added (docs/stability.md, rule 4). The engine
  prints each warning when it loads or reloads the file
  (`warning: particles/fire.yaml: unknown key "colour" ...`; the browser's console on the web), and
  `particle-check` lists it. An unknown block name is still an error: a block
  can't be skipped without changing what the system does.
- An empty or missing `particles/` folder leaves recordings' scene hash as it
  was, so recordings made before particle files still replay.

## Stages and blocks

| Stage | Runs | Blocks in this version | Planned |
|---|---|---|---|
| `spawn` | decides when particles are born | `rate`, `burst`, `for` | `per-distance` |
| `init` | once per new particle | `position`, `velocity`, `life`, `size`, `color`, `rotation`, `spin`, `set` | |
| `update` | per particle, as a function of its age | `gravity`, `force`, `drag`, `orbit`, `noise`, `<attr>-over-life`, `<attr>-over`, `rate-of`, `kill` | `collide`, `attract`, `speed-limit` (need a stepped path) |
| `output` | when drawn | `shape`, `sprite`, `line`, `trail` | |
| `events` | when a particle dies | `on-death` (plays a system where it died) | `report` to game code (held) |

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
| `trail` | `{length, points, width, taper, fade, blend, z, alpha}`: a ribbon through where the particle was over the last `length` seconds (0.2), worked out from its own formula at `points` (8, from 2 to 64) earlier ages, never before its birth. `width` (the particle's size by default) narrows to `taper` times that at the tail (0); `fade` (true) fades it out along the way |

A trail costs a particle `points` evaluations, so it suits tens or hundreds
of particles (sparks, comets, a magic trail behind a `space: local` emitter),
not thousands.

`blend` is `alpha` (the default) or `add` (`multiply` and `screen` are planned).
`alpha`, `size` and `width` can be a number, keys over life, a `$param` or the
name of a number attr (`alpha: heat`).

### events

| Block | Arguments |
|---|---|
| `on-death` | `{particles, burst, rate, for, with}`: when a particle dies (at its `life`, or where a `kill` attr runs out), system `particles` plays where it died, as a `{particles ...}` command would: `burst: n` (or a `[lo hi]` range) goes off at once, `rate` streams for `for` seconds (0 by default), `with` sets its params (and can pass this system's `$params` on) |

```yaml
# particles/shell.yaml: a firework shell that bursts into sparks
spawn: [{burst: 1}]
init:
- velocity: {angle: -1.5708, spread: 0.3, speed: 220}
- life: 1
update: [{gravity: [0, 150]}]
output: [{trail: {length: 0.3, width: 3}}]
events:
- on-death: {particles: spark, burst: [30, 40], with: {color: '#ffd23d'}}
```

Each death's system is seeded from the dead particle, so the same play draws
the same sparks every time, and nothing is kept between frames: the deaths of
the last few moments are worked out again from the formula. The played
system's own `on-death` events don't play (a warning says so), and its angles
are the world's (the emitter's `rot` doesn't turn it). A system with only an
`on-death` block needs no `output` of its own. Systems with `trail` or
`on-death` are drawn on the CPU (docs/performance.md).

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
out. The editor saves the stage form.

## Drawing a system

A view draws a system with one command:

```yaml
{particles: fire, t: 1.25, seed: 7, x: 360, y: 280}
```

| Key | Meaning |
|---|---|
| `particles` | the system's name (its file in `particles/`) |
| `t` | seconds since it started; the game keeps this (a clock in the state) |
| `seed` | which random particles: a number or a string. Two plays with the same seed are the same |
| `x`, `y` | where the emitter is |
| `pos` | `[x y z]`: where a 3D system's emitter is (see [3D systems](#3d-systems)) |
| `rot`, `scale` | turns and scales the emitter (velocities, offsets and sizes too); 0 and 1 |
| `with` | params, `{name value}`, in place of the file's defaults |
| `burst` | n more particles at `t` 0, for a system without spawn blocks (flat shorthand) |
| `rate` | n more particles a second, from `t` 0 |
| `until` | no particle spawns after this many seconds (an effect stopped with a fade, a cue that streams `for` a while); the ones alive play out |
| `path` | `[t x y ...]`: where the emitter was when, so particles start along the path it moved on |
| `blend` | as on any command, for all its outputs |

The engine works out every live particle from the system, the seed and `t`
alone: when it spawned (from the `spawn` blocks), its random numbers (a counter
hash of the seed, the block and its index), where it is (the solved motion,
then `orbit` and `noise`), then the attribute blocks in list order. Nothing is
stored between frames, so a replay, a `shot` of a state, rewind and a rejoin
draw the same particles. On a GPU the renderer does this work in a vertex
shader, one quad instance per particle, so tens of thousands of particles cost
the CPU next to nothing; the CPU evaluator (software maths, `libm`, the same
numbers everywhere) is the reference, and draws on software adapters and for
the few systems the shader can't take (see
docs/performance.md, "Particles on the GPU"). The two agree to a small fraction
of a pixel. Either way each output block is one draw, oldest particles first,
so a command costs a few draw calls however many particles it has.

`space: world` (the default) keeps particles where they were born when the
emitter moves; `space: local` moves them with it. `capacity` keeps the newest
live particles. Values not given: life 1 second, size 1, white. `velocity` with
no `angle` goes every way; with one, `spread` is 0. A `line` is drawn as a thin
rect along the velocity, `width` the size and `stretch` 0.05 seconds when left out.

Wrong names and broken files are reported once, like other draw errors, and
draw nothing. Files with only warnings draw.

### 3D systems

`3d: true` at the top of a file makes a system move in x, y and z (y up, world
units) and draw into the 3D scene. Play it with `pos` in place of `x` and `y`:

```yaml
# particles/flame.yaml
format: 1
3d: true
spawn:
- rate: 120
init:
- position: {circle: 0.3}                     # on the ground (x and z)
- velocity: {dir: [0, 1, 0], spread: 0.6, speed: [0.8, 1.6]}
- life: [0.6, 1.1]
- size: [0.15, 0.3]
update:
- force: [0, 0.8, 0]
- noise: {strength: 0.4, freq: 2}
- color-over-life: ['#fff0b0', '#ff7a20', '#80200000']
output:
- shape: {kind: circle, blend: add}
```

```yaml
{particles: flame, t: 1.25, seed: 7, pos: [-2, 0, 0]}
```

What changes in a 3D file:

- `position`: `point [x y z]`, `box [w h d]`, `sphere r` (inside), `shell r` (on its
  surface), `line [x1 y1 z1 x2 y2 z2]`, and `circle r` and `ring r`, which lie on
  the ground.
- `velocity`: `dir [x y z]` (default up) and `spread`, the cone's whole width in
  radians (no `dir`: every way), with `speed`; or `radial`, out from the emitter
  in 3D. There is no `angle`.
- `gravity n` pulls down, -y; `gravity` and `force` as lists are `[x y z]`.
  `orbit` turns particles about the vertical through the emitter, `noise` moves
  them in z too, and the command's `rot` is a yaw.
- Outputs: `circle` draws spheres and `rect` cubes (a `meshes` batch, turned by
  `rot`), `sprite` draws square billboards (`rot` and `facing` aren't drawn),
  and `line` and `trail` draw a `ribbon` each. All are unlit; `blend: add` makes
  them glow (docs/3d.md).
- `path` is `[t x y z ...]`, four numbers a point.
- 3D groups move and scale it, like any 3D command. 3D systems are worked out
  on the CPU (about 0.3 microseconds a particle); the GPU path is 2D only for
  now. Effect files play them with `vfx-play-3d` ([3D effects](vfx.md#3d-effects)).

### Quality

`vfx-quality` (0 to 1) is the share of particles drawn: each particle is kept or
dropped by its own hash, so lowering it thins an effect evenly and the same
particles stay. Set it in `config` (`graphics: {vfx-quality: 0.5}`) or with
`gay run --vfx-quality 0.5`; in the browser, `?vfx-quality=0.5`. Canvas
2D draws at most half (0.5) unless the page asks for more. `shot`, `movie`,
`vfx-strip` and tests draw everything (1) unless given `--vfx-quality`.

### Contact sheets

```bash
gay vfx-strip examples/games/sparks fire --out out/fire.png
```

draws the system at several ages side by side into one PNG, each cell labelled
with its age and its live particle count: a way to review an effect without
running the game. `--times 0,0.1,0.5,1` picks the ages, `--seed`, `--with
'{color: "#40a0ff"}'` and `--burst 40` set the play, and `--cell 160x160`,
`--cols 4` and `--origin X,Y` the layout.

### Limits in this version

Systems are formula only: no `collide`, no stepped particles, no particle
deaths reported to the game and no `defblock` blocks yet. A particle can't read
another one.

## Functions

| Function | What it does |
|---|---|
| `particle-system(src name)` | The system `name` from `src` (env, or a map with `"particles"`), in the stage form; an error that names the file when it is missing or `particle-check` finds errors (warnings don't stop it). |
| `particle-stages(sys)` | `sys` in the stage form: flat shorthand turned into stages, or a staged system with every stage there. |
| `particle-staged?(sys)` | True when `sys` has a stage key, false for flat shorthand. |
| `particle-check(sys)` | What is wrong, as a list of messages (`[]` when nothing): unknown blocks, a block in the wrong stage or not built yet, bad values and colours, undeclared params and attrs, `kill` without `rate-of`, nothing to draw, and the latch rule. Unknown keys are listed too, as warnings: messages that start with `warning: `, which the engine ignores. |
| `particle-check-with(sys known)` | The same, also checking names against `known`: `"animations"` (clips, such as `env.animations`), `"images"` (image names), `"particles"` (systems, for `on-death`) and `"live"` (more live params, such as an effect's). A key left out skips that check. |
| `particle-params(sys)` | The declared params, `{name {"value" v "live" bool}}`. |
| `particle-registry(particles animations)` | Every system in the stage form, ready to draw (the engine calls it): `anim` names resolved to their clips, unknown top-level keys left out and `particle-check`'s warnings under `"warnings"` (the engine prints them), or `{"error" why}` for a file `particle-check` finds errors in. |
| `check-warning?(msg)` | True when a message from `particle-check` or `vfx-check` is a warning (it starts with `warning: `). |
| `check-errors(msgs)`, `check-warnings(msgs)` | The errors (what stops a system or effect) or the warnings among check messages. |
| `particle-blocks` | The blocks each stage has in this version, `{stage [names]}`. |
