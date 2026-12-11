# slice

The YS half of the `slice` native plugin (`crates/gay-slice`): cutting terrain and props
apart while a game runs. `requires: [slice]` loads both. See [docs/slice.md](../../docs/slice.md).

- `slice-heightfield-solid(heights w cell depth uv-scale?)`: a heightfield as a closed solid.
- `slice-terrain(mesh a b opts?)`: a slanted cut along a line on the ground: `{"stay" "fall"}`.
- `slice-piece-fx(id mesh opts?)`: a cut piece as a falling body of convex hulls.
- `slice-ground-fx(id mesh opts?)`: a mesh as fixed ground.
