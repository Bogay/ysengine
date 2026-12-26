# ao

Ambient occlusion for GAY Engine's 3D scenes: corners, cracks and the ground under things
darken softly. `ao-posts` gives the post passes that find it in the depth of the finished
picture at half size, smooth it and darken the picture by it, so the meshes and their shaders stay as they
are.

Load it with `requires: [ao]` in a game's `config()`, or copy this folder into a game's
`plugins/` to change it. The full guide is [docs/plugins/ao.md](../../docs/plugins/ao.md);
tests run with `scripts/test-packages.sh ao`.
