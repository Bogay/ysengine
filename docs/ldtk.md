# LDtk levels

[LDtk](https://ldtk.io) is a free level editor. The editor's `ldtk-import`
plugin (`editor/plugins/ldtk-import/`) turns an LDtk project into the files
the engine already reads: a scene per level, a tileset, and entities that use
your prefabs. It is one way: LDtk stays the place where levels are edited,
and each import replaces what the last one wrote. The scenes then work
everywhere a scene does (`run`, `shot`, `test`, bundles, the browser, the
editor's tools, path preview).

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

Pick **ldtk-import** in the editor's Tool menu. The panel finds the `.ldtk`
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

From an agent, a script or a terminal (`gay-engine edit <dir> --cmd`, see
[the editor](editor.md#commands-for-agents-and-scripts)):

| Command | Does |
|---|---|
| `{cmd: ldtk-info, file: ldtk/world.ldtk}` | What the project holds: `levels` (with the scene each one makes), `layers`, `entities`, `enums`, `tilesets` (each with its image, its sheet and any `problem`), `worlds`, and `unmapped`: the entity identifiers and IntGrid values `import.yaml` doesn't list |
| `{cmd: ldtk-import, file: ldtk/world.ldtk}` | Write the scenes and the tileset. Replies `new`, `changed` and `unchanged` files, `written`, `hand-edited` (generated files changed since the last import; they are replaced), `warnings` and `sources` (the files it read: the project, `import.yaml`, external levels) |
| `{cmd: ldtk-import, file: ..., dry-run: true}` | The same reply, writing nothing |
| `{cmd: ldtk-init, file: ldtk/world.ldtk}` | Write a starter `ldtk/import.yaml`; `force: true` replaces one that is there |

```bash
gay-engine edit games/mygame --cmd '[{cmd: ldtk-import, file: ldtk/world.ldtk},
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
| fields | Int, Float, Bool, String, Multilines, FilePath as they are; Color `#rrggbb`; Enum the value's name; Point the cell's centre in the level (or `[cx, cy]` with `points: cell`); EntityRef the target's id in the same scene, `{scene, id}` in another; Tile `{sheet, tile: [col, row], rect}`; arrays as lists |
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

## Not done

- LDtk's auto-rules are not run again: the importer uses the tiles LDtk baked.
- No export back to LDtk.
- Level background images, entity tiles (`__tile`) as looks, and custom tile
  data parsed as YAML are not imported yet.
- A demo game is next.
