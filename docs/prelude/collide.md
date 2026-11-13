# collide (`src/prelude/20-collide.ys`)

Overlap tests for points, rects and circles, all plain maps with string keys:

| Shape  | Keys              |
| ------ | ----------------- |
| point  | `x` `y`           |
| rect   | `x` `y` `w` `h` (top-left corner and size, like `hit?`) |
| circle | `x` `y` `r` (center and radius) |

- `point-in-rect?(p r)`: is the point inside the rect? A point on the top or
  left edge is inside and one on the right or bottom edge is not, so a grid of
  rects covers every point exactly once.
- `point-in-circle?(p c)`: is the point inside the circle?
- `circles-hit?(a b)`: do two circles overlap?
- `circle-rect-hit?(c r)`: does the circle overlap the rect?
- `hit?(a b)` (in [core](core.md)) covers rect against rect.

Shapes that only touch do not count as a hit.

```yaml
defn bounce-ball(s):
  if circle-rect-hit?(s.ball s.paddle):
    then: assoc-in(s ["ball" "vy"] (0 - s.ball.vy))
    else: s
```

The engine's `circle` draw command takes `[x y r]`, so a ball kept as
`{"x" .. "y" .. "r" ..}` draws with `{"circle" [b.x b.y b.r]}`.
