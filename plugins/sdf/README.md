# sdf

2D shapes as signed distance fields for GAY Engine games: circles, boxes,
segments and triangles, moved, turned, scaled, rounded and ringed, joined
with union, intersect and subtract, plain or smooth. Shapes are plain
data; `sdf-define` makes a shader for a shape's structure, `sdf-draw` draws
it, and `sdf-distance` measures the same data on the CPU for hit tests.

Load it with `requires: [sdf]` in a game's `config()` (see `examples/games/putty`),
or copy this folder into a game's `plugins/` to change it. The full guide is
[docs/plugins/sdf.md](../../docs/plugins/sdf.md); the tests are in
`tests/sdf.ys`.
