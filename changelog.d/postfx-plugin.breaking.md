**Breaking: effects over a 3D picture are one plugin.** The new [`postfx`](docs/plugins/postfx.md) plugin draws
the 3D with ambient occlusion, bloom, tone mapping and smooth edges (anti-aliasing, new) over it, a key
each: `postfx/scene(world(s) {"ao" true "fxaa" true})`. It keeps them in the order that suits them,
fits a game's own post passes in between (`"custom"`), and `ao` now fades in the camera's fog.
It replaces the `ao` plugin: write `requires: [postfx]` for `requires: [ao]`, and
`postfx/posts({"ao" {"radius" 1}})` for `ao-posts({"radius" 1})`.
`examples/games/postfx` compares the picture with and without them.
