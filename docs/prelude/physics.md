# physics: rigid bodies with Rapier

Rigid-body physics with [Rapier](https://rapier.rs), in 2D and 3D: bodies with
box, ball, capsule, polygon and line shapes, joints, ray casts, area queries and
a character mover for platformers. `examples/games/tumble` (2D) and `examples/games/dominoes` (3D)
show all of it.
The code is in
[`crates/gay-core/prelude/35-physics.ys`](../../crates/gay-core/prelude/35-physics.ys).

## How it fits the engine

`update` and `view` stay pure. The physics world lives in the engine, keyed by
the ids you give your bodies:

1. `init` or `update` returns `physics` effects (built by `phys-add`,
   `phys-impulse`, ...) with `fx(state effect...)`. The engine applies them right
   after the call, in order.
2. Before the next `update`, the engine steps the world by `input.dt` and puts
   what changed into `input.physics`.
3. `phys-sync(s in)`, first thing in `update`, folds that into your state under
   `"physics"`. From then on `phys-body(s id)` reads a body's position, rotation
   and velocity, in `update` and in `view`.

```yaml
defn init(env):
  world =: phys-world({"gravity" [0 900] "unit" 32})
  floor =: phys-add("floor" {"type" "fixed" "pos" [320 340] "shape" "box" "size" [640 20]})
  ball =: phys-add("ball" {"pos" [320 0] "shape" "ball" "radius" 12 "density" 0.002 "restitution" 0.6})
  =>: fx({"seed" env.seed} world floor ball)

defn update(s in):
  s =: phys-sync(s in)
  =>: if(in.pressed.space fx(s phys-impulse("ball" [0 -400])) s)

defn view(s):
  b =: phys-body(s "ball")
  =>: if(b vector(merge(phys-circle(b 12) {"color" "orange"})) [])
```

The world is a deterministic function of the effects and the `dt`s (Rapier runs
with its enhanced-determinism option), so a recording replays it exactly without
storing it, `shot` renders the same frames every time, and the browser build
gives the same numbers as the desktop. F2 time travel keeps world snapshots
next to the states it keeps, so stepping back puts the bodies back too. Online
lockstep games work the same way: every machine steps the same world, desktop
and browser players in one room included ([tested
combinations](../multiplayer.md#tested-combinations)). Hot
reload keeps the world, like the state. Restarting the game (calling `init`
again) starts with no world.

A world appears with the first `physics` effect. `phys-world` makes a new one,
dropping the old one; without it, the first body gets a 2D world with no gravity.

## The world

`phys-world(opts)`:

| Key | Default | Meaning |
|---|---|---|
| `dim` | `2` | `2` or `3` |
| `gravity` | none | `[x y]` or `[x y z]`. The canvas's y grows down, so 2D gravity is usually `[0 900]`. |
| `unit` | `1` | how long a typical object is, in your units. Rapier's tolerances scale with it, so a pixel game sets it to about the size of its sprites (say 32); a 3D game in metres keeps 1. |
| `iterations` | `4` | solver iterations: more is stiffer (stacks, chains) and slower. |
| `time` | `1` | how fast its clock runs; see [Time](#time-slow-motion-stop-freeze). |
| `up` | against gravity | which way is up for `phys-move` (characters). |

## Time: slow motion, stop, freeze

The world's clock can run slower than the game's, or stop:

| Function | What it does |
| --- | --- |
| `phys-time(scale)` | The effect that makes each step `input.dt * scale` from now on. `1` is normal, `0.2` slow motion, `0` stops every body in place. `phys-world` takes the same as `"time"`. |
| `phys-freeze(ids)` | The effect that stops only those bodies (an id or a list) where they are, in the air or mid-spin, while the rest of the world goes on. A frozen body is a wall to the others. |
| `phys-thaw(ids)` | The effect that lets them go with the velocity they had, plus the kicks they took while frozen. |
| `phys-freeze-all(except)` | The effect that freezes every body but the ids in `except` (the player and what they carry): a time stop the player walks through. |
| `phys-thaw-all()` | The effect that thaws them all. |

Characters follow `phys-time` too: a `phys-move` while time stands still doesn't move them, and in
slow motion they go as far as you tell them (scale `by` yourself to slow them too). Kicks a frozen
body takes (`phys-impulse`, as if at its centre), and the `vel`, `spin` or `type` a `phys-set`
gives it, wait for the thaw; forces are dropped.

Only dynamic and kinematic bodies freeze. All of it is an effect, so recordings, F2 time
travel and online games stay in step.

```yaml
defn update(s in):
  s =: phys-sync(s in)
  =>:
    cond:
      in.pressed.t: fx(assoc(s "stopped" true) phys-freeze-all(["player"]))
      in.released.t: fx(assoc(s "stopped" false) phys-thaw-all())
      else: s
```

## Snapshots and rewind

| Function | What it does |
| --- | --- |
| `phys-snapshot(name)` | The effect that keeps a copy of the whole world. Snapshots go with the world through F2 time travel. |
| `phys-restore(name)` | The effect that puts it back in the next step (bodies added since are reported gone, removed ones come back). |
| `phys-forget(name)` | The effect that drops it. |
| `phys-record(seconds)` | The effect that starts keeping the last `seconds` of motion (`0` stops). |
| `phys-rewind(seconds [speed])` | The effect that plays the world backwards, bodies flying back along the paths they took, and lands on the world as it was that long ago (to the nearest quarter second), from where it goes on exactly as it did the first time. `speed` `2` plays back twice as fast as it happened. |

While a rewind plays the world does not step, its `phys-move`s are dropped and changes
made to it are lost when it lands. `phys-rewinding?(s)` is true meanwhile
(`phys-rewind-left(s)` gives the seconds to go), and `phys-rewound?(s)` on the update it lands.

A recording keeps, per step, where the bodies that moved were, plus a copy of the world every
quarter second: about 30 bytes per moving body per step, so 2,000 tumbling bodies over 3
seconds take about 11 MB.

```yaml
defn init(env):
  =>: fx({} phys-world({"dim" 3 "gravity" [0 -9.8 0]}) phys-record(4))

defn update(s in):
  s =: phys-sync(s in)
  =>: if(in.pressed.b fx(s phys-rewind(3 2)) s)
```

## Bodies

`phys-add(id opts)` adds a body, or replaces the body with that id. An id is any
string or number. Options:

| Key | Meaning |
|---|---|
| `type` | `dynamic` (default: moved by forces), `fixed` (never moves), `kinematic` (moved by its `vel`, pushes others, nothing pushes it), `character` (moved with `phys-move`) |
| `pos`, `rot` | where it starts. `rot` is radians in 2D; in 3D a number (yaw), `[x y z]` radians (applied y, then x, then z, as `mesh` does) or a quaternion `[x y z w]` |
| `vel`, `spin` | starting velocity; spin is radians per second (3D: `[x y z]`) |
| `damping`, `angular-damping` | slow it down over time |
| `gravity-scale` | `0` floats, `2` falls twice as fast |
| `lock-rotation` | `true`: never turns (a player box that should stay upright) |
| `ccd` | `true`: continuous collision, so a fast small body can't pass through thin walls |
| `can-sleep` | `false` keeps it simulated when it comes to rest |
| `one-way` | `up`: a platform solid only from above (against `up`, see `world`): things land on it and jump up through it from below or the side; characters too. Put it on a thin `fixed` or `kinematic` box. |

and the shape, in the same map:

| 2D shape | Fields |
|---|---|
| `box` (default) | `size: [w h]` (the full size, centred on `pos`), `round` (corner radius) |
| `ball` | `radius` |
| `capsule` | `radius`, `height` (end to end, upright) |
| `poly` | `points: [[x y] ...]` around the body's origin; the convex hull is used |
| `line` | `points`, a chain of segments for terrain; `loop: true` closes it. Use it on fixed bodies. |

| 3D shape | Fields |
|---|---|
| `box` (default) | `size: [w h d]`, `round` |
| `ball` | `radius` |
| `capsule`, `cylinder`, `cone` | `radius`, `height` (along y) |
| `hull` | `points: [[x y z] ...]`, convex hull (or `positions: [x y z ...]`, flat) |
| `mesh` | `points` and `faces: [[i j k] ...]` (triangles), for fixed level geometry; or flat `positions` and `indices` as `mesh-make` takes them, so a mesh pick's [`geometry`](../3d.md#a-meshs-triangles) goes in with `merge` |

and the material:

| Key | Default | Meaning |
|---|---|---|
| `density` | `1` | mass is density times area (2D) or volume (3D), in your units |
| `mass` | | sets the mass directly instead |
| `friction` | `0.5` | |
| `restitution` (or `bounce`) | `0` | `1` bounces back as high |
| `sensor` | `false` | detects overlaps (contacts) but nothing collides with it |
| `pack` | none | a name: the body is reported with the others in that pack as flat lists, not by itself (see [Many bodies: packs](#many-bodies-packs)) |
| `layers`, `mask` | all | collision layers 0-31: two shapes collide when each one's `layers` meets the other's `mask` |

A body with several shapes lists them in `shapes`; each entry is a shape map
with an optional `offset` (`[x y]` from the body's origin) and `angle`, and takes
the body's material where it names none:

```yaml
cart =: phys-add("cart" {"pos" [100 100] "shapes" [{"size" [60 10]}
          {"shape" "ball" "radius" 8 "offset" [-22 8]} {"shape" "ball" "radius" 8 "offset" [22 8]}]})
```

A body with no shape at all is allowed (a joint anchor, say).

A tilemap's solid tiles become fixed boxes with
[`tilemap-colliders`](tilemap.md#physics-bodies-for-the-solid-tiles), which joins
runs of tiles into as few bodies as it can.

### Changing bodies

| Helper | Does |
|---|---|
| `phys-set(id opts)` | change `pos`, `rot`, `vel`, `spin`, `type`, `damping`, `angular-damping`, `gravity-scale`, `enabled` (false takes it out of the world for now), `sleep` (true/false) |
| `phys-impulse(id v)` | an instant kick (mass times change in velocity) |
| `phys-force(id v)` | a force for the next step only; send it every update to keep pushing |
| `phys-spin(id t)` | an angular kick |
| `phys-remove(id)` | remove it (and its joints); `{"physics" "remove" "ids" [...]}` removes several |

`phys-impulse` and `phys-force` are `{"physics" "push" ...}` effects, which can
also take `"at"` (a world point, so the kick also turns the body) and `"torque"`.

Masses come from density times area, so in a pixel world a 32x32 box with the
default density weighs 1024. Either use small densities (the samples use 0.002)
or change velocities with `phys-set` instead of impulses.

## Reading bodies

After `phys-sync`, the state holds `"physics"` and these read it:

| Function | What it does |
| --- | --- |
| `phys-body(s id)` | In 2D `{"x" "y" "rot" "vx" "vy" "spin"}`, in 3D `{"pos" [x y z] "rot" [qx qy qz qw] "vel" [..] "spin" [..]}`, or nil. A 3D body draws as `{"mesh" "cube" "pos" b.pos "rot" b.rot}`. |
| `phys-bodies(s)` | Every body, `{id body}`. |
| `phys-touched(s id)` | The bodies that started touching `id` during the last step; `phys-parted(s id)`: the ones that stopped. `phys-touched?(s a b)`. Sensors count, so a sensor body is a trigger zone. |
| `phys-grounded?(s id)` | Whether the last `phys-move` of that character ended on the ground. |
| `phys-touching(s id)` | What that character touched after its last `phys-move`, `{"down" "up" "left" "right"}` (booleans; `down` is the same as `phys-grounded?`, `up` a ceiling, `left` and `right` a wall on the -x and +x sides). A ceiling is as flat as a floor can be (`"slope"`); a wall is steeper, so a crate that leans is a wall. |
| `phys-ground(s id)` | The id of the body that character stands on, or nil. |

`input.physics` only carries the bodies that moved, so a body at rest keeps its
last values in the state. Fixed bodies are reported once, when they are added.

For drawing 2D bodies: `phys-rect(b w h)` is a `rect` command centred on the
body and turned with it, `phys-circle(b r)` a circle, and `phys-spoke(b r)` a
line from the centre that shows a ball rolling. Merge in `"color"` and the rest.
The engine does not tell you a body's shape: keep what you need to draw it in
your state when you add it. `examples/games/tumble` keeps each body's `look` on its
entity (from its scene file, or added when a crate is dropped); `scene-draw`
draws looks like these for you.

## Joints

`phys-joint(id a b opts)` joins bodies `a` and `b`. Anchors are points in each
body's own frame (`anchor-a` on a, `anchor-b` on b, both default to the
origin); the joint pulls them together. Jointed bodies don't collide with each
other unless `collide: true`.

| `kind` | Fields |
|---|---|
| `hinge` (default) | turns freely around the anchor. `limits: [lo hi]` in radians, a motor (below). 3D: `axis` (default `[0 1 0]`) |
| `fixed` | glues the two together, turned as they are when joined |
| `slider` | moves only along `axis`; `limits` in units, a motor |
| `rope` | keeps the anchors at most `length` apart |
| `spring` | pulls toward `length` apart with `stiffness` (100) and `damping` (1) |
| `ball` | 3D only: turns any way around the anchor |

Motors (hinge and slider): `motor-speed` drives toward a speed, `motor-target`
toward a position (with `motor-stiffness`, default 100), `motor-damping`
(default 1), and `motor-force` caps the force.

`phys-unjoint(id)` removes a joint.

### Joints that break

`break-force` (newtons: mass times units per second squared) and `break-torque` make a joint
break when it holds more than that in a step. It is removed, and on the next update
`phys-broken(s)` lists its id (`phys-broke?(s id)` for one). A weld holding a 1 kg box
under gravity 10 holds 10; give it `break-force` 30 and it holds three such boxes, and
breaks when a fourth lands on them, or when something hits it hard. The force is the one the
joint holds at the end of the step, so a sharp blow counts as much as it pushes then. A
rewind (or `phys-restore`) to before a joint broke brings it back.

```yaml
# A wall of welded bricks that a hard hit knocks apart:
fx: s phys-joint("w-3-4" "b3" "b4" {"kind" "fixed" "anchor-a" [0 0.5 0] "anchor-b" [0 -0.5 0] "break-force" 400})
```

## Force fields

A field pushes every dynamic body in its reach, every step, in Rust: a black hole, a
tornado, a gust. `phys-field(id kind opts)` starts one; sent again with the same id it
changes only the keys given (`phys-field-set(id opts)` moves one without naming its kind),
and `phys-field-off(id)` stops it.

| `kind` | Pushes |
|---|---|
| `pull` | toward `at` (negative `strength` pushes away: a blast) |
| `swirl` | around an `axis` through `at` (3D: default the world's up; 2D: +x turns toward +y, negative turns the other way). `in` draws bodies toward the axis, `lift` raises them along it, `height` limits how far up it reaches |
| `wind` | along `dir`, everywhere or within `radius` of `at` |

`strength` (and `in`, `lift`) is an acceleration, units per second squared, so heavy and
light bodies move alike; gravity 10 against a `lift` of 14 raises them. With a `radius`, the
push fades from full in the middle (the axis, for a swirl) to nothing at the edge:
`falloff` is `linear` (default), `smooth` or `none`. `drag` (per second) slows the bodies
in reach, which keeps a swirl from flinging them out or a pull from shooting them through.
`layers` limits it to bodies with a collider in those layers. `life` (seconds) ends it, and
on the next update `phys-spent(s)` lists its id (`phys-spent?(s id)` for one); `grow` and
`fade` (seconds) ramp it in and out. Its clock is the world's: `phys-time` slows and stops
it too, and a rewind or `phys-restore` to before it started takes it away.

```yaml
# A black hole for four seconds that drags in the bricks of a tower, and a tornado:
fx: s phys-field("hole" "pull" {"at" [0 3 0] "radius" 12 "strength" 40 "drag" 1 "life" 4 "fade" 1})
fx: s phys-field("twister" "swirl" {"at" [5 0 0] "radius" 4 "strength" 25 "in" 8 "lift" 16 "height" 10 "drag" 0.5})
```

## Many bodies: packs

Each moving body costs YS a map in `phys-sync` and a draw command in `view`. With hundreds or
thousands of bodies (the bricks of a wall, rubble, a pile of crates) that is most of an
update. Give such bodies a `pack` name and they stop coming one by one: `phys-body` doesn't
know them. Instead `phys-pack(s name)` gives the whole pack as flat lists, in the order the
bodies were added:

- 3D: `{"pos" [x y z ...] "rot" [qx qy qz qw ...] "ids" [...]}`, three numbers and a
  quaternion per body.
- 2D: `{"pos" [x y ...] "rot" [angle ...] "ids" [...]}`.

`phys-pack-meshes(s name cmd)` draws a 3D pack as one `meshes` batch (docs/3d.md, "Many
objects"): `cmd` names the mesh and its shared `scale`, `color` and so on, and the pack
gives every copy its place and turn. YS does nothing per body, so the cost of a pack is the
physics step and the numbers it sends.

```yaml
# 2,000 crates, added once with "pack" "crates", drawn with one command:
view: phys-pack-meshes(s "crates" {"mesh" "crate" "scale" [0.8 0.8 0.8]})
```

The pack is sent only on updates where one of its bodies moved (all of it then), and not
while they all sleep. Its `ids` come again only when bodies join or leave it, and an emptied
pack goes away. Removing, freezing, kicking and jointing a packed body work by id as for
any other. Measured with 2,000 boxes falling onto a floor (desktop, no GPU): 9.0 ms per
update drawn body by body, 4.7 ms as a pack, the same picture.

## Queries

A query is answered after the next step, in the next `update`, under the id you give it:

| Function | What it does |
| --- | --- |
| `phys-ray(id from to [opts])` | The effect that finds the first body on the segment. `phys-hit(s id)` is then `{"body" id "point" [..] "normal" [..] "dist" d}`, or nil. |
| `phys-area(id opts)` | The effect that finds the bodies overlapping a shape (the same shape fields as bodies, plus `pos` and `rot`). `phys-area-hits(s id)` lists them. |

Both skip sensors unless `"sensors" true`, and skip the bodies in `"exclude" [id ...]`.
To check something every update, ask every update; the answer is one step behind.

## Characters

A `character` body is moved by you, not by forces: `phys-move(id v)` or
`phys-move(id v opts)` moves it by `v` this update (so `v` is a velocity times
`in.dt`), sliding along walls and floors instead of stopping, and walking up
and down slopes. `phys-grounded?(s id)` then says whether it stands on
something. Gravity and jumping are yours to add, which keeps them easy to tune:

```yaml
defn hero-move(s in):
  ground =: phys-grounded?(s "hero")
  vy =: if((ground && (s.vy > 0)) 60 s.vy)            # stay pressed to the floor
  vy =: if((ground && in.pressed.space) -430 vy)      # jump
  vy =: min((vy + (900 * in.dt)) 700)                 # fall
  step =: vector((input-axis(in.keys "left" "right") * 150 * in.dt) (vy * in.dt))
  =>: fx(assoc(s "vy" vy) phys-move("hero" step {"push" 2}))
```

Options: `slope` (the steepest floor it walks on, radians, default 0.8), `snap`
(how far it drops to stay on the ground when walking down; `false` turns it off;
default a fifth of its height) and `push` (its mass: with it, it shoves dynamic
bodies it walks into). Characters push dynamic bodies in the step either way,
like kinematic bodies do; `push` adds a shove for the ones it runs into while moving.

`ride: true` adds the motion of the body it stands on (a `kinematic` lift moving by its
`vel`) after the move, so it travels with a moving platform, and a rising lift carries it
up even while the move presses it down onto the floor as above. A character that something
moved into since its last move (a lift rising under it without `ride`, a platform sliding
against it) is first pushed back out. After the move,
`phys-touching(s id)` tells whether it hit a ceiling (`up`) or a wall (`left`, `right`), and
`phys-ground(s id)` which body is under it, so a jump can stop under a ceiling without comparing
positions. A `one-way: up` platform counts as ground only when it comes down onto it from above.

## Effects reference

The helpers build these maps; you can also write them by hand:

```text
{"physics" "world" "dim" 2 "gravity" [0 900] "unit" 32}
{"physics" "add" "id" ID ...body options...}
{"physics" "set" "id" ID ...}
{"physics" "push" "id" ID "impulse" V "force" V "at" P "spin" T "torque" T}
{"physics" "remove" "id" ID}           or "ids" [ID ...]
{"physics" "joint" "id" ID "a" A "b" B ... "break-force" F "break-torque" T}   a broken joint: input.physics.broken [ID ...]
{"physics" "unjoint" "id" ID}
{"physics" "move" "id" ID "by" V ...}     ... "slope" "snap" "push" "ride"; the answer: input.physics.moves rows [id down up left right ground]
{"physics" "ray" "id" Q "from" P "to" P ...}
{"physics" "area" "id" Q ...shape... "pos" P}
{"physics" "time" "scale" S}           step by dt * S (0 stops)
{"physics" "field" "id" F "kind" K ...}     K: pull, swirl, wind; "off" true stops it; spent: input.physics.spent [F ...]
{"physics" "freeze" "ids" [ID ...]}    or "id" ID, or "all" true "except" [ID ...]; "on" false thaws
{"physics" "snapshot" "name" N}        also "restore", "forget"
{"physics" "record" "seconds" S}       0 stops
{"physics" "rewind" "seconds" S "speed" K}   input.physics.rewind: seconds left, then "done"
input.physics.packs: {name {"pos" [...] "rot" [...] "ids" [...]}}   packed bodies (ids only when they change)
{"physics" "clear"}                    drop the world
```

A malformed effect prints a message (`physics: no body 9 in {...}`) and the rest still apply.

`input.physics` itself is compact (lists, not maps, to keep it cheap to parse);
`crates/gay-physics/src/lib.rs` documents it. `phys-sync` is the way to read it.

## In the browser

The browser engine runs the same Rust code, compiled to wasm in `web/physics`:

```bash
scripts/build-web.sh physics     # writes web/physics/pkg (needs wasm32 and wasm-bindgen-cli)
```

`gay bundle --web` and `web/build-artifact.sh` include it when it is
built. Without it, a game that returns a `physics` effect stops with an error
in the browser.
