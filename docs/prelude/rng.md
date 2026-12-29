# rng: dice, picks and shuffles

Random helpers built on `roll` (in [core](core.md)). The code is in
[`crates/gay-core/prelude/25-rng.ys`](../../crates/gay-core/prelude/25-rng.ys). Each takes the state
and returns `[value new-state]`, using and advancing `state.seed` the same way `roll` does. Put a
seed in the state in `init`, and keep the returned state:

```yaml
defn spawn(s):
  x s =: roll-range(s 0 640)
  hp s =: roll-int(s 1 3)
  kind s =: roll-pick(s ["bat" "slime" "ghost"])
  update s "enemies" conj: hash-map("x" x "hp" hp "kind" kind)
```

| Function | What it does |
| --- | --- |
| `roll-int(state lo hi)` | A whole number from `lo` to `hi`, both included, so `roll-int(s 1 6)` is a die. `lo` must not be greater than `hi`. |
| `roll-range(state lo hi)` | A float in `[lo, hi)`. |
| `roll-pick(state coll)` | A random item of `coll`, or `nil` if it is empty. |
| `roll-chance?(state p)` | `true` with probability `p` (`0` never, `1` always). |
| `roll-shuffle(state coll)` | The items of `coll` in a random order, as a vector. It rolls once per item after the first, so an empty or one-item `coll` comes back with the seed unchanged. |
| `roll-weighted(state weights)` | An item picked by weight. `weights` is a map `{item weight}` or a list of `[item weight]` pairs: `roll-weighted(s {"sword" 1 "potion" 5 "gold" 10})` gives gold ten times as often as the sword. Weights of 0 or less never come up; `nil` when they add up to 0. |
| `roll-normal(state mean sd)` | A float on a bell curve: most values near `mean`, about two thirds within `sd` of it. Good for damage spread, aim wobble and natural-looking sizes. |
| `roll-dice(state n sides)` | The total of `n` dice: `roll-dice(s 2 6)` is 2d6. |
| `roll-in-circle(state [x y] r)` | A point spread evenly over a disc (a burst, a spawn ring). |
| `roll-in-rect(state rect)` | A point inside a rect, `{"x" "y" "w" "h"}` or `[x y w h]`. |

## Shuffle bags

`bag-draw(state name items)` draws from a shuffled bag of `items`; when the bag is empty
it is refilled and shuffled again. Every item comes up exactly once per round, so luck
evens out (the "7-bag" of falling-block games, a fair deck of cards, enemy waves that
don't repeat the same kind five times). Bags live under `"bags"`, by name; passing
different `items` starts a new round. `bag-left(state name)` is what remains this round.

```yaml
piece s =: bag-draw(s "pieces" ["I" "J" "L" "O" "S" "T" "Z"])
```

## Streams

Every `roll-*` uses `state.seed`, so one extra roll anywhere (a spark, a random sound)
changes every roll after it. `roll-on(state stream f args...)` runs a roll on a separate,
named stream instead: `state.seed` stays as it is, and the stream's seed lives under
`"seeds"`. Give effects and other cosmetic randomness their own stream, and tuning them
never changes the gameplay rolls (the level, the loot, an online match).

A plugin rolls on a stream of its own name, so that using it doesn't change the game's rolls;
`gay lint` warns about one that doesn't ([`plugin-seed`](../lint.md#rules-and-groups)).

```yaml
n s =: roll-on(s "loot" roll-int 1 6)
p s =: roll-on(s "sparks" roll-in-circle [x y] 8)
```

`f` is any function that reads and writes only `"seed"` (`roll` and the `roll-*`
helpers above; not `bag-draw`). A new stream's first seed comes from `state.seed` and
the stream's name, so different names give different numbers. That first seed depends on
when the stream is first used; to pin it, put it in the initial state
(`"seeds" {"fx" 7}`).

## Stateless rolls

Some rolls happen deep inside a loop: a crit for each hit or a drop for each kill, hundreds
in one update. Passing the state through each of them is awkward. `roll-at(seed keys...)`
gives a float in [0, 1) from a seed and any numbers or strings, and
`roll-at?(seed p keys...)` is true with probability `p`. Neither reads or changes the state.
The same arguments always give the same number on every machine and runtime, so they're
safe for lockstep and rollback.

```yaml
crit =: roll-at?(s.seed 0.1 "crit" foe.id in.tick)
loot =: roll-at(s.seed "drop" foe.id)
```

Give each kind of roll its own key (`"crit"`, `"drop"`), and include something that
changes (the tick, a counter), or the same foe gets the same roll every time. Floats count
to 1/65536 of a unit, so pass the tick rather than the time; a whole float such as `3.0`
is the same key as `3`. Keywords and booleans count by their text. The mix is a 32-bit integer
hash (Wellons' lowbias32), with no visible pattern across neighbouring keys.

The names start with `roll-` so they don't clash with Clojure's `shuffle` or a
game's own `pick`. The same seed always gives the same results, which keeps
replays and tests deterministic.
