# terrain: autotiling from terrain names

Autotiling: a map says *grass* here and *water* there, and drawing picks the
edge or corner tile each cell needs from its neighbours. The grid keeps the
terrain names, so game logic, `tile-at`, `tilemap-move` and `tilemap-path`
still see `"grass"`; only the drawing changes. The tiles are picked once, when
a map is built or loaded (or a live edit changes it), never per frame.
The code is in
[`crates/gay-core/prelude/66-terrain.ys`](../../crates/gay-core/prelude/66-terrain.ys).

Terrains live in **tileset** files, `tilesets/<name>.yaml`. `init` gets them as
`env.tilesets` (`{name: tileset}`); they live-reload while `run` is going
(`input.scene-edit` under `"tilesets"`), ship in bundles and work in the
browser, like the other scene files (see [Scene files](../game-api.md#scene-files)). A scene
tilemap layer uses one with `tileset: <name>` (see
[scene](scene.md#tilemap-layers-with-a-tileset)); a grid in code uses
`terrain-resolve` directly.

## Tileset files

```yaml
# tilesets/overworld.yaml
format: 1                     # optional, as for scene files
sheet: tiles                  # assets/tiles.png
tile: 16                      # the sheet's tile size: a number or [w, h]
tiles:                        # free per-tile data, by region name
  water: {solid: true}
  mud: {cost: 3}
terrains:
  grass:
    mode: blob                # sides, corners or blob
    layout: blob-47           # a standard sheet layout...
    at: [0, 1]                # ...starting at this column and row of the sheet
    tiles:                    # masks the layout doesn't cover, or overrides
      full: [[6, 6], [7, 6]]  # a list is variants
      "n e": grass-ne         # a region name of assets/tiles.atlas.json
```

| Key | What it is |
|---|---|
| `sheet` | The sprite sheet (`assets/<sheet>.png`) the tiles come from. A tilemap layer uses it unless it names its own. |
| `tile` | The size of a tile in the sheet, needed for `[col row]` tiles and layouts. |
| `tiles` | Data about tiles, by region name: anything you like (`solid`, `cost`, `sound`, ...). The terrain module doesn't read it; it is there for game logic. The editor's path preview (Tiles tool, `path` command) reads `solid: true` and a number `cost`. |
| `terrains` | The terrains, by name. A grid cell holding that name is a cell of the terrain. |

A terrain has:

| Key | What it is |
|---|---|
| `mode` | Which neighbours count: `sides`, `corners` or `blob` (below). |
| `layout` | Optional. A standard layout that names a tile for every mask at once: `sides-4x4`, `wang-4x4` or `blob-47` (it must suit the mode). |
| `at` | Where the layout's block starts in the sheet, `[col, row]` in tiles (default `[0, 0]`). |
| `tiles` | Optional. Tiles by mask, which win over the layout's. |

A **tile** is a region name, or `[col, row]` of the sheet. A **list** of tiles
is variants: each cell picks one from a hash of its column and row, so the
same map always looks the same (on every machine), while a big field doesn't
repeat one tile.

For a mask, a terrain draws its `tiles` entry, else the layout's tile, else its
`full` entry, else the region named like the terrain. So a terrain with only
`tiles: {full: grass}` draws every cell as `grass`, and adding a few masks
(`"n"`, `"s"`, ...) gives edges where you drew them.

## Masks and modes

A cell's **mask** says which of its neighbours hold the same terrain.
Anything else (another terrain, a plain tile, an empty cell) does not match;
cells outside the grid do, so a terrain that runs into the map's edge has no
edge there. Masks are written with compass letters, in any order: `n`, `ne`,
`e`, `se`, `s`, `sw`, `w`, `nw`, as in `"n e s"`. `full` is every letter the
mode uses and `none` is no letter.

- **sides** looks at the 4 side neighbours `n e s w`: 16 masks. Good for
  paths, fences and thin strips; inner corners are not drawn.
- **corners** looks at the 4 corners `ne se sw nw`. A corner is in when the
  two sides and the diagonal around it all match, which is the classic
  "Wang 2-corner" set: 16 masks. Every corner tile shape follows from which
  2x2 blocks are filled, so a one-cell-wide strip draws as `none` tiles.
- **blob** looks at all 8 neighbours, a corner only when both of its sides
  match (otherwise the corner makes no difference): 47 masks. It draws thin
  strips, outer corners and inner corners right.

Masks are numbers inside the module, with `n 1, ne 2, e 4, se 8, s 16, sw 32,
w 64, nw 128`; the layouts below use that numbering.

## Standard layouts

A layout says where each mask's tile sits in a block of the sheet. Put the
block anywhere and point `at` at its top left. `scripts/assets/terrain-layouts.py
template OUT.png LAYOUT` writes a 16 px guide sheet for a layout to paint
over. In the pictures, the grey numbers are the column and row inside the
block, and the letters are the mask.

**`sides-4x4`** (mode `sides`): the tile at index `n 1 + e 2 + s 4 + w 8`,
four to a row, so `"e s"` (6) is column 2, row 1.

![sides-4x4](terrain-sides-4x4.png)

**`wang-4x4`** (mode `corners`): the tile at index `ne 1 + se 2 + sw 4 + nw 8`,
four to a row, so `"se"` (2) is column 2, row 0.

![wang-4x4](terrain-wang-4x4.png)

**`blob-47`** (mode `blob`): the 47 blob masks in increasing order of their
number, eight to a row (six rows, the last one has 7 tiles). `none` is column
0, row 0 and `full` is column 6, row 5; the free slot at column 7, row 5 is a
good place for a second `full` variant.

![blob-47](terrain-blob-47.png)

## Functions

| Function | What it does |
|---|---|
| `terrain-resolve(grid tileset)` | The grid as drawn: each terrain cell becomes the tile its mask picks (a region name or `[col row]`), other cells stay as they are. Draw it with `tilemap-view` or a `tilemap` command with the tileset's `sheet` and `tile`. |
| `terrain-resolve-at(drawn grid cx cy tileset)` | After `tile-set(grid cx cy v)`, `drawn` (the old resolve) with the 3x3 cells around `(cx, cy)` picked again from the new grid. Much cheaper than resolving the whole map. |
| `terrain-mask(grid cx cy name mode)` | The mask of a cell for terrain `name`, as compass letters (`"n e s"`, `"none"`). |
| `terrain-tile(tileset name mask)` | The tile terrain `name` draws for a mask (`"n e"`, `"full"`), before variants are picked, or nil. |
| `tileset-check(ts)` | What is wrong with a tileset, as a list of messages (empty when it is fine). A scene layer that uses a wrong tileset stops with these messages. |
| `terrain-layouts` | `{"sides-4x4" "sides" "wang-4x4" "corners" "blob-47" "blob"}`: each layout and its mode. |

A grid in code, outside scene files:

```yaml
defn init(env):
  ts =: get(env.tilesets "overworld")
  grid =: tilemap-parse(LEVEL {"," "grass" "." "dirt"})
  =>: hash-map("grid" grid "drawn" terrain-resolve(grid ts) "ts" ts)

# Dig: change the cell, then fix the drawing around it.
defn dig(s cx cy):
  grid =: tile-set(s.grid cx cy "dirt")
  merge s:
    hash-map("grid" grid "drawn" terrain-resolve-at(s.drawn grid cx cy s.ts))

defn view(s):
  vector: tilemap-view(s.drawn {"sheet" "tiles" "tile" 16 "size" 32})
```

## Editing terrains

- The editor's Assets tool sets up terrains on a sprite sheet: click the
  edges and corners of each tile, or fill a terrain from a standard layout,
  and save the tileset ([setting up terrains](../editor.md#setting-up-terrains)).
  Its Tiles tool paints terrains with a terrain brush and shows the resolved
  tiles as you paint, and `gay edit --cmd` edits and saves tilesets
  (`tileset-get`, `tileset-set`, `terrain-bits`, `tileset-save`); see
  [the editor](../editor.md#terrains).
- `examples/games/maze` uses a blob grass terrain: see `examples/games/maze/tilesets/ground.yaml`
  and the block under row 0 of `examples/games/maze/assets/tiles.png`
  (`scripts/assets/terrain-layouts.py maze` draws it).
- Tools that import maps from other editors (LDtk auto-layers, Tiled or Godot
  terrains) can write a tileset's `tiles` by mask, since every mask has a
  name.

## Limits

One terrain matches only itself. Transitions between two terrains (grass into sand) are a later
step; for now, draw each over a plain background.
