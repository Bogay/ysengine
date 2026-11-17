# tilemap (`src/prelude/65-tilemap.ys`)

Tile grids: read them from text, look up and change cells, convert between
world pixels and cells, collide a moving rect with solid tiles, and find
paths with A*. Draw a grid with the `tilemap` draw command (see the README),
which `tilemap-view` builds for you. For edge and corner tiles picked from a
cell's neighbours (autotiling), see [terrain](terrain.md).

A **grid** is a vector of rows, each a vector of tile values. A tile value can
be anything: a character like `"#"`, a sheet index, a region name. A **cell**
is `[cx cy]` (column, row), with `[0 0]` at the top left. **`size`** is the
size of a tile in world pixels: a number, or `[w h]`.

Arguments named `solid` or `passable` say which tile values count. They can be
a function of the tile value (`\(_ != "#")`), a list of values (`["#" "~"]`),
a set or map, or one value (`"#"`).

## Grids

- `tilemap-parse(text)`: one row per line and one tile per character, so
  `"#.\n.#"` becomes `[["#" "."] ["." "#"]]`. Blank lines are skipped.
- `tilemap-parse(text legend)`: each character becomes `legend[ch]`;
  characters not in the legend stay as they are.
- `tilemap-cols(grid)`, `tilemap-rows(grid)`: the size of the grid.
- `tile-at(grid cx cy)`: the tile at a cell, or `nil` outside the grid.
- `tile-set(grid cx cy v)`: the grid with one cell changed (no change outside it).
- `tilemap-find(grid want)`: every cell whose tile is `want` (or passes it, if
  it is a function), in reading order. `tilemap-find(grid "@").first()` finds
  a start position.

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

- `world-to-cell(x y size)`: the cell containing a point (floors, so negative
  positions land in negative cells).
- `cell-to-world(cx cy size)`: a cell's top-left corner, as `[x y]`.
- `cell-center(cx cy size)`: a cell's center.

## Collision

- `tile-solid?(grid cx cy solid)`: is the cell solid? Cells outside the grid
  are solid, so nothing leaves the map.
- `tilemap-hit?(rect grid size solid)`: does a rect (`x` `y` `w` `h`) overlap a
  solid tile? Edges that only touch don't count, like `hit?`.
- `tilemap-move(rect dx dy grid size solid)`: move a rect by `dx`, then by `dy`,
  stopping flush against solid tiles. Returns the rect with its new `x` and
  `y`, plus `hit-x` and `hit-y`: true when that axis was blocked. Other keys
  are kept, so you can pass a whole entity. Moving one axis at a time is what
  lets a box slide along a wall. Long moves go at most one tile per step, so
  fast objects don't pass through walls. The rect should start outside solid
  tiles.

```yaml
defn step-player(p dt grid):
  p =: tilemap-move(p (p.vx * dt) (p.vy * dt) grid 16 "#")
  # Landing on (or bumping into) something stops vertical speed.
  if p.hit-y: assoc(p "vy" 0) p
```

## Paths

- `tilemap-path(grid from to passable)`: the shortest path between two cells
  with A*, moving up, down, left and right. Returns the list of cells from
  `from` to `to`, both included, so `second(path)` is the next step; or `nil`
  when there is no path (including when `to` is a wall or off the grid).
- `tilemap-path(grid from to passable opts)`, with options:
  - `"diagonal" true`: allow diagonal steps (cost √2). A diagonal step never
    cuts across the corner of a cell that isn't passable.
  - `"blocked" [[cx cy] ...]`: cells to avoid, such as other monsters. The
    goal itself is never blocked, so a monster can path to the player.
  - `"max" n`: give up (return `nil`) after searching `n` cells (default 10000).

Paths are deterministic: the same grid and cells give the same path every
time, which record/replay needs.

```yaml
# A monster takes one step toward the player.
path =: tilemap-path(s.map [m.x m.y] [s.px s.py] \(_ != "#") {"blocked" other-monsters})
next =: if((count(path) > 1) second(path) [m.x m.y])
```

## Drawing

- `tilemap-view(grid opts)`: a `tilemap` draw command for the grid. `opts` holds
  the command's fields (`sheet`, `tile`, `size`, `x`, `y`, `color`) plus
  `"tiles"`, a map from tile values to sheet indices or region names. Tiles not
  in that map are not drawn. Without `"tiles"`, the grid's values are used as
  they are.

```yaml
TILES =:: {".": 0, "#": 1, ">": 2}

defn view(s):
  vector: tilemap-view(s.map {"sheet" "tiles" "tile" 16 "size" 32 "tiles" TILES})
```

`games/delve` uses this module for its levels and map, and `games/maze`
shows wall sliding with `tilemap-move` and a ghost that chases with
`tilemap-path`, on a grid read from a scene file's tilemap layer
(`scene-tilemaps`, see [scene](scene.md)).
