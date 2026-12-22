# ease: easing curves and tweens

Easing curves and tweens. Every curve maps `t` in `[0, 1]`, starting at 0 and
ending at 1. All but the back curves stay in `[0, 1]` on the way.
The code is in [`crates/gay-core/prelude/15-ease.ys`](../../crates/gay-core/prelude/15-ease.ys).

## Curves

`ease-in-sine`, `ease-out-sine`, `ease-in-out-sine`, and the same three for
`quad`, `cubic`, `circ`, `expo` and `back`, such as `ease-out-quad(t)`. They don't
clamp `t`. The `back` curves overshoot by about 10%: `ease-out-back` goes a
little past 1 and settles (a shard springing up, a panel popping in),
`ease-in-back` pulls back below 0 before it goes.

`ease(kind t)` picks a curve by name and clamps `t` to `[0, 1]` first. The
name drops the `ease-` prefix (`"out-quad"`, `"in-out-expo"`), and
`"linear"` is also allowed. An unknown name throws. Names are strings, so a
curve can be kept in the state.

```yaml
# Fade a title in over the first second.
alpha =: ease("out-sine" (input.tick / 60))
```

## Tweens

A tween is a plain map you keep in the state, so it survives the JSON round
trip, replays and hot reload. These tween one number or list that you store
and step yourself; to move entity fields or state values in one line, with
sequences, loops and events, use the [tween](tween.md) module.

| Function | What it does |
| --- | --- |
| `tween(from to dur kind="linear")` | A tween from `from` to `to` over `dur` seconds. `from` and `to` are numbers or equal-length vectors like `[x y]`. A `dur` of 0 or less jumps straight to `to`. |
| `tween-step(tw dt)` | The tween advanced by `dt` seconds (usually `input.dt`). Time stops at `dur`. |
| `tween-value(tw)` | The current, eased value. |
| `tween-done?(tw)` | True once the time has reached `dur`. |

```yaml
defn init(env)::
  slide:: tween([0 -40] [0 100] 0.6 "out-expo")

defn update(s input):
  assoc s "slide": tween-step(s.slide input.dt)

defn view(s):
  x y =: tween-value(s.slide)
  # draw the banner at x y
```
