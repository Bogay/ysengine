# scene: split a game into scenes

Split a game into scenes (title, play, game over, ...) without a big `cond`
in `update` and `view`. The current scene is the string in `s["scene"]`; set
it in `init`.
The code is in [`crates/gay-core/prelude/45-scene.ys`](../../crates/gay-core/prelude/45-scene.ys)
and [`46-scene-draw.ys`](../../crates/gay-core/prelude/46-scene-draw.ys).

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
| `scene-go(s name)` | Switch scenes. The old scene is kept in `s["scene-prev"]`, and pushed scenes are dropped. |
| `scene-is?(s name)` | Is `name` the current scene? |
| `scene-update(s input table)` | Call `table[scene](s input)`. Whatever it returns, including `fx(...)`, is passed through. |
| `scene-view(s table)` | Call `table[scene](s)`. With pushed scenes, each one's view draws, bottom first; a fade draws over everything. |

A scene with no entry in the table is an error that names the scene and the
known ones. Build the table with `hash-map(...)`: a bare `{...}` flow map on
its own line is parsed as YAML, not code.

Setup for a new scene (resetting a level, starting a timer) is ordinary code
next to the switch: `start-level(scene-go(s "play"))`.

### Pushing a scene over another

A pause menu, an inventory or a dialogue box often goes *over* the game: the game stays
on screen, frozen, until the menu closes.

```yaml
defn play-update(s input):
  if input.pressed.escape: scene-push(s "pause") (step-game s input)

defn pause-update(s input):
  if input.pressed.escape: scene-pop(s) s
```

| Function | What it does |
|---|---|
| `scene-push(s name)` | Put scene `name` over the current one. Only the top scene updates; `scene-view` draws every scene in the stack, bottom first, so the game shows under its pause menu. |
| `scene-pop(s)` | Back to the scene underneath (unchanged when there is none). |
| `scene-stack(s)` | The scenes under the current one, bottom first (`s["scene-stack"]`, `[]` when none). |
| `scene-under(s)` | The scene right under the current one, or nil. |

### Fades between scenes

`scene-fade-to(s "play" 0.6)` fades the screen to black over the first half, switches
scene in the middle, and fades back in over the second half. The fade lives in
`s["scene-fade"]` and moves on inside `scene-update` by `input.dt`, so it needs a game
with real time (not `tick-rate: 0`); the scenes keep updating while it runs.
`scene-view` draws it on top, as a rect over the whole screen.

| Function | What it does |
|---|---|
| `scene-fade-to(s name secs)`, `(s name secs opts)` | Fade out, switch, fade in, over `secs` in all. `opts`: `"color"` (default `"#000000"`) and `"how"`: `"go"` (default), `"push"` or `"pop"`. A new fade replaces a running one. |
| `scene-fade-pop(s secs)`, `(s secs opts)` | `scene-pop` behind a fade. |
| `scene-fading?(s)` | Is a fade running? Handy to ignore input meanwhile. |
| `scene-fade-alpha(s)` | How much the fade covers the screen, 0..1. |

```yaml
defn title-update(s input):
  if (input.pressed.enter && not(scene-fading?(s))): scene-fade-to(s "play" 0.6) s
```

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
  filter: linear           # optional: draw this layer smooth (see docs/drawing.md, Sprite sheets)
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
  r =: fx-split(scene-spawn(s scene-file(env "level1")))
  apply fx: r.0 world r.1           # the world first, then the bodies

defn update(s in): phys-sync(s in)

