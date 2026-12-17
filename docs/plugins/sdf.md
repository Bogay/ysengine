# sdf: 2D shapes as signed distance fields

An optional package, not part of the prelude: smooth 2D shapes kept as plain data,
drawn by a shader made for them and measured on the CPU with the same data. A
signed distance field gives, for any point, how far it is from a shape's edge:
negative inside, positive outside. That makes shapes that melt into each other,
outlines and glows of any width, and hit tests that agree with the pixels. It is
plain YS in [`plugins/sdf/`](../../plugins/sdf/), built on `defshader`'s
[helper functions and loops](../drawing.md#helper-functions-and-loops).

## Using it

Name it in `config()`'s `requires:` (as [`examples/games/putty`](../../examples/games/putty/) does):

```yaml
defn config()::
  title: My game
  engine: '0.2'
  requires: [sdf]

defn blob(s): +["smooth-union" 16 ["move" s.x 120 ["circle" 30]] ["move" 200 120 ["box" 80 40]]]

blob-shader =: sdf-define("blob" blob({"x" 130}))

defn init(env):: {x: 130}
defn update(s input): s
defn view(s):
  =>: vector(sdf-draw(blob-shader blob(s) {"color" "#ff7a59" "line" 2 "line-color" "#fff"}))
```

A shape in code starts with `+[`: YS reads a line that starts with `[` as YAML, where
`(s.x)` is not an expression. Inside a call, a plain `[` is fine.

## Shapes

A shape is a vector: its op, then its numbers, then the shapes it is made of.
Coordinates are pixels with y down, as everywhere in the engine. Ops can be
strings, keywords or symbols.

| Shape | What it is |
|---|---|
| `["circle" r]` | a circle of radius r at the origin |
| `["box" w h]` | a w by h box centred on the origin |
| `["segment" x1 y1 x2 y2]` | a line with no width (round it for a capsule) |
| `["triangle" x1 y1 x2 y2 x3 y3]` | a triangle |
| `["move" x y shape]` | shape moved by x, y |
| `["rotate" a shape]` | shape turned by a radians about the origin (clockwise on screen, as y is down) |
| `["scale" s shape]` | shape scaled by s about the origin |
| `["round" r shape]` | shape grown by r, with rounded corners |
| `["ring" w shape]` | a band w wide along shape's edge |
| `["union" shape...]` | all of them |
| `["intersect" shape...]` | where they all overlap |
| `["subtract" a b]` | a with b cut out |
| `["smooth-union" k shape...]` | a union melted together over about k pixels |
| `["smooth-intersect" k shape...]` | an intersection with rounded seams |
| `["smooth-subtract" k a b]` | a cut with a rounded edge |

Build shapes from the state with plain functions, as `blob` does above, so the
view and the update use the same ones.

## Drawing

`sdf-define(name shape)` makes a shader named `name` for the shape's *structure*:
its ops and how they nest, not its numbers. Call it at the top level of `main.ys`
(or a file it loads), as you would write `defshader`. It returns the name.

`sdf-draw(name shape opts)` returns a draw command (a `rect` with that shader)
for a shape with the same structure and any numbers; the numbers go to the
shader as params each frame, so moving, turning, growing and melting cost
nothing extra. A shape with another structure is an error: define a second
shader for it. opts:

| Key | Default | |
|---|---|---|
| `color` | `"#fff"` | the fill (`"#0000"` for none) |
| `line` | 0 | an outline this many pixels wide, centred on the edge |
| `line-color` | `"#000"` | its colour |
| `glow` | 0 | a halo in the fill colour, fading over about this many pixels and gone at 4 x glow |
| `pad` | 0 | more room around the shape (the rect covers its bounds, the line and the glow) |

Any other key goes into the command as it is, such as `blend: add` or `unlit: true`.
Edges are antialiased at any zoom. A shape has at most 44 numbers
(`sdf-max-numbers`); the shader's params share 56 floats with the drawing's own.

## Measuring

These read the same data on the CPU, so a game's rules agree with what it draws:

| Function | Returns |
|---|---|
| `sdf-distance(shape [x y])` | the signed distance: below 0 inside |
| `sdf-inside?(shape [x y])`, `sdf-inside?(shape [x y] pad)` | whether the point is inside (or within pad pixels) |
| `sdf-bounds(shape)` | a box `[x0 y0 x1 y1]` the shape stays in (not always the tightest) |
| `sdf-numbers(shape)` | the numbers in order, as the shader gets them |
| `sdf-structure(shape)` | the shape without its numbers |
| `sdf-check(shape)` | the shape, or an error naming the part that is wrong |

They are plain arithmetic on numbers in the state, so they replay and stay in step
online like the rest of a game. The pixels are drawn in floats on the GPU and can
differ from the CPU's answer by a fraction of a pixel at an edge.

Points are in the shape's own pixels. If the command is drawn inside a `group`
that moves or scales, or under a scene camera, turn the mouse position into those
pixels first.

## In your own shaders

The package's shader helpers work in any `defshader` of a game that requires it:
`sdf-circle(p r)`, `sdf-box(p half-size)`, `sdf-segment(p a b)`,
`sdf-triangle(p a b c)`, `sdf-turn(p angle)`, `sdf-smin(a b k)`, `sdf-smax(a b k)`
and `sdf-shade(d color line line-color glow)`, which colours a distance the way
`sdf-draw` does. For example a ring of eight dots from an array param:

```yaml
defshader dots(uv color):
  pts =: param(vec2 8)
  p =: uv * 200
  d =:
    reduce _ 1000 range(8):
      fn(d i): min(d sdf-circle((p - pts.$i) 10))
  =>: sdf-shade(d color 0 vec4(0 0 0 0) 6)
```
