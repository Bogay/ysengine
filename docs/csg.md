# csg: solids of flat faces

`requires: [csg]` gives a native function for solids made of flat faces, the shape the
[model plugin](plugins/model.md) and the editor's [Model tool](editor.md#model) keep: it cuts the
faces into triangles. A game wants it when it makes such solids while it runs and draws them itself
with [`mesh-make`](3d.md#meshes-made-at-run-time). The code is in
[`crates/gay-csg/`](../crates/gay-csg/).

```yaml
defn config()::
  title: Wall
  engine: "0.7"
  requires: [csg]

# A wall 4 by 3 with a window 1 by 1 in it: one face, its hole going round the other way.
WALL =::
  points: [[0, 0, 0], [4, 0, 0], [4, 3, 0], [0, 3, 0], [1, 1, 0], [2, 1, 0], [2, 2, 0], [1, 2, 0]]
  faces:
  - loop: [0, 1, 2, 3]
    holes: [[4, 7, 6, 5]]

defn init(env): hash-map("triangles" first(csg-triangles(WALL)))      # 8 of them, [[a b c] ...]
```

## A solid

A solid is a map of `points`, a list of `[x y z]`, and `faces`. A face is a map with a `loop`, the
numbers of the points round it, counter-clockwise seen from outside, and optionally `holes`, a list
of loops that go round the other way. Other keys of a face, such as the model plugin's `material`,
are left alone.

## Functions

| Function | What it does |
| --- | --- |
| `csg-triangles(solid)` | Returns a list with one entry for each face: its triangles `[[a b c] ...]` as numbers of the solid's points, turning the way the face's loop does. A face that can't be cut gives `nil`: one with no area, or whose loops cross or go the wrong way round. |

- Every point of the outline and the holes is a corner of some triangle, also one in the middle of a
  straight edge, so two faces that share an edge meet along it without gaps.
- No point is added.
- A hole may touch the outline, another hole or itself, in a point or along an edge. Where its corner
  lies in the middle of the outline's edge, that edge is cut in two there, but the edge of the face
  on the other side is not.
- Triangles are as close to equal-sided as the points allow (a constrained Delaunay triangulation).

## Cost

The time grows with the points of a face: a floor with 64 square holes, 260 points, takes about
0.2 ms on a cloud machine.

## Limits

- A face is cut as if it were flat: a bent one gives triangles, but the bend goes where the cuts
  happen to be. `model-check` finds such faces.
