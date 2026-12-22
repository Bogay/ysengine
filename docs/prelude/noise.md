# noise: smooth random values

Smooth random values: the same seed and point always give the same value, nearby points
give nearby values, and from a distance it looks random. Use it for terrain heights,
caves, clouds, wind, a wobbling flame or a camera that drifts. Values are in -1..1.
The code is in [`crates/gay-core/prelude/26-noise.ys`](../../crates/gay-core/prelude/26-noise.ys).

It is gradient (Perlin-style) noise built on integer hashing and plain arithmetic, so the
desktop and the browser give the same bits, and a level made from a seed is the same for
every player.

```yaml
# A cave map from noise: walls where the noise is high.
defn make-cave(seed):
  g =: noise-grid(seed 40 30 0.15 3)
  =>: grid-map(g \(if((_1 > 0.15) "#" ".")))

# A flame that flickers the same way on every replay.
defn flame-size(s): 12 + (3 * noise1(9 (s.t * 4)))
```

| Function | What it does |
|---|---|
| `noise1(seed x)` | Noise along a line. Pass time as `x` for a value that drifts. |
| `noise2(seed x y)` | 2D noise. Features are about 1 unit apart, so scale the point: `noise2(seed (x * 0.05) (y * 0.05))` makes hills about 20 pixels across. It is 0 at whole-number points. |
| `noise3(seed x y z)` | 3D noise. Pass time as `z` to animate a 2D pattern smoothly. |
| `noise-fbm(seed p octaves)`, `(seed p octaves opts)` | Fractal noise: `octaves` layers, each twice as fine and half as strong, added and scaled back to -1..1. More octaves give rougher, more natural detail. `p` is `[x]`, `[x y]` or `[x y z]`. `opts`: `"lacunarity"` (how much finer each layer is, default 2) and `"gain"` (how much weaker, default 0.5). |
| `noise-grid(seed cols rows scale octaves)` | A grid of `noise-fbm` values, cell `[cx cy]` sampled at `[cx cy] * scale`, as rows like the [tilemap](tilemap.md) and [grid](grid.md) modules use. |

The seed is a whole number. Use a constant, or the state's `seed` when a level is made,
not a value that changes every tick (that gives new noise every frame). Different seeds
give unrelated patterns.

Cost: one `noise2` is about 10 µs on the desktop (ysc), so a 64x48 `noise-grid` with 4
octaves (about 12,000 samples) takes about 0.13 s. Make maps once, when a level starts,
and sample a few values per tick for wobble or wind.
