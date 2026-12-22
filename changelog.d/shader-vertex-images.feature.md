**A mesh shader's vertex part reads images**: `image("name" uv)` works in `defshader-vertex`, so
  a height map raises a grid, a wind map pushes grass, and a `feedback` canvas moves a water mesh.
  The two parts of a shader share its 4 images (docs/drawing.md, "Moving vertices by an image").
