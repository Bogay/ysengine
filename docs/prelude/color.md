# color: build, blend and convert colours

Build, blend and convert colours. Every function accepts any colour the engine
draws: `"#rgb"`, `"#rgba"`, `"#rrggbb"`, `"#rrggbbaa"`, or one of the engine's
names (`white`, `black`, `red`, `green`, `blue`, `yellow`, `gray`/`grey`,
`transparent`), or an `[r g b a]` list in 0–1 (alpha optional). They return a lowercase `"#rrggbb"` string, or `"#rrggbbaa"`
when the alpha rounds to less than `ff`, so the result goes straight into a draw
command's `color`. Anything else throws `not a color -- ...`.
The code is in [`crates/gay-core/prelude/50-color.ys`](../../crates/gay-core/prelude/50-color.ys).

Building colours:

- `rgb(r g b)` and `rgba(r g b a)`: r, g and b in 0–255, a in 0–1. Values
  are rounded and clamped, so `rgb(300 -5 127.6)` is `"#ff0080"`.
- `hsl(h s l)` and `hsla(h s l a)`: hue in degrees (any value, it wraps),
  saturation and lightness in 0–1. `hsl((i * 30) 0.8 0.55)` steps around the
  colour wheel.

Changing colours:

- `color-mix(a b t)`: blend from `a` (t = 0) to `b` (t = 1), alpha included.
  The blend is a straight line in sRGB, like CSS `color-mix(in srgb, ...)`.
- `color-lighten(c amt)` and `color-darken(c amt)`: move `c` toward white or
  black by `amt` in 0–1, keeping its alpha. `color-darken(c 0.3)` makes a
  shadow; `color-lighten(c 1)` is white.
- `color-alpha(c a)`: the same colour with alpha `a` in 0–1, for example
  `color-alpha("#5fd3ff" 0.2)` for a glow.

Reading colours:

- `color-rgba(c)` returns `[r g b a]` (r g b in 0–255, a in 0–1).
- `color-hsla(c)` returns `[h s l a]` (h in 0–360). To shift a hue:
  `h s l a =: color-hsla(c)` then `hsla((h + 40) s l a)`.

```yaml
defn view(s):
  base =: hsl((s.tick * 2) 0.7 0.5)
  =>: vector(
    hash-map("circle" vector(60 35 60) "color" color-alpha(base 0.15))
    hash-map("rect" vector(10 10 100 40) "color" base)
    hash-map("rect" vector(10 50 100 6) "color" color-darken(base 0.4)))
```
