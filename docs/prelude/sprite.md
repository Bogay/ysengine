# sprite (`src/prelude/70-sprite.ys`)

Frame animation over the named regions of a sprite sheet. The sheet and its
atlas file are described in the README under "Sprite sheets"; this module only
picks which region to draw, so it stays pure.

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

- `anim-frame(anim t)`: the region showing at time `t`.
- `anim-index(anim t)`: its index in `frames`.
- `anim-length(anim)`: seconds for one pass.
- `anim-done?(anim t)`: true once a non-looping animation has finished.
- `anim-durations(anim)`: seconds per frame.

## Players

A player keeps the current animation and its time in the state:
`{"name" "run" "t" 0}`.

- `anim-play(player name)`: switch to an animation. If it is already playing,
  the player is returned unchanged, so you can call this every update. Pass
  `nil` to start a new player.
- `anim-step(player dt)`: advance its time.
- `anim-region(anims player)`: the region to draw, from a map of animations.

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
