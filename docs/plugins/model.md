# model: 3D models made of flat faces

A model is a room, a staircase or a pillar described as plain data: solids, each a list of points
and the flat faces between them. The model plugin in [`plugins/model/`](../../plugins/model/)
checks that a model's solids are closed, cuts its faces into triangles, makes a
[mesh](../3d.md#meshes-made-at-run-time) for each material, draws it with repeating textures and gives
[physics](../physics.md) a shape to collide with. A game wants it for level geometry it builds in
code or reads from a file. It is also the file format the scene editor's
[Model tool](../editor.md#model) writes. `examples/games/outpost` is a small level of three models made
there, read, drawn and collided with by a short game.

This whole game builds a floor with a pillar on it and turns the camera round them:

```yaml
!ys-0

defn config()::
  title: Pillar
  engine: "0.6"
  requires: [model]

MATS =: hash-map("stone" hash-map("texture" "stone" "size" 2))

defn init(env):
  m =: model-add(model-new("hall" MATS) model-box([-3 -0.2 -3] [3 0 3] "stone"))
  m =: model-add(m model-cylinder([0 0 0] 0.5 2.5 "stone"))
  =>: apply(fx hash-map("m" m "t" 0) model-make(m))

defn update(s in): assoc(s "t" (s.t + in.dt))

defn view(s):
  vec: concat(vector(cam3-orbit([0 1 0] (s.t * 0.4) 0.4 9) hash-map("light3d" [-0.5 -1 -0.4])) model-draw(s.m))
```

## Using it

Name it in `config()`'s `requires:` (`requires: [model]`). It loads like any
[plugin](../plugins.md#built-in-plugins), on the desktop, in the browser and in bundles. Every
name starts with `model-`, and a model is plain data, so it goes in the state, in a save or in a
file as it is.

## Describing a model

A model has a name, its materials and its solids. A solid has `points` and `faces`; a face names
its points by number, counter-clockwise seen from outside the solid.

```yaml
name: room
materials:
  brick: {texture: bricks, size: 1}   # assets/bricks.png, one repeat a world unit
  plain: {}                           # no image and no colour: drawn white
  rust: {color: '#d9772f'}            # a colour of its own, with or without an image
solids:
- points: [[0, 0, 0], [4, 0, 0], [4, 3, 0], [0, 3, 0], [1, 1, 0], [2, 1, 0], [2, 2, 0], [1, 2, 0]]
  faces:
  - loop: [0, 1, 2, 3]            # the outline
    holes: [[4, 7, 6, 5]]         # each hole runs the other way round
    material: brick
    double: true                  # seen from both sides
```

- A face is flat. Its outline may be concave, and `holes` cut openings in it.
- `double: true` makes a face a sheet seen from both sides (a fence, a banner). Its mesh holds it
  twice, the second copy turned round, so each side is lit from its own side.
- `smooth: true` lights a face as part of a round surface: where smooth faces meet at a point
  they share the average of their normals. `model-cylinder` marks its sides smooth and leaves
  its caps sharp.
- An image repeats by world position (`size` world units a repeat), along the axes a face looks
  down, so faces side by side continue each other, in one model and across models.
- A material's `color` (`"#rrggbb"`) colours its faces, and tints its image when it has one.
  `model-draw` puts it on the material's mesh command, so a `color` in `opts` takes its place
  for every material; a `.glb` gets it as the material's base colour.

`model-box(lo hi material)`, `model-prism(base up material)` and
`model-cylinder(centre radius height material)` make the common solids, and `model-add(model solid)`
puts one in a model.

## Checking a model

`model-check(model)` returns a list of sentences, empty when nothing is wrong. It names a face
that is not flat, has no area, crosses itself or names a point its solid lacks, and a solid that is not closed:
every edge of a closed solid is walked once in each direction by the faces on its two sides.
`model-open-edges(solid)` lists the edges that break that rule. A `double` face is left out of
the count, so a sheet on its own passes. For a file somebody may have edited by hand,
`model-data-problem(model)` says what keeps it from being read at all, or nil; the other functions
stop with an error on such data, and `model-check` returns that one sentence.

```yaml
problems =: model-check(m)        # [] or ["solid 0 is open at 4 edges, the first [2 6]"]
```

## Drawing a model

A model draws as one mesh for each material, named `<model>.<material>`. `model-draw(model opts)`
returns the commands, with `cull: back` and the material's image repeating; `opts` (`pos`, `rot`,
`scale`, `color`, `id`) go on every one. The meshes come from one of two places:

1. `model-make(model)` returns [`mesh-make`](../3d.md#meshes-made-at-run-time) effects that build them in
   memory. A game that makes or changes its models as it runs does this.
2. `model-bake(id model)` returns effects that write `assets/<model>.<material>.obj`, which the
   engine then loads by name like any mesh file. A [hosted game](../prelude/host.md)
   can't make meshes, so a model drawn there is baked first.

```yaml
fx(s model-bake("bake" m "user://"))    # user://room.brick.obj, one file a material
```

Outside the [scene editor](../editor.md) a game writes only under `user://`, so `model-bake`
takes the folder as its third argument (default `assets`).

## Painting a model

A model with a `paint` key has one more image over its materials: paint, see-through where
nothing was painted, for stains, signs, marks and colour that a repeating material can't give.

```yaml
name: room
paint: {density: 32}        # pixels a world unit; the game draws assets/room.paint.png
materials: {brick: {texture: bricks}}
solids: [...]
```

- Every face has its own patch of the image, an island, so paint on one face never shows on
  another. `model-paint-layout(model)` works the islands out from the faces: each is the box round
  the face's outline at `density` pixels a unit, put in rows with a gap of 4 pixels, on the
  smallest square image from 256 to 4096 pixels that holds them all. A model too large for 4096
  gets half the density, and half again, until it fits.
- The paint mesh, `<model>.paint`, is the model's faces again, lifted 0.004 units off the surface,
  each corner pointing at its place in the image. A corner moves once for all the faces that meet
  there, so painted faces still join along their edges. On a sheet with two sides, where the
  faces look away from each other, each face lifts its corners alone. `model-make`, `model-bake` and `model-draw` take
  it along: `model-bake` writes `assets/<model>.paint.obj`, and `model-draw` draws it last with the
  image `<model>.paint` (or the one `paint` names under `image`).
- A double face has the same paint on both sides.
- A material named `paint` would have the paint mesh's name, so `model-check` reports it on a model
  with a paint layer.
- The editor's [Model tool](../editor.md#model) paints the image and saves it. A game can draw
  into it too: `model-paint-at(layout island point)` gives a point's pixel, for a
  [canvas](../drawing.md#canvases) named under `image`.
- The layout follows the faces. A face whose outline changes, or a face added, moves the
  islands, and an image painted for the old layout no longer fits: paint after the modelling, or
  use the Model tool, which moves the paint of the faces that stayed.

## Colliding with a model

`model-collider(model)` is a physics shape: every face as triangles, in one `mesh` shape. Add it
as a fixed body. A triangle mesh is a surface with nothing inside, so give fast bodies `ccd`.

```yaml
fx(s phys-add("room" merge(model-collider(m) {"type" "fixed" "pos" [0 0 0]})))
```

## Cutting solids with solids

`model-boolean` takes one solid away from another, makes two into one or keeps what both have,
wherever they go through each other. This cuts a door down to the floor:

```yaml
defn block(p q height material): model-outline-solid(model-ground() model-rect(p q) height material)

# Solid 0 is a brick wall, solid 1 the block that cuts the door.
defn with-door():
  wall =: model-add(model-new("wall") block([0 0] [4 0.25] 3 "brick"))
  both =: model-add(wall block([1.5 -1] [2.5 1] 2 "wood"))
  =>: get(model-boolean(both 0 1 "subtract") "model")
```

- The second solid is gone afterwards, and later solids move up one. The result takes the first
  one's place. A cut that leaves several parts, as a slit through a wall does, makes each a solid: the
  first takes the place and the others go to the end of the model. `solids` has all their numbers.
- Faces keep their material. The inside of a cut has the second solid's: the door frame above is wood.
- `error` says why nothing was done: a solid is open or has a bent face, `nothing would be left`,
  `the solids have no space in common`, or, for a union, `the solids don't touch`. An edge or a point
  in common doesn't count as touching.

The cutting is [`csg-boolean`](../csg.md)'s; [its limits](../csg.md#limits) hold here too.

## Moving a hole

A solid remembers the holes cut into it with `model-boolean`'s `"subtract"` and with `model-pocket`,
so a window can go elsewhere afterwards. The wall closes where the hole was:

```yaml
# The door of with-door() a unit further along the wall, and then a second one.
defn two-doors():
  moved =: get(model-move-hole(with-door() 0 0 [1 0 0]) "model")
  =>: get(model-copy-hole(moved 0 0 [-2 0 0]) "model")
```

- A solid keeps its holes under `cuts`: for each the `cutter`, the solid that was taken away, and the
  `plug`, what it cut out. They go into the model's file with it. Drawing, colliding and exporting
  don't look at them.
- `error` says why a hole stayed where it was: `the hole would be off the solid`, `the hole would cut
  the solid in two`, `the hole would be closed in the solid`, or that `csg-boolean` could not put it
  together.
- `model-deepen-hole` moves only the floor of a hole and leaves its opening, so a pocket gets deeper
  or goes through the wall.
- What is put back looks like the wall round it today, and the inside of the hole keeps its look.
- Holes go along when the whole solid moves, and through `model-map-solid`, which turns and scales it.
- An edit can settle a hole: it stays, and can't be moved any more. A face that is pulled settles the
  holes it passes near, so a wall made thicker settles its windows and one made higher
  keeps them. A block that fills part of a hole settles it, and a cut that leaves several solids
  settles all of theirs. So does any change to `points` or `faces` made without this plugin's
  functions: `cuts-mark` is a number made from them, and holes whose mark doesn't fit are left alone.

## Exporting to glTF

`model-export(id model path)` writes the model as a `.glb` file (glTF 2.0) for Blender and other
tools: one mesh with a primitive for each material, with normals and the repeating uvs. A
material's image is named by a path beside the file (`bricks.png`); a fourth argument goes in
front of each (`"../assets/"`). A material's `double` faces are a primitive of their own, written
once with a material marked `doubleSided` (`plain (double)`): the two copies back to back that the
baked meshes hold show black in a ray tracer. The engine draws a model from its baked meshes, not
from this file.

```yaml
fx(s model-export("glb" m "user://room.glb"))
```

## Functions

| Function | What it does |
| --- | --- |
| `model-new(name materials={})` | A model with no solids. `materials` maps a name to `{"texture" image "size" units "color" "#rrggbb"}`, each key optional. |
| `model-add(model solid)` | The model with one more solid. |
| `model-box(lo hi material)` | A box from corner `lo` to corner `hi`. |
| `model-prism(base up material smooth=false)` | The flat outline `base` (points, counter-clockwise seen from where `up` points) pushed along `up`. `smooth` marks the sides. |
| `model-cylinder(centre radius height material sides=24)` | A cylinder standing on `centre` along y, its sides smooth. |
| `model-check(model)` | The problems as sentences, or `[]`. |
| `model-data-problem(model)` | What keeps a value from being a model the other functions can read (a sentence), or nil. |
| `model-open-edges(solid)` | The edges `[a b]` that keep a solid from being closed. |
| `model-face-normal(solid face)` | A face's unit normal, or nil when it has no area. |
| `model-face-triangles(solid face)` | A face cut into triangles `[[a b c] ...]` of its solid's point numbers. The cutting is [`csg-triangles`](../csg.md#functions)'s. |
| `model-pick-face(model ray)` | The nearest face a [ray](../prelude/3d.md) hits from its front (a `double` face from either side): `{"solid" "face" "t" "point"}`, or nil. |
| `model-pick-edge(model cam x y w h radius)` | The edge drawn nearest that pixel, within `radius` pixels: `{"solid" "edge" [a b]}`, the numbers of its two points with the lower first, or nil. An edge is two points next to each other on a face's outline or a hole's. |
| `model-pick-point(model cam x y w h radius)` | The point drawn nearest the pixel `x`, `y` of a `w` by `h` view of camera `cam`, within `radius` pixels: `{"solid" "point"}`, or nil. |
| `model-face-points(face)` | The point numbers a face uses, its outline's and its holes', each once. |
| `model-move-points(model solid points delta)` | The model with those points of solid number `solid` moved by `delta`. [Holes](#moving-a-hole) near a face that moved settle; with all points of the solid they go along. |
| `model-remove-face(model solid face)`, `model-flip-face(model solid face)` | The model without face number `face`; with it turned to face the other way. |
| `model-set-face(model solid face key value)` | The model with one key of a face set; a false `double` or `smooth` is left out. |
| `model-split-edge(model solid a b p)` | `[model k]`: the model with point `p` put on the edge between points `a` and `b`, in every face that has the edge, and the point's number. |
| `model-cut-face(model solid face p q)` | The model with a face cut in two along the line from `p` to `q`, two points `[x y z]` on its outline. The first piece keeps the face's number, the second is the solid's last face. nil when a point is off the outline, the line runs along an edge or leaves the face, or the face has holes. |
| `model-open-loops(solid)` | The loops of open edges, each the outline of a face that would close the solid. |
| `model-fill(model solid material=nil)` | The model with a face on every such loop, in `material` or the solid's first face's. |
| `model-pocket(model solid face outline depth)` | The model with an outline (`[a b]` points on the face's plane) pushed into a face: the face gets it as a hole, with walls behind it and a floor `depth` down, the solid's last face. With `depth` `"through"` the hole comes out of the face that lies behind and there is no floor. nil when the outline does not lie inside the face clear of its edges and holes, nothing lies behind, or another part of the solid is in the way (its far side, another pocket). |
| `model-shell(model solid thickness)` | The model with a solid hollowed: a second skin `thickness` inside the first, facing in. nil unless the solid is convex with three planes to a corner and no holes, and wider than its walls. |
| `model-join(model solid other)` | The model with two solids joined into one: wherever a face of one lies on a face of the other (inside it, reaching its edges or covering it), both faces go and the larger keeps what the smaller doesn't cover (and the smaller what lies over a hole of the larger, as a lid over a pocket). The joined solid takes `solid`'s place, `other` is gone and later solids move up one. nil when no face of one lies wholly on a face of the other, or the result isn't closed (two boxes that would meet along a bare edge). |
| `model-boolean(model solid other op)` | Two solids that go through each other put together: `op` is `"union"`, `"subtract"` or `"intersect"`. Returns `{"model" model "solids" [numbers]}` or `{"error" text}` ([Cutting solids with solids](#cutting-solids-with-solids)). |
| `model-holes(solid)` | The holes of a solid that can be moved, `[{"cutter" solid "plug" [solids]} ...]`, `[]` when there are none. |
| `model-move-hole(model solid hole by)` | Hole number `hole` of a solid moved by `by`, `[x y z]`. Returns `{"model" model "hole" n}` or `{"error" text}` ([Moving a hole](#moving-a-hole)). |
| `model-deepen-hole(model solid hole by n=nil)` | The hole made `by` units deeper, or less deep with a negative number, against `n`, the normal of the face it opens in (`model-hole-normal`'s without it). The same answer. |
| `model-hole-normal(solid hole)` | The normal of the face that a hole (one of `model-holes(solid)`) opens in, the largest when it opens in several (a door opens at its foot too); nil for one that opens nowhere. |
| `model-copy-hole(model solid hole by)` | A second hole like it, moved by `by`: the same answer, `"hole"` the new one's number. |
| `model-remove-hole(model solid hole)` | The hole filled again: `{"model" model}` or `{"error" text}`. Later holes move down one. |
| `model-pick-hole(model ray)` | The nearest hole a ray goes into with nothing in front of it, also where it goes on through the opening: `{"solid" "hole" "t"}`, or nil. |
| `model-map-solid(solid f)` | The solid with every point through `f`, its holes too: for a move, a turn or a scale of the whole solid. |
| `model-keep-holes(model before)` | The model with the holes that `before` had, for a game that moved some points of `before`'s solids itself: holes near a face that moved settle. |
| `model-tidy(model solid)` | The model with a solid's faces that lie in one plane, share an edge and look the same (material, `double`, `smooth`; none with holes) made one face, and the points left as needless stops on straight edges, the triangles without area beside them and the points nothing uses dropped. Faces and points are renumbered. |
| `model-mend(model)` | The model with every face that is not flat cut into triangles; the first keeps the face's number, the others are the solid's last faces. A flat model comes back as it is. |
| `model-ground()` | The ground as a plane to draw on, `{"origin" "u" "v" "n"}`: a point `[a b]` of it is `[a 0 b]` in the world. |
| `model-face-plane(solid face)` | A face's plane, its normal pointing out of the solid, or nil for a face with no area. `u` and `v` run along the world's axes where the face does. |
| `model-plane-point(plane ab)`, `model-plane-coords(plane p)` | The point `[x y z]` of a plane at `[a b]`; where a point of the world is on the plane. |
| `model-plane-hit(plane ray)` | Where a ray meets a plane, from either side, as `[a b]`, or nil. |
| `model-rect(p q)`, `model-circle(centre radius sides=24)` | The outline of a rectangle between two corners; of a circle as a polygon. Each is a list of `[a b]`. |
| `model-outline-solid(plane outline height material smooth=false)` | A solid from an outline on a plane pushed `height` along its normal (into the plane when negative), closed whichever way the outline runs: face 0 is the outline's, face 1 the far one. nil for an outline with no area or no height. |
| `model-materials(model)` | The names of the materials the faces use, sorted. |
| `model-mesh(model material)` | One material's mesh: `positions`, `normals`, `uvs` and `indices`, as `mesh-make` takes them. |
| `model-mesh-name(model material)` | The name that mesh is drawn by: `room.brick`. |
| `model-make(model)` | The `mesh-make` effects, one a material, and the paint mesh's. |
| `model-obj(model material)` | One material's mesh as the text of an OBJ file. |
| `model-bake(id model dir="assets")` | The effects that write the OBJ files; answers arrive under `id/material`, the paint mesh's under `id/paint`. |
| `model-draw(model opts={})` | The draw commands, one a material, and the paint's last. |
| `model-paint?(model)` | Does the model have a paint layer? |
| `model-paint-name(model)` | The name of the paint mesh and its image: `"room.paint"`. |
| `model-paint-layout(model)` | Where every face is on the paint image: `{"size" pixels "density" pixels-a-unit "islands" [{"solid" i "face" j "plane" plane "lo" [a b] "span" [w h] "rect" [x y w h]}]}` (`span` in units, `rect` in pixels). |
| `model-paint-island(layout solid face)` | A face's island in a layout, or nil. |
| `model-paint-at(layout island point)` | Where a point `[x y z]` of an island's face is on the image, in pixels from its top left: `[x y]`. |
| `model-paint-mesh(model)` | The paint mesh, as `model-mesh` gives a material's. |
| `model-collider(model)` | A physics `mesh` shape of every face. |
| `model-glb(model images="")` | The model as the bytes of a `.glb` file. |
| `model-export(id model path images="")` | The effect that writes the `.glb` file. |
| `model-path(name)`, `model-read(id name)`, `model-save(id model)` | `models/<name>.yaml`, and the effects that read it (`fs-data(in id)` is the model) and write it. |

## Cost

Building meshes runs in YS when the game asks, not every frame; cutting the faces is native
([`csg-triangles`](../csg.md#cost)). A box's mesh takes well under 0.1 ms, a 24-sided cylinder's about
1 ms and that of a wall with 32 windows about 3 ms. Bake or make a model once and keep the result.
`model-boolean` takes about 0.5 ms for two boxes. Moving a hole of a wall with 32 windows takes about
13 ms, and a wall with 8 windows is a file of about 10 KB, 3 KB of it the wall. `model-glb` turns every number into bytes in YS,
about 15 ms for a thousand corners.

## Limits

- Faces are flat polygons: there are no curved surfaces, and a cylinder's outline stays a polygon.
- A model has one paint image. Islands are put in rows, which leaves gaps a tighter packing
  would fill, so a large model's paint is coarser than its area alone would need.
- The `.glb` export leaves the paint layer out.
- `model-check` finds an outline that crosses itself, but not two faces that cross each other or a
  solid turned inside out.
- `model-join` joins solids that meet face to face. Solids that pass through each other, or
  faces that overlap only in part, are not joined; `model-boolean` joins those.
- `model-tidy` leaves two faces apart when one of them has a hole, or when they meet along two
  separate runs of edges.
- A face whose outline crosses itself can't be cut properly. It is drawn as a fan round its outline,
  and `model-check` names it.
- The `.glb` export names images by path and doesn't pack them into the file.

## Tests

`scripts/test-packages.sh model` runs `plugins/model/tests/`: closed and open solids, faces
with holes and concave outlines keeping their area, solids cut and joined keeping their volume,
smooth normals on a cylinder, the OBJ text, the draw commands, the physics shape and the `.glb`
header, floats and UTF-8. `holes.ys` moves, copies and removes holes, and compares 40 random walls after
each edit with what cutting all their holes anew makes.
