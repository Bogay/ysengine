# Changes to boolmesh 0.2.3

This is [boolmesh](https://github.com/komietty/boolmesh) 0.2.3 by Saki Komikado (MPL-2.0, `LICENSE`)
with two changes for GAY Engine's `csg` plugin. Go back to the crates.io release when it has both.

1. `src/manifold/mod.rs`: `Manifold::new_unmerged`, which is `new_with_values` without merging
   points in the same place. Merged, two parts of a solid that touch along an edge share that edge
   between four faces, and the mesh is refused, though `compute_boolean` itself makes such results.
2. `src/lib.rs`, `compute_boolean`: an error when the triangles that come out don't pair up.
   A mesh that goes through itself can do that, and `simplification` then indexed past the end of
   its lists: a panic, which stops a browser page.

`Cargo.toml` is cut down: the `rayon` and `bevy` features and the example are gone.
