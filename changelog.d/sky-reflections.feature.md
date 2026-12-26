**Meshes can mirror the sky.** A `defshader` on a mesh reads the camera's sky in any direction with
`sky(dir)`, or `sky(dir blur)` for a duller surface, and `scene-light` is all the light the surface
takes, point and spot lights included. docs/drawing.md, "Shaders on meshes", has a shiny material.