defn view(s): scene-draw(s)
```

| Function | What it does |
|---|---|
| `scene-file(src name)` | The scene `name` with prefabs merged into its entities. `src` is `env`, or a state: a spawned file (`s["scene-files"]`), else the `"scenes"`, `"prefabs"`, `"animations"` and `"tilesets"` the state kept (copy them from `env` to load later levels), and the effect and particle files `vfx-init` kept in `s["vfx"]`. An effect look naming a file that isn't there is an error too. An unknown scene or prefab, a look or `anim` that plays a clip that is missing or wrong (`anim-check`, `tl-check`), or a tilemap layer whose tileset is missing or wrong (`tileset-check`), is an error that names it. |
| `scene-entities(file)` | The file's entities, prefabs merged, in file order. |
| `scene-physics(file)` | The `phys-world` effect for the file's top-level `physics:` map, with defaults from its entities. Send it before `scene-spawn`'s effects. |
| `scene-spawn(s file)` | Adds the entities to `s["entities"]` (`{id: entity}`), keeps the file in `s["scene-files"]` by name, adds its effect and particle files to `s["vfx"]` (ones `vfx-init` kept win), and returns `fx(s ...)` with a `phys-add` for each entity with a `body` and a `phys-joint` for each joint. |
| `scene-despawn(s name)` | Takes a spawned file's entities out again, with `phys-remove` and `phys-unjoint` effects. Entities from elsewhere that were attached to them become roots where they are. |
| `scene-entity(s id)` | The entity with this id, or nil. |
| `scene-find(s tag)` | The entities whose `tags` hold `tag`, sorted by id. |
| `scene-draw(s extra=[])` | Draw commands for the spawned files: tilemap and image layers, then each entity's look (sorted by the look's `z`, a child's added to its parent's), posed by its timeline clip and placed by its parent. A layer with `z` sorts among the looks instead, and a `hidden` layer draws nothing (see "Layer order and hidden layers"). Layers and looks with `parallax` carry it for `scene-camera-view` (see "Parallax and image layers"). Effect looks draw their effect, and the effects playing on the `"world"` layer of `s["vfx"]` sort in by their `z`. Every command carries `id` (entity id or layer name), for picking. `extra` is a list of the game's own draw commands, drawn over all of these and lit with them (see "Lights"). |
| `scene-tilemaps(file)` | The file's tilemap layers in order, hidden ones too, each with `grid` (rows of cells), `size` (cell size, default `tile`) and `draw` (a `tilemap` command). A layer with a `tileset` also has `drawn`, the tiles its terrains resolve to (see "Tilemap layers with a tileset"). |
| `scene-animate(s dt)` | Steps the `anim` player of every live entity that plays a clip (an animated look, or `anim: {clip: ...}`) by `dt` times its `speed`, skipping paused ones, and returns `[s events]`, by entity id: the timeline events the step passed (each with `"id"`, `"clip"` and `"at"` added), then `{"id" id "name" "end" "clip" name}` for each non-looping clip that reached its end (see "Animated looks" and "Timeline clips"). An event with `vfx` plays that effect at the entity and comes back with `"vfx-id"` (see "Effects from clip events"). |
| `scene-anim-play(s id name)` | Switches entity `id`'s player to the clip `name`, a timeline or a frame clip, or a clip of the glTF file a mesh look draws. The clip already playing keeps its time; another starts from 0. `speed` and `paused` stay. |
| `scene-anim-restart(s id name)` | The same, but always from the start (play a one-shot again). |
| `scene-posed(s id)` | Entity `id` as it is drawn, in the world: where its body is, posed by its timeline clip, then placed by its parent (see "Parent and child entities"). Use it for collisions and game logic; `scene-entity` keeps the authored (local) values. nil for an unknown id. |
| `scene-clips(s)` | The clips entities can play: the spawned files' `animations`, then `s["animations"]`, which win. |
| `scene-edited(s edit)` | Applies live edits; the engine calls it (see below). |
| `scene-fire(s fire)` | Plays the effect an editor fired at a point (see Live edits). |
| `scene-view3d(s)` | The 3D scene's camera and sun as commands: the live camera entity as a `camera3d` with the file's `sky` and `fog`, `s["camera3d"]` over it, and the file's `sun` as a `light3d`. `scene-draw` puts them before the entities; `[]` for a scene without them (see "3D scenes"). |
| `scene-cameras(s)` | The ids of the scene's camera entities (a `camera3d` look), in file order. |
| `scene-camera-live(s)` | The live camera's id: the one `scene-camera-use` chose, else the highest `priority` (the first in file order on a tie). nil without cameras. |
| `scene-camera-use(s id)` | Makes camera `id` live whatever the priorities; nil goes back to them. Returns s. |
| `scene-camera-cmd(s id)` | Camera entity `id` as a `camera3d` command (pos, target, fov, near, far, ortho). |
| `scene-instance(s prefab id pos [opts])` | Adds prefab `prefab` as entity `id` at `pos`, with its `children`, merged over by `opts` (any entity fields). Returns `fx(s ...)` with a `phys-add` for each body. The prefabs are `s["prefabs"]` or a spawned file's. |

The functions for parents and children (`scene-attach`, `scene-to-world`,
...) are in "Parent and child entities" below.

A file may also have a top-level `camera:` (`follow: player`, `limits:
tilemap`, `smoothing`, `drag`, `zoom`, `snap`, `shake`, ...). The
[camera](camera.md#scene-camera) module reads it: `scene-camera-init`,
`scene-camera-step` and `scene-camera-view`.

- **Prefabs** are merged under the entity (see "Prefab overrides" below for
  the whole rule): maps such as `look`, `body` and `props` key by key, a list
  of named maps item by item, anything else (like `tags`) replaced, and
  `{$delete: true}` drops the prefab's key: `look: {rect: {$delete: true},
  circle: 8}` draws a circle over a prefab's rect. An entity without an `id`
  gets `"<scene>/<index>"`; a joint without one gets `"<scene>/joint/<index>"`.
- **Bodies** are added at the entity's `pos` and `rot` with the `body` map as
  the `phys-add` options. `scale` does not resize bodies; give `body` its own
  size - or set `scale-body: true` on the entity, and the body's size,
  radius, height, round corner, points, flat `positions` (hull and
  trimesh) and offset are scaled by `scale` when it spawns
  (the editor's Scale gizmo then keeps the collider on the look). Start the
  world (`phys-world`, or `scene-physics` below) before the spawn effects.
- **The world.** A top-level `physics: {dim: 3, gravity: [0, -9.8, 0]}`
  (or `{dim: 2, gravity: [0, 900], unit: 32}`) is the scene's physics
  world; `scene-physics(file)` turns it into the `phys-world` effect,
  defaulting from the entities (an `[x y z]` pos means 3D) when the file
  says nothing. The editor's physics preview runs the game itself in a
  second hosted copy, so it uses the game's own world.
- **Looks.** `pos` is the entity's centre and `rot`/`scale` turn and size the look around it. A look
  is one map (or a list of them) with one of: `rect: [w h]` (centred), `circle: r`, `poly: [[x y]
  ...]`, `polyline: [[x y] ...]` (either also as a flat `[x0 y0 x1 y1 ...]`) and `line: [x1 y1 x2
  y2]` (relative to `pos`; widths are not scaled), `light: radius` (a 2D light, see "Lights"),
  `sprite: name` (`pos` is where its pivot lands, the top left without one; scaled through `w`/`h`,
  or a `group` without them), `text: "..."` (`size` times the scale), or `mesh: name` (3D: `pos`,
  `rot` and `scale` go to the mesh as they are). The other fields (`color`, `region`, `fill`,
  `filter`, ...) pass through to the command, and `z` orders looks (default 0; equal ones keep file
  order). A body is drawn where physics has it (`phys-body`), so `phys-sync` keeps the picture
  moving.
- **Animated looks.** A look with `anim: <clip>` plays a clip from
  `animations/<clip>.yaml` (see [sprite](sprite.md), "Clip files"): it draws
  as a sprite whose `region` is the clip's frame, from the look's `sprite`,
  or the clip's `sheet` when the look names none. The time is the entity's
  `anim` player (`{"clip" name "t" seconds}`, 0 without one): call
  `scene-animate(s input.dt).0` in `update` to move it (`.1` holds the
  entities whose non-looping clip just ended), and
  `scene-anim-play(s id name)` to switch clips (the player's `clip` replaces
  the look's frame clip). A scene file can start an entity part way in with
  `anim: {t: 0.25}`. Everything else about the look (`w`, `h`, `pivot`,
  `flip-x`, `z`, ...) is as for a sprite.

  ```yaml
  # scenes/level1.yaml
  entities:
  - id: coin
    pos: [120, 80]
    look: {sprite: items, anim: spin, w: 32, h: 32}
  ```
- **Animated mesh looks.** A look `{mesh: robot, anim: Idle}` plays a clip
  of the glTF file itself (see [Animated meshes](../3d.md#animated-meshes)), not one from
  `animations/`: it draws the `mesh` command with `anim` and `time`, the
  entity's `anim` player time, which `scene-animate` moves as for sprites.
  `scene-anim-play(s id "Walking")` switches the clip (a player clip that is
  not in `animations/` names a clip of the mesh), and `fade: 0.2` on the look
  blends the old clip out and the new one in over 0.2 seconds after a switch
  (the player keeps the old clip and its time in `from`). `loop: false`
  passes through to the mesh, and so does an `anim` that is already a blend
  list `[[clip time weight] ...]`, `morph` (morph target weights by name,
  such as a face's `{Angry: 1}`), and `attach` (things held on the mesh's
  bones; see [Animated meshes](../3d.md#animated-meshes); child entities hang on bones with `bone:`, see
  "Parent and child entities"). The engine checks the clip names when it
  draws, so a wrong one is an error then. A mesh look with `loop: false` sends
  an `end` event (`{"id" id "name" "end" "clip" name}`, like a timeline's)
  from `scene-animate` in the step that reaches the clip's length, once the
  scene knows the lengths: return `scene-mesh-picks(s)` among the effects of
  an update and call `s =: scene-take-picks(s in.picks)` at the start of the
  next (it asks each mesh file once, and the answers stay in
  `s["mesh-clips"]`). Until then, and for blend lists, there is no `end`.
  A timeline clip on the same entity still poses it, as on any entity.

  ```yaml
  # scenes/yard.yaml
  entities:
  - id: hero
    pos: [0, 0, 0]
    scale: 0.5
    look: {mesh: robot, anim: Idle, fade: 0.25}
  ```

  ```yaml
  defn update(s in):
    s1 =: scene-animate(s in.dt).0
    if in.down.right: scene-anim-play(s1 "hero" "Running") scene-anim-play(s1 "hero" "Idle")
  ```
- **Timeline clips.** An entity with `anim: {clip: <name>}` plays the
  [timeline](timeline.md) clip `animations/<name>.yaml` (a file with `tracks`).
  The `anim` map is the entity's player: `clip`, `t` (seconds in, default 0),
  `speed` (default 1; 0.5 is half speed) and `paused` (default false), all
  optional. `scene-animate` steps it and returns the clip's events;
  `scene-draw` draws the entity posed by the clip at its time (`tl-apply`,
  honouring `add`), and `scene-posed(s id)` gives that posed entity. The
  stored entity keeps its authored values, so live edits and the editor's
  inspector keep working, and tracks with `add: true` move from wherever it
  stands. A `look.anim` track can switch the look's frame clip; it plays on
  the same clock. A look's own `anim` takes frame clips only.

  ```yaml
  # scenes/level1.yaml
  entities:
  - id: platform
    pos: [120, 200]
    anim: {clip: slide}           # animations/slide.yaml
    look: {rect: [80, 12], color: '#8a93b8'}
  - id: box
    pos: [400, 110]
    anim: {clip: pop, t: 0.6}     # a one-shot that starts at its end
    look: {rect: [36, 36]}
  ```

  ```yaml
  defn update(s in):
    r =: scene-animate(s in.dt)
    s1 =: if(in.pressed.space scene-anim-restart(r.0 "box" "pop") r.0)
    # r.1 holds events such as {"id" "platform" "clip" "slide" "name" "bump" ...}
    apply fx: s1 map(\(play-sound(get(_ "name"))) r.1)
  ```

  Events at `t: 0` fire on the first step of a player that has no `t` yet
  (a fresh entity, or after `scene-anim-play` or `scene-anim-restart`). A
  body is not moved by its clip: the look is drawn posed from where physics
  has the body.
- **Several clips at once.** A player may hold `layers`,
  `[[clip time weight loop] ...]` (`loop` optional), in place of `clip`:
  clips mixed by weight, as an animation graph writes them. Whoever writes
  the layers moves their times; `scene-animate` leaves them alone and fires
  no clip events for them. `scene-draw` and `scene-posed` mix them by kind:
  timeline clips with [`tl-mix`](timeline.md#mixing-clips) (their tracks
  that target children too), a mesh look's glTF clips (names not in
  `animations/`) as its blend list, at most the 8 heaviest, and frame clips
  on a look with `anim` by showing the heaviest layer's frame. Pixels don't
  blend into a useful pose, so that is a cut; `dissolve: true` on the look
  draws the two heaviest frames instead, the heavier on top, each with its
  share of their weight as alpha. A mesh look's `fade` is the same thing
  with two layers, the clip it came from and the new one.

  ```yaml
  - id: hero
    anim: {layers: [[idle, 0.4, 0.25], [walk, 0.1, 0.75]]}
    look: {sprite: hero, anim: idle, dissolve: true}
  ```
- **Effect looks.** A look `{vfx: torch}` draws the effect
  `vfx/torch.yaml` at the entity, posed with it (a child's at its world
  pose), and `{particles: fire}` draws one particle system as a one-cue
  effect (with `burst`, `rate`, `for` and `blend` as a particles cue takes
  them). Both take `at: [dx dy]` (in the entity's space) and `params`, and
  loop: when the effect's length (its file's `length`, else when its cues
  and particles are done) has passed it starts again, with its own seed,
  while the last pass's particles play out; `loop: false` plays it once. An
  effect that streams for ever just runs. A look only draws: its sounds,
  shakes, flashes, hitstop, slow-mo, rumbles, post cues and events are left
  out. Its time is the player's `vfx-t`, which `scene-animate` steps by `dt`
  times the player's `speed` (paused players stop it) and which switching
  clips doesn't reset. A look naming a file that isn't there is an error
  when the scene loads. See [docs/vfx.md](../vfx.md#effects-in-scenes).

  ```yaml
  # scenes/level1.yaml
  entities:
  - id: torch
    parent: platform              # rides on the platform
    pos: [-30, -14]
    look:
    - {rect: [4, 16], color: '#6b4f3a'}
    - {vfx: torch, at: [0, -8]}
  - id: coin
    look: [{circle: 10}, {particles: glint}]
  ```
- **Light looks.** A look `{light: radius}` is a 2D light at the entity:
  a `light2d` command ([2D lights](../drawing.md#2d-lights)) with `color`, `energy`, `cone`
  and `soft` passed through, moved by `at: [dx dy]` in the entity's space,
  its radius scaled with the entity and a cone pointing along the entity's
  `rot` plus the look's own `rot`. See "Lights" below.
- **Effects from clip events.** A timeline clip's event with `vfx: dust`
  plays `vfx/dust.yaml` at the entity when `scene-animate` passes it,
  turned and scaled with the entity; `vfx: {name: dust, at: [40, 6],
  params: {...}, z: 1, follow: true}` places it in the entity's space, sets
  its params and draw order (default: the entity's look `z`) and makes it
  move with the entity. The event comes back with `"vfx-id"`, the
  instance's id. These effects live in `s["vfx"]`, so the game calls
  `vfx-step` in `update` (and applies its sounds and rumbles). `scene-draw`
  draws the `"world"` layer's instances in its `z` sort, after the looks of
  the same `z`; `vfx-view(s "screen")` still draws the `screen` layer and
  `post` cues.
- **Tilemaps.** A cell is `legend[char]` (or the char without a legend entry;
  `null` is empty), so the grid is ready for `tile-at`, `tilemap-move` and
  `tilemap-path` with the layer's `size`. For a layer drawn at `x`/`y`, pass
  `[x y]` as the origin to `world-to-cell`, `cell-center` and `tilemap-move`,
  or use `scene-path(s layer-name from to opts)`, which does it for you (see
  [tilemap](tilemap.md#paths-over-a-scenes-tilemap-layer)).
- **Flipped tiles.** In list rows, a cell `[col row flip]` or
  `{region: name, flip: n}` draws mirrored (1 in X, 2 in Y, 3 both; see
  [Tilemaps](../drawing.md#tilemaps)). The grid keeps the cell as written, so
  `tile-at` returns the list or map.
- **Camera.** A top-level `camera:` describes how the game's camera follows,
  stops at the level's edges and shakes; see [camera](camera.md#scene-camera).
  The scene helpers here ignore it.
- **Determinism.** Everything is pure and runs in file order, so spawns and
  edits give the same effects on every machine and in replays.
- **Format.** A file may say `format: 2` (none means 1). The engine
  refuses a newer one by name before `init`; `scene-format` is the newest it
  reads (2), and `scene-format-error(name doc)` gives nil or the reason, for tools
  that open scene files themselves (the editor does). Format 1 files are
  upgraded as they are read (`scene-upgrade`, see "Prefab overrides"); the
  editor saves format 2. See [docs/stability.md](../stability.md#file-formats).

### Prefab overrides

An entity with `prefab: crate` starts from `prefabs/crate.yaml` and its own
keys override the prefab's (format 2, the format the editor writes):

- **Maps** (`look`, `body`, `props`, ...) merge key by key, as deep as they go.
- **Lists of named maps** merge item by item: when every item of the
  entity's list, and of the prefab's, is a map with a different `name`, an
  item overrides the prefab's item of the same name (merged like a map), the
  prefab's order is kept and new names come after. This is how a look made of
  parts changes one part:

  ```yaml
  # prefabs/tank.yaml
  look:
  - {name: body, rect: [40, 20], color: green}
  - {name: gun, rect: [24, 4], pivot: [0, 2]}
  # scenes/level1.yaml: a red gun, and a flag after it
  - id: boss
    prefab: tank
    look:
    - {name: gun, color: red}
    - {name: flag, rect: [8, 6], color: white}
  ```
- **Anything else** (numbers, strings, `null`, lists without names like
  `tags`) replaces the prefab's value. `null` is a plain value: `props:
  {lockedWith: null}` says "empty" and the entity has `lockedWith: null`.
- **Directives** are keys starting with `$`. They tell the merge what to do
  and never reach the entity:
  - `$delete: true` removes what it stands in for: `tags: {$delete: true}`
    removes the prefab's `tags`, `look: {rect: {$delete: true}}` its rect,
    and `- {name: gun, $delete: true}` the named item `gun`. It takes no
    other keys (but an item's `name`).
  - `$replace: true` on an item of a list (alone, `- {$replace: true}`, or on
    any item) turns name merging off for that list: the entity's list
    replaces the prefab's whole, as lists without names always do.
  - Any other key starting with `$` is an error that names the scene, the
    entity and where (`scene "level1" entity "boss" at look.gun: "$colour"
    is not a merge directive here`). So `$` can't start a key of your own.

**Format 1** (files without `format:`, written before named merging) is
upgraded as it is read, so it means what it always did: every `null` in an
entity becomes `{$delete: true}` (in format 1 a null dropped the prefab's
key), and a list of named maps gets a `{$replace: true}` item first (format 1
replaced lists whole). `scene-upgrade(doc)` does this and returns a format 2
doc as it is; the editor runs it on every scene it opens and saves the result.

| Function | What it does |
|---|---|
| `scene-merge(prefab e)` | `e` with `prefab` merged under it by the rules above, as `scene-file` does (the prefab's `format` key left out). An unknown directive is an error. |
| `scene-upgrade(doc)` | A scene file in format 2: a format 1 doc upgraded as above, anything else as it is. |

### Parent and child entities

An entity with `parent: <id>` moves, turns and scales with that entity: its
`pos`, `rot` and `scale` are relative to the parent. Turrets on tanks, items
in hands, name tags over players and multi-part characters are a few
entities, not code that moves each part every tick.

```yaml
# scenes/level1.yaml
entities:
- id: tank
  pos: [200, 300]
  body: {shape: box, size: [60, 24], density: 0.002}
  look: {rect: [60, 24], color: '#6c8a4f'}
