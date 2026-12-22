# sfx: sound effects as numbers, and an editor for them

A built-in plugin over the [synth](../synth.md) native plugin: a game keeps its
sound effects as numbers in `data/sfx.yaml` (no sound files), makes them into
sounds when it starts, and plays them by name. `sfx-editor` is a
[ui](../prelude/ui.md) widget that makes and tunes them: the
[sketch](../commands.md)'s **Sound** and the [editor](../editor.md#sound-effects)'s
**Sound effects** tool are this widget. It grew out of `examples/games/sfxlab`
and is plain YS in [`plugins/sfx/`](../../plugins/sfx/).

synth is a native plugin, which loads only when the game names it, so a game
asks for both:

```yaml
defn config()::
  title: My game
  requires: [sfx, synth]

defn init(env):
  # data/sfx.yaml: {coin1: {wave: square, freq: 950, ...}, ...}
  apply fx: hash-map("score" 0) sfx-sounds(env)

defn update(s in):
  if in.pressed.space:
    then: fx(s {"sound" "coin1"})
    else: s
```

## The file

`data/sfx.yaml` maps a name to a `synth-sfx` parameter map
([docs/synth.md](../synth.md)), so `env.data.sfx` has them all. The editor
writes every parameter, rounded to 3 decimals; a hand-written one may leave
any out.

| Function | What it does |
| --- | --- |
| `sfx-sounds(env)` | A `make-sound` effect for each effect in `env.data.sfx`, named as in the file. Return them from `init` (or any update), then play one with `{"sound" name}` or `play-sound(name)`. |

## The editor

```yaml
defn init(env): hash-map("ui" ui-new() "sfx" sfx-new(get-in(env ["data" "sfx"])))

defn update(s in):
  ui =: sfx-editor(ui-begin(s.ui in) "sfx" [20 20 760 560] s.sfx)
  ui =: ui-end(ui)
  apply fx: merge(s hash-map("ui" ui "sfx" ui-value(ui "sfx" s.sfx))) ui-effects(ui)
```

The widget shows the effects by name on the left (click one to hear it, Delete
takes it away), **New** buttons that make an effect of a kind (`coin`,
`laser`, `explosion` ... `random`, a `synth-preset` named `<kind><n>`),
**Play**, **Mutate** (a cousin of it, `synth-mutate`), the wave, the name
(enter renames it), its waveform and length, and sliders for pitch, slide,
vibrato, arp, duty, attack, sustain, decay, punch, lowpass and highpass (0 is
off), repeat and volume. A change plays the effect once the mouse is let go,
as a sound named `sfx-<id>`, so pass the widget's `ui-effects` on. Its value
is the doc, and a change emits `"change"`.

- `sfx-new(sounds)`: a doc over a map of effects (the file's).
- `sfx-data(doc)`: what goes in the file. Write it with
  `fs-write-yaml("save" "data/sfx.yaml" sfx-data(doc))`.
- `sfx-add(doc kind)`, `sfx-mutate(doc)`, `sfx-remove(doc)`,
  `sfx-rename(doc name)` (refused when the name is taken), `sfx-params(doc)`
  (the current effect's parameters).
- `SFX-KINDS`, `SFX-WAVES`, `SFX-SLIDERS` (`[key label min max step]`; pitch
  is on a log2 scale).

The tests are in `plugins/sfx/tests/sfx.ys` (`scripts/test-packages.sh sfx`).
A music editor is not part of it yet.
