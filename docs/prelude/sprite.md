# sprite: frame animation over a sprite sheet

Frame animation over the named regions of a sprite sheet. The sheet and its
atlas file are described in [Sprite sheets](../drawing.md#sprite-sheets); this module only
picks which region to draw, so it stays pure.
The code is in [`crates/gay-core/prelude/70-sprite.ys`](../../crates/gay-core/prelude/70-sprite.ys).

## Animations

An animation is a map:

```yaml
ANIMS =::
  idle: {frames: [idle], fps: 1}
  run:  {frames: [run-1, run-2, run-3, run-4], fps: 10}
  hit:  {frames: [hit-1, hit-2], durations: [0.05, 0.3], loop: false}
```

- `frames`: region names, in order.
- `fps` (default 10), or `durations`: seconds per frame, one per frame.
- `loop` (default true). A non-looping animation holds its last frame.

Time is whatever you step it by: seconds of game time (`input.dt`), or 1 per
turn in a turn-based game.

## Clip files

Clips can also live in their own files, one clip per file:
`animations/<name>.yaml` in the game folder (`.yml` works too). `init` gets
them as `env.animations`, a map of `{name: clip}` that works wherever a map of
animations does, and the [scene](scene.md) module lets an entity's look play
one by name. Code-defined maps keep working, and the two mix with `merge`.

```yaml
# animations/run.yaml
sheet: hero                         # optional: the sprite sheet it draws from
frames: [run-1, run-2, run-3, run-4]
fps: 10
```

```yaml
# animations/hit.yaml
sheet: hero
frames: [hit-1, hit-2]
durations: [0.05, 0.3]
loop: false
```

The format, version 1. These keys are read; their meaning won't change:

| Key | Value | Default |
|---|---|---|
| `frames` | Region names of the sheet's atlas, in order. Required, not empty. | |
| `fps` | Frames per second, above 0. | 10 |
| `durations` | Seconds per frame (or turns), one number above 0 per frame. Use this or `fps`, not both. | |
| `loop` | `true` wraps around; `false` holds the last frame. | `true` |
| `format` | The file format (see [stability](../stability.md#file-formats)); a newer one than the engine reads is refused by name. | 1 |
| `sheet` | The sprite (`assets/<sheet>.png`) the regions belong to. A look that names a `sprite` uses its own; tools use this one to preview the clip. | |

Other keys are passed through as they are and ignored here, so a file can
carry data for tools or later features. [Timeline](timeline.md) clips live in the
same folder, with `tracks` in place of `frames`. New keys this module reads
are optional, with defaults that keep today's behaviour.

While `run` is going, a saved clip file reaches the game in
`input.scene-edit` under `"animations"` (see [Scene files](../game-api.md#scene-files)), and
the scene module's default `scene-edited` refreshes `s["animations"]` and the
clips its spawned files use, so the change shows at once. The browser reads
the same files.

| Function | What it does |
| --- | --- |
| `anim-clip(anims name)` | The clip called `name`, or an error that lists the clips there. |
| `anim-check(clip)` | What is wrong with a clip, as a vector of messages (`[]` when nothing is). Scene files run it on every clip their looks name. |

```yaml
defn init(env)::
  animations:: env.animations       # or merge(env.animations ANIMS)
  anim: {name: idle, t: 0}

defn view(s)::
- sprite: hero
  region:: anim-region(s.animations s.anim)
```

| Function | What it does |
| --- | --- |
| `anim-frame(anim t)` | The region showing at time `t`. |
| `anim-index(anim t)` | Its index in `frames`. |
| `anim-length(anim)` | Seconds for one pass. |
| `anim-done?(anim t)` | True once a non-looping animation has finished. |
| `anim-durations(anim)` | Seconds per frame. |

## Players

A player keeps the current animation and its time in the state:
`{"name" "run" "t" 0}`.

| Function | What it does |
| --- | --- |
| `anim-play(player name)` | Switch to an animation. If it is already playing, the player is returned unchanged, so you can call this every update. Pass `nil` to start a new player. |
| `anim-step(player dt)` | Advance its time. |
| `anim-region(anims player)` | The region to draw, from a map of animations (code-defined, or `env.animations`). `anim-play` and `anim-region` also read a scene entity's player, which names its clip `clip`. |

```yaml
defn update(s in):
  name =: if((dx == 0) 'idle' 'run')
  merge s::
    anim:: anim-step(anim-play(s.anim name) in.dt)

defn view(s)::
- sprite: hero
  region:: anim-region(ANIMS s.anim)
  x:: s.x
  y:: s.y
  flip-x:: s.facing < 0
```
