# hex: hexagonal grids

An optional plugin, not part of the prelude: hex coordinates, neighbours,
distance, lines, rings and ranges, movement ranges with costs, paths, maps
stored as rows, and pixel conversion for pointy and flat tops. It is plain YS in
[`plugins/hex/`](../../plugins/hex/), and follows Red Blob Games'
[guide to hexagonal grids](https://www.redblobgames.com/grids/hexagons/), so
its pictures explain the ideas here.

## Using it

Name it in `config()`'s `requires:` (as [`examples/games/hexes`](../../examples/games/hexes/)
does):

```yaml
defn config()::
  title: My game
  requires: [hex]
```

It loads like any [plugin](../plugins.md#built-in-plugins), on the desktop,
in the browser and in bundles. Keep the list on one line: the engine reads it
before the game runs. To change the plugin, copy `plugins/hex/` into your
game's `plugins/hex/`; the game's own copy wins.

Every name starts with `hex-`. Everything is plain data and plain arithmetic
(`+ - * /` and `floor`), so a hex in the state saves, replays and stays in
step online like any other value.

## Coordinates

A hex is its axial coordinates `[q r]`, two whole numbers. Cube coordinates
add `s = -q - r`, so they always sum to 0; you rarely need them.

```yaml
h =: hex/at(2 -1)                 # [2 -1], the same as writing [2 -1]
hex/add([1 0] [0 1])           # [1 1]; also hex/sub, hex/scale(h k)
hex/cube([2 -1])               # [2 -1 -1]
hex/from-cube([2 -1 -1])       # [2 -1]
hex/distance([0 0] [2 -1])     # 2 steps
hex/length([2 -1])             # 2: steps from [0 0]
```

## Neighbours and directions

```yaml
hex/dirs                       # [[1 0] [1 -1] [0 -1] [-1 0] [-1 1] [0 1]]
hex/neighbors([0 0])           # the six around it, in that order
hex/neighbor([0 0] 2)          # [0 -1]
hex/dir(-1)                    # directions wrap: the same as hex/dir(5)
hex/diagonals([0 0])           # the six two steps away, between neighbours
hex/diagonal-dirs              # their steps
```

Direction 0 is `+q`, and each next one turns a sixth of a turn
counter-clockwise on the screen, with either layout. With pointy tops that
is east, north-east, north-west, west, south-west, south-east.

## Turning and mirroring

```yaml
hex/rotate([3 0] 1)            # [3 -3]: a sixth of a turn counter-clockwise
hex/rotate(h -2 center)        # two sixths clockwise around center
hex/reflect(h)                 # mirrored across the q axis (r = 0)
hex/reflect(h center)          # across the q-axis line through center
```

`hex/rotate` turns around `[0 0]` unless given a centre; a turn of 6 is a
full turn. They are handy for rotating a piece made of hexes: map one over
its hexes.

## Lines, rings and ranges

```yaml
hex/line([0 0] [5 -3])         # 6 hexes: one per step, a first and b last
hex/ring([0 0] 2)              # the 12 hexes exactly 2 steps away
hex/range([0 0] 2)             # the 19 within 2 steps, nearest first
```

`hex/line` gives `hex/distance(a b) + 1` hexes, each a neighbour of the one
before. When the line runs exactly along hex edges it always goes to the same
side, so the result is the same every time. It is the hexes a straight shot
passes through: check them for walls for line of sight.

`hex/ring` starts at the hex in direction 4 (south-west for pointy tops) and
goes round counter-clockwise. `hex/range` is a spiral: the centre, then ring 1,
ring 2 and so on, `1 + 3n(n+1)` hexes in all; it is also how to make a
hexagon-shaped map.

For snapping a fractional position (between hex centres) to a hex:

```yaml
hex/round([0.3 0.4])           # [0 1]
hex/lerp(a b 0.5)              # the fractional point halfway from a to b
```

## Moving on a map

`passable?` is a function of the hex, true where a unit may stand; `nil`
means every hex.

```yaml
open? =: \(hex/grid-get(s.map _ "odd-r") == ".")
hex/reachable(s.unit 3 open?)  # where it can go in 3 moves, nearest first
hex/reach(s.unit 3 {"cost" terrain-cost})  # with costs, nil for a wall: {hex [cost from]}
hex/path(s.unit goal open?)    # the hexes from unit to goal, or nil
hex/path(s.unit goal open? {"cost" terrain-cost "max" 2000})
```

`hex/reachable` walks only through passable hexes (a flood fill to a number
of moves), so a wall in the way cuts off what is behind it. The start hex is
always in it.

`hex/path` is A*: the shortest way, both ends included, or `nil` when there
is none (on a map stored as rows, the [pathfinding native plugin](../pathfinding.md)'s
`nav/path` finds the same hexes in Rust, much faster). Options:

| Option | Default | What it does |
|---|---|---|
| `"cost"` | 1 for every hex | a function of the hex being entered: its cost, or `nil` to block it (forest 2, road 1); keep costs at 1 or more, or the way found may not be the shortest |
| `"max"` | 10000 | give up after looking at that many hexes; on an endless map this is what stops a search for a goal that can't be reached |

Ties between equally short ways are broken the same way every time, so both
players of an online game get the same path.

### Movement ranges with costs and a stop rule

For a tactics game, where hexes cost different amounts to enter and a unit
next to an enemy has to stop, `hex/reach` finds every hex a walk can end on
and how it gets there:

```yaml
cost =: \(terrain-cost(g _))    # nil blocks the hex
zoc? =: \(next-to-enemy?(g _))  # may enter, may not leave
r =: hex/reach(u.hex 5 {"cost" cost "stop" zoc?})
# {[3 1] [0 nil] [4 1] [2 [3 1]] ...}: each hex's [cost from]
keys(r)                        # where it can go (its own hex included): the hexes to shade
get(r h)                       # [cost from]: what getting to h costs, and the hex before it
hex/reach-path(r h)            # [start ... h], to show the way and walk it; nil if h isn't in r
```

`budget` is the move points to spend: a hex is in the answer when the
cheapest way to it costs at most that. The start is always in it, as
`[0 nil]`. Options:

| Option | Default | What it does |
|---|---|---|
| `"cost"` | 1 for every hex | a function of the hex being entered: its cost, above 0, or `nil` to block it (water, rock). A cost of 0 or less is an error: the search could go on for ever. Halves and quarters add up exactly; for tenths, scale costs and budget to whole numbers |
| `"stop"` | no hex stops | a function of the hex: true where a walk may end but not go on (a zone of control). The start hex never stops, so a unit that begins next to an enemy can still walk away |

It is Dijkstra, and ties between equally cheap ways are broken the same way
every time, so `from` (and `hex/reach-path`) is the same on every machine.
Hexes where a unit may pass but not stand (a friend's hex) are still in the
answer: leave them out of the hexes the player can pick, as with
`remove(\(occupied?(g _)) keys(r))`. With every cost 1 and no stop, its hexes
are `hex/reachable`'s.

## Maps stored as rows

A map is easiest to keep the way the tilemap module and the grid helpers do:
a vector of rows, each a vector of values, with cells `[col row]` from the
top left. On a hex map each row (or column) is pushed half a hex, and
`kind` says which:

| kind | tops | shifted |
|---|---|---|
| `"odd-r"` | pointy | odd rows right |
| `"even-r"` | pointy | even rows right |
| `"odd-q"` | flat | odd columns down |
| `"even-q"` | flat | even columns down |

```yaml
hex/to-offset([0 1] "odd-r")         # [0 1]: the cell in the rows
hex/from-offset([3 2] "odd-r")       # [2 2]: the hex of a cell
hex/grid-get(map h "odd-r")          # the value at hex h, nil off the map
hex/grid-set(map h "odd-r" "#")      # the map with it changed
hex/grid-in?(map h "odd-r")          # is h on the map?
hex/grid-neighbors(map h "odd-r")    # h's neighbours that are on the map
hex/grid-hexes(cols rows "odd-r")    # every hex of the map, reading order
```

Do the hex maths (neighbours, distance, lines, paths) on hexes, and convert
only to read or write the rows. Neighbours in offset cells depend on whether
the row is odd or even; neighbours of hexes never do.

## Pixels

A layout is plain data that says how hexes sit on the screen:

```yaml
lay =: hex/layout("pointy" 24 [400 300])
# {"orient" "pointy" "size" [24 24] "origin" [400 300]}
```

- `orient`: `"pointy"` (a corner at the top, hexes in rows) or `"flat"` (an
  edge at the top, hexes in columns).
- `size`: from a hex's centre to a corner, in pixels; `[sx sy]` squashes them
  (for a tilted look, or to match art).
- `origin`: where the centre of hex `[0 0]` is (default `[0 0]`).

```yaml
hex/to-pixel(lay h)               # the centre of h, [x y]
hex/from-pixel(lay [mx my])       # the hex under the mouse
hex/pixel-frac(lay [x y])         # the same point in fractional [q r]
hex/corners(lay h)                # six [x y] corners, clockwise
hex/corners(lay h 0.9)            # shrunk towards the centre: gaps between hexes
hex/pixel-size(lay)               # a hex's [width height]
```

A pointy hex is `sqrt(3) * size` wide and `2 * size` tall, and rows are
`1.5 * size` apart; a flat one is the other way round. The corners make a
`poly` to fill or a closed `polyline` to outline:

```yaml
defn view(s):
  lay =: hex/layout("pointy" 20 [120 80])
  tile =: \(hash-map("poly" hex/corners(lay _ 0.92) "color" "#2f6f73"))
  =>: mapv(tile hex/grid-hexes(13 9 "odd-r"))
```

Use `"pointy"` with `odd-r`/`even-r` maps and `"flat"` with `odd-q`/`even-q`.

## Example

[`examples/games/hexes`](../../examples/games/hexes/main.ys): a small map with walls. Point at
a hex to see the way there, click to walk it, and Tab switches between pointy
and flat tops. The shaded hexes are within 3 moves.
