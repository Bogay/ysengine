# det (`src/prelude/12-det.ys`)

Math that gives exactly the same result, to the last bit, on every machine:
`det-sin`, `det-cos`, `det-tan`, `det-atan`, `det-atan2(y x)`, `det-exp`,
`det-log` and `det-pow(x y)`. They take and return the same things as their
`clojure::math/` namesakes, and are within an ulp or two of the exact answer.

## Why

A game is deterministic as long as every machine computes the same numbers.
`+`, `-`, `*`, `/` and `sqrt` do: each one rounds once, the IEEE way,
everywhere. The `clojure::math/` functions come from Go's math library, and
that is built differently for each machine:

| | desktop, x86-64 | desktop, ARM (Apple Silicon) | browser (ys.wasm) |
|---|---|---|---|
| `exp`, `pow`, `sinh`, `cosh`, `tanh` | hand-written assembly | fused multiply-adds | plain Go |
| `sin`, `cos`, `tan`, `atan`, `log`, ... | plain Go | fused multiply-adds | plain Go |

So `clojure::math/exp` differs in the last bit between a Linux or Windows
desktop and the browser for about one input in six, and on a Mac nearly every
transcendental function can. That is invisible on screen, but in an
[online game](../multiplayer.md) the error grows tick by tick, and a desktop
player and a browser player end up in different games.

The `det-` versions are written in YS with only `+ - * /` (following fdlibm,
the same algorithms Go and Java use), so they come out the same everywhere.

## When to use them

- In `update` and `init`, for anything that ends up in the state, in games
  that may be played online (or whose replays should play back on any machine).
- `view` code can keep `clojure::math/`: a last-bit difference in where a
  sprite is drawn changes nothing.

The prelude already uses them where its results go into the state:
`v-from-angle`, the ease curves, particle emission and drag, `camera-follow`,
`cam3-orbit`, `cam3-follow`, `cam3-ray` and the quaternion helpers
(`quat-axis-angle`, `quat-from-euler`, `quat-slerp`). A test
(`state_helpers_use_det_math` in src/game.rs) keeps it that way.

## Cost

In the browser a `det-` call costs 20 to 60 µs (`det-pow` with a fractional
exponent about 150 µs), against about 2 µs for `clojure::math/`. Natively
both are fast. Fine for a few calls per tick; for hundreds, keep a table or
rotate with a precomputed sin/cos pair.

`det-pow` with a whole exponent up to 64 multiplies by squaring, which is
exact for small powers (`det-pow(2 -5)` is `0.03125`).
