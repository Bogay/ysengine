# Cutting meshes: the `slice` plugin

`requires: [slice]` gives four functions for cutting things apart at run time: a sword cut
through a crate, a slab of hillside sliding off, a rock split by a spell. They work on the map
the [`mesh-make`](3d.md#meshes-made-at-runtime) effect takes, so a result goes straight back
to the GPU with `mesh-make`, and to the physics world as [hull shapes](prelude/physics.md#bodies).

| Function | Gives |
| --- | --- |
| `mesh-slice(mesh point normal opts?)` | `{"front" mesh "back" mesh}`: the mesh cut by the plane through `point` with that `normal`. `front` is the part on the side the normal points to. Where the cut goes through a closed surface, each part gets a flat cap over the hole. |
| `mesh-islands(mesh)` | the mesh's separate parts, a vector of meshes: one cut through a ring or a ridge can leave several pieces on one side. |
| `mesh-center(mesh)` | `{"mesh" m "center" [x y z]}`: the centre of the mesh's volume (of its surface when it is open), and the mesh moved so that centre is its origin. Make the body at `center` and draw `m` at the body. |
| `mesh-hulls(mesh opts?)` | convex pieces that together fill a closed mesh, as a vector of point lists `[[x y z] ...]`: give each to a body as a `hull` shape, so a concave piece falls and rolls like itself. |

A mesh is a map: `positions` (x y z per vertex, one flat list), `indices` (three per
triangle; without them every three vertices are one), and optionally `normals`, `colors`
(r g b a per vertex) and `uvs`. Results have the same lists: the cut's new vertices take the
colours, uvs and normals of the edge they lie on, mixed by where on it they are.

`mesh-slice` options:

| Key | Default | Meaning |
| --- | --- | --- |
| `cap` | `true` | `false`: leave the holes open |
| `cap-color` | `[1 1 1 1]` | the caps' vertex colour (when the mesh has `colors`): the inside of a log, the stone of a cut rock |
| `cap-uv` | `1` | caps' uvs are where they are on the plane, times this, so a texture drawn over them tiles |

`mesh-hulls` options: `max` (the most pieces, default 16) and `resolution` (how many voxels
along the mesh's longest side it works at, default 64; more is finer and slower). It is the
slow one, tens of milliseconds for a mesh of a few thousand triangles, so call it once per cut,
not every tick.

`games/cleave` cuts a block over and over. A piece keeps its mesh around its centre, so the
body's position and rotation draw it; a cut turns the world plane into the piece's own frame,
and each half becomes a new piece where its centre is:

```yaml
defn half-fx(b half id push):
  c =: mesh-center(half)
  at =: v3-add(b.pos quat-rotate(b.rot c.center))
  =>: piece-fx(id c.mesh at b.rot v3-add(b.vel push))

defn piece-fx(id mesh at rot vel):
  shapes =: map(hull-shape mesh-hulls(mesh {"max" 6 "resolution" 32}))
  =>: vector(merge(mesh {"mesh-make" id}) phys-add(id {"pos" at "rot" rot "vel" vel "shapes" shapes}))

# in cut: n is the cut's normal in the world, b the piece's body
halves =: mesh-slice(get(s.pieces id) [0 0 0] quat-rotate(quat-conj(b.rot) n) {"cap-color" INSIDE})
```

- A cap covers each closed loop the cut leaves on its own; caps have no holes. So a cut
  across a hollow pipe fills its hollow too: the inner loop's cap lies over the outer one's.
- Everything is computed afresh from the arguments, with the same answer on every machine,
  so a cut in a lockstep or rollback game happens alike for every player.
- `games/cleave` shows it: space cuts the biggest piece along a new slanted plane, and the
  halves fall apart as physics bodies.
