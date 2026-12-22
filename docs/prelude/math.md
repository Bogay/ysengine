# math: scalar helpers and 2D vectors

Scalar helpers and 2D vectors. YS already has `round`, `floor`, `abs`,
`sqrt` and `pow`; use `clojure::math/sin`, `clojure::math/cos`, `clojure::math/atan2`
and `clojure::math/PI` for trig (`Math/sin` works too, but is about 80 times slower in the browser).
In `update`, prefer the [det](det.md) versions (`det-sin`, `det-cos`, `det-atan2`):
they give the same bits on the desktop and in the browser, so online games stay in step.
The code is in [`crates/gay-core/prelude/10-math.ys`](../../crates/gay-core/prelude/10-math.ys).

## Numbers

| Function | What it does |
| --- | --- |
| `lerp(a b t)` | `a` at `t = 0`, `b` at `t = 1`. `t` is not clamped. |
| `approach(x target step)` | Move `x` toward `target` by at most `step` without overshooting. Good for speeds: `approach(vx 0 (friction * input.dt))`. |
| `wrap(x lo hi)` | Wrap `x` into `[lo, hi)`. `wrap(-1 0 360)` is `359`. |
| `sign(x)` | `-1`, `0` or `1`. |
| `remap(x a1 a2 b1 b2)` | Map `x` from `[a1, a2]` to `[b1, b2]` (not clamped). |
| `round-to(x step)` | Round to the nearest multiple of `step`. `round-to(17 5)` is `15`. |
| `flash(t hz)` | `true` for the first half of each `1/hz`-second period, for blinking. `t` is a time in seconds, such as `input.tick / 60`. |

## Vectors

Vectors are `[x y]` pairs, so they fit in the JSON state and destructure
with `x y =: pos`.

| Function | What it does |
| --- | --- |
| `v-add(a b)`, `v-sub(a b)` | The sum and the difference `a - b`. |
| `v-scale(a k)` | `a` times the number `k`. |
| `v-len(a)` | The length of `a`. |
| `v-dist(a b)` | The distance between two points. |
| `v-norm(a)` | The unit vector in the direction of `a`. `[0 0]` stays `[0 0]`. |
| `v-from-angle(angle len=1)` | A vector at `angle` radians. 0 points right, and since y grows down, `clojure::math/PI / 2` points down. |

```yaml
defn update(s input):
  k =: input.keys
  dir =: v-norm([(if(k.right 1 0) - if(k.left 1 0)) (if(k.down 1 0) - if(k.up 1 0))])
  assoc s "pos": v-add(s.pos v-scale(dir (120 * input.dt)))
```