- id: turret
  parent: tank
  pos: [0, -16]                  # 16 px above the tank's centre, turning with it
  look: {circle: 10, color: '#87a866'}
- id: muzzle
  parent: turret
  pos: [30, 0]                   # the end of the barrel
- id: tag
  parent: tank
  pos: [0, -40]
  inherit: [pos]                 # follows, but doesn't turn or scale
  look: {text: P1, size: 1, align: center}
```

```yaml
defn update(s in):
  s =: phys-sync(s in)
  d =: v-sub(vector(in.mouse.x in.mouse.y) scene-to-world(s "turret" [0 0]))
  s =: scene-set-world(s "turret" {"rot" det-atan2(d.1 d.0)})   # aim in world angles
  m =: scene-posed(s "muzzle")                                  # where a shot starts
  =>: if(in.pressed.space fire(s m.pos m.rot) s)
```

- **Local values are what is stored.** `pos`, `rot` and `scale` of a child
  are relative to its parent; a root's are in the world, as before. Tweens,
  timeline tracks, live edits and the editor's inspector all write the
  stored (local) value, so a tween on the turret's `rot` turns it on the
  tank, and a clip that moves the tank moves its children too.
- **World poses are worked out, never stored.** `scene-posed(s id)` gives
  the world `pos`, `rot` and `scale` (after the body's pose and the timeline
  clip), `scene-world-all(s)` every entity's in one pass (cheaper when you
  need many), and `scene-to-world`/`scene-to-local` move a point between an
  entity's space and the world. These use [det](det.md) trig, so game logic
  gets the same bits on every machine: rollback, lockstep and the desync
  hash need nothing new. `scene-draw` uses the faster host trig, since draw
  commands are never compared.
- **How it composes:** world pos = parent pos + the child's pos turned by the
  parent's rot and scaled by its scale, world rot = the sum, world scale =
  the product (per axis). There is no shear: under a parent scaled
  `[2, 1]`, a turned child keeps its shape.
- **In 3D** (a parent or child with an `[x y z]` pos, or a rot that is a list)
  the same holds in three axes: the child's pos is turned by the parent's
  rotation, rotations multiply, scales multiply per axis. As for meshes, a
  number `rot` there is a yaw (a turn about y), `[x y z]` is Euler angles
  (yaw, then pitch, then roll) and four numbers are a quaternion
  `[x y z w]`. A world rot comes out as a number when both are yaws, as the
  child's own when the parent doesn't turn, and else as a quaternion, which
  a mesh look draws as it is. A 2D child under a 3D parent sits at z 0 of
  the parent's space. `scene-to-world`, `scene-to-local`, `scene-attach`,
  `scene-set-world` and kinematic bodies (`scene-follow-bodies`) work in 3D
  too.
- **On bones.** `bone: <node>` on a child hangs it on that node (bone) of
  its parent's mesh look, so a sword in a hand or a hat on a head follows
  every clip and blend. Its `pos`, `rot` and `scale` are relative to the
  bone (which, as for `attach`, gives its place and turn but not its
  scale), and it draws with its whole subtree inside the parent's mesh
  command's `attach`, after the look's own attach for that node. The
  parent's tint carries down; `z` doesn't matter there (3D draws by
  depth). A parent without a mesh look is an error when drawn.

  ```yaml
  - id: robot
    pos: [0, 0, 0]
    look: {mesh: robot, anim: Idle, fade: 0.2}
  - id: sword
    parent: robot
    bone: Palm2.R              # a node of robot.glb (the mesh pick's "nodes")
    pos: [0, 0.1, 0]
    look: {mesh: sword, scale: 0.4}
  ```

  Game logic (`scene-posed`, `scene-world-all`, `scene-set-world`,
  `scene-follow-bodies`) only knows a bone's pose once the engine has said
  where it is: return `scene-mesh-picks(s)` among the effects of each
  update, and call `s =: scene-take-picks(s in.picks)` at the start of the
  next one. Until an answer comes (and in the browser while the mesh file
  loads) a child on a bone is placed at its parent's origin; after that it
  is a tick behind the drawing. Bone poses come from the engine's float
  maths, so lockstep and rollback games should draw with them, not decide
  with them.
- **Reaching for a point** (an arm at the mouse, a leg on the ground, a
  tail): `scene-ik(s ["shoulder" "forearm" "hand"] target)` turns a chain
  of children so the last one reaches `target`. See [ik](ik.md).
- **`inherit`** narrows what a child takes from its parent: `[pos]` for name
  tags and health bars, `[pos rot]` to ignore the parent's scale, `[]` for a
  child that only goes where its parent goes when removed. The default is
  `[pos, rot, scale]`.
- **`hidden: true`** on an entity hides it and its whole subtree from
  `scene-draw` (and so from picks). Its world pose still works.
- **`tint`** (any colour) multiplies the colours of an entity's looks and of
  its whole subtree's, whatever `inherit` says: `tint: '#ffffff80'` draws a
  character with its sword and name tag at half alpha, and a tween on it
  fades them all (`tween-to(s "hero" "tint" "#ffffff00" 0.5)`; a timeline
  track can animate `tint` too). Tints multiply down the tree, a look
  without a `color` is tinted from white, and `outline`, `shadow` and
  `colors` are tinted as well. Lights are not. `scene-posed` gives the
  world `tint` (as `[r g b a]` in 0..1 under a tinted parent). A root's
  `tint` works the same, with or without children.
- **Draw order.** A child's `z` is added to its parent's (a turret with `z: 1`
  stays over its own tank and under a tank at `z: 5`), and at the same `z` a
  child draws after its parent, the tree taken depth first with siblings in
  file order. `z: -1` puts a child behind its parent. Entities without a
  parent draw as they always did.
- **Parallax.** A child scrolls with its parent's `parallax`; its own is
  ignored.
- **Bodies.** A parent with a body takes its children along wherever physics
  moves it. A child with a `dynamic` body is added where it is in the world
  and then moves on its own (join it with a `fixed` joint to keep it on).
  A child with a `kinematic` body follows its parent when the game calls
  `scene-follow-bodies(s)` each update, after `phys-sync`:
  `apply(fx s scene-follow-bodies(s))`.
- **In files**, a parent must be an entity of the same file, a `bone` needs
  a parent and must be a name, and a cycle is
  an error, both named by `scene-file`. At run time a parent can come from
  any spawned file. An entity whose parent is gone draws as a root;
  `scene-check(s)` lists such orphans and cycles made in code.

| Function | What it does |
|---|---|
| `scene-parent(s id)` | The parent's id, or nil. |
| `scene-children(s id)` | The ids of its children, sorted. |
| `scene-descendants(s id)` | Its whole subtree, parents before their children. |
| `scene-root(s id)` | Its top ancestor (itself for a root), to select a whole thing from a click on a part. |
| `scene-world-all(s)` | Every entity's world pose, `{id entity}`, in one pass. |
| `scene-to-world(s id [x y])` | A point in the entity's own space, in the world. |
| `scene-to-local(s id [x y])` | A world point, in the entity's own space. |
| `scene-set-world(s id pose)` | Writes the local values that put the entity at a world pose: a map with any of `"pos"`, `"rot"` and `"scale"`. |
| `scene-attach(s id parent)` | Makes `id` a child of `parent`, keeping where it is in the world. A parent inside `id`'s own subtree is an error. |
| `scene-detach(s id)` | Makes it a root again, keeping where it is. |
| `scene-remove(s id)` | Removes it and its subtree, with `phys-remove` for their bodies: `fx(s ...)`. |
| `scene-follow-bodies(s)` | `phys-set` effects that put each kinematic child body where its parent has it. |
| `scene-mesh-picks(s)` | Mesh pick effects asking where the bones that children hang on (`bone:`) are now, one per parent (tag `"scene-bones:<id>"`), and the clip lengths of mesh files played with `loop: false` not known yet (tag `"scene-mesh:<file>"`, for `end` events). |
| `scene-take-picks(s picks)` | Keeps the answers to `scene-mesh-picks` from `input.picks`: each parent's `"bones"`, so game logic puts children on their bones, and clip lengths in `s["mesh-clips"]`. Other picks and error answers are left alone. |
| `scene-check(s)` | Problems with the live tree, as strings: orphans, cycles, and timeline targets that aren't below the entity playing the clip. |

Picking up and dropping, with a [tween](tween.md) to snap into the hand:

```yaml
s =: scene-attach(s "sword" "hand")        # stays where it is on screen
s =: tween-to(s "sword" "pos" [0 0] 0.15)  # then slides into the hand
...
s =: scene-detach(s "sword")               # dropped where it is
```

#### Timeline targets

A [timeline](timeline.md) track with `target: <id>` writes on a descendant of
the entity that plays the clip instead of on the entity itself, so one clip
animates a whole rig: the tank rocks, the turret recoils and the muzzle
flashes, all from the tank's `anim`.

```yaml
# animations/fire.yaml, played by the tank (anim: {clip: fire})
length: 0.4
tracks:
- {path: rot, add: true, keys: [{t: 0, v: 0}, {t: 0.1, v: -0.05}, {t: 0.4, v: 0}]}
- {path: pos, target: turret, add: true, keys: [{t: 0, v: [0, 0]}, {t: 0.05, v: [-6, 0]}, {t: 0.4, v: [0, 0]}]}
- {path: look.color, target: muzzle, keys: [{t: 0, v: '#ffffff'}, {t: 0.1, v: '#ffd166'}]}
events:
- {t: 0, name: shot}
```

- `target` names a child or any deeper descendant by its id. For an instance
  of a prefab with `children`, the child's name in the prefab works too:
  `turret` in a clip played by `rival` targets `rival/turret`, so a clip in
  the prefab's files works on every instance. That goes for clips played by
  a prefab child too: `muzzle` in a clip played by `rival/turret` targets
  `rival/muzzle` (a sibling in the prefab, parented to the turret).
- A target that isn't in the player's subtree is left alone; `scene-check(s)`
  lists it.
- The values are posed, not stored, like the entity's own clip: `scene-posed`
  and `scene-draw` see them, and the stored fields stay as written. A child's
  own clip applies first, then its ancestors' tracks that target it, the
  nearest ancestor last (so it wins).
- Events stay on the entity that plays the clip.
- In the editor, the hosted game draws targeted children moving while the
  Timeline panel previews the parent's clip; the selection box of a child
  stays at its unanimated place.

#### Prefab children

A prefab can bring children along, so a tank with a turret is one prefab:

```yaml
# prefabs/tank.yaml
body: {shape: box, size: [60, 24], density: 0.002}
look: {rect: [60, 24]}
children:
  turret: {pos: [0, -16], look: {circle: 10}}
  muzzle: {parent: turret, pos: [30, 0]}   # a sibling as its parent
  wheel-a: {prefab: wheel, pos: [-20, 12]} # a child can use a prefab
  wheel-b: {prefab: wheel, pos: [20, 12]}
