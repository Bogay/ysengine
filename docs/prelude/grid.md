# grid: neighbours, flood fills and field of view on cell grids

Neighbours, flood fills, lines, matches, turns and field of view on cell grids: the grid
chores of puzzle games and roguelikes. A grid is the same as in the
[tilemap](tilemap.md) module: a vector of rows, each a vector of values, with cells as
`[cx cy]` and `[0 0]` at the top left. `tilemap-parse` makes one from text.
The code is in [`crates/gay-core/prelude/64-grid.ys`](../../crates/gay-core/prelude/64-grid.ys).

```yaml
g =: tilemap-parse("#####\n#..##\n#.#.#\n#####")
room =: grid-flood(g [1 1] \(_ != "#"))          # [[1 1] [2 1] [1 2]]
seen =: grid-fov(g [1 1] 8 \(_ == "#"))           # what the player at [1 1] sees
```

## Cells

| Function | What it does |
|---|---|
| `grid-new(cols rows v)` | A grid with every cell `v`. |
| `grid-size(g)` | `[cols rows]`. |
| `grid-in?(g c)` | Is cell `c` inside the grid? |
| `grid-get(g c)`, `grid-set(g c v)` | Read or change one cell (nil, or unchanged, outside). Same as `tile-at` / `tile-set` with a cell instead of two numbers. |
| `grid-cells(g)` | Every cell, in reading order. |
| `grid-where(g pred)` | The cells whose value `pred` is true for, in reading order. |
| `grid-map(g f)` | `f(value cell)` in every cell. |
| `grid-neighbors(g c)`, `grid-neighbors(g c true)` | The cells next to `c` inside the grid: up, right, down, left, and with `true` the four corners after them. |

## Areas and lines

| Function | What it does |
|---|---|
| `grid-flood(g start pred)`, `(g start pred true)` | The cells connected to `start` whose values `pred` is true for, nearest first (diagonal steps too with `true`). Empty when `pred` is false at `start`. Paint bucket, rooms, "is the level connected". |
| `grid-regions(g pred)`, `(g pred true)` | Every connected group of such cells, as `grid-flood` gives each. Islands, caves, groups of same-coloured pieces (`\(_ == "red")`). |
| `grid-line(a b)` | The cells on the straight line from `a` to `b`, both included (Bresenham); coordinates are cut to whole numbers. Aiming, line of sight, drawing walls. |
| `grid-fov(g c r opaque?)` | The cells seen from `c` within radius `r`, where `opaque?` is true for values that block sight (walls, which are seen themselves). Rays go to every cell on the square around `c`. For fog of war in roguelikes. |

`tilemap-line-clear?` in the [path](tilemap.md#paths-in-world-points) module answers "can a see b"
for one pair, and `grid-path` there finds the shortest path between two cells.

## Puzzles

| Function | What it does |
|---|---|
| `grid-runs(g n)` | Runs of `n` or more equal values in a row or a column, each a vector of cells: rows top to bottom first, then columns. nil never matches. A cell where a row run and a column run cross is in both (count it once with `distinct(apply(concat runs))`). |
| `grid-drop(g blank)` | Let values fall: in each column the values that aren't `blank` move to the bottom, in order, and `blank` fills the top. Match-3 refills, falling blocks. |
| `grid-rotate(g)` | A quarter turn clockwise. Four turns give the grid back. |
| `grid-flip-x(g)`, `grid-flip-y(g)` | Flip left to right, or top to bottom. |
| `grid-transpose(g)` | Rows become columns. |

A match-3 turn:

```yaml
defn settle(s):
  runs =: grid-runs(s.board 3)
  if empty?(runs):
    then: s
    else:
      gone =: distinct(apply(concat runs))
      board =: reduce(\(grid-set(_1 _2 nil)) s.board gone)
      board =: grid-drop(board nil)
      =>: assoc(s "board" board "score" (s.score + count(gone)))
```
