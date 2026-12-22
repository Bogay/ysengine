# coll: finding, changing and removing items in lists

Finding, changing and removing items in lists. Games keep enemies, bullets and items as
vectors of maps, and these are the list chores nearly every game writes. Each one returns
a new value and leaves its input alone, like the rest of YS.
The code is in [`crates/gay-core/prelude/05-coll.ys`](../../crates/gay-core/prelude/05-coll.ys).

```yaml
defn enemy-at(s x y): find-index(s.enemies where("x" x "y" y))

defn hit(s id dmg):
  foes =: update-where(s.enemies where("id" id) \(assoc(_ "hp" (_.hp - dmg))))
  =>: assoc(s "enemies" remove-where(foes \(_.hp <= 0)))

defn say(s msg): assoc(s "log" push-capped(s.log msg 4))   # keep the last 4 lines
```

| Function | What it does |
|---|---|
| `where(k v ...)` | A predicate for maps with these values: `where("kind" "goblin" "hp" 3)`. An odd number of arguments is an error. |
| `find-index(coll pred)` | The index of the first item `pred` is true for, or nil. |
| `find-first(coll pred)` | The first item `pred` is true for, or nil. |
| `count-where(coll pred)` | How many items `pred` is true for. |
| `remove-at(v i)` | `v` without the item at `i` (unchanged when `i` is out of range or nil). |
| `insert-at(v i x)` | `v` with `x` put in at `i` (clamped to the ends). |
| `update-at(v i f args...)` | `v` with the item at `i` replaced by `f(item args...)`. A game that defines `update(s in)` replaces clojure's `update`, so use this instead of `update(v i f)`. |
| `update-where(v pred f args...)` | `f(item args...)` for every item `pred` is true for. |
| `remove-where(v pred)` | `v` without the items `pred` is true for. |
| `push-capped(v x n)` | `x` added at the end, keeping only the last `n` items (a message log, a trail). |
| `index-by(coll k)` | A map from each item's `k` to the item: `index-by(s.enemies "id")`. |
| `sum-by(coll f)` | The sum of `f` over `coll`. `f` is a function or a key: `sum-by(s.chests "gold")`. |
| `min-by(coll f)`, `max-by(coll f)` | The item with the smallest or largest `f` (a function or a key), or nil when `coll` is empty. The first of equal items wins. |
| `nearest(coll [x y])` | The item nearest to the point, or nil. An item is a map with `"x"` and `"y"`, a map with `"pos" [x y]`, or an `[x y]` pair. |
| `within(coll [x y] r)` | The items within `r` of the point, nearest first. |

`examples/games/delve` finds monsters and items and keeps its message log with these.