```

```yaml
# scenes/level1.yaml
entities:
- id: rival
  prefab: tank
  pos: [520, 260]
  children:
    turret: {look: {color: '#a8668a'}}     # override one child's fields
    wheel-b: {$delete: true}               # drop a child
```

- Each child becomes an entity with the id `<instance>/<name>` (`rival/turret`)
  and `parent` the instance, or `<instance>/<sibling>` when it names one.
- `children` merges like any other prefab field (see "Prefab overrides"), so a
  scene entity changes a child's fields by name and `{$delete: true}` drops
  one (a child that is `null` is dropped too).
- Siblings draw in name order (YAML maps don't keep theirs); give them a `z`
  when it matters.
- Saving the prefab while the game runs changes every instance's children,
  adds new ones and removes deleted ones, as for any live edit.
- From code, `scene-instance(s "tank" "t2" [300 200])` adds a tank and its
  children, with `phys-add` effects for the bodies.

### Paths

An entity with a `path:` carries a curve drawn in the scene editor: a patrol
route, a moving platform's track, a camera rail, a race line. It is the
[curve](curve.md) prelude's Bézier node list, in the entity's own space, so the
path moves, turns and scales with the entity and its parents. 2D only for now.

```yaml
# scenes/level1.yaml
entities:
- id: patrol
  pos: [200, 300]
  path:
    nodes:
    - [0, 0]                                         # a corner
    - {pos: [120, 0], in: [-40, 0], out: [40, 0]}    # a smooth node: handles relative to pos
    - [240, 60]
    closed: false                                    # true joins the last node to the first
