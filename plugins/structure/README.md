# structure

Breakable structures for 3D physics: straight walls in running bond and round
towers, built from box bricks each welded to its neighbours with welds that
snap past a force. The bricks are packed, so thousands of them cost YS almost
nothing to update and draw.

Load it with `requires: [physics, structure]` in a game's `config()` (see
`examples/games/rampart`), or copy this folder into a game's `plugins/` to change it.
The full guide is [docs/plugins/structure.md](../../docs/plugins/structure.md);
the tests are in `tests/structure.ys`.
