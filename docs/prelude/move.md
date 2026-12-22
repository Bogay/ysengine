# move: followers, springs, angles and steering

Motion helpers for cameras, UI, enemies and crowds: smooth followers, springs, angles
and steering. The ones that move something take its velocity and return the next value
and velocity, so both live in the state and replay the same way. They use only
arithmetic, `sqrt` and the [det](det.md) functions, so every machine agrees.
The code is in [`crates/gay-core/prelude/27-move.ys`](../../crates/gay-core/prelude/27-move.ys).

## Followers and springs

```yaml
defn update(s in):
  # The camera eases toward the player and never overshoots.
  p v =: v-smooth-damp(s.cam-pos s.player.pos s.cam-vel 0.25 in.dt)
  # The score pops: a bouncy spring toward 1.
  k kv =: spring-step(s.score-scale 1 s.score-vel 300 10 in.dt)
  =>: assoc(s "cam-pos" p "cam-vel" v "score-scale" k "score-vel" kv)
```

| Function | What it does |
|---|---|
| `smooth-damp(value target vel smooth-time dt)` | Move toward `target` like a critically damped spring: quick at first, slowing as it arrives, never past it. `smooth-time` is roughly how long it takes. Keep `vel` in the state (start at 0). Returns `[value vel]`. The same as Unity's `SmoothDamp`. |
| `v-smooth-damp(p target vel smooth-time dt)` | The same for `[x y]` points (`vel` is an `[x y]`). Returns `[point vel]`. |
| `spring-step(value target vel stiffness damping dt)` | Move a spring on by `dt`: `stiffness` is how hard it pulls, `damping` how fast the bounce dies (around `2 * sqrt(stiffness)` it stops without bouncing; less bounces). `dt` is split into steps of at most 1/120 s, so a slow frame or a low tick rate moves it the same way instead of blowing it up. Returns `[value vel]`. |
| `v-spring-step(p target vel stiffness damping dt)` | The same for points. |
| `v-approach(a b step)` | Point `a` moved toward `b` by at most `step` (the 2D `approach`). |
| `v-limit(v max)` | `v` shortened to at most `max` long. |

## Angles

| Function | What it does |
|---|---|
| `angle-diff(a b)` | The turn from `a` to `b` the short way round, in (-π, π]. |
| `angle-approach(a b step)` | `a` turned toward `b` by at most `step`, the short way. Turrets, ships, heads. |
| `angle-to(a b)` | The angle from point `a` to point `b` (0 is +x; y grows down, so π/2 points down). |

## Steering

Each `steer-*` returns the velocity something *wants*. `v-steer` turns its actual
velocity toward that by a limited amount per tick, so it curves instead of snapping.
Add several with `v-add` to mix behaviours.

```yaml
defn bat-step(s bat dt):
  want =: v-add(steer-arrive(bat.pos s.player.pos 90 40)
                steer-separate(bat.pos map(\(_.pos) s.bats) 24 60))
  vel =: v-steer(bat.vel want (300 * dt))
  =>: assoc(bat "vel" vel "pos" v-add(bat.pos v-scale(vel dt)))
```

| Function | What it does |
|---|---|
| `steer-seek(pos target speed)` | Straight at `target`. |
| `steer-flee(pos threat speed)` | Straight away from `threat`. |
| `steer-arrive(pos target speed radius)` | Toward `target`, slowing inside `radius` so it stops there. |
| `steer-separate(pos others radius speed)` | Away from the `others` (`[x y]` points) closer than `radius`, harder the closer they are, up to `speed`. Keeps a crowd from piling up. |
| `steer-wander(s heading turn)` | A heading that drifts by up to `turn` radians per call, using the state's seed. Returns `[heading s]`; move along `v-from-angle(heading speed)`. |
| `v-steer(vel desired max-change)` | `vel` turned toward `desired` by at most `max-change` (a maximum acceleration times `dt`). |