```

A node is `[x y]`, or `{pos: [x y], in: [dx dy], out: [dx dy]}` with either
handle left out; a segment with no handle at either end is straight.
`scene-file` stops with the entity's name on a wrong path (a node that isn't
a point, a handle that isn't `[dx dy]`, a key a path doesn't read such as
`close:`). An empty `nodes: []` is fine. The engine doesn't draw a path; give
the entity a look if the game should show it.

Game code reads it as a baked curve in the world and measures it with the
curve helpers:

```yaml
defn init(env):
  r =: fx-split(scene-spawn(hash-map("seed" env.seed) scene-file(env "level1")))
  s =: assoc(r.0 "track" scene-curve(r.0 "patrol") "d" 0)
  apply fx: s r.1

defn update(s in):
  assoc: s "d" (s.d + (60 * in.dt))

defn view(s):
  at =: curve-at(s.track s.d {"loop" true})
  =>: vector(hash-map("circle" vector(at.pos.0 at.pos.1 6) "color" "#fc4"))
```

Bake it again (`scene-curve`) when the entity or its parent moves, and on a
live edit. `curve-nearest(curve [x y])` gives the distance along it of the
point closest to a spot, so a mover can join the path where it stands.

| Helper | What |
|---|---|
| `scene-curve(s id [opts])` | The entity's path as a baked curve in world space (`curve-at`, `curve-length`, `curve-nearest`, `path-follow` take it), or `nil` for an unknown id or an entity without a path. opts: `"n"` points per curved segment (default 16). |
| `scene-curve-check(path)` | What is wrong with a `path:` value, as strings (`[]` when it is right). |

### Layer order and hidden layers

By default `scene-draw` draws every tilemap layer first, in file order, and
the entities' looks over them. Two optional layer keys change that:

```yaml
layers:
- tilemap: back            # no z: under every look, as before
  sheet: tiles
  tile: 16
  rows: [...]
