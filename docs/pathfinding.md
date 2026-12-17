# Pathfinding

`nav` is a [native plugin](plugins.md#native-plugins): pathfinding written in Rust and built
into the engine. It finds the cheapest way across a grid of square cells or hexes (A*), makes
one flow field that any number of chasers follow, and lists every cell a unit can reach for so
much movement. `examples/games/horde` uses it: three hundred chasers find their way to you around walls
and mud, and the walls you build.

```yaml
ROWS =::
- '#########'
- '#.....~.#'
- '#.###.~.#'
- '#.......#'
- '#########'

defn config()::
  requires: [nav]

defn init(env):
  hash-map "nav": nav-grid(ROWS ["." "~"] {"cost" {"~" 3}})   # "." and "~" are open, mud costs 3

defn update(s in):
  way =: nav-path(s.nav [1 1] [7 3])          # [[1 1] [1 2] [1 3] [2 3] ... [7 3]], or nil
  flow =: nav-flow(s.nav [player-cell])        # one search toward the player...
  step =: nav-step(flow chaser-cell)           # ...and each chaser's next cell from it
  ...
```

| Function | Gives |
| --- | --- |
| `nav-grid(rows passable opts)` | a grid to search, from rows of tiles (lists of values, or strings of one-letter tiles). `passable` says which tiles are open: a tile value, a list or set of them, a map, or a function of the tile; nil means all of them. Options: `"cost"`, a map from tile to what entering it costs (tiles it doesn't name cost 1) or a function of the tile (nil or false closes it); `"hex"`, the offset kind (`odd-r`, `even-r`, `odd-q` or `even-q`) for a hex map stored as rows. |
| `nav-path(nav from to opts)` | the cells from `from` to `to`, both included (so the next step is `second(way)`), or nil when there is no way. Options: `"diagonal"` (square cells: corners too, never across a closed corner), `"blocked"` (cells to go around, such as other units; never `to`), `"max"` (give up after looking at that many cells; default 10,000). |
| `nav-flow(nav goals opts)` | a flow field toward a goal cell, or a list of goals (whichever is nearest). Options: `"diagonal"`, `"blocked"` (cells left out), `"max"` (leave out cells further than that). |
| `nav-step(flow cell blocked)` | the next cell from `cell` toward the goal (the cell itself at a goal), or nil when there is no way. With `blocked` (a list or set of cells, such as where the other chasers are), a blocked next cell is swapped for the best free neighbour that is still closer, or the cell itself (wait). A set is quicker to look in when it holds every chaser. |
| `nav-move(nav flow x y step opts)` | one step, `step` pixels long, for a unit at world point `[x y]` following `flow` on square cells of `"cell"` pixels: toward the middle of `nav-step`'s next cell, or straight to `"goal"` `[x y]` once within `"near"` pixels of it (default 1.5 cells). Where the way is closed it slides along x or y alone, or stays. `"slow"` true divides `step` by the cost of the cell it is on. Gives the new `[x y]`, or nil when the field has no way from there. |
| `nav-dist(flow cell)` | what getting from `cell` to the goal costs, or nil. |
| `nav-cuts?(nav cells goals starts opts)` | would closing `cells` (a cell or a list) leave any of `starts` (a cell or a list) with no way to any of `goals`? For "can the player build here?" in a maze game. One search from the goals that stops once every start is reached, with no flow field made. A start that is itself closed (and not a goal), or off the grid, counts as cut off, as `nav-dist` gives nil for it. Options: `"diagonal"` (a closed corner is never cut across, as in `nav-flow`), `"blocked"`. |
| `nav-reach(nav from budget opts)` | every cell reachable from `from` for at most `budget`, `from` included, cheapest first: where a unit can move this turn. Options: `"diagonal"`, `"blocked"`. |
| `nav-set(nav cells cost)` | the grid with a cell (or each of a list of cells) costing `cost` to enter; nil closes it. For walls built and knocked down, doors, and so on. |
| `nav-cost(nav cell)` | what entering `cell` costs, or nil when it is closed or off the grid. |

Cells are `[x y]` on square grids (x the column, y the row, `[0 0]` at the top left) and axial
hexes `[q r]` on hex grids, as the [hex package](plugins/hex.md) has them: `rows` are its
offset cells (`hex-to-offset`), and the six neighbours are `hex-dirs`. Entering a cell costs
its cost, times sqrt 2 for a diagonal step. Keep costs at 1 or more, or the way found may not
be the cheapest; a cost below 0 is an error.

**The answers are the prelude's.** On square cells `nav-path` gives the same cells as
`tilemap-path`, `nav-flow` the same distances and next cells as `tilemap-flow` (read with
`nav-dist` and `nav-step` as with `flow-dist` and `flow-step`), and on hexes `nav-path` gives
the same hexes as `hex-path`. Ties break the same way, and the sums are the same numbers
(whole numbers stay whole until a diagonal step joins in, as in YS), so every machine and the
browser find the same paths tick for tick, and lockstep and rollback peers agree.
`crates/gay-ys-host/tests/nav.rs` checks this on random grids.

**Make the grid once, keep it in the state.** `nav-grid` looks at every tile (and calls
`passable` and `"cost"` for each), so make it in `init` or when the level changes, and change
single cells with `nav-set`. The other functions read the grid as it is.

**One flow field, many chasers.** A flow field is one search from the goal that every chaser
reads with a cheap `nav-step`. Make it when the goal moves to another cell (or on a timer, as
`examples/games/horde` does), not once per chaser.

**Moving many units along fields.** `nav-move` is the whole "walk along the field" step for a
unit that moves in pixels: it reads `nav-step`, aims at the next cell's middle and slides
along walls, in one call instead of a dozen YS ones. Saltmarch's 400-unit battle spent 3.4 ms
a tick on this in YS and 1.7 ms with `nav-move`; with `grid-separate` from the
[spatial plugin](spatial.md#keeping-a-crowd-apart) for pushing units apart, a tick went from
13.8 to 10.2 ms (800 units: 27.3 to 19.8 ms).

```yaml
p =: nav-move(s.nav flow u.x u.y (u.speed * in.dt) {"cell" 12 "goal" [gx gy] "slow" true})
u =: if(p assoc(u "x" p.0 "y" p.1) u)          # nil: no way from here
```

**Closing cells next to a route.** Two traps for "build only off the route" checks (use
`nav-cuts?` when you can, it answers the real question):

- With `"diagonal"`, a diagonal step needs both of its corner cells open, so closing the two
  cells beside a diagonal step closes the step, though neither is on the route. Count the corner
  cells of every diagonal step in the route (the cells sharing a row with one end and a column
  with the other) as part of it.
- `nav-step` returns nil from a cell with no way out (and `nav-dist` nil), so a unit that
  ignores nil never moves. Check for nil and give it something to do (wait, pick another
  goal, or the game's "stuck" rule).

## The values

The grid and the flow field are plain maps of a few flat vectors, so they print, save, replay
and roll back like the rest of the state, and YS can read them. A cell's slot is `y * w + x`
(on hex grids, its offset cell's).

| `nav-grid` | Holds |
| --- | --- |
| `"w"`, `"h"` | the columns and rows |
| `"shape"` | `"square"`, or the hex offset kind |
| `"cost"` | what entering each cell costs, or nil where it is closed |

| `nav-flow` | Holds |
| --- | --- |
| `"w"`, `"h"`, `"shape"` | as the grid's |
| `"diagonal"` | whether it was made with diagonal steps |
| `"dist"` | each cell's cost to the goal, or nil |
| `"next"` | each cell's next slot toward the goal, or nil |

## In YS

The prelude's `tilemap-path`, `tilemap-flow`, `flow-step`, `grid-path` and the hex
package's `hex-path` do the same searches in YS, more slowly, without the plugin.

## Speed

Desktop, release build, one cloud container, a grid with a fifth of it walls, corner to
corner with diagonal steps, milliseconds per call:

| Grid | `nav-grid` | `nav-path` | `tilemap-path` | `nav-flow` | `tilemap-flow` |
| --- | ---: | ---: | ---: | ---: | ---: |
| 32 x 18 | 0.07 | 0.04 | 5.5 | 0.08 | 10.4 |
| 64 x 36 | 0.26 | 0.29 | 41 | 0.43 | 57 |
| 128 x 72 | 1.5 | 1.5 | 168 | 1.6 | 241 |

`examples/games/horde` makes a flow field over 64 x 36 cells and moves 300 chasers with `nav-step`
about eight times a second, at about 2 ms a tick in all.
