# pixel

A small pixel art editor for GAY Engine games, as a ui widget: tools, a
16-colour palette, frames with an animated preview, undo, and saving as a PNG
sprite sheet (with an atlas naming the frames) and as YAML to open again.
The sketch's Draw and the editor's Pixel art tool (`editor/plugins/pixel-art/`)
use it.

Load it with `requires: [pixel]` in a game's `config()`, or copy this folder
into a game's `plugins/` to change it. The guide is
[docs/plugins/pixel.md](../../docs/plugins/pixel.md); the tests are in
`tests/pixel.ys`.
