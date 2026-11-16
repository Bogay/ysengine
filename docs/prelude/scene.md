# scene (`src/prelude/45-scene.ys`)

Split a game into scenes (title, play, game over, ...) without a big `cond`
in `update` and `view`. The current scene is the string in `s["scene"]`; set
it in `init`.

```yaml
defn init(env):
  =>: {"scene" "title" "score" 0}

defn title-update(s input):
  if input.pressed.enter: scene-go(s "play") s

defn update(s input):
  scene-update: s input hash-map("title" title-update "play" play-update)

defn view(s):
  scene-view: s hash-map("title" title-view "play" play-view)
```

| Function | What it does |
|---|---|
| `scene-go(s name)` | Switch scenes. The old scene is kept in `s["scene-prev"]`. |
| `scene-is?(s name)` | Is `name` the current scene? |
| `scene-update(s input table)` | Call `table[scene](s input)`. Whatever it returns, including `fx(...)`, is passed through. |
| `scene-view(s table)` | Call `table[scene](s)`. |

A scene with no entry in the table is an error that names the scene and the
known ones. Build the table with `hash-map(...)`: a bare `{...}` flow map on
its own line is parsed as YAML, not code.

Setup for a new scene (resetting a level, starting a timer) is ordinary code
next to the switch: `start-level(scene-go(s "play"))`.

## Scene files

A game can keep its levels as data in `scenes/<name>.yaml`, with shared
defaults in `prefabs/<name>.yaml`. The engine passes them raw to `init` as
`env.scenes` (`{name: scene}`) and `env.prefabs`; these helpers turn them
into entities, physics bodies and draw commands. The scene editor writes the
same files.

```yaml
# scenes/level1.yaml
size: [640, 360]
layers:
- tilemap: ground          # a tilemap layer: its name
  sheet: tiles
  tile: 16
  rows: ["####", "#..#"]   # text rows (or lists of cells), mapped by the legend
  legend: {"#": wall, ".": null}
entities:
- id: crate1
  prefab: crate            # defaults from prefabs/crate.yaml
  pos: [600, 327]
  look: {color: '#b07a45'} # merged over the prefab's look
  tags: [pushable]
  props: {hp: 3}           # free data for the game
- id: hero
  pos: [40, 300]
  look: {sprite: hero, region: idle}
joints:
- {id: j1, a: crate1, b: crate2, kind: hinge, anchor-a: [10, 0]}
```

```yaml
# prefabs/crate.yaml
look: {rect: [26, 26]}
body: {shape: box, size: [26, 26], density: 0.002}
tags: [box]
```

A simple game needs no view code for what the scene holds:

```yaml
defn init(env):
  s =: hash-map("seed" env.seed "scene" "play")
  world =: phys-world({"gravity" [0 900] "unit" 32})
  r =: engine-split(scene-spawn(s scene-file(env "level1")))
  apply fx: r.0 world r.1           # the world first, then the bodies

defn update(s in): phys-sync(s in)

defn view(s): scene-draw(s)
```

| Function | What it does |
|---|---|
| `scene-file(src name)` | The scene `name` with prefabs merged into its entities. `src` is `env`, or a state: a spawned file (`s["scene-files"]`), else the `"scenes"`, `"prefabs"` and `"animations"` the state kept (copy them from `env` to load later levels). An unknown scene or prefab, or a look that plays a clip that is missing or wrong (`anim-check`), is an error that names it. |
| `scene-entities(file)` | The file's entities, prefabs merged, in file order. |
| `scene-spawn(s file)` | Adds the entities to `s["entities"]` (`{id: entity}`), keeps the file in `s["scene-files"]` by name, and returns `fx(s ...)` with a `phys-add` for each entity with a `body` and a `phys-joint` for each joint. |
| `scene-despawn(s name)` | Takes a spawned file's entities out again, with `phys-remove` and `phys-unjoint` effects. |
| `scene-entity(s id)` | The entity with this id, or nil. |
| `scene-find(s tag)` | The entities whose `tags` hold `tag`, sorted by id. |
| `scene-draw(s)` | Draw commands for the spawned files: tilemap layers, then each entity's look. Every command carries `id` (entity id or layer name), for picking. |
| `scene-tilemaps(file)` | The file's tilemap layers in order, each with `grid` (rows of cells), `size` (cell size, default `tile`) and `draw` (a `tilemap` command). |
| `scene-animate(s dt)` | Steps the `anim` player of every live entity with an animated look by `dt` and returns `[s events]`: `{"id" id "name" "end" "clip" name}` for each non-looping clip that reached its end in this step (see "Animated looks"). |
| `scene-anim-play(s id name)` | Switches entity `id` to the clip `name` (`anim-play`: the clip already playing keeps its time). |
| `scene-clips(s)` | The clips looks can play: the spawned files' `animations`, then `s["animations"]`, which win. |
| `scene-edited(s edit)` | Applies live edits; the engine calls it (see below). |

