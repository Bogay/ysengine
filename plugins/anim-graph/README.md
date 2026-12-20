# anim-graph

Animation state machines as data: a file in `animations/` with `states` says which clip
plays in which state and when it changes, and the changes crossfade without snapping,
for glTF, timeline and frame clips alike. Plain YS, with no engine support needed beyond
the prelude's `tl-mix` and players with `layers`.

Load it with `requires: [anim-graph]` in a game's `config()`, or copy this folder into a
game's `plugins/` to change it. The full guide is
[docs/plugins/anim-graph.md](../../docs/plugins/anim-graph.md); the tests are in
`tests/anim-graph.ys`.
