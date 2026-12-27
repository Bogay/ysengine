# fxaa

Smooth edges for GAY Engine's 3D scenes. `fxaa-post` gives one post pass that finds the stair
steps along edges in the finished picture and blends them away, so the meshes and their shaders
stay as they are.

Load it with `requires: [fxaa]` in a game's `config()`, or copy this folder into a game's
`plugins/` to change it. The full guide is [docs/plugins/fxaa.md](../../docs/plugins/fxaa.md);
tests run with `scripts/test-packages.sh fxaa`.
