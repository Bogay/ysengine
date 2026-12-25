# csg: solids of flat faces

`requires: [csg]` gives native functions for solids made of flat faces, the shape the
[model plugin](plugins/model.md) and the editor's [Model tool](editor.md#model) keep: they join
two solids, take one away from the other, keep what both have, and cut faces into triangles. A game
wants it to cut doors and windows into walls while it runs, or to draw such solids itself with
[`mesh-make`](3d.md#meshes-made-at-run-time). The code is in
[`crates/gay-csg/`](../crates/gay-csg/).

```yaml
defn config()::
  title: Door
  engine: "0.7"
  requires: [csg, model]

# A box from the ground up, over the rectangle from corner p to corner q.
defn block(p q height): model-outline-solid(model-ground() model-rect(p q) height nil)

# A wall 4 wide and 3 high with a door 1 wide and 2 high in it, down to the floor.
defn init(env): csg-boolean(block([0 0] [4 0.25] 3) block([1.5 -1] [2.5 1] 2) "subtract")
```

## A solid

A solid is a map of `points`, a list of `[x y z]`, and `faces`. A face is a map with a `loop`, the
numbers of the points round it, counter-clockwise seen from outside, and optionally `holes`, a list
of loops that go round the other way. Other keys of a face, such as the model plugin's `material`,
say how it looks.

## Joining and cutting

`csg-boolean` needs two closed solids: every edge of a face is the edge of one other face, walked the
other way. Faces of the result know where they come from:

- A face keeps its keys. The inside of a cut looks like the solid that was taken away, so a door
  frame gets the `material` of the block that cut the door.
- Parts of one plane that look alike become one face, also when one comes from `a` and one from `b`.
  Where they look different, the border between them stays.
- Where a face of `a` and a face of `b` lie over each other, `a`'s is kept.
- Points less than 0.00001 apart along the walls count as in line, so walls that meet up to rounding,
  as in a building that stands at an angle, meet exactly.
- A part that hangs together with the rest by a point or an edge only is a solid of its own. A hollow
  inside a solid is part of it.

## Functions

| Function | What it does |
| --- | --- |
| `csg-triangles(solid)` | Returns a list with one entry for each face: its triangles `[[a b c] ...]` as numbers of the solid's points, turning the way the face's loop does. A face that can't be cut gives `nil`: one with no area, or whose loops cross or go the wrong way round. |
| `csg-boolean(a b op)` | Puts two solids together: `op` is `"union"`, `"subtract"` (`b` taken away from `a`) or `"intersect"` (what both have). Returns `{"solids" [...]}`, one solid for each part of the result and `[]` when nothing is left, or `{"error" text}`, which says what is wrong: `the first solid is not closed`, `the second solid has a face, 3, that is not flat`, `the result is not a closed solid`. |

The triangles of `csg-triangles`:

- Every point of the outline and the holes is a corner of some triangle, also one in the middle of a
  straight edge, so two faces that share an edge meet along it without gaps.
- No point is added.
- A hole may touch the outline, another hole or itself, in a point or along an edge. Where its corner
  lies in the middle of the outline's edge, that edge is cut in two there, but the edge of the face
  on the other side is not.
- Triangles are as close to equal-sided as the points allow (a constrained Delaunay triangulation).

## Cost

The time grows with the points of a face: a floor with 64 square holes, 260 points, takes about
0.2 ms on a cloud machine. Taking a box from a box takes about 0.3 ms, the 33rd window from a wall
that has 32 about 4 ms, and a round pillar of 64 sides from another about 4 ms.

## Limits

- A face is cut as if it were flat: a bent one gives triangles, but the bend goes where the cuts
  happen to be. `model-check` finds such faces, and `csg-boolean` refuses them.
- `csg-boolean` refuses open solids, solids turned inside out, and a result it can't put together.
  Of 33,584 cuts and joins of random boxes on a grid, straight and turned, one after another so that
  faces and edges meet all the time, it refused four. Of 9,591 with boxes and round pillars at any
  angle it refused six.
- On solids whose faces already meet in many corners, a result can have a flat fin: two faces back to
  back with nothing between. The volume is right.
- A solid that goes through itself isn't looked for. The result of one can be wrong or refused.

## Tests

`cargo test -p gay-csg` runs known cases, runs of random boxes checked by volume, boxes and pillars at
any angle checked point by point, and meshes that go through themselves. `CSG_RUNS=20` makes the
random ones 20 times as long; they then fail with a list of the few refusals named under Limits. The booleans are
[boolmesh](https://github.com/komietty/boolmesh)'s, with the changes in
[`vendor/boolmesh/CHANGES.md`](../vendor/boolmesh/CHANGES.md).