- tilemap: front
  sheet: tiles
  tile: 16
  z: 1                     # sorted among the looks by z: over looks with z 0
  rows: [[[0, 3, 1], [0, 3, 0]]]   # [col row flip] cells
- tilemap: solid
  hidden: true             # drawn nowhere; its grid still works
  legend: {'#': wall, '.': null}
  rows: ['#..#']
```

- `z` is a number. A layer with `z` draws in order with the looks (a look's
  own `z`, default 0); at the same `z` the layer draws under the looks, and
  layers keep file order among themselves.
- `hidden: true` keeps the layer in `scene-tilemaps` (its `grid`, `size` and
  `draw`), so `tile-at`, `tilemap-move` and `scene-path` use it, but
  `scene-draw` leaves it out. Use it for collision or path data that is not
  meant to be seen. The editor's Tiles tool still shows the layer, dimmed,
  while it is the selected layer, and marks it "(hidden)" in the layer list.

### Isometric layers and y-sorting

A tilemap layer with `shape: isometric` or `shape: staggered` draws its cells as
diamonds (see [Tilemaps](../drawing.md#tilemaps)); `size` (or `tile`) is the
diamond's width and height. The layer map holds its `shape` with `x` and `y`,
so the layer itself (from `scene-tilemaps` or `scene-path-layer`) works as the
origin argument of `world-to-cell` and `cell-center`, and `scene-path` follows
the shape on its own. `tilemap-move` stays square: move in grid space and draw
at `grid-to-world` (see [Diamond maps](tilemap.md#diamond-maps-isometric-and-staggered)).

`y-sort: true` at the top of a scene file draws its entities' looks sorted by
where their feet are, within each `z`: the entity's `pos` y, plus the look's
`feet` (a y offset, for an entity whose `pos` is its middle, such as a physics
body). Looks with the same feet keep file order. Layers and effects are not
sorted by y.

```yaml
y-sort: true
layers:
- tilemap: ground
  sheet: iso
  tile: [32, 32]
  size: [32, 16]
  shape: isometric
  x: 160
  rows: ['....', '....']