- **Prefabs** are merged under the entity: maps such as `look`, `body` and
  `props` key by key, anything else (like `tags`) replaced. A `null` in the
  entity drops the prefab's key: `look: {rect: null, circle: 8}` draws a
  circle over a prefab's rect, and `look: null` draws nothing. An entity without
  an `id` gets `"<scene>/<index>"`; a joint without one gets
  `"<scene>/joint/<index>"`.
- **Bodies** are added at the entity's `pos` and `rot` with the `body` map as
  the `phys-add` options. `scale` does not resize bodies; give `body` its own
  size. Start the world (`phys-world`) before the spawn effects.
- **Looks.** `pos` is the entity's centre and `rot`/`scale` turn and size the
  look around it. A look is one map (or a list of them) with one of:
  `rect: [w h]` (centred), `circle: r`, `poly: [[x y] ...]` and
  `line: [x1 y1 x2 y2]` (relative to `pos`), `sprite: name` (`pos` is where
  its pivot lands, the top left without one; scaled through `w`/`h`, or a
  `group` without them), `text: "..."` (`size` times the scale), or
  `mesh: name` (3D: `pos`, `rot` and `scale` go to the mesh as they are). The
  other fields (`color`, `region`, `fill`, ...) pass through to the command,
  and `z` orders looks (default 0; equal ones keep file order). A body is
  drawn where physics has it (`phys-body`), so `phys-sync` keeps the picture
  moving.
- **Animated looks.** A look with `anim: <clip>` plays a clip from
  `animations/<clip>.yaml` (see [sprite](sprite.md), "Clip files"): it draws
  as a sprite whose `region` is the clip's frame, from the look's `sprite`,
  or the clip's `sheet` when the look names none. The time is the entity's
  `anim` player (`{"name" clip "t" seconds}`, 0 without one): call
  `scene-animate(s input.dt).0` in `update` to move it (`.1` holds the
  entities whose non-looping clip just ended), and
  `scene-anim-play(s id name)` to switch clips (the player's `name` replaces
  the look's clip). A scene file can start an entity part way in with
  `anim: {t: 0.25}`. Everything else about the look (`w`, `h`, `pivot`,
  `flip-x`, `z`, ...) is as for a sprite.

  ```yaml
  # scenes/level1.yaml
  entities:
  - id: coin
    pos: [120, 80]
    look: {sprite: items, anim: spin, w: 32, h: 32}
  ```
- **Tilemaps.** A cell is `legend[char]` (or the char without a legend entry;
  `null` is empty), so the grid is ready for `tile-at`, `tilemap-move` and
  `tilemap-path` with the layer's `size` (they assume the layer's `x`/`y` are 0).
- **Determinism.** Everything is pure and runs in file order, so spawns and
  edits give the same effects on every machine and in replays.
- **Format.** A file may start with `format: 1` (none means 1). The engine
  refuses a newer one by name before `init`; `scene-format` is the newest it
  reads, and `scene-format-error(name doc)` gives nil or the reason, for tools
  that open scene files themselves (the editor does). See
  [docs/stability.md](../stability.md#file-formats).

### Live edits

While `run` is going, changed scene, prefab and clip files reach the game as
`input.scene-edit` = `{"scenes": {name: scene-or-null}, "prefabs": {...},
"animations": {...}}` (only the changed files; null means deleted), and the
engine calls `scene-edited(s edit)` before `update`. The default:

- refreshes `s["scenes"]`, `s["prefabs"]` and `s["animations"]` when the state
  keeps them;
- rebuilds every spawned file from the new scene, prefabs and clips and compares it
  with the old one by entity id;
- spawns new entities and removes deleted ones (bodies too);
- writes only the fields that changed in the file into a live entity, so data
  the game added (say `hp`) stays; a moved entity with a body gets a
  `phys-set` of its `pos`/`rot`, a changed `body` is rebuilt with `phys-add`;
- unjoins removed joints and (re)joins new and changed ones, and the ones on
  a rebuilt body.

A game that keeps its world in another shape defines its own
`scene-edited(s edit)`, or restarts.
