# postfx

Effects over a finished 3D picture for GAY Engine: ambient occlusion, light shafts,
depth of field, bloom, tone mapping and smooth edges, a key each, and the game's own between them.
`postfx/scene` draws the 3D with them in the order that suits them, so the HUD drawn after it stays clean.

Load it with `requires: [postfx]` in a game's `config()`, or copy this folder into a game's
`plugins/` to change it. The full guide is [docs/plugins/postfx.md](../../docs/plugins/postfx.md);
tests run with `scripts/test-packages.sh postfx`.
