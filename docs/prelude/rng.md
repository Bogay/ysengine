# rng (`src/prelude/25-rng.ys`)

Random helpers built on `roll` (in [core](core.md)). Each takes the state and
returns `[value new-state]`, using and advancing `state.seed` the same way
`roll` does. Put a seed in the state in `init`, and keep the returned state:

```yaml
defn spawn(s):
  x s =: roll-range(s 0 640)
  hp s =: roll-int(s 1 3)
  kind s =: roll-pick(s ["bat" "slime" "ghost"])
  update s "enemies" conj: hash-map("x" x "hp" hp "kind" kind)
```

- `roll-int(state lo hi)`: a whole number from `lo` to `hi`, both included,
  so `roll-int(s 1 6)` is a die. `lo` must not be greater than `hi`.
- `roll-range(state lo hi)`: a float in `[lo, hi)`.
- `roll-pick(state coll)`: a random item of `coll`, or `nil` if it is empty.
- `roll-chance?(state p)`: `true` with probability `p` (`0` never, `1` always).
- `roll-shuffle(state coll)`: the items of `coll` in a random order, as a vector.
  It rolls once per item after the first, so an empty or one-item `coll`
  comes back with the seed unchanged.

The names start with `roll-` so they don't clash with Clojure's `shuffle` or a
game's own `pick`. The same seed always gives the same results, which keeps
replays and tests deterministic.
