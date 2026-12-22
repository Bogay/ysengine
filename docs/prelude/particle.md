# particle: emitters kept in the game state

Particle emitters kept in your state. An emitter is a plain map: its
settings, its own `"seed"`, and its live particles under `"parts"`. Nothing
reads the clock, so a recording or a `shot` run gives the same particles every
time. The `examples/games/sparks` sample has a fountain, a fire and fireworks.
The code is in
[`crates/gay-core/prelude/55-particle.ys`](../../crates/gay-core/prelude/55-particle.ys).

Particle systems can also be files, `particles/<name>.yaml`, in stages of
blocks; their settings may be this module's flat settings as shorthand. See
[particle file](particle-file.md).

## Using it

```yaml
defn init(env)::
  sparks:: particle-emitter({"x" 320 "y" 400 "rate" 40 "spread" 0.6 "gravity" 200})
  boom:: particle-emitter({"speed" [40, 160] "drag" 1.5 "seed" 7})

defn update(s in):
  s =: if(hit assoc(s "boom" particle-burst-at(s.boom ex ey 40)) s)
  merge s::
    sparks:: particle-step(particle-move(s.sparks s.player.x s.player.y) in.dt)
    boom:: particle-step(s.boom in.dt)

defn view(s):
  concat: world(s) particle-view(s.sparks) particle-view(s.boom)
```

Call `particle-step` once per update for each emitter. One emitter can serve
every explosion of one kind: `particle-burst-at` puts new particles anywhere,
and they live on their own from then on. Particles are in world space, so
their draw commands go inside `camera-view` like the rest of the world.

## Settings

Anything left out takes its default. A "range" is a number or `[lo hi]`; each
particle picks its own value in it. "Stops" are a single value or a list that
runs evenly over each particle's life.

| Key | Default | Meaning |
|---|---|---|
| `x`, `y` | `0` | where new particles start |
| `rate` | `0` | particles per second while `on` (0: bursts only) |
| `on` | `true` | steady emission on or off |
| `duration` | `nil` | stop emitting after this many seconds (nil: never) |
| `angle` | `-pi/2` (up) | direction, in radians (0 is +x, y grows down) |
| `spread` | `2pi` (all round) | width of the cone around `angle`, in radians |
| `speed` | `[40, 80]` | range, pixels per second |
| `gravity` | `0` | pixels per second², down; or `[gx gy]` |
| `drag` | `0` | slows particles by `exp(-drag)` per second |
| `life` | `[0.5, 1]` | range, seconds |
| `size` | `[4, 0]` | stops, diameter in pixels; a particle at size 0 isn't drawn |
| `color` | `['#ffffff', '#ffffff00']` | stops, any colour the engine draws; alpha fades too |
| `shape` | `circle` | `circle` or `rect` |
| `sprite` | `nil` | an image name: each particle draws as `assets/<name>.png`, `size` wide and high, centred on it (one `sprites` batch), tinted and faded by `color` |
| `blend` | `nil` | `add` draws the particles additively (glows, fire, sparks); nil or `alpha` is normal |
| `area` | `[0, 0]` | `[w h]` of a box around `x`, `y` that particles start in |
| `max` | `300` | the oldest particles go first past this many |
| `seed` | `1` | the emitter's own random seed; give each emitter its own |

## Functions

| Function | What it does |
|---|---|
| `particle-emitter(settings)` | A new emitter with those settings. |
| `particle-step(em dt)` | Moves and ages the particles, drops dead ones, and emits `rate * dt` new ones. |
| `particle-burst(em n)` | `n` new particles at the emitter. |
| `particle-burst-at(em x y n)` | `n` new particles at `(x, y)`; the emitter stays put. |
| `particle-move(em x y)` | Moves the emitter. Live particles keep going. |
| `particle-emitting(em on)` | Turns steady emission on or off. |
| `particle-restart(em)` | Starts a timed (`duration`) emitter over. |
| `particle-count(em)` | How many particles are alive. |
| `particle-done?(em)` | True when nothing is alive and nothing more will come on its own. |
| `particle-view(em)` | Draw commands for the live particles, oldest first: one `circles` (or `rects`, or `sprites`) batch with a `colors` entry (`[r g b a]`) per particle, or none when nothing is alive. |

Settings are plain keys, so `assoc(em "rate" 0)` or `assoc(em "color" ...)`
change an emitter on the fly. They are read again when drawing, so one
emitter's particles can be drawn twice with a different look, such as a soft
additive glow under the sparks:

```yaml
fire-glow =::
  sprite: glow
  blend: add
  size: [56, 20]
  color: ['#ff9a3d48', '#e2321c00']

defn view(s):
  concat: particle-view(merge(s.fire fire-glow)) particle-view(s.fire)
```

## Cost

Each particle is a vector `[x y vx vy age life]`. The whole state crosses
the engine's JSON boundary every tick, and that is where nearly all the time
goes: about 0.1 ms per live particle per tick (measured on libys 0.3.7, before 0.3.0), against
0.001 ms for the stepping itself. A few hundred live particles across all
emitters fit in a 60 Hz tick; use `max` to keep it there.