entities:
- {id: tree, pos: [180, 60], look: {sprite: tree, pivot: [0.5, 1]}}
- {id: hero, pos: [170, 70], look: {sprite: hero, pivot: [0.5, 1]}}
```

### Parallax and image layers

Tilemap layers and looks may scroll slower or faster than the world, and a
`layers:` entry may be an image instead of a tilemap, for backgrounds with
no entity behind them:

```yaml
camera: {x: 240, y: 135}
layers:
- {image: sky, parallax: 0}                    # stays on the screen
- {image: mountains, y: 96, parallax: 0.2, repeat: x}
- {image: hills, y: 160, parallax: 0.5, repeat: x}
- tilemap: far-trees
  parallax: [0.8, 1]                           # x and y apiece
  sheet: tiles
  tile: 16
  rows: [...]
entities:
- {id: bird, pos: [300, 40], look: {sprite: bird, parallax: 1.2}}
```

- `parallax: p` (or `[px py]`) on a tilemap layer, an image layer or a look
  makes it scroll `p` times as fast as the camera: 0 stays put on the screen,
  1 is the world (the same as no parallax), between is further away and above
  1 nearer. It takes effect through
  [`scene-camera-view`](camera.md#scene-camera), which shifts the command by
  `(1 - p)` times how far the camera is from where `scene-camera-init` put it
  (`s["camera"]["home"]`). So at the start every layer is where the file puts
  it, and the editor shows it there. Without `scene-camera-view` (or without a
  camera) parallax does nothing.
- An image layer is `image` (an `assets/` PNG) and optionally `name` (its
  id; the image's name by default), `x`, `y` (default 0), `w`, `h` (default
  the image's size), `region`, `color`, `filter`, `flip-x`, `flip-y`, `offset`, `z`,
  `hidden` and `repeat`. It draws in file order with the tilemap layers, and
  `z` and `hidden` work as for them. It is not in `scene-tilemaps`.
- `repeat: x` (or `y`, or `true` for both) makes the image endless along
  that axis: `scene-camera-view` draws it (with the sprite's `repeat` and
  `offset`, see [Nine-slice and repeating sprites](../drawing.md#nine-slice-and-repeating-sprites)) across the
  whole view and around it, anchored at the layer's `x` `y` plus its `offset`.
  `scene-draw` alone covers the scene's `size`.
- A gameplay layer (walls for `tilemap-move`, paths) should keep parallax
  off: its grid is in world coordinates. `limits: tilemap` leaves layers with
  a parallax out.
- `examples/games/skyline` scrolls a camera over four repeating image layers and a bush
  with its own parallax.

### Lights

A scene can be dark and lit by its entities' lights:

```yaml
ambient: '#262630'               # the light where no lamp reaches
entities:
- id: torch
  pos: [60, 300]
  look:
  - {circle: 5, color: '#ffc061', unlit: true}    # the flame isn't darkened
  - {light: 110, color: '#ff9a40'}                # a point light, radius 110
- id: searchlight
  pos: [600, 200]
  rot: 3.3                                        # the way the cone points
  look:
  - {rect: [18, 12], color: '#5d6b80'}
  - {light: 320, at: [10, 0], cone: 0.6, energy: 1.2, color: '#a8ccff'}
