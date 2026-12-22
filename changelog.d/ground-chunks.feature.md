**Ground made of chunks without seams**: `mesh-heightfield` takes `"border"` (chunks shade alike
where they meet), `"step"` (fewer triangles far away) and `"skirt"` (no cracks between steps), and
a shader tiles an image with `image-repeat("rock" uv)`, to paint ground by height and slope
(docs/3d.md, "Ground made of chunks").
