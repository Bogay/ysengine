# ik: point arms, legs and tails at a target

Inverse kinematics: say where the end of an arm, a leg, a tail or a crane
should be, and get the angles of its bones. Two-bone IK solves an arm or a leg
exactly, with the elbow or knee on the side you pick; FABRIK moves a longer chain.
`scene-ik` poses [parent and child entities](scene.md#parent-and-child-entities)
with either, so a rig made in a scene or a prefab reaches for the mouse in one line.
Those work in 2D; [`ik-two-bone-3d`](#two-bones-in-3d) is the arm or the leg of a 3D model.
The code is in [`crates/gay-core/prelude/47-ik.ys`](../../crates/gay-core/prelude/47-ik.ys).

Angles are radians, 0 along +x and growing clockwise on screen (y grows down), the
same as `rot`. The module uses only arithmetic, `sqrt` and [det](det.md) trig, so
every machine gets the same bits: it is safe in rollback and lockstep games.

## Posing entities

Build the limb as a chain of children, each one sitting where the bone before it
ends, then call `scene-ik` from the root joint to the tip every tick:

```yaml
# scenes/yard.yaml: each joint draws the bone that runs to its child.
- {id: hero, pos: [200, 200], look: {rect: [20, 40]}}
- id: shoulder                   # the upper arm, 26 long
  parent: hero
  pos: [0, -12]
  look: {poly: [[0, -3], [26, -3], [26, 3], [0, 3]]}
- id: forearm                    # sits at the elbow, 22 long
  parent: shoulder
  pos: [26, 0]
  look: {poly: [[0, -2], [22, -2], [22, 2], [0, 2]]}
- {id: hand, parent: forearm, pos: [22, 0], look: {circle: 4}}
```

```yaml
defn update(s in):
  mouse =: vector(in.mouse.x in.mouse.y)
  # The hand reaches for the mouse; the elbow bends down (bend -1: up).
  =>: scene-ik(s ["shoulder" "forearm" "hand"] mouse {"bend" 1})
```

| Function | What it does |
|---|---|
| `scene-ik(s ids target opts)` | Turns the entities in `ids` (the root joint first, the tip last, each a child of the one before) so the tip reaches `target`, a world point. Returns the state. Two ids aim one bone (a turret at the mouse), three use `ik-two-bone`, more use `ik-chain` starting from the current pose. `opts` (optional): `"bend"` 1 or -1 for three ids, `"iterations"` and `"tol"` for longer chains. |

- **Bones come from the scene.** A bone runs from a joint to where its child sits,
  so its length and its angle at rest are the child's local `pos`. A forearm
  drawn pointing down (`pos: [0, 30]`) works as well as one along +x.
- **Only `rot` changes.** Each joint gets the local `rot` that points its bone
  the right way (written with `scene-set-world`), so the root joint still moves
  and turns with its own parent, and the tip keeps its own `rot`.
- **What wins.** `scene-ik` reads the posed scene (bodies, timeline clips), so call
  it after anything that moves the parent. A timeline track or a tween on a
  joint's `rot` is applied on top when drawing and wins over the IK, so keep
  aim clips on other entities. A joint with `inherit` leaving out `rot`, or a
  negative or uneven `scale`, doesn't follow its parent's turn, and the tip
  misses.
- **Out of reach**, the limb points straight at the target. A chain whose ids
  aren't parent and child in that order is an error naming the pair.

## Two bones

```yaml
r =: ik-two-bone(shoulder mouse 26 22 1)
# r.rots: [shoulder angle, elbow angle relative to the shoulder]
# r.joint: where the elbow is; r.end: where the hand landed
```

| Function | What it does |
|---|---|
| `ik-two-bone(root target len1 len2 bend)` | A bone `len1` long from `root`, then one `len2` long, with the tip on `target`. `bend` picks the joint's side: 1 (the default) clockwise of the root-to-target line on screen (below it when reaching right), -1 the other side. Returns `{"rots" [a1 a2] "joint" [x y] "end" [x y] "reached" bool}`: `a1` is the first bone's world angle, `a2` the second's relative to the first (its `rot` as a child). Past `len1 + len2` the limb points straight at the target; closer than `abs(len1 - len2)` it folds as far as it can. |

For legs, flip `bend` with the facing direction so knees always point forward.

## Two bones in 3D

A leg of a walking machine: the foot stands where the game puts it, and the knee follows. `pole`
is the direction the knee bends toward, such as the body's forward, or up and out for a spider.

```yaml
!ys-0

defn init(env): hash-map("t" 0)
defn update(s in): assoc(s "t" (s.t + in.dt))

# A box from a to b, w thick: the built-in cube has its origin in its middle.
defn bone(a b w front):
  mat =: m4-along(v3-lerp(a b 0.5) b front)
  =>: hash-map("mesh" "cube" "matrix" m4-mul(mat m4-scale(v3(w v3-dist(a b) w))) "color" "#c9b28a")

defn view(s):
  hip =: v3(0 3 0)
  foot =: v3(0 (0.4 + (0.4 * det-sin(s.t * 3))) det-cos(s.t * 3))
  leg =: ik-two-bone-3d(hip foot 1.6 1.7 [0 0 1])
  =>: vector(cam3([5 3 2] [0 1.6 0]) bone(hip leg.joint 0.35 leg.side) bone(leg.joint leg.end 0.25 leg.side))
```

| Function | What it does |
|---|---|
| `ik-two-bone-3d(root target len1 len2 pole)` | A bone `len1` long from `root`, then one `len2` long, with the tip on `target`; points are `[x y z]`. The joint bends toward `pole`, a direction of any length. Returns `{"joint" [x y z] "end" [x y z] "side" [x y z] "reached" bool}`: `side` is the unit vector the joint bends along, at right angles to the line from root to target. Out of reach and too close work as in `ik-two-bone`. |

- **Turn the pole with the body.** `m4-apply-dir(body-matrix [0 0 1])` keeps the knee in front of a
  body that turns and leans.
- **Keep the pole away from the limb's own line.** The joint can jump from one side to the other
  when the limb swings past the pole. A pole exactly along the limb picks no side, and the function
  takes any.
- There is no `scene-ik` in 3D. Draw the bones from the points, as above.

### Laying a model along a bone

`m4-along(a b front)` ([3d](3d.md#matrices)) gives the `matrix` of a mesh that runs from `a` to
`b`. Model the bone from its joint along +Y, with its front along +Z, and pass the leg's `side` as
`front`: the kneecap then stays on the outside of the bend.

```yaml
hash-map("mesh" "thigh" "matrix" m4-along(hip leg.joint leg.side))
hash-map("mesh" "shin" "matrix" m4-along(leg.joint leg.end leg.side))
```

The matrix doesn't stretch the model. For a rope or a piston, multiply by a scale, as `bone` does
above.

## Chains (FABRIK)

```yaml
defn tail-step(s in):
  # The first joint follows the body; the tip chases the mouse.
  pts =: assoc(s.tail 0 s.body.pos)
  =>: assoc(s "tail" ik-chain(pts vector(in.mouse.x in.mouse.y)))
```

| Function | What it does |
|---|---|
| `ik-chain(points target iterations tol)` | Moves a chain of joints `[[x y] ...]` so the last one reaches `target`, with FABRIK: the first joint stays, every bone keeps its length. Out of reach it points straight at the target. Runs up to `iterations` passes (default 10) and stops within `tol` (default 0.01). Pass last tick's joints, so the chain moves smoothly instead of jumping between poses. |
| `ik-lengths(points)` | The length of each bone of a chain. |
| `ik-chain-rots(points)` | The `rot`s that pose a chain as parent and child entities: the first bone's world angle, then each bone's turn from the one before, in (-π, π]. |

There are no joint limits: keep a chain natural with its rest pose (FABRIK starts
from it) or clamp the angles from `ik-chain-rots` yourself.
