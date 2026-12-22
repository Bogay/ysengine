# pick: which draw commands are under a point

Which draw commands are under a point: for mouse hover, clicking on things
that are drawn rather than kept as rectangles in the state, and tools like the
scene editor.
The code is in [`crates/gay-core/prelude/32-pick.ys`](../../crates/gay-core/prelude/32-pick.ys).

Any draw command may carry an `id` (a string). Renderers ignore it. A `pick`
effect asks which ids are under a canvas point, and the **next** update's input
answers it in `input.picks`, keyed by the pick's tag, topmost first:

```yaml
defn update(s in):
  s =: if(in.mouse.pressed assoc(s "selected" picked-top(in "hover")) s)
  fx: assoc(s "hover" picked-top(in "hover")) pick-mouse(in "hover")

defn view(s):
  =>: vector(
    {"rect" [40 40 80 60] "color" "#4b7bec" "id" "crate1"}
    {"sprite" "hero" "x" s.x "y" s.y "id" "hero"})
```

`examples/games/picking` shows every kind of command, 3D meshes included.

## Functions

| Function | What it does |
| --- | --- |
| `pick-at(x y [tag])` | The effect `{"pick" [x y] "tag" tag}`. The tag defaults to `"pick"`. Several picks with different tags can go out in one update; they are answered together, and a later pick with the same tag wins. |
| `pick-mouse(in [tag])` | The pick at the mouse. |
| `pick-preload(meshes images=[] tag="preload")` | Not a point but a request: load these meshes and images before the view draws them. `picked(in tag)` then gives `{"ready" "done" "total" "failed"}`. See [Loading ahead and freeing](../3d.md#loading-ahead-and-freeing). |
| `picked(in [tag])` | The answer: the ids under the point, topmost first, each once. `[]` means nothing with an id was there; `nil` means this input answers no pick with that tag (none was asked for in the last update). |
| `picked-top(in [tag])` | The topmost id, or nil. |

## What counts as under the point

The bounds are those of the view the last update returned, as drawn, after
`group` transforms. Each id covers the convex hull of what it drew, except
polygons and polylines:

- rects (rotated too), circles, outlines, lines (with their width);
- polygons by their own shape, concave ones too: the triangles they are cut into,
  so a point in a star's notch or an L's corner is not on them. An outlined
  polygon covers its inside as well as its edges;
- polylines by their stroke (width, joints and caps), so the inside of a U is not
  on it;
- sprites by their quad (pivot, rotation and flips included);
- text by its measured box (all lines, spaces too), bitmap font or TTF;
- tilemaps by their whole grid, empty cells too;
- a `group` with an id by the hull of all its children (so a rotated cross
  also covers the corners between its arms). Its children's own ids come first;
- 3D meshes by their bounding box projected through the camera. Meshes are
  ordered near to far, between the 2D drawn before the first 3D command
  (below them) and the 2D drawn after it (above).

The same id on several commands is listed once, at its topmost.

## Replays, timing and online games

- Picks are answered by the engine from `crates/gay-render/src/draw/` on the CPU, the same
  code on the desktop, in `shot` and in the browser's wgpu renderer.
  `input.picks` is part of the input, so `--record` writes it
  and `replay` and `shot` play it back.
- A sprite or font that has not loaded yet has no bounds until it has.
- Turn-based games (`tick-rate: 0`) get an extra update to answer a pick. A
  game that picks on every update then updates every frame.
- Picks from `init` are answered in the first update's input, as ones from
  `update` are in the next.
- Online games get no picks for now: each player's view and mouse differ, so
  an answer in the shared input would desync them. Online, pick with the
  prelude's own geometry (`collide`, `cam3-ray`) on the merged input instead.