```

- A scene file with a top-level `ambient` colour, or with any light look,
  draws as one lit group: `scene-draw` returns
  `[{group: [...its commands...], ambient: ...}]` (white without an
  `ambient`, so lights only brighten). Everything in it is multiplied by the
  ambient plus the lights; add your HUD after it and it stays unlit.
  `scene-camera-view` reaches into that group for parallax.
- Sprites the game draws itself go inside the lit group as `scene-draw`'s second argument:
  `scene-draw(s things-view(s))`. They draw over the scene's looks, and a light among them
  (`light2d`) lights the scene too. Without lights and `ambient` they follow the other
  commands, unlit.
- `unlit: true` on a look leaves it out of the lighting (flames, glowing
  eyes, a lamp's own bulb).
- Lights move with their entity, so a light on the player or on a child
  entity follows it. Change `energy` or `radius` in the entity's look to
  flicker or pulse (`examples/games/lantern` flickers its torches and sweeps its
  searchlight by turning the entity). `s["scene-files"][name]["ambient"]` is
  the ambient `scene-draw` uses: change it there for day and night.
- Normal maps ([drawing.md](../drawing.md#normal-maps)): `normal: name` on a
  sprite look, an image layer or a tilemap layer gives it one, and `height`
  on a light look says how far above the scene the light is (default a
  quarter of its radius; it grows with the entity's scale like the radius).
  `examples/games/relief` has a normal-mapped wall and shields.
- Shadows ([drawing.md](../drawing.md#shadows)): `occluder: true` on a rect,
  circle, poly, polyline, line or sprite look, or on a tilemap layer, makes
  it block the scene's lights (its shadow starts at its far side; its own
  body stays lit). `shadows: false` on a light look ignores occluders, and
  `penumbra` (the lamp's width in pixels, growing with the entity's scale)
  softens its shadows. `examples/games/umbra` is a crypt with a wall layer, pillars
  and crates that cast them.
- In the [editor](../editor.md) a light look shows its radius (a wedge for a
  cone), and the selected light has a handle on its edge to resize it or
  turn the cone; the inspector edits its radius, colour, cone, energy,
  height, penumbra and shadows, a sprite look's normal map, a shape or
  sprite look's Occluder, and the Scene section sets `ambient`.

### 3D scenes: cameras, lights, sun and sky

A 3D scene file holds what the game sees it through and what lights it, so the
game's `view` is `scene-draw(s)` and the editor edits all of it:

```yaml
sky: {top: '#2b4a7a', horizon: '#f0b27a', bottom: '#3a3a40'}
fog: {near: 25, far: 70}                     # no color: far things fade into the sky
sun: {dir: [-0.4, -1, -0.3], ambient: sky, shadows: true}
entities:
- id: eye
  pos: [0, 8, 16]
  look: {camera3d: true, fov: 50, look-at: island}
- id: boat-cam
  pos: [0, 0, 0]
  look: {camera3d: true, priority: 1, follow: boat, offset: [0, 2, 5], look-at: boat}
- id: lamp
  parent: house
  pos: [0, 2.2, 0.6]
  look: {light3d: true, color: '#ffb060', range: 6, energy: 1.5}
```

- `sky` and `fog` are the [camera3d](../3d.md#sky) command's keys, and `sun` is the
  sun's `light3d` (`dir` the way the light travels, `color`, `ambient`, which may be `sky`,
  and `shadows`; see [3D](../3d.md)). `scene-draw` puts the camera and the sun before
  the entities.
- A look `{light3d: true, range, color, energy}` is a [point light](../3d.md#point-lights-and-fog)
  at the entity, so it moves with it and with its parent. With `cone` (and `soft`) it is a
  [spot light](../3d.md#spot-lights): the entity's `rot` turns it from straight down, or from the
  direction in `light3d: [x y z]`.
- A look `{camera3d: true}` makes the entity a virtual camera; it draws nothing. The scene
  shows the one with the highest `priority` (default 0; the first in file order on a tie),
  or the one `scene-camera-use(s id)` chose. A camera is at its `pos`, turned by its `rot`
  (it looks along its -z), with `fov`, `near`, `far` and `ortho` as on `camera3d`.
  `look-at: id` faces that entity; `follow: id` puts it at that entity plus `offset`
  (default `[0 2 6]`), and then its own `pos` doesn't count. A cut from one camera to the
  next is instant.
- `s["camera3d"]`, a camera map from the game (`cam3-orbit`, `cam3-follow`), wins over
  the camera entities and keeps the file's sky and fog. A game that draws its own
  `camera3d` command should set this instead, because the scene's camera comes later.
- A file with none of these keys and no camera or light looks draws as before.
- In the [editor](../editor.md) the Scene section edits the sun, sky and fog, the 3D view
  shows a bulb at each point light and a frustum at each camera, and a camera's
  **Set from view** and **Look through** buttons trade places with the view.

### Tilemap layers with a tileset

A tilemap layer can name a tileset, a file in `tilesets/` (see
[terrain](terrain.md)). Its rows keep terrain names, and drawing picks the
edge or corner tile each terrain cell needs:

```yaml
layers:
- tilemap: ground
  tileset: ground          # tilesets/ground.yaml: sheet, tile and terrains
  size: 32
  legend: {'#': wall, '.': floor, ',': grass}   # grass is a terrain there
  rows: ['#####', '#,,.#', '#,,.#', '#####']
```

- `grid` still holds `"grass"`, so `tile-at`, `tilemap-move` and
  `tilemap-path` work on terrain names; `drawn` holds the tiles (region names
  or `[col row]`) and `draw` draws them.
- `sheet` and `tile` default to the tileset's. Cells that are not terrains of
  the tileset draw as they are (through the layer's `tiles` map when it has one).
- The tiles are picked when the file is spawned or edited (a changed tileset is
  a live edit too), never per frame. A game that changes cells at run time
  re-resolves around them with `terrain-resolve-at`.
- A layer without `tileset` draws as before.

### Live edits

While `run` is going, changed scene, prefab, clip and tileset files reach the game as
`input.scene-edit` = `{"scenes": {name: scene-or-null}, "prefabs": {...},
"animations": {...}, "tilesets": {...}}` (only the changed files; null means deleted), and the
engine calls `scene-edited(s edit)` before `update`. The default:

- refreshes `s["scenes"]`, `s["prefabs"]`, `s["animations"]` and `s["tilesets"]` when the state
  keeps them;
- rebuilds every spawned file from the new scene, prefabs, clips and tilesets and compares it
  with the old one by entity id;
- spawns new entities and removes deleted ones (bodies too);
- writes only the fields that changed in the file into a live entity, so data
  the game added (say `hp`) stays; a moved entity with a body gets a
  `phys-set` of its `pos`/`rot`, a changed `body` is rebuilt with `phys-add`;
- unjoins removed joints and (re)joins new and changed ones, and the ones on
  a rebuilt body;
- plays an effect the editor fired (ctrl+click in its view): `"fire"` =
  `{"kind": "vfx" | "particles", "name", "x", "y"}` goes to
  `scene-fire(s fire)`, which calls `vfx-play` (or `particle-play`: a burst
  of 12 for a system without spawn blocks, a second of its stream for one
  with them) and leaves `s` as it was when the name is wrong.

A game that keeps its world in another shape defines its own
`scene-edited(s edit)`, or restarts.
