# slice: cutting meshes apart

`requires: [slice]` gives four functions for cutting things apart at run time: a sword cut through a
crate, a slab of hillside sliding off, a rock split by a spell. They work on the map the
[`mesh-make`](3d.md#meshes-made-at-run-time) effect takes, so a result goes straight back to the GPU
with `mesh-make`, and to the physics world as [hull shapes](prelude/physics.md#bodies). A glTF, OBJ
or built-in mesh gives that map too: a mesh pick with [`"geometry" true`](3d.md#a-meshs-triangles).
The code is in [`crates/gay-slice/`](../crates/gay-slice/).

| Function | Gives |
| --- | --- |
| `slice/mesh(mesh point normal opts?)` | `{"front" mesh "back" mesh}`: the mesh cut by the plane through `point` with that `normal`. `front` is the part on the side the normal points to. Where the cut goes through a closed surface, each part gets a flat cap over the hole. |
| `slice/islands(mesh)` | the mesh's separate parts, a vector of meshes: one cut through a ring or a ridge can leave several pieces on one side. |
| `slice/center(mesh)` | `{"mesh" m "center" [x y z]}`: the centre of the mesh's volume (of its surface when it is open), and the mesh moved so that centre is its origin. Make the body at `center` and draw `m` at the body. |
| `slice/hulls(mesh opts?)` | convex pieces that together fill a closed mesh, as a vector of point lists `[[x y z] ...]`: give each to a body as a `hull` shape, so a concave piece falls and rolls like itself. |

A mesh is a map: `positions` (x y z per vertex, one flat list), `indices` (three per
triangle; without them every three vertices are one), and optionally `normals`, `colors`
(r g b a per vertex) and `uvs`. Results have the same lists: the cut's new vertices take the
colours, uvs and normals of the edge they lie on, mixed by where on it they are.

`slice/mesh` options:

| Key | Default | Meaning |
| --- | --- | --- |
| `cap` | `true` | `false`: leave the holes open |
| `cap-color` | `[1 1 1 1]` | the caps' vertex colour (when the mesh has `colors`): the inside of a log, the stone of a cut rock |
| `cap-uv` | `1` | caps' uvs are where they are on the plane, times this, so a texture drawn over them tiles |

`slice/hulls` options: `max` (the most pieces, default 16) and `resolution` (how many voxels
along the mesh's longest side it works at, default 64; more is finer and slower). It is the
slow one, tens of milliseconds for a mesh of a few thousand triangles, so call it once per cut,
not every tick.

With `max` 1 the answer is the hull of the mesh's points, with no voxels, which is quick. With
more, the decomposition gives up on some meshes: `slice/hulls` then answers with that one hull,
except in the browser, where the page stops.

`examples/games/cleave` cuts a block over and over. A piece keeps its mesh around its centre, so the
body's position and rotation draw it; a cut turns the world plane into the piece's own frame,
and each half becomes a new piece where its centre is:

```yaml
defn half-fx(b half id push):
  c =: slice/center(half)
  at =: v3-add(b.pos quat-rotate(b.rot c.center))
  =>: piece-fx(id c.mesh at b.rot v3-add(b.vel push))

defn piece-fx(id mesh at rot vel):
  shapes =: map(hull-shape slice/hulls(mesh {"max" 6 "resolution" 32}))
  =>: vector(merge(mesh {"mesh-make" id}) phys-add(id {"pos" at "rot" rot "vel" vel "shapes" shapes}))

# in cut: n is the cut's normal in the world, b the piece's body
halves =: slice/mesh(get(s.pieces id) [0 0 0] quat-rotate(quat-conj(b.rot) n) {"cap-color" INSIDE})
```

- A cap covers each closed loop the cut leaves on its own; caps have no holes. So a cut
  across a hollow pipe fills its hollow too: the inner loop's cap lies over the outer one's.
- Everything is computed afresh from the arguments, with the same answer on every machine,
  so a cut in a lockstep or rollback game happens alike for every player.
- `examples/games/cleave` shows it: space cuts the biggest piece along a new slanted plane, and the
  halves fall apart as physics bodies.

## Terrain: cutting a hillside

`requires: [slice]` also loads the plugin's YS half (`plugins/slice/`), for the common case of
cutting the ground itself:

| Function | Gives |
| --- | --- |
| `slice/heightfield-solid(heights w cell depth uv-scale?)` | the closed solid under a heightfield: the same top surface and uvs as [`mesh-heightfield`](prelude/3d.md), walls round its edge and a flat bottom `depth` under its lowest point. Only a closed mesh gets caps when cut, so cut this rather than the open surface. |
| `slice/terrain(mesh a b opts?)` | a cut along the line on the ground from `a` `[x z]` to `b`, leaning `tilt` radians from upright (default 0.6) so the part right of the line (seen from above, walking from `a` to `b`) sits on a slope: `{"stay" mesh "fall" [mesh ...]}`. Options: `tilt`, `y` (the height where the cut meets the line; default halfway up the mesh), `cap-color`, `cap-uv`. |
| `slice/piece-fx(id mesh opts?)` | the effects that make a piece a falling body: the mesh moved to its centre and uploaded as `id`, and a dynamic body of its convex hulls there. `opts` go to the body (`density`, `vel`, ...), `hulls` to `slice/hulls`. Draw it with `{"mesh" id "pos" b.pos "rot" b.rot}`. |
| `slice/ground-fx(id mesh opts?)` | the effects that make a mesh fixed ground: uploaded as `id` and a fixed `mesh` body at the origin. Draw it with `{"mesh" id}`. |

```yaml
c =: slice/terrain(s.ground [x 8] [x 0] {"tilt" 1 "y" (height-at(x) - 0.25)})
ids =: map(\(str("slab" s.cuts "-" _)) range(count(c.fall)))
slabs =: mapcat(\(slice/piece-fx(_1 _2 {"density" 1.5 "friction" 0.1})) ids c.fall)
=>: apply(fx assoc(s "ground" c.stay) concat(slice/ground-fx("ground" c.stay) slabs))
```

A slab slides only when its cut comes out through the side of the solid, above its bottom (else
it rests on whatever is under it), and the slope (`pi/2 - tilt`) is steeper than its friction
allows: a tilt near 1 with a low-friction slab, cut just under the top, slides well.
`examples/games/landslip` cuts a round hill five times; each slab slides off down its cut.
