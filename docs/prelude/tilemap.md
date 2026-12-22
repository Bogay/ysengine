# tilemap: tile grids, collision and paths

Tile grids: read them from text, look up and change cells, convert between
world pixels and cells, collide a moving rect with solid tiles, and find
paths with A* (with costs per tile), flow fields for many chasers, paths
on any grid or waypoint graph, and move along a path. Draw a grid with the
`tilemap` draw command (see [Tilemaps](../drawing.md#tilemaps)), which `tilemap-view` builds for you.
For edge and corner tiles picked from a cell's neighbours (autotiling), see
[terrain](terrain.md).
The code is in
[`crates/gay-core/prelude/65-tilemap.ys`](../../crates/gay-core/prelude/65-tilemap.ys) and
[`crates/gay-core/prelude/67-path.ys`](../../crates/gay-core/prelude/67-path.ys).

A **grid** is a vector of rows, each a vector of tile values. A tile value can
be anything: a character like `"#"`, a sheet index, a region name. A **cell**
is `[cx cy]` (column, row), with `[0 0]` at the top left. **`size`** is the
size of a tile in world pixels: a number, or `[w h]`.

Arguments named `solid` or `passable` say which tile values count. They can be
a function of the tile value (`\(_ != "#")`), a list of values (`["#" "~"]`),
a set or map, or one value (`"#"`).

World positions assume the grid's top-left corner is at world `(0, 0)`. When
it isn't (a scene tilemap layer drawn at `x` / `y`), pass an **origin** as the
optional last argument of `world-to-cell`, `cell-to-world`, `cell-center`,
`tilemap-hit?` and `tilemap-move`: either `[x y]` or an options map holding
`"origin" [x y]`. Calls without it work as before. The options map can also
hold `"shape"` (see [Diamond maps](#diamond-maps-isometric-and-staggered)).

## Grids

| Function | What it does |
| --- | --- |
| `tilemap-parse(text)` | One row per line and one tile per character, so `"#.\n.#"` becomes `[["#" "."] ["." "#"]]`. Blank lines are skipped. |
| `tilemap-parse(text legend)` | Each character becomes `legend[ch]`; characters not in the legend stay as they are. |
| `tilemap-cols(grid)`, `tilemap-rows(grid)` | The size of the grid. |
| `tile-at(grid cx cy)` | The tile at a cell, or `nil` outside the grid. |
| `tile-set(grid cx cy v)` | The grid with one cell changed (no change outside it). |
| `tilemap-find(grid want)` | Every cell whose tile is `want` (or passes it, if it is a function), in reading order. `tilemap-find(grid "@").first()` finds a start position. |

```yaml
LEVEL =: |
  #######
  #@..$.#
  #######

defn init(env):
  grid =: tilemap-parse(LEVEL)
  start =: tilemap-find(grid "@").first()
  # Turn the markers into floor once you have read them out.
  floor =: reduce(\(tile-set(_1 _2.0 _2.1 ".")) grid tilemap-find(grid ["@" "$"]))
  =>: hash-map("map" floor "px" start.0 "py" start.1)
```

## Cells and world positions

| Function | What it does |
| --- | --- |
| `world-to-cell(x y size [origin])` | The cell containing a point (floors, so negative positions land in negative cells). |
| `cell-to-world(cx cy size [origin])` | A cell's top-left corner, as `[x y]`. |
| `cell-center(cx cy size [origin])` | A cell's centre. |

```yaml
# A layer drawn at x 100, y 40 with 16 px cells.
world-to-cell(130 50 16 [100 40])          # [1 0]
cell-center(1 0 16 {"origin" [100 40]})    # [124 48]
```

## Diamond maps (isometric and staggered)

A grid drawn with `shape: isometric` or `shape: staggered` (see
[Tilemaps](../drawing.md#tilemaps)) has diamond cells. Pass the shape in the
options map, `{"origin" [x y] "shape" "isometric"}` (a scene tilemap layer is
such a map already), and `world-to-cell` finds the diamond a point is in,
while `cell-to-world` and `cell-center` give its box's top left and its
centre. `size` is the diamond's width and height.

- **isometric**: a square grid turned 45°. Cell `[cx cy]`'s box is at
  `(cx - cy) * w/2`, `(cx + cy) * h/2`, so columns run down-right and rows
  down-left from `[0 0]` at the top. Neighbours are the same cells as on a
  square grid, so `tilemap-path`, `tilemap-flow` and smoothing work as they
  are.
- **staggered**: rows of diamonds `h/2` apart, odd rows half a cell to the
  right, which makes a rectangular map. A cell's four edge neighbours are
  different from a square grid's: `tilemap-path`, `tilemap-flow`,
  `tilemap-path-points` and `scene-path` step between them when their
  options hold `"shape" "staggered"` (with `"diagonal" true`, also to the
  diamonds that touch at a corner). `"smooth"` is ignored there.
- `cell-neighbors(cx cy [opts])`: the edge neighbours of a cell: up, right,
  down, left on a square or isometric map (on screen an isometric "up" is
  up-right), up-right, down-right, down-left, up-left on a staggered one.
  `"diagonal" true` adds the corners. They may be outside the grid.
- `grid-to-world(gx gy size [origin])` and `world-to-grid(x y size [origin])`:
  between world points and grid space, where cell `[cx cy]` covers `cx` to
  `cx + 1` and `cy` to `cy + 1`. Square and isometric maps only (a
  staggered map has no straight grid space, and these throw there).

`tilemap-hit?`, `tilemap-move` and `tilemap-colliders` work on square cells
and throw for another shape. On an isometric map keep a walker's position in
grid space and collide there, then draw it where `grid-to-world` puts it:

```yaml
# p is {"x" "y" "w" "h"} in cells; the map's diamonds are 64 x 32 at [320 40].
p =: tilemap-move(p (dx * dt) (dy * dt) grid 1 "#")
at =: grid-to-world((p.x + (p.w / 2)) (p.y + p.h) [64 32] {"origin" [320 40] "shape" "isometric"})
# draw the hero's feet at `at`, in a y-sorted group with the trees
```

## Collision

| Function | What it does |
| --- | --- |
| `tile-solid?(grid cx cy solid)` | Is the cell solid? Cells outside the grid are solid, so nothing leaves the map. |
| `tilemap-hit?(rect grid size solid [origin])` | Does a rect (`x` `y` `w` `h`) overlap a solid tile? Edges that only touch don't count, like `hit?`. |
| `tilemap-move(rect dx dy grid size solid [origin])` | The rect moved by `dx`, then by `dy`, stopping flush against solid tiles, with its new `x` and `y` plus `hit-x` and `hit-y`: true when that axis was blocked. Other keys are kept, so you can pass a whole entity. |

`tilemap-move` moves one axis at a time, which lets a box slide along a wall. Long moves go at most
one tile per step, so fast objects don't pass through walls. The rect should start outside solid
tiles.

```yaml
defn step-player(p dt grid):
  p =: tilemap-move(p (p.vx * dt) (p.vy * dt) grid 16 "#")
  # Landing on (or bumping into) something stops vertical speed.
  if p.hit-y: assoc(p "vy" 0) p
```

### Physics bodies for the solid tiles

| Function | What it does |
| --- | --- |
| `tilemap-colliders(grid size solid [opts])` | Fixed [physics](physics.md) bodies for the solid tiles, as a vector of `phys-add` effects. Each row's runs of solid cells become one box, and a run with the same columns on the rows below joins it, so a wall is one body. |

| Key | Default | Meaning |
| --- | --- | --- |
| `"origin"` | `[0 0]` | The grid's top left in the world. |
| `"id"` | `"tile"` | The ids' prefix, giving `"tile-COL-ROW"` for a box's top left cell. |
| `"top"` | | `{tile h}`: those tiles are a box `h` high at the top of the cell, for planks and ledges; neighbours with the same `h` join into one. |
| any body key | | `"friction"`, `"restitution"`, ..., given to every body. |

```yaml
defn start-level(s):
  ground =: scene-path-layer(s "ground")      # its grid, cell size, x and y
  bodies =: tilemap-colliders(ground.grid ground.size ["grass" "dirt" "stone"]
    {"origin" [get(ground "x" 0) get(ground "y" 0)] "top" {"plank" 6} "friction" 0})
  apply fx: s phys-world({"gravity" [0 900]}) bodies
```

## Paths

| Function | What it does |
| --- | --- |
| `tilemap-path(grid from to passable [opts])` | The shortest path between two cells with A*, moving up, down, left and right: the list of cells from `from` to `to`, both included, so `second(path)` is the next step; or `nil` when there is no path (including when `to` is a wall or off the grid). |

| Key | Default | Meaning |
| --- | --- | --- |
| `"diagonal"` | false | Allow diagonal steps (cost √2). A diagonal step never cuts across the corner of a cell that isn't passable. |
| `"blocked"` | | `[[cx cy] ...]`: cells to avoid, such as other monsters. The goal itself is never blocked, so a monster can path to the player. |
| `"max"` | 10000 | Give up (return `nil`) after searching that many cells. |
| `"cost"` | 1 a cell | What stepping into a cell costs: see below. |
| `"origin"` | | Ignored (cells have none), so one options map can go to both `tilemap-path` and `tilemap-path-points`. |

`"cost"` lets mud cost 3: it is a map from tile values to costs (values not in it cost 1), or a
function of the tile value. A `nil` or `false` cost makes the cell impassable, so water can be
shut off from data: `{"mud" 3 "water" nil}`. A diagonal step costs √2 times the cell's cost. Keep
costs at 1 or more: the search assumes no step is cheaper than 1, and may miss the cheapest path
otherwise.

Paths are deterministic: the same grid and cells give the same path every
time, which record/replay needs. Costs are plain sums, so the desktop and the
browser agree too.

```yaml
# A monster takes one step toward the player, avoiding mud when it can.
path =: tilemap-path(s.map [m.x m.y] [s.px s.py] \(_ != "#") {"blocked" other-monsters "cost" {"~" 3}})
next =: if((count(path) > 1) second(path) [m.x m.y])
```

### Paths in world points

| Function | What it does |
| --- | --- |
| `tilemap-path-points(grid from-xy to-xy size passable [opts])` | The path between two world points (`[x y]` each) as the world centres of its cells, from the start cell to the goal cell, or `nil`. Options are `tilemap-path`'s plus `"origin" [x y]` and `"smooth" true`. |
| `tilemap-line-clear?(grid a b passable [opts])` | Is the straight line between the centres of cells `a` and `b` clear? Every cell it passes through must be passable (and not `"blocked"`); where it passes exactly through a corner, both cells beside the corner must be. Handy for line of sight. |

Smoothing drops the points that a straight line through clear cells can skip, so a monster walks
straight across a room instead of in steps. A smoothed line never cuts a closed corner, and never
crosses a cell that costs more than the cells it replaces (so it doesn't take a short cut through
mud).

### Flow fields: many chasers, one search

When many monsters chase one target, one A* search each adds up. A flow
field searches once, outward from the goal, and then tells any cell which
way to go.

| Function | What it does |
| --- | --- |
| `tilemap-flow(grid goal passable [opts])` | A Dijkstra map toward `goal` (a cell, or a list of cells: the nearest one wins): `{"dist" rows "next" rows "diagonal" bool}`, rows shaped like the grid, `nil` where the goal can't be reached. Options as `tilemap-path` (`"diagonal"`, `"cost"`, `"blocked"`) plus `"max"`: cells that would cost more than that are left out (handy for "only chase when close"). |
| `flow-step(flow cell [blocked])` | The next cell from `cell` toward the goal on a cheapest path (the cell itself at a goal), or `nil` when the goal can't be reached from there. Ties break the same way every time. |
| `flow-dist(flow cell)` | The cost from `cell` to the goal, or `nil`. |

Keep the flow field in the state and rebuild it when the goal moves to another cell. With
`blocked` (other monsters, say), when the next cell is in it `flow-step` picks the open neighbour
closest to the goal that is still closer than `cell`, or `cell` itself (wait a turn) if there is
none. Monsters then spread out instead of stacking.

```yaml
# Rebuild the field when the player changes cell; every ghost reads it.
defn refresh-flow(s):
  if s.flow-goal == s.player-cell:
    then: s
    else: merge(s hash-map("flow" tilemap-flow(s.map s.player-cell WALK {"cost" {"mud" 3}})
                          "flow-goal" s.player-cell))

defn ghost-next(s g others):
  flow-step(s.flow g.cell others) || g.cell
```

### Paths without a tilemap

| Function | What it does |
| --- | --- |
| `grid-path(w h passable? from to [opts])` | A* over a `w` × `h` grid of cells, where `passable?` is a function of the cell `[cx cy]` (or `nil` for all open). Options as `tilemap-path`, except `"cost"` is a function of the cell. Use it when the grid lives somewhere else (a board game, a set of occupied cells). |
| `graph-path(graph from to)` | A* over waypoints, `{node {"at" [x y] "to" [node ...]}}`. A link goes one way (list each node in the other's `"to"` for a two-way link) and costs the straight distance between the two `"at"`s. Returns the nodes from `from` to `to`, or `nil` (also for an unknown node). |

```yaml
ROADS =::
  gate:   {at: [0, 0],    to: [square]}
  square: {at: [100, 0],  to: [gate, inn, well]}
  inn:    {at: [100, 80], to: [square]}
  well:   {at: [200, 0],  to: [square]}

route =: graph-path(ROADS "gate" "inn")   # ["gate" "square" "inn"]
points =: map(\(get(get(ROADS _) "at")) route)
```

### Following a path

| Function | What it does |
| --- | --- |
| `path-follow(pos path speed dt)` | `[pos path]`: `pos` (`[x y]`) moved along `path` (a list of `[x y]` points, or a baked [curve](curve.md)) at `speed` per second for `dt` seconds. Points it reaches are dropped and leftover movement carries on to the next one; the path is empty once the last point is reached. |

```yaml
# Walk the monster along its smoothed path.
pos path =: path-follow(m.pos m.path 80 in.dt)
m =: assoc(m "pos" pos "path" path)
```

### Paths over a scene's tilemap layer

| Function | What it does |
| --- | --- |
| `scene-path(s layer-name from-xy to-xy [opts])` | The path (world points) over a spawned scene file's tilemap layer, using the layer's cell `size` and its `x` / `y` as the origin. Options: `"solid"` (tile values that block, in any form `solid` takes; default none), `"cost"` (as `tilemap-path`), `"avoid" tag` (cells under entities with that tag are blocked, except the goal), plus `"diagonal"`, `"smooth"`, `"blocked"` and `"max"`. It throws when no spawned file has a tilemap layer by that name. |
| `scene-path-layer(s layer-name)` | That layer (with `"grid"`, `"size"` and `"draw"`, see [scene](scene.md)), when you want the grid for a flow field. |

```yaml
# The cheapest way to the clicked spot, around walls and crates, through
# mud only when it pays.
scene-path(s "ground" hero-pos click-pos {"solid" "wall" "cost" {"mud" 3} "avoid" "crate" "smooth" true})
```

To see paths while making a level, use the editor's Tiles tool (shift-click
two cells, see [the editor](../editor.md#tiles)) or its `path` command, which
replies with the cells and the cost so a script can check that every goal can
be reached. Both take `solid` and `cost` from the layer's tileset.

### How fast is it?

Searches run in the game's YAMLScript, so big maps cost real time. On the
desktop (measured on libys 0.3.7 before 0.3.0, cloud container) a 64 × 64 maze where the path winds
through about 3000 open cells takes about 0.2 s for one A* path from corner
to corner and about 0.15 s for a whole flow field; a path across a few cells
takes a millisecond or two. So: search when something changes (the target
reaches a new cell), not every tick; share one flow field between chasers;
and cap long searches with `"max"`. `crates/gay-core/src/game/` has a test that prints these
numbers (`cargo test --release path_timing -- --ignored --nocapture`).

For big maps or many searches a tick, the [pathfinding native plugin](../pathfinding.md)
(`requires: [nav]`) does the same searches in Rust, about a hundred times faster, with the
same answers: `nav-path` for `tilemap-path`, and `nav-flow`, `nav-step` and `nav-dist` for
`tilemap-flow`, `flow-step` and `flow-dist`.

## Drawing

| Function | What it does |
| --- | --- |
| `tilemap-view(grid opts)` | A `tilemap` draw command for the grid. `opts` holds the command's fields (`sheet`, `tile`, `size`, `x`, `y`, `color`, `filter`) plus `"tiles"`, a map from tile values to sheet indices or region names. Tiles not in that map are not drawn. Without `"tiles"`, the grid's values are used as they are. |

```yaml
TILES =:: {".": 0, "#": 1, ">": 2}

defn view(s):
  vector: tilemap-view(s.map {"sheet" "tiles" "tile" 16 "size" 32 "tiles" TILES})
```

`examples/games/delve` uses this module for its levels and map, and `examples/games/maze`
shows wall sliding with `tilemap-move`, two ghosts that share one flow field
(`tilemap-flow`) where mud costs 3, and a smoothed `scene-path` to the cell you
click, on a grid read from a scene file's tilemap layer (`scene-tilemaps`, see
[scene](scene.md)).
