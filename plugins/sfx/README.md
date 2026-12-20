# sfx

Sound effects for GAY Engine games as numbers in `data/sfx.yaml`, made into
sounds by the synth plugin when the game starts, and `sfx-editor`, a ui widget
that makes and tunes them: presets, sliders, mutate and a waveform. The
sketch's Sound and the editor's Sound effects tool (`editor/plugins/sound-fx/`)
use it.

Load it with `requires: [sfx, synth]` in a game's `config()` (synth is a native
plugin, which a game names itself), or copy this folder into a game's
`plugins/` to change it. The guide is
[docs/plugins/sfx.md](../../docs/plugins/sfx.md); the tests are in
`tests/sfx.ys`.
