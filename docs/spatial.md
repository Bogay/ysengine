# spatial: a spatial hash for crowds

`spatial` is a [native plugin](plugins.md#native-plugins): four functions, written in
Rust and built into the engine, that find which entities are near a point and which pairs
are near each other without checking every entity against every other
([#319](https://github.com/Bogay/ysengine/issues/319)), and push a crowd apart. `examples/games/swarm` uses it.
The code is in [`crates/gay-spatial/`](../crates/gay-spatial/).

```yaml
defn config():
  requires: [spatial]

defn update(s in):
  g =: spatial/grid(s.ents 16)          # once a tick: the entities in cells of 16 px
  near =: spatial/near(g in.mouse.x in.mouse.y 16)   # indexes of the ones within 16 px of the mouse
  hits =: spatial/pairs(g 16)              # every pair [i j], i < j, within 16 px of each other
  ...
```

| Function | Gives |
| --- | --- |
| `spatial/grid(ents cell)` | the grid of `ents` in square cells of side `cell`. An entity is a map with `x` and `y`, a map with `pos` `[x y]`, or a vector `[x y]`, as for the prelude's `nearest` and `within`. |
| `spatial/near(g x y r)` | the indexes (into `ents`) of the entities within `r` of `[x y]`, lowest first. None for a negative `r`. |
| `spatial/pairs(g r)` | every pair `[i j]` with `i < j` of entities within `r` of each other, sorted. `r` defaults to the cell size. |
| `spatial/separate(g r opts)` | for each entity, the push `[dx dy]` that moves it away from the others within `r`: half the overlap `r - d` from each, along the line between them. Options: `share` (instead of half), `nudge` (two at one spot move this far apart along x, the lower index left; default `r / 16`), `every` `[n k]` (only entities whose index is `k` mod `n` move, so `[2 rem(tick 2)]` moves half the crowd each tick; the rest get `[0 0]`). |

"Within" is `dx*dx + dy*dy <= r*r`, in floats, so an entity exactly `r` away counts.

**Make the cell the query radius.** A query looks at the cells within `ceil(r / cell)` of
the point's own: the 3x3 block when `r <= cell`. Smaller cells mean more of them to look
at, bigger ones more entities to check in each. A radius much bigger than the grid looks at
every entity, which gives the same list.

**Build the grid once a tick**, after the entities move, and query it as often as you like
in that tick. The grid is a plain map (below), so it can be kept in the state, but it
describes the entities as they were when it was built.

**The lists are the same everywhere.** The same entities give the same lists in the same
order on every machine and in the browser, so lockstep and rollback peers agree tick for
tick. Indexes, not entities, keep the lists small: `get(ents i)` gets one back.

## Keeping a crowd apart

`spatial/separate` does the "push away from the ones I stand on" step that RTS units, swarms
and crowds need every tick, in one call. The game adds each push, checking walls itself:

```yaml
defn separate(s us):
  pushes =: spatial/separate(spatial/grid(us 7) 7 {"every" [2 rem(s.tick 2)]})
  =>: mapv(\(push-unit s _1 _2) us pushes)    # moves the unit by the push unless a wall is there
```

Saltmarch's 400-unit battle spent 3.3 ms a tick on this in YS, 1.9 ms with
`spatial/separate` (most of the rest is its own wall checks); at 800 units, 7.4 ms
went to 3.6 ms.

## The grid

The grid is a map of a few flat vectors, so it can print and go in the state, and YS can
read it:

| Key | Holds |
| --- | --- |
| `"cell"` | the cell size, a float |
| `"xs"`, `"ys"` | each entity's position, as floats |
| `"order"` | the indexes, by cell, then index |
| `"keys"` | the cell of each index in `"order"`, as one number: `cx * 2^32 + cy` |
| `"cells"` | each cell's first place in `"order"` |

Entity `i` is in the cell `[floor(x / cell) floor(y / cell)]`. Entities further out than
about 2 billion cells (2^31) are an error.

## In YS

The same functions in YS are in
[`crates/gay-spatial/reference.ys`](../crates/gay-spatial/reference.ys): copy it into the
game's `plugins/spatial/` (and leave `spatial` out of `requires:`) to read or change them;
they run more slowly. It is the reference the plugin is tested against: both build the same grid and
give the same lists (`crates/gay-ys-host/tests/spatial.rs`).

## Cost

Desktop, release build, one 4-core cloud container, entities spread over 640 x 360, cells
and radius 16, milliseconds for `spatial/grid` then `spatial/pairs` (and for `spatial/grid`
then one `spatial/near` per entity):

| Entities | Pairs | Native: pairs | Native: near each | YS reference: pairs | YS reference: near each |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 200 | 25 | 0.2 | 0.6 | 4.8 | 4.9 |
| 500 | 312 | 0.9 | 1.5 | 21 | 21 |
| 1,000 | 1,453 | 3.0 | 4.4 | 77 | 81 |
| 2,000 | 6,718 | 12.7 | 8.2 | 278 | 268 |

Most of the native time is making the result: each YS vector, even a pair `[i j]`, costs about 300
bytes on ysc (4 KB when this was measured). Fewer, bigger queries (one `spatial/pairs` instead of a
`spatial/near` per entity) are the cheaper way to ask.
