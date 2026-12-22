# det: math that gives the same bits on every machine

Math that gives exactly the same result, to the last bit, on every machine:
`det-sin`, `det-cos`, `det-tan`, `det-atan`, `det-atan2(y x)`, `det-exp`,
`det-log` and `det-pow(x y)`. They take and return the same things as their
`clojure::math/` namesakes, and are within an ulp or two of the exact answer.
The code is in [`crates/gay-core/prelude/12-det.ys`](../../crates/gay-core/prelude/12-det.ys).

## Why

A game is deterministic as long as every machine computes the same numbers.
`+`, `-`, `*`, `/` and `sqrt` do: each one rounds once, the IEEE way,
everywhere. On ysc the `clojure::math/` functions come from the Rust `libm`
crate on every target, so today they agree between machines too. They did not on
libys (before 0.3.0), whose Go math library was built differently for each
machine (hand-written assembly on x86-64, fused multiply-adds on ARM, plain Go in
the browser), and they still may change in the last bit with a `libm` release.
That is invisible on screen, but in an [online game](../multiplayer.md) the error
grows tick by tick, and two players on different engine builds end up in
different games.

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
(`state_helpers_use_det_math` in crates/gay-core/src/game/) keeps it that way.

## Cost

In the browser a `det-` call costs 20 to 60 µs (`det-pow` with a fractional
exponent about 150 µs), against about 2 µs for `clojure::math/`. Natively
both are fast. Fine for a few calls per tick; for hundreds, keep a table or
rotate with a precomputed sin/cos pair.

`det-pow` with a whole exponent up to 64 multiplies by squaring, which is
exact for small powers (`det-pow(2 -5)` is `0.03125`).
