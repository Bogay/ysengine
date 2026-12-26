# LDtk levels

[LDtk](https://ldtk.io) is a free level editor. The official editor plugin `ldtk-import`
turns an LDtk project into the files
the engine already reads: a scene per level, a tileset, and entities that use
your prefabs. It is one way: LDtk stays the place where levels are edited,
and each import replaces what the last one wrote. The scenes then work
everywhere a scene does (`run`, `shot`, `test`, bundles, the browser, the
editor's tools, path preview).

## Installing the importer

The plugin doesn't come with the engine. The editor offers to install it when a project has a `.ldtk` file,
or run this once and open the editor again:

```bash
gay pkg add --editor ldtk-import
```

It lives in [gay-plugins](https://github.com/Bogay/gay-plugins/tree/main/plugins/ldtk-import), and is installed for every
project ([Plugins for a file format](editor.md#plugins-for-a-file-format)).

## The workflow

1. Make the levels in LDtk, with the project saved in the game folder and its
   tilesets in `assets/` (below).
2. Run `ldtk-init` once for a starter `ldtk/import.yaml`, and say there which
   prefab each entity uses and which IntGrid values are solid.
3. Import from the editor's **ldtk-import** tool, and turn on **Watch**: from
   then on, saving in LDtk imports again, and the editor (and the game, in
   Play or `gay run`) reloads the changed levels.
4. The game knows only scenes: it spawns `scenes/<level>.yaml`, finds
   entities by id, prefab or tag, reads LDtk's fields from `props`, walls from
   the IntGrid layer (`scene-tilemaps`, `tilemap-move`, `scene-path`), and
   moves between levels with the scene's `ldtk.neighbours` and `ldtk.world`.
5. Commit the generated scenes and tileset with the project, so the game runs
   without the importer (bundles, the browser, CI).

`examples/games/ldtk-demo` does all of this; see [the demo](#the-demo) below.

## Setting up

1. Save the project in the game folder, say `ldtk/world.ldtk`.
2. Keep the tileset images in the game's `assets/` folder and point LDtk's
   tilesets at them (`../assets/tiles.png`). The importer doesn't copy
   images; one outside `assets/` stops the import with a message naming it.
   Images must be PNGs with no padding or spacing between tiles.
3. Optionally write `ldtk/import.yaml` (next to the project) to map entities
   to prefabs and IntGrid values to tile data. `ldtk-init` writes a starter
   one that lists every identifier.

## The editor panel

Pick **ldtk-import** (the map icon) in the editor's toolbar. The panel finds the `.ldtk`
projects in the game's folder and in its folders (one level down), picks the
first, and checks it: it lists what an import would write (`+` new files, `~`
changed ones, how many are unchanged), the generated files that were edited by
hand since the last import, and the warnings. **Refresh** looks for projects
again, and the list at the top picks another one.

- **Import** writes the files, as `ldtk-import` does. The open scene and the
  scene list update at once (with Play on, the game reloads the level).
- **Check** runs the dry run again.
- **Watch** imports again each time the project, one of its external levels
  (`.ldtkl`) or `import.yaml` is saved, so saving in LDtk shows the level in
  the editor a moment later. Turning it on imports once, so the scenes start in
  step. It keeps going while another tool is picked; the status bar says what
  each import wrote, or why it failed.

## Commands

From an agent, a script or a terminal (`gay edit <dir> --cmd`, see
[the editor](editor.md#commands-for-agents-and-scripts)):

| Command | Does |
|---|---|
| `{cmd: ldtk-info, file: ldtk/world.ldtk}` | What the project holds: `levels` (with the scene each one makes), `layers`, `entities`, `enums`, `tilesets` (each with its image, its sheet and any `problem`), `worlds`, and `unmapped`: the entity identifiers and IntGrid values `import.yaml` doesn't list |
| `{cmd: ldtk-import, file: ldtk/world.ldtk}` | Write the scenes and the tileset. Replies `new`, `changed` and `unchanged` files, `written`, `hand-edited` (generated files changed since the last import; they are replaced), `warnings` and `sources` (the files it read: the project, `import.yaml`, external levels) |
| `{cmd: ldtk-import, file: ..., dry-run: true}` | The same reply, writing nothing |
| `{cmd: ldtk-init, file: ldtk/world.ldtk}` | Write a starter `ldtk/import.yaml`; `force: true` replaces one that is there |

```bash
gay edit examples/games/mygame --cmd '[{cmd: ldtk-import, file: ldtk/world.ldtk},
  {cmd: open, scene: Level_0}, {cmd: shot, out: out/level0.png}]'
```

An unchanged file is not written again, so a running game only reloads the
levels that changed.

## What becomes what

| LDtk | GAY Engine |
|---|---|
| level | `scenes/<level>.yaml` (`<world>-<level>` with Multi-Worlds) with `size: [w, h]`, the level's fields in `props`, and `ldtk: {source, iid, world: [x, y], depth, neighbours, layout, world-name, bg-color}`. `neighbours` maps LDtk's directions (`n`, `e`, `<`, `o`...) to the neighbouring scenes, so a game can stream rooms of a GridVania world |
| layer order | each tilemap layer gets a `z`; 0 is the lowest entity layer, so tile layers above the entities draw over them |
| IntGrid layer | a tilemap layer of value names (`wall`, `water`, or the number when a value has no identifier), one char per value in its `legend`, `hidden: true` (kept for logic: `scene-tilemaps`, `scene-path`, `tilemap-move`) and `tileset: ldtk-<project>` |
| auto-layer, Tiles layer, an IntGrid layer's rule tiles | tilemap layers of `[col, row]` cells of the tileset's sheet (`[col, row, flip]` when flipped: 1 X, 2 Y, 3 both), through a legend. Tiles stacked in one cell go to `<layer>-2`, `-3`...; tiles off the grid or see-through go to layers of their own with `x`, `y` and `color`. IntGrid rule tiles are `<layer>-tiles`, `-tiles-2`... |
| layer offset, opacity, hidden layer | `x`, `y`, `color` (alpha), `hidden: true` |
| entity | `id`, `prefab` (from `import.yaml`), `pos` at its centre (from LDtk's pivot and size), `tags`, its fields in `props` and `props.size: [w, h]`. Without a prefab it gets a placeholder `look: {rect: [w, h], color}` in LDtk's colour |
| entity id | an LDtk field named `id` wins, then `import.yaml`'s `id`, else `<Identifier>-<first 6 of its iid>`, which stays the same from import to import; a second one with the same id gets `-2` |
| fields | Int, Float, Bool, String, Multilines, FilePath as they are; Color `#rrggbb`; Enum the value's name; Point the cell's centre in the level (or `[cx, cy]` with `points: cell`); EntityRef the target's id in the same scene, `{scene, id}` in another; Tile `{sheet, tile: [col, row], rect}`; arrays as lists; a field with no value is `null` (the scene files are format 2, where `null` is a plain value, so the entity keeps the key) |
| tilesets | `tilesets/ldtk-<project>.yaml`: `sheet` and `tile` of the first tileset the layers use, `tiles` with `import.yaml`'s data per IntGrid value (so `solid` and `cost` work in the editor's path preview), and `sheets`: per image, LDtk's enum tags (`tags`) and custom data (`data`, as text) by `"col row"` |

Each generated file starts with a comment saying where it came from. Edit the
level in LDtk and import again: changes made to a generated file are replaced
(the reply lists them under `hand-edited`, from the hashes the importer keeps
in `ldtk/.import.yaml`).

## import.yaml

```yaml
scenes: '{level}'          # scene names; '{world}-{level}' with Multi-Worlds
tileset: ldtk-world        # the tileset file the importer writes
points: world              # Point fields as world points, or cell
entities:                  # by LDtk identifier
  Player: {prefab: hero, id: player}   # a fixed id, for one per level
  Coin: {prefab: coin}     # or just: Coin: coin
  Debug_marker: skip       # left out
  Sign: {}                 # placeholder rect, fields in props
intgrid:
  Collisions:              # by IntGrid layer, then value
    wall: {solid: true}
    mud: {cost: 3}
    hidden: false          # draw the layer (values as region names of the sheet)
```

Entities not listed still import, with a placeholder look, and the reply
warns about them.

## The demo

`examples/games/ldtk-demo` is LDtk's "Typical TopDown" sample (MIT; its licence is in
`examples/games/ldtk-demo/assets/LDtk-LICENSE.txt`) as a small game: three rooms, keys,
doors and buttons. Run it with `gay run examples/games/ldtk-demo`, or open it in
the editor (`gay edit examples/games/ldtk-demo`) and, with the importer installed, pick **ldtk-import**.

- `ldtk/world.ldtk` is the project as LDtk saved it, with its tileset pointed
  at `../assets/TopDown_by_deepnight.png`.
- `ldtk/import.yaml` gives the `Player` the `hero` prefab and the fixed id
  `player`, gives `Item` and `Button` prefabs, leaves `Door` and `SecretWall`
  as placeholder rects (their LDtk size and colour), and makes the IntGrid
  `walls` solid.
- `scenes/World_Level_0.yaml` to `_2` and `tilesets/ldtk-world.yaml` are what
  the import wrote, committed as they are.
- `main.ys` walks the player with `tilemap-move` against the `Collisions`
  layer, with closed doors marked in a copy of its grid. A door opens when
  touched unless its `lockedWith` field names an item the player hasn't
  picked up, or a button's `targets` field (an LDtk entity reference, now an
  entity id) points at it. Walking off a room's edge finds the neighbour in
  `ldtk.neighbours` whose `ldtk.world` rectangle holds that point, and enters
  it there. `examples/games/ldtk-demo/tests/demo.ys` checks each of these.

To try the round trip, open the project in LDtk, move a door or paint a wall,
and save with the editor's Watch on: the scene reloads in the editor, and a
running `gay run examples/games/ldtk-demo` reloads the level.

## Not done

- LDtk's auto-rules are not run again: the importer uses the tiles LDtk baked.
- No export back to LDtk.
- Level background images, entity tiles (`__tile`) as looks, and custom tile
  data parsed as YAML are not imported yet.
