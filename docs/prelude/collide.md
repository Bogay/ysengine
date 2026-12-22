# collide: point, rect and circle tests

Overlap tests for points, rects and circles. The code is in
[`crates/gay-core/prelude/20-collide.ys`](../../crates/gay-core/prelude/20-collide.ys). A shape is a
plain map with string keys or a vector:

| Shape  | Keys              | or a vector |
| ------ | ----------------- | ----------- |
| point  | `x` `y`           | `[x y]` |
| rect   | `x` `y` `w` `h` (top-left corner and size, like `hit?`) | `[x y w h]`, like the [ui](ui.md) kit's rects |
| circle | `x` `y` `r` (centre and radius) | |

So `point-in-rect?([in.mouse.x in.mouse.y] [10 10 80 20])` tests the mouse against a
button's rect.

| Function | What it does |
| --- | --- |
| `point-in-rect?(p r)` | Is the point inside the rect? A point on the top or left edge is inside and one on the right or bottom edge is not, so a grid of rects covers every point exactly once. |
| `point-in-circle?(p c)` | Is the point inside the circle? |
| `circles-hit?(a b)` | Do two circles overlap? |
| `circle-rect-hit?(c r)` | Does the circle overlap the rect? |
| `hit?(a b)` | Rect against rect, maps or vectors (in [core](core.md)). |

Shapes that only touch do not count as a hit.

```yaml
defn bounce-ball(s):
  if circle-rect-hit?(s.ball s.paddle):
    then: assoc-in(s ["ball" "vy"] (0 - s.ball.vy))
    else: s
```

The engine's `circle` draw command takes `[x y r]`, so a ball kept as
`{"x" .. "y" .. "r" ..}` draws with `{"circle" [b.x b.y b.r]}`.
