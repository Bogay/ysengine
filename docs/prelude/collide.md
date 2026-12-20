# collide (`crates/gay-core/prelude/20-collide.ys`)

Overlap tests for points, rects and circles, as plain maps with string keys or
as vectors:

| Shape  | Keys              | or a vector |
| ------ | ----------------- | ----------- |
| point  | `x` `y`           | `[x y]` |
| rect   | `x` `y` `w` `h` (top-left corner and size, like `hit?`) | `[x y w h]`, like the [ui](ui.md) kit's rects |
| circle | `x` `y` `r` (center and radius) | |

So `point-in-rect?([in.mouse.x in.mouse.y] [10 10 80 20])` tests the mouse against a
button's rect.

- `point-in-rect?(p r)`: is the point inside the rect? A point on the top or
  left edge is inside and one on the right or bottom edge is not, so a grid of
  rects covers every point exactly once.
- `point-in-circle?(p c)`: is the point inside the circle?
- `circles-hit?(a b)`: do two circles overlap?
- `circle-rect-hit?(c r)`: does the circle overlap the rect?
- `hit?(a b)` (in [core](core.md)) covers rect against rect, maps or vectors.

Shapes that only touch do not count as a hit.

```yaml
defn bounce-ball(s):
  if circle-rect-hit?(s.ball s.paddle):
    then: assoc-in(s ["ball" "vy"] (0 - s.ball.vy))
    else: s
```

The engine's `circle` draw command takes `[x y r]`, so a ball kept as
`{"x" .. "y" .. "r" ..}` draws with `{"circle" [b.x b.y b.r]}`.
