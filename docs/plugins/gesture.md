# gesture: name the shape of a drawn stroke

An optional plugin, not part of the prelude: it follows a stroke drawn with the
mouse or a finger and says which shape it is, for spells cast by drawing a sigil,
swipes, or quick commands. It is plain YS in [`plugins/gesture/`](../../plugins/gesture/).
`examples/games/sigils` shows it.

## Using it

```yaml
defn config()::
  title: Sigils
  engine: '0.3'
  requires: [gesture]

defn init(env): hash-map("g" nil "cast" nil)

defn update(s in):
  g =: gesture/step(get(s "g") in)          # follow the mouse or the first finger
  done =: get(g "done")                     # the stroke, the update it is let go
  m =: when(done gesture/match(done))       # {"name" "circle" "score" 0.97}, or nil
  =>: assoc(s "g" g "cast" (m || get(s "cast")))

defn view(s):
  =>: gesture/view(get(s "g") {"color" "#ffd38a"})   # the stroke being drawn
```

`gesture/feed` does the same as `gesture/step` for any pointer, such as a cursor a stick moves, and
`gesture/add` adds a shape of your own to the built-in `gesture/templates()`. The
[API reference](https://gay-engine-website.bogay.workers.dev/doc/gesture/)
lists every function, from the comments in the plugin's source.

## How it matches

It uses Protractor (Yang Li, CHI 2010), a close relative of the $1 recogniser.
A stroke is resampled to 32 points evenly spaced along it, moved so their centre is
at 0 and scaled to unit size, so where and how big it is drawn, and how fast,
don't matter. It is then compared with each template by the angle between the two,
with the stroke turned (up to `turn`) to fit best. The score is 1 for the same shape
and falls to 0 at a right angle. Matching a stroke against the built-ins takes well
under a millisecond, and only happens once, when the stroke ends.

Shapes that differ mainly in their corners score close together. A circle scores
about 0.92 as a square, for example, so keep `min-score` high when a mistake costs
something, or compare the first two of `gesture/scores`. A stroke is one line: a
sigil drawn in two strokes needs two matches, or a game's own rule for joining
them. Only shapes are compared, not where a stroke is drawn on the screen, so a
game that cares (a sigil drawn over an enemy, say) checks the stroke's points
itself. There is no webcam or hand tracking: the engine has no camera input.
