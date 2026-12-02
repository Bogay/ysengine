# procgen: caves, rooms, walks and spread-out points

`procgen` is an optional package in [`packages/procgen/`](../../packages/procgen): level
makers for roguelikes, cave games and anything that needs a map or a scatter
of points made from a seed. It is not part of the prelude, so a game that
doesn't use it doesn't get its names.

![Caves, rooms, a random walk and Poisson-disc points](procgen.png)

## Using it

Copy the folder into the game's `plugins/` (leave out `tests/`):

```bash
cp -r packages/procgen games/mygame/plugins/ && rm -r games/mygame/plugins/procgen/tests
```

When the engine's built-in packages land, `requires: [procgen]` in `config()`
will load it without a copy. [`games/delve`](../../games/delve) uses it for
levels 4 to 6 and keeps a copy in `games/delve/plugins/procgen/`;
`scripts/test-packages.sh` fails if that copy and `packages/procgen/` differ.

It builds on the prelude's [grid](../prelude/grid.md) helpers (flood fill,
regions, lines) and works with [noise](../prelude/noise.md) grids.

## Seeds and plain data

Every maker takes the state and returns `[value new-state]`, rolling with
`state.seed` the way `roll-int` does. So the same seed always makes the same
level, on every machine and in online games, and the result is plain data
you keep in the state, save, or send:

```yaml
g s =: procgen-caves(s 48 32)
```

Making a level uses many rolls. To keep them apart from the game's other
rolls (fights, loot), run the maker on its own stream with `roll-on`; then
`state.seed` doesn't move and a level change doesn't change any other roll:

```yaml
g s =: roll-on(s "level" procgen-caves 48 32)
```

Grids are the same as the tilemap and grid modules: a vector of rows, each a
vector of tiles, with cells as `[cx cy]` from the top left. Walls are `"#"`
and floor `"."` unless `opts` says `"wall"` and `"floor"`; the outer edge is
always wall. All `opts` are optional (`nil` is fine).

## Caves

```yaml
g s =: procgen-caves(s cols rows opts)
```

Cellular automata: the grid starts with random walls (`"fill"`, 0.45 of the
cells), then `"steps"` (4) rounds where a wall stays a wall with `"survive"`
(4) or more wall neighbours and a floor turns to wall with `"birth"` (5) or
more, counting outside the grid as wall. Lower `fill` gives roomier caves,
more steps smoother ones.

Smaller caves cut off from the rest are handled by `"keep"`:

| `keep` | |
|---|---|
| `"largest"` (default) | only the biggest cave stays; the others become wall |
| `"connect"` | a bent tunnel joins each smaller cave to the nearest cell of the biggest |
| `"all"` | leave them |

## Rooms and halls

```yaml
d s =: procgen-rooms(s cols rows opts)
d.grid     # the level
d.rooms    # [{"x" "y" "w" "h"} ...]
d.halls    # [[cell ...] ...], one per cut
```

Binary space partition: the grid is cut in two across its longer side, and
each half again, `"depth"` (4) times or until a part is too small to hold
two rooms. Each part gets one room between `"min-room"` (3) and
`"max-room"` cells a side, with wall around it, and the two halves of every
cut are joined by a hall between their nearest rooms, bent once. Every room
can reach every other. `procgen-rect-center(room)` and
`procgen-rect-cells(room)` help with placing things in rooms.

## Random walks

```yaml
g s =: procgen-walk(s cols rows opts)
```

A digger starts at `"start"` (the middle) and steps up, down, left or right
at random, digging floor, until `"ratio"` (0.4) of the cells inside the edge
are floor (or after `"steps"`, 100 per cell). The floor is all connected and
winds more than a cave.

## Points

```yaml
pts s =: procgen-poisson(s [x y w h] r opts)
```

Poisson-disc sampling (Bridson's algorithm): points spread evenly over a
rect (`[x y w h]` or `{"x" "y" "w" "h"}`), no two closer than `r` and no gap
much wider than `2r`. Good for trees, stars, pickups or spawn points that
shouldn't clump. `"tries"` (30) is how many points it tries around each one
before giving up on it; `"max"` stops after that many points. The points are
floats; the angles use `det-cos`/`det-sin`, so every machine gets the same.

For grids, `procgen-scatter` picks up to `n` cells from a list, no two closer
than `gap` cells (straight-line), in random order (`n` nil takes as many as
fit):

```yaml
floor =: grid-where(g \(_ == "."))
spots s =: procgen-scatter(s floor 6 4)
```

## Noise bands and carving

`procgen-bands` turns a grid of numbers, such as a
[noise-grid](../prelude/noise.md), into tiles: each value takes the tile of
the first `[limit tile]` band whose limit is above it, and a `nil` limit
takes the rest.

```yaml
g =: procgen-bands(noise-grid(seed 48 32 0.1 4) [[-0.25 "~"] [0.3 "."] [nil "#"]])
```

`procgen-carve(g cells tile)` sets every cell of a list (rooms, halls,
`grid-line`) to a tile.

## Placing the start and the stairs

The prelude's `grid-flood` returns cells nearest first, so its last cell is
the one farthest from where it started: a good place for the stairs.

```yaml
start s =: roll-pick(s grid-where(g \(_ == ".")))
stairs =: last(grid-flood(g start \(_ != "#")))
```

## Speed

On ysc, making all four of the picture above (60 x 38 cells each, about 200
points) takes about 17 ms, so make levels when one starts, not every tick.

## Tests

`scripts/test-packages.sh procgen` runs `packages/procgen/tests/` in a
throwaway game (`RUNTIME=libys` for libys); `scripts/check.sh` runs it for
every package.
