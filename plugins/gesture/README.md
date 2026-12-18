# gesture

Drawn-stroke gestures: capture a stroke from the mouse or a finger and name the
shape it is (circle, triangle, square, star, zigzag, v, caret, line, or shapes of
your own), with a score from 0 to 1. Plain YS, with no engine support needed.

Load it with `requires: [gesture]` in a game's `config()` (see `examples/games/sigils`), or
copy this folder into a game's `plugins/` to change it. The full guide is
[docs/plugins/gesture.md](../../docs/plugins/gesture.md); the tests are in
`tests/gesture.ys`.
