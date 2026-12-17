# Visual effects

How a hit, an explosion or a torch is made in GAY Engine, from the particles up.
There are three layers, each a file a person, the editor and an agent all write
the same way:

1. **Particle files**, `particles/<name>.yaml`: how many particles, where they
   start, what happens to them and how they look, in stages of blocks (like
   Unity's VFX Graph or Unreal's Niagara without the node graph).
   Reference: [particle file](prelude/particle-file.md).
2. **Effect files**, `vfx/<name>.yaml`: a short timeline of cues (particles, a
   flipbook sprite, a sound, a shake, a flash, hitstop, slow-mo, a rumble, a
   post shader, other effects) that plays as one thing.
   Reference: [vfx](prelude/vfx.md).
3. **Game code**: `vfx-play` when something happens, `vfx-step` in `update`,
   `vfx-view` in `view`.

`examples/games/juice` uses all three; `examples/games/sparks` draws particle files directly.

## 1. A particle system

```yaml
# particles/sparks.yaml
format: 1
params:
  color: '#ffd24a'
init:
- velocity: {angle: 0, spread: 2.2, speed: [160, 380]}
- life: [0.25, 0.5]
- size: 3
- color: $color
update:
- drag: 4
- alpha-over-life: [1, 0]
output:
- line: {width: 3, stretch: 0.05, blend: add}
```

This one has no `spawn` blocks: the effect that plays it gives the burst. Check
how it looks without running the game:

```bash
gay vfx-strip examples/games/juice sparks --burst 14 --times 0,0.1,0.2,0.4 --out out/sparks.png
```

Particles are never stored. The engine works each one out from the system, the
play's seed and its age when it draws (on the GPU in a vertex shader where
there is one, else in Rust), so a burst of 2000 costs the game state nothing,
and with a GPU it costs the CPU next to nothing too.

## 2. An effect

```yaml
# vfx/bounce.yaml
format: 1
params:
  color: '#ffd24a'
cues:
- {t: 0, particles: sparks, burst: [10, 16], color: $color}
- {t: 0, shake: {px: 6, secs: 0.25}}
- {t: 0, hitstop: 0.05}
- {t: 0, rumble: {strong: 0.2, weak: 0.5, secs: 0.12}}
```

Cues at the same `t` happen together; later ones wait. Keys a `particles` cue
doesn't take itself (`color` here) are params of its system. `[10, 16]` is
picked once per play. A cue's number can also be keys over its own time, so a
sprite can swell and fade:

```yaml
- {t: 0, sprite: glow, blend: add, for: 0.4,
   scale: [{t: 0, v: 1}, {t: 0.4, v: 7, ease: out-quad}],
   alpha: [{t: 0, v: 0.8}, {t: 0.4, v: 0}]}
```

`events: [{t: 0.1, name: damage}]` hands names back to the game at those times,
the way timeline clips do. `vfx: other` plays a nested effect.

## 3. The game

```yaml
defn init(env):
  s =: vfx-init(start() env)                         # keep the files in the state
  vfx-play: s "trail" s.ball.x s.ball.y {"id" "trail" "layer" "under"}

defn update(s in):
  s =: juice-tick(s in.dt)                           # hitstop and slow-mo count down here
  # ... move things ...
  s =: vfx-move(s "trail" ball.x ball.y)             # the trail follows the ball
  s =: if(bounced vfx-play(s "bounce" ball.x ball.y {"rot" normal}) s)
  r =: vfx-step(s in.dt)                             # [s events effects]
  s =: reduce(on-vfx-event r.0 r.1)
  =>: apply(fx s r.2)                                # sounds and rumbles

defn world(s):                                      # inside the camera
  concat: grid() vfx-view(s "under") [ball(s)] vfx-view(s "world")

defn view(s):
  scene =: camera-view(s.cam W H world(s))
  juice-view: s W H concat([scene] hud(s) vfx-view(s "screen"))
```

A play's `layer` decides which `vfx-view` draws it: `world` (the default),
`screen`, or a name of the game's own, here `under` so the trail draws beneath
the ball and the sparks over it.

`rot` turns the whole effect: the sparks above fly along the wall's normal.
`vfx-stop(s id 0.3)` ends an effect gently: no new particles, the rest play out.

## Effects in scenes

A game with scene files can leave most of this to the scene. `examples/games/timeline`
does all three:

```yaml
# scenes/main.yaml: effects as looks
- id: torch
  parent: platform                 # a child: the flame rides with the platform
  pos: [-30, -14]
  look:
  - {rect: [4, 16], color: '#6b4f3a'}
  - {vfx: torch, at: [0, -8]}      # vfx/torch.yaml, looping
- id: glint
  parent: coin
  look: {particles: glint}         # one system as a look

# animations/slide.yaml: an effect from a clip event
events:
- {t: 1.0, name: bump, vfx: {name: dust, at: [40, 6]}}
```

```yaml
defn init(env):
  s =: vfx-init(hash-map("scenes" env.scenes "prefabs" env.prefabs "animations" env.animations) env)
  =>: fx-split(scene-spawn(s scene-file(s "main"))).0

defn update(s in):
  r =: scene-animate(juice-tick(s in.dt) in.dt)   # plays the clip events' effects
  f =: vfx-step(r.0 in.dt)                         # steps them
  =>: apply(fx f.0 f.2)

defn view(s): juice-view(s W H scene-draw(s))       # looks and effects, in z order
```

- **Looks** (`{vfx: name}`, `{particles: name}`) loop by themselves and need
  no code: `scene-animate` moves their clock and `scene-draw` draws them,
  posed with the entity, a child at its world pose. Only what draws is
  played (particles, sprites, nested effects): a looping look doesn't shake
  the screen or play sounds every pass. Each pass has its own seed, and the
  last pass's particles play out while the next one starts.
- **Clip events** with `vfx:` play the effect at the entity, turned and
  scaled with it, as `vfx-play` would; `follow: true` makes it move with the
  entity. They are ordinary instances in `s["vfx"]`, so `vfx-step` times
  them and returns their sounds, rumbles and events.
- **`follow`** works from code too: `vfx-play(s "aura" 0 -8 {"follow"
  "hero"})` plays at a point in the hero's own space and keeps it there.
  When the entity is removed, the effect stops spawning and its particles
  play out.
- **Draw order.** `scene-draw` draws the instances of the `world` layer
  among the looks, by their `z` (`vfx-play(... {"z" -1})` puts an explosion
  behind the level's looks); call `vfx-view(s "screen")` outside the camera
  for the `screen` layer and `post` cues.
- **Space.** A look has no path of its own, so a `space: world` system on a
  moving entity moves with it; for a trail, play the effect with `follow`
  (which samples its path) or use `space: local`.
- `vfx-init` is optional with scene files: `scene-spawn` adds the game's
  `vfx/` and `particles/` files to `s["vfx"]` when `scene-file` was given
  `env` (or a state that called `vfx-init`).

## What can change while it plays

An effect's `spawn` and `init` values (how many particles, how fast, what
colour they start) are fixed when it plays: every particle is worked out again
each frame, so changing one later would make them all jump. Params marked
`live: true` may change, with `vfx-param`, and only feed what `update` and
`output` read, such as a glow:

```yaml
# vfx/trail.yaml
params:
  glow: {value: 0.5, live: true}
cues:
- {t: 0, particles: trail, glow: $glow}
```
```yaml
s =: vfx-param(s "trail" "glow" if(slow-mo 1.2 0.5))
```

`vfx-check` and `particle-check` report a live param that reaches `spawn` or
`init`.

## Time

Effects run on game time: hitstop freezes them with the world, slow-mo slows
them. `clock: real` in the file (or in `vfx-play`) is for effects that should
not slow down, such as the flash that announces slow-mo. Turn games
(`tick-rate: 0`) tick at 60 a second while an effect plays and go back to turns
when it is done; `vfx-step` returns the `tick-rate` effects for that.

## Replays, rewind and online play

An effect instance is a few numbers in `s["vfx"]`: its name, place, time,
params and seed. Seeds come from a counter there, not from `roll`, so effects
never shift the game's own random numbers. Everything else is worked out from
the state when drawn, so recordings, `shot`, `movie`, F2 rewind, rejoins and
the desync check all see the same effects. `vfx-quality` (fewer particles on
slow machines) changes only pixels.

## Renderers

Desktop, WebGPU and WebGL2 draw everything, and work particles out on the GPU
(docs/performance.md, "Particles on the GPU"); pixels may differ between GPUs
by a fraction of a pixel, the state never does.

## Not yet

The editor edits systems as block cards and effects as cues on the Timeline
(docs/editor.md, "Assets and prefabs" and "Cues of an effect"). Particles that
collide, report their deaths to the
game or are stepped frame by frame are held until a game needs them; particles
the game logic reads stay on the [particle](prelude/particle.md) module.
