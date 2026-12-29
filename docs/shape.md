# shape: meshes from outlines and paths

`requires: [shape]` gives native functions that make meshes from a few numbers: a line turned
round an axis (a vase, a pillar), an outline moved along a path (a rail, a cable, a road), a skin
over rings (a boat's hull) and an outline pulled up with bevelled edges (a crate, a window frame).
A game wants it to build its props in code, or to make them anew while it runs. The code is in
[`crates/gay-shape/`](../crates/gay-shape/).

```yaml
defn config():: {title: Post, engine: "0.8", requires: [shape]}

POST =:: [[0, 0.3], [0.1, 0.3], [0.2, 0.1], [1, 0.1], [1.2, 0]]

defn init(env):
  post =: shape/lathe(POST {"sides" 12})
  rail =: shape/sweep([[0 0.8 0] [2 0.8 0]] 0.05)
  fence =: shape/join([post [post {"pos" [2 0 0]}] rail])
  =>: fx({} assoc(fence "mesh-make" "fence"))

defn update(s input): s
defn view(s)::
- {camera3d: [1, 2, 4], target: [1, 0.5, 0]}
- {light3d: [-1, -2, -1]}
- {mesh: fence}
```

## Using it

Name it in `requires: [shape]`. Every function returns a mesh: the map that the
[`mesh-make` effect](3d.md#meshes-made-at-run-time) takes, without its name, as in the
[slice plugin](slice.md). So `assoc(mesh "mesh-make" "crate")` is the effect that uploads it, and
`slice/mesh` can cut it. Lengths are metres, and `y` is up.

`examples/games/potter` is a potter's wheel: dragging changes the line of a pot's side, and
`shape/lathe` turns it into a new mesh in the same update.

## Turning a line round an axis

`shape/lathe` takes a line of `[height radius]` points from the bottom up. A radius of 0 closes the
shape in a point; an end with a wider radius gets a flat lid, unless `"caps"` is false. A line that
goes up the outside and down the inside makes a vessel with a wall. A line from the top down makes
the same surface seen from within.

## Sweeping along a path

`shape/sweep` moves a section along a path of `[x y z]` points. The section is a radius, or an
outline of `[right up]` points as somebody sees it who walks along the path. Corners are mitred, so
a square rod keeps its width round them.

- Without `"up"`, the section turns only as the path bends, which suits a cable or a vine.
- With `"up"` it stays as upright as the path allows, which suits a road: with
  `{"open" true "up" [0 1 0]}` a section of `[[-2 0] [2 0]]` is a strip 4 metres wide that faces up.
- `"scale"` has an entry for each point of the path, so a vine can end in a tip.

## Stretching a skin over rings

`shape/loft` joins rings of equally many points, the first point of one to the first of the next. A
ring goes counter-clockwise for somebody at the last ring who looks back; for rings that go up,
that is seen from above. The other way round, the outside is in.

## Pulling up an outline

`shape/extrude` takes a list of outlines on the ground, `[x z]` points: the first is the shape and
the rest are its holes, whichever way they go round. `"bevel"` cuts the edges at the top and the
bottom, and more `"steps"` make them rounder. To stand the result upright, turn it with
`shape/move(mesh {"rot" [1.5708 0 0]})`: its top then looks towards +z.

## Functions

| Function | What it does |
| --- | --- |
| `shape/lathe(profile opts=nil)` | Returns the mesh of a line turned round the y axis. |
| `shape/sweep(path section opts=nil)` | Returns the mesh of a section moved along a path. |
| `shape/loft(rings opts=nil)` | Returns the mesh of a skin over rings. |
| `shape/extrude(outlines height opts=nil)` | Returns the mesh of an outline with holes, from `y` 0 up to `height`. |
| `shape/move(mesh opts)` | Returns the mesh scaled, turned and moved, in this order. |
| `shape/join(parts)` | Returns one mesh of a list of meshes. A part is a mesh, `[mesh opts]` with the options of `shape/move`, or nil, which is left out. `[mesh opts]` costs less than `shape/move` first. |

An option that a function doesn't know is an error. All of them take these:

| Key | Default | Meaning |
| --- | --- | --- |
| `"color"` | none | `[r g b]` or `[r g b a]`, 0 to 1: the colour of every vertex, so that joined parts keep theirs. |
| `"uv-at"`, `"uv-scale"` | `[0 0]`, `[1 1]` | The uvs are multiplied by the scale and then moved. |

The four that make a shape take `"crease"`, and more of their own:

| Key | Default | Meaning |
| --- | --- | --- |
| `"crease"` | 50 | Two faces that meet at up to this many degrees are shaded as one bend; a sharper edge stays an edge. An eight-sided tube is smooth and a six-sided one has edges. 0 makes every face flat. |
| `"sides"` | 16, or 8 in `sweep` | How many sides a round shape has, 3 to 256. |
| `"caps"` | true | Whether the ends of a lathe, sweep or loft are filled. |
| `"loop"` | false | For a sweep or loft: the end is joined to the start. |
| `"open"` | false | For a sweep or loft: the section or the rings are lines, not outlines. The result has one side. |
| `"scale"` | 1 everywhere | For a sweep: a list with a number or `[right up]` for each point of the path. |
| `"up"` | none | For a sweep: the direction that the section's up stays near. |
| `"bevel"` | 0 | For an extrusion: metres cut off the edges. It must be less than half the height, and the outline must have room for it. |
| `"steps"` | 1 | For an extrusion: how many flat parts a bevel has, up to 64. |

And `shape/move` has the keys of a [`mesh` command](3d.md):

| Key | Default | Meaning |
| --- | --- | --- |
| `"pos"` | `[0 0 0]` | Where the mesh's origin goes. |
| `"rot"` | 0 | A yaw, `[x y z]` or a quaternion `[x y z w]`. |
| `"scale"` | 1 | A number or `[x y z]`. A negative one mirrors the mesh, and its outside stays out. |

## Textures and colours

The uvs are in metres: u goes round a ring or an outline and v along the shape, both from 0. A
texture that is drawn with `repeat` tiles once a metre, and `"uv-scale"` changes that. v grows
upwards and the rows of an image go down, so `"uv-scale" [1 -1]` puts a picture the right way up. All
rings of a shape have the u of the longest one, so a pattern gets narrower where the shape does.

## In the browser

It is part of the browser engine and makes the same meshes there.

## Cost

On a cloud machine, a lathe of 8 points and 10 sides takes about 0.2 ms, a tube of 12 points about
0.2 ms and a bevelled box 0.05 ms. Joining takes about 0.1 ms for each such part. That is
fast enough to make a few parts anew in every update. For more, keep the numbers that describe a
shape in the state and make its mesh when they change; a mesh in the state costs memory in the
history.

## Limits

- A shape is built from 200,000 points at most (rings times points), and a bigger one is an error.
- Only an extrusion has bevels. The edges of other meshes, such as one from a `.glb` file or
  from [csg](csg.md), can't be bevelled afterwards.
- `shape/join` puts meshes together as they are, also where they go through each other.
  `csg/boolean` cuts and joins solids of flat faces.
- A sweep whose section is wider than a bend of its path is tight goes through itself there.

## Tests

`cargo test -p gay-shape` checks that the shapes are closed, look outward and have the right volume.
`cargo test -p gay-ys-host --test shape` calls them from YS.
