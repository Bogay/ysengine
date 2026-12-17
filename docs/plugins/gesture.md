# gesture: name the shape of a drawn stroke

An optional package, not part of the prelude: it follows a stroke drawn with the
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
  g =: gesture-step(get(s "g") in)          # follow the mouse or the first finger
  done =: get(g "done")                     # the stroke, the update it is let go
  m =: when(done gesture-match(done))       # {"name" "circle" "score" 0.97}, or nil
  =>: assoc(s "g" g "cast" (m || get(s "cast")))

defn view(s):
  =>: gesture-view(get(s "g") {"color" "#ffd38a"})   # the stroke being drawn
```

| Function | What it does |
|---|---|
| `gesture-step(g in)` | the tracker `g` (nil to start) after this update's input: while the first finger on the screen, or else the mouse's button, is down, its position joins the stroke (once it has moved 2 px); the update it comes up, the stroke is in `"done"`, for that update only. Returns `{"drawing" bool "points" [[x y] ...] "done" [[x y] ...]}`. |
| `gesture-feed(g p down)` | the same for any pointer: `p` is `[x y]` and `down` whether it draws now. Use it for a cursor a stick moves, with a button held to draw. |
| `gesture-match(points [templates] [opts])` | the template the stroke is most like, `{"name" n "score" s}`, or nil when the stroke is under `"min-size"` (24 px) across, or nothing scores `"min-score"` (0.8). `"turn"` (0.7854 radians, an eighth of a turn) is how far the stroke may be turned to fit, so a slanted square is still a square but a `v` is not a `caret`. |
| `gesture-scores(points [templates] [opts])` | every template's score, best first: `[{"name" "score"} ...]`, to tune `min-score` or to see what a stroke came close to. |
| `gesture-templates()` | the built-in templates: `circle`, `triangle`, `square`, `star` (five points, drawn without lifting), `zigzag` (a Z), `v`, `caret` (`^`) and `line` (across). Closed shapes match from any corner and either way round, and open ones from either end. |
| `gesture-add(templates name points)` | the templates with one more shape for `name`, from a stroke as drawn. Add a few strokes under one name to make it easier to hit. Start from `gesture-templates()` to keep the built-ins, or from `{}` for only your own. |
| `gesture-view(g opts)` | the stroke being drawn, as a `polyline` command in a list (empty when there is none). `"color"` (`#ffffff`) and `"width"` (3). |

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
something, or compare the first two of `gesture-scores`. A stroke is one line: a
sigil drawn in two strokes needs two matches, or a game's own rule for joining
them. Only shapes are compared, not where a stroke is drawn on the screen, so a
game that cares (a sigil drawn over an enemy, say) checks the stroke's points
itself. There is no webcam or hand tracking: the engine has no camera input.
