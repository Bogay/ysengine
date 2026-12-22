# Physics

Rigid bodies with [Rapier](https://rapier.rs), in 2D or 3D: boxes, balls, capsules, polygons and
line terrain, joints (hinges, sliders, ropes, springs, welds; any of them can break past a force),
ray casts, area queries and a character mover for platformers. The world lives in the engine, keyed
by ids you choose; `physics` effects change it, and each `update` gets what moved as `input.physics`
(thousands of bodies can come as packed flat lists instead, drawn as one batch):

```yaml
defn init(env):
  world =: phys-world({"gravity" [0 900] "unit" 32})
  floor =: phys-add("floor" {"type" "fixed" "pos" [320 340] "shape" "box" "size" [640 20]})
  ball =: phys-add("ball" {"pos" [320 0] "shape" "ball" "radius" 12 "density" 0.002})
  =>: fx({"seed" env.seed} world floor ball)

defn update(s in):
  s =: phys-sync(s in)                  # input.physics into the state
  =>: if(in.pressed.space fx(s phys-impulse("ball" [0 -400])) s)

defn view(s):
  b =: phys-body(s "ball")              # {"x" "y" "rot" "vx" "vy" "spin"}
  =>: if(b vector(phys-circle(b 12)) [])
```

- The engine applies a call's `physics` effects right after it, then steps the world by
  `input.dt` before the next `update`. Queries (rays, areas) are answered in that next update.
- The world is a deterministic function of the effects and the `dt`s (Rapier's
  enhanced-determinism), so recordings, `shot`, `gay test` and the browser give the same bodies,
  and F2 time travel restores the world with the state. A test can step it with `test-step`
  (see [testing](testing.md#physics)).
- Its clock can slow down or stop (`phys-time`), and single bodies can be frozen in place and
  thawed with the velocity they had (`phys-freeze`, `phys-freeze-all`): see
  [Time](prelude/physics.md#time-slow-motion-stop-freeze). It can keep named snapshots and play
  its last seconds backwards (`phys-snapshot`, `phys-record`, `phys-rewind`): see
  [Snapshots and rewind](prelude/physics.md#snapshots-and-rewind).
- Force fields (`phys-field`: pull, swirl, wind) push every body in their reach each step,
  in Rust: see [Force fields](prelude/physics.md#force-fields).
- The [physics](prelude/physics.md) prelude module has the helpers and every option.
  `examples/games/tumble` (2D) and `examples/games/dominoes` (3D) use them.
- In the browser the same Rust code runs as wasm: build it with `scripts/build-web.sh physics`.
