# toon

Toon (cel) shading for GAY Engine's 3D meshes: two tones with a soft edge and a
tinted shade, rim light, a highlight band on hair, a gentler face, ramp images,
outlines drawn as an inverted hull (pushed out along the vertex part's `smooth-normal`, so
hard-edged meshes like the built-in cube keep their faces joined), and inner lines (`toon-edges`) found in
the drawn frame from depth, normals and parts. The shaders are `defshader`s that light an
`unlit` mesh themselves from the scene's sun, so the sun's shadows still fall on
it; `toon-mesh` draws a model with them, a look per glTF material.

Load it with `requires: [toon]` in a game's `config()`, or copy this folder into a
game's `plugins/` to change it. The full guide is
[docs/plugins/toon.md](../../docs/plugins/toon.md); tests run with
`scripts/test-packages.sh toon`.
