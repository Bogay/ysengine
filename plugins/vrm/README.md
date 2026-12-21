# vrm

VRM avatars for GAY Engine: humanoid bone names, expressions as morph weights, MToon
materials as [toon](../toon/) looks, clips borrowed from an animation library by humanoid
bones, eyes and head that look at a point, and spring bones (hair, skirts) kept in the
game's state. VRM 0.x and 1.0 files both work; save a `.vrm` as `assets/<name>.glb`.

Load it with `requires: [vrm]` in a game's `config()` (it loads toon itself), or copy this
folder and toon's into a game's `plugins/`. The full guide is
[docs/plugins/vrm.md](../../docs/plugins/vrm.md); tests run with
`scripts/test-packages.sh vrm`.
