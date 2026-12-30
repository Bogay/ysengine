# The scene editor

The scene editor lays out a game's levels by hand: it edits the game's
[scene files](game-api.md#scene-files) (`scenes/*.yaml`, with the prefabs in `prefabs/*.yaml`)
while the game itself runs in the middle of the window, so every change shows as the game draws
it. `gay edit` opens it on a game folder:

```bash
gay edit examples/games/tumble
```

The editor is a GAY Engine game too, written in YAMLScript like any other
(`editor/` in this repository, built into the binary). It reads and writes the
files with [fs](prelude/fs.md) effects, runs the game with
[host](prelude/host.md) effects, and its panels are the ui kit
([ui](prelude/ui.md), [ui fields](prelude/ui-fields.md),
[ui lists](prelude/ui-lists.md)). So anything it does, your own tools can do.

## Making a new game

`gay edit` on a folder without a `main.ys` (a new folder is made)
shows **Create game here** in the view. It writes a starter game: `main.ys`
(a hero that runs and jumps, R starts over), `scenes/main.yaml` (the hero and
a floor) and `prefabs/block.yaml`, and opens it. A scene you made in the
editor before that is kept instead of the starter level, and the game loads
it by its name. In the browser, `web/edit.html#<name>` under `serve.py` works
the same for an `examples/games/<name>/` that isn't there yet.

## Finding your way around

The window has a toolbar along the top, the Scenes and Entities panels on the left, the view in
the middle and the Inspector on the right. Each tool (Select, 3D, Assets, Tiles, Physics, Path,
Code, Input and the editor plugins' tools) puts its own panel on the right.

- **Toolbar**: icon buttons (from [Lucide](https://lucide.dev), ISC; listed in
  the Third-party notices) for Play, Save, Undo, Redo, then one per tool, then,
  in a 3D scene, the 3D gizmo's modes (move, rotate, scale), then Grid (with its
  cell size), Add, Timeline and the Camera overlay. The current tool and the
  toggles that are on show in the theme's primary colour; hover one for its
  name and key. An editor plugin that is a tool names its icon (and, if it
  wants, its key) in its `plugin.yaml` ([Editor tools](plugins.md#editor-tools)).
- **Keys** (Godot's): **Q** picks the Select tool, **Ctrl+1** to **Ctrl+9** the
  tools by their place in the toolbar, and **W**, **E** and **R** pick move,
  rotate and scale: the 3D tool's gizmo in a 3D scene, the Select tool's
  handles in a 2D one (below). **Ctrl+/** (or the palette
  menu's **Keyboard shortcuts**) lists every key, the view's own (F, Home, C,
  the arrows) included. Letters go to a text field or the code while one has
  the keys, and to the game while playing; tool keys wait while a mouse button
  is held (the 3D tool flies with Q and E while orbiting).
- **Panels** (Scenes, Entities, Inspector): the icons in a panel's header
  collapse it (the left column or the Inspector folds to a slim rail and the
  view takes the room), pin it (a pinned panel stays open: collapsing is
  refused) and lock it (a locked panel takes no edits, picks no scene or
  selection, and its fold, pin and size stay put). Drag a panel's inner edge
  to resize it (the left column, the Inspector, and the line between Scenes
  and Entities); double-click the edge to go back to the default size. All of
  it is kept in the editor's save slot, and a collapsed panel keeps its size
  for when it opens again.
- **The palette icon** (the toolbar's right end): zoom the whole editor (100% to
  200%), switch to the light theme (dark is the default) or to a high-contrast
  one. The colours are named tokens after daisyUI's dark and light themes (base
  surfaces, primary, accent, info, success, warning, error), which the tools'
  overlays use too. The choice is yours, not the folder's: it is kept in the
  editor's own save slot and comes back next time (see
  [accessibility](accessibility.md#in-the-editor)). Its **Third-party notices** lists
  everything the engine ships (its plugins, crates and fonts) with their licences and
  texts, in the [credits plugin](plugins/credits.md)'s view.
- **Scenes** (top left): the scenes in `scenes/`. Click one to open it; with
  unsaved changes it asks first (Save, Discard or Cancel). **New** makes an
  empty scene file, **Rename** renames the open one's file, **Delete** deletes
  it (it asks first). Names are file names: letters, digits, `-` and `_`. The
  view shows what the game's code loads, so a new or renamed scene shows up
  there once the code asks for it by that name.
- **Entities** (left): the open scene's entities by id, as a tree: children
  sit under their parent ([parents](prelude/scene.md#parent-and-child-entities)),
  and the arrow beside a parent opens and closes it. Click one to select it;
  ctrl-click adds or removes one, shift-click selects a range. A prefab
  instance shows its prefab's children too (`turret  (tank)`): they are edited
  in the prefab, so clicking one selects the instance. Dragging rows
  reparents them (**Parents** below). Rows mark `[3D]` and `[body]`. The
  filter above the tree (ctrl+f) matches the id, prefab and tags, and also
  words for what an entity is (`3d`, `2d`, `body`, `mesh <name>`,
  `sprite <name>`, `parent <id>`); the tree keeps each match's ancestors and
  descendants in place. Enter selects the first match and Escape clears it.
- **The view** (middle): the game, paused, as the scene sets it up. A dot marks
  each entity. Click anything an entity draws to select it, and drag to move
  it: where things overlap, the one drawn on top wins (by the engine's pick,
  see [pick](prelude/pick.md)); an entity with no look is clicked on its dot.
  A click that doesn't move the mouse doesn't move the entity. The selected
  one gets a box around its look (or its body), with **handles**: a square on
  each corner and edge scales it (shift on a corner keeps its shape) and the
  knob over its top edge turns it (shift, or the grid on, snaps to 15°), both
  about its pos and in its own frame, so a turned box grows along its own
  sides. They write its `rot` and `scale` (local to a parent), one undo step
  a drag, keyed at the playhead while the Timeline records. **W** hides them
  (a drag only moves), **E** leaves the knob, **R** the squares, **Q** brings
  them all back; the view's corner names the mode. Right or middle drag pans; the
  wheel zooms at the mouse; F frames the selected entity, or the whole scene;
  Home goes back to the game's own view. The zoom shows in the view's bottom
  left corner. In a 2D scene with an `ambient` colour, **L** shows it in plain light
  and back (**Full bright**, also `{cmd: view-3d, bright: true}`), so a dark room can be
  edited. When the game stops on an error the view keeps its last picture, dimmed. Every change restarts the game from the edited scene, so what
  you see is what `init` makes of it.
- **Several at once**: shift-click in the view adds an entity to the
  selection, or takes it out. A drag from empty space draws a box and selects
  every entity whose position is in it (with shift held, it adds them).
  Dragging one of several selected moves them all, and delete, ctrl+d,
  ctrl+c and the arrows act on all of them. The inspector shows the last one
  picked; the status bar counts them.
- **Parents**: drag a row of the entity list onto another row to make it
  that one's child, between two rows to make it their sibling (it moves there
  in the file, which sets the draw order among siblings), or below the last
  row to make it a root. The inspector's **Parent** menu does the same. Each
  keeps where it is in the world: its `pos`, `rot` and `scale` are worked out
  again under the new parent (kept to 4 decimals), so nothing jumps. A parent
  can't go under its own child. The view shows and moves children in the
  world: the box, the dot, picking, box select, dragging, the arrow keys and
  the grid all work where the child is drawn, and the editor writes the local
  values that put it there. With a parent and its child both selected, only
  the parent moves (the child goes along). Alt+click selects the top of the
  tree under the mouse. The inspector shows a child's world position under
  its `pos`. Delete, duplicate, copy and cut take an entity's children with
  it; the copies name the copied parents, and a pasted entity whose parent
  isn't in that scene goes where it was in the world, as a root. Renaming a
  parent fixes its children's `parent`. In 3D the 3D tool does the same:
  its arrows and ground drag move a child where it is drawn, and the ring
  turns its own yaw, about its parent's up (so it tilts with the parent).
- **Copy and paste**: ctrl+c copies the selected entities (and the joints
  between them), ctrl+x cuts, ctrl+v pastes them selected. Pasted where they
  came from, they go a step over (a grid cell, or 16 pixels), and each paste
  again a step further; in another scene, they keep their places. An id
  already in use gets the next number. The copy also goes on the system
  clipboard as JSON (`{"entities": [...], "joints": [...]}`, which is YAML
  too), so another editor window can paste it, and it can go into a scene file.
- **Arrow keys** move the selection one pixel (shift: 10), or a grid cell
  with the grid on (shift: 10 cells). Each press is one undo step. A text
  field, a number field or a list with the focus keeps the arrows.
- **Inspector** (right): the selected entity's id, prefab, position, rotation, scale and tags; its
  look's shape (none, rect, circle, light, sprite, text, and mesh for an entity at a 3D pos), size
  and colour (a sprite's **Image** and, when the image has an atlas, **Region**, picked from the
  images in `assets/`; a text's **Text** (Enter sets it), **Size** and **Font** from the fonts in
  `assets/`; a mesh's **Mesh**, a built-in shape or a `.glb`/`.gltf`/`.obj` in `assets/`; a light's
  radius, plus its cone width, energy, height, penumbra and **Casts shadows**; a sprite's [normal
  map](drawing.md#normal-maps), typed and set with Enter; **Occluder** on a rect, circle, poly,
  polyline, line or sprite look, which makes it cast [shadows](drawing.md#shadows)); and its
  `props`. Dragging a number or the colour is one undo step. Enter keeps a new id, tag list or prop
  value; renaming an entity fixes the joints, children, `listens` and camera that name it. A value
  the entity gets from its prefab shows grey; editing it gives the entity its own, and a **×** at
  the row's end goes back to the prefab's. Props are typed as text: numbers, `true`/`false`, `[a,
  b]` lists and words; the last row adds one (key, value, Enter or **+**), and **×** removes one.
  Other look shapes (poly, polyline, line) and map-valued props show as text: edit those in the
  YAML. The body shows as a summary (the physics tool edits it). The panel scrolls when it doesn't
  fit. The filter at its top keeps only the rows that match what you type, loosely (`fric` finds the
  body's friction, `ps` finds pos): a whole word beats the start of one, which beats a piece of one,
  which beats letters in order, ignoring case. A section's heading stays while a row under it
  matches, and typing a heading (`look`) keeps its whole section. Escape or the x clears it,
  ctrl+shift+f (cmd+shift+f) gives it the focus, and it stays while you select other entities.
- **Looks** (in the Inspector): an entity can draw several
  [looks](prelude/scene.md), such as a lamp's sprite and its light. The Looks row picks the
  one the rows under it edit, **+** adds one over the others (a light to go with a
  picture, a box when there is none; Shape makes it something else) and **x**
  removes the picked one. A light's **At** is where it is, from the entity's own place.
  Changing a look of a prefab's list gives the entity a list of its own (only what
  differs, when the looks have a `name`).
- **Script** (in the Inspector): the entity's [script](prelude/script.md), picked from the
  game's `defscript`s, which the editor reads from the code without running it (again whenever a
  `.ys` file changes). With a script, its `props::` drive the Props rows: they come first, set or
  not (a prop left out shows the script's default, grey), and each gets a field by its type: a
  number (with the schema's `min`, `max` and `step`), a pair of numbers (`point`, `size`), a
  checkbox (`bool`), a menu of the scene's
  entities (`entity`) or of its `options`; the tooltip shows the type, default and `doc`.
  A prop with [`show`](prelude/script.md#showing-a-prop-in-the-editor) is drawn in the 2D view as a
  green box, circle or line, brighter on the selected entity.
  **Open code** shows the `defscript` in the Code tool (the schema is changed there, not in the
  Inspector). Under the buttons, in amber, is what is wrong with the entity: a script that isn't
  defined, a prop of the wrong type, a sender that isn't in the scene, an event its script has no
  `on-` hook for, or one the sender's `emits::` doesn't list. **Check scripts** reads the scripts
  again and says how many problems the whole scene has.
  **Listens** lists who the entity listens to, by event: the script's `listens::` default grey,
  the entity's own with a **×**. The last row adds one: a sender (another entity, `..`, `*` or
  `all`) and an event, offered from the sender script's `emits::` (or the entity's own `on-`
  hooks), then **+**. A `{from, as}` entry shows as `door1 as on-ring`; write those in the YAML.
  **heard by** at the end lists the entities that listen to this one.
- **Toolbar**: Play runs the game with your keys and mouse (with the scene as
  edited, saved or not), and Stop goes back to the scene. **Movie** (while it
  plays) renders what you played since Play into `movies/<scene>-<n>.mp4` in
  the game's folder: the same updates replayed frame by frame at the game's
  tick rate, with its sound, as `gay movie` does (a folder of PNG
  frames and `audio.wav` when ffmpeg is not on the PATH). The game plays on
  while it renders, and the toolbar shows how far it got; scrubbing back
  first renders up to there. While it plays, the
  inspector shows the selected entity as the game has it now: its
  position (its body's, when physics moves it), rot, scale, tags and props,
  any data the game added to it, and its body's velocity. Values that differ
  from the scene file are yellow. The rows the scene file has (pos, rot, scale,
  tags, props) are fields: type a value and press Enter, and it goes into the
  scene (one undo step) and, as a live edit, into the playing game. **Keep**
  beside a yellow row writes the value the game has now into the scene, and
  **Keep all** every yellow row, so a position or a prop you tuned by playing
  stays after Stop (numbers are kept to 2 decimals). Save writes them to the
  file as usual. The game reads your keys too while it plays, so Pause first
  when it would act on what you type. It reads the entities the scene helpers
  spawned (`s["entities"]`), so a thing the game removed (a collected coin)
  says so, and a game that keeps its own copy elsewhere (maze's player and
  ghost) shows the scene's values. Pick a name on the left to watch another
  one. Save writes the scene file. **Grid** shows a grid over the view in cells of
  the size beside it (8 pixels at first; a far zoom draws every 2nd or 4th
  line) and snaps dragged and added positions, and the arrow keys, to it. **Add**
  (the toolbar's +) opens a search over everything it can make: a plain box, a
  light, what plugins add (a path) and the prefabs. Type to filter, up and down
  to pick, Enter or a click to add it in the middle of the view; it opens on the
  last thing added, so + then Enter adds another.
- **The entity list's menu**: right-click a row (it selects it) for **Add child**
  (a box, or a cube in 3D, under it), **Duplicate**, **Rename** (the Inspector's
  Id field), **Delete**, **Save as prefab** (as the Assets tool's New from
  selected), **Unpack prefab** and **Detach from parent**. Files dragged from the Assets tool into
  the view become entities; files dragged from the desktop don't (the engine
  gets no file drops).
- **Lights**: a [light look](prelude/scene.md#lights) shows over the view as a ring at its radius,
  or a wedge for a cone, with a bulb in its colour (bright when selected). The selected light has a
  square handle on its edge (on the first light of an entity's own list of looks): drag it to set
  the radius, and for a cone to turn it (the entity's `rot`, so its other looks turn too); each drag
  is one undo step. A light draws nothing to click on, so a click near its bulb picks it. **Add**
  has **light** (a point light), and with nothing selected the Scene section's **Ambient** sets how
  dark the scene is between lights.
- **Scene camera**: with nothing selected, the inspector shows the **Scene**:
  its `size` (grey: the game's window, until you set one; **×** drops it) and
  its `camera:` ([camera](prelude/camera.md#scene-camera)): the entity it
  follows, offset, zoom, smoothing, drag zone, limits (none, the tilemap's
  bounds, or a rect), snap and shake. **Add camera** gives a scene one and
  **Remove** takes it away; each change is one undo step. **Camera** in the
  toolbar (on at first) draws it over the view: the rectangle the game
  starts with (worked out from the file as `scene-camera-init` does, so it
  moves as you type), the drag zone around the follow target (dim) and the
  limits (orange). **Preview camera** (or C in the view) makes the view what
  the game's camera shows at the start, HUD and all; Home goes back. Parallax
  layers and looks ([scene](prelude/scene.md#parallax-and-image-layers)) sit
  where the file puts them while editing, as they do at the start; Play
  shows them scroll. While
  editing, the view shows the scene's own coordinates even when the game
  draws its world through its scene camera (`scene-camera-view`): the editor
  reads the game's `s["camera"]` and takes it back out, so markers, picks and
  tools line up wherever the camera is. A camera the game keeps elsewhere, or
  a turned one, still shows as the game draws it. Play shows the game through
  its own camera.
- **3D tool** (toolbar: the cube), for scenes whose entities have `[x y z]` positions
  (examples/games/cubes): opening such a scene turns it on by itself, with the first 3D entity
  selected and its gizmo showing. The view shows the game through an orbit camera of the editor's
  own, over a ground grid with a dot on each entity. Right drag orbits (hold it and WASDQE flies -
  Shift for speed, the wheel while held sets how fast), middle drag pans, the wheel zooms, F focuses
  the selection, 7/1/3 are top/front/side views and 5 toggles ortho. The orbit belongs to the view,
  not the tool: Assets and the other tools keep it, and the right and middle buttons and the wheel
  move it there too. Click an entity to select it (the mesh under the mouse: at once by the
  triangles of each mesh, which the editor asks the engine for when the scene opens, then by the
  engine's own pick of what is drawn there, which wins while nothing has moved) and drag it to move
  it over its ground plane; shift-click adds to the selection, dragging empty space box-selects, and
  the hovered entity is outlined. With several selected the gizmo sits at their centre and moves,
  turns or scales them all together, keeping their offsets (a child selected with its parent rides
  along once); pressing one of the selection to drag it keeps the rest selected. The gizmo has three
  modes (the panel's **Gizmo** row, the toolbar's gizmo icons, or the keys) - **W** move (arrows,
  plus a yaw ring), **E** rotate (a ring per axis; a plain yaw stays a number, other turns write a
  quaternion `rot`), **R** scale (axis cubes and a centre cube for uniform) - in world or the
  entity's local axes (**Local axes** in the panel). With Grid on, moves, turns and scales snap to
  the panel's **Snap** amounts; the amounts and Grid itself are remembered between sessions.
  Dragging a mesh, sprite or prefab from Assets shows a translucent ghost of the thing itself (a
  prefab's children too) where it lands - on the ground, or on top of the entity under the cursor,
  on its mesh's surface (a terrain's slope where the cursor is) - and Escape cancels. Play shows the
  game's own camera again. The view shows the game's sky behind the meshes. The scene's light and
  cameras are part of the file ([3D scenes](prelude/scene.md#3d-scenes-cameras-lights-sun-and-sky)):
  with nothing selected the Scene section adds and edits the **Sun** (direction, colour, ambient,
  which can come from the sky, and shadows), the **Sky** gradient and the **Fog**. A 3D entity's
  Shape menu has **light3d**, a point light (Range, Energy, Colour and Cone rows, a Cone above 0 making it a spot
  light; the view draws a bulb in its colour, and range rings or the cone while it is selected), and **camera3d**, a camera (Priority, Fov, Look
  at and Follow rows; the view draws a frustum, brighter for the live one). A camera's **Set from
  view** puts it where the view is, looking the same way (with Follow, it sets the offset), and
  **Look through** moves the view to it. In a 3D scene Add's light is a point light. For an indoor
  level the right panel has a **View** row above the inspector: **Cut above y** hides everything
  above the height beside it (default 2; dragging or typing a height turns it on), cutting through
  walls, so the ceiling no longer hides the level, and entities above it lose their dots and can't
  be clicked; **Full bright** draws the scene in plain light (no `color` tints except on `blend:
  add` glows, no lamps or fog; each face a grey by which way it turns, lighter higher up, so a box's
  top stands out from the floor), so a dark game shows. Both change only the editor's view, for this
  session: the game, Play and `shot`s of the game itself see nothing of them. `{cmd: view-3d}` sets
  them too. A game that opens on a title screen draws that under the open scene's dots; with
  `env.edit` its `init` can start in the scene being edited (see [What the game knows in the
  editor](#what-the-game-knows-in-the-editor)).

**Keys** for the scene: ctrl+z undoes, ctrl+shift+z or ctrl+y redoes, ctrl+s saves, ctrl+a
selects all, ctrl+c / ctrl+x / ctrl+v copy, cut and paste, ctrl+d
duplicates (the copy is numbered: `coin` gives `coin2`, `coin2` gives
`coin3`), delete deletes, the arrows move, escape deselects (cmd on macOS); F frames, Home
resets the view. While playing, only ctrl+s works: the other keys go to the
game and leave the scene alone. What lies outside the game's screen is dimmed while it plays.

Closing the window with unsaved work (the scene, the Code tool's files, the
open prefab, the regions being sliced) asks first: **Save** writes them all and closes, **Discard**
closes without saving, **Cancel** (or escape) keeps editing. In the browser,
leaving or reloading the page with unsaved work shows the browser's own
"leave site?" prompt.

## Assets and prefabs

Pick **assets** in the toolbar. The right panel then shows the
game's files in place of the inspector (clicking and dragging in the view
still selects and moves things):

- **Files**: a thumbnail of every image in `assets/` and of each region of
  its atlas (`<name>.atlas.json`), and the meshes (`.glb`, `.gltf`, `.obj`, each
  drawn from above one corner, fitted to its bounds), fonts (`.ttf`, `.otf`) and sounds. Drag one into the view
  to add an entity that shows it where you let go: an image or a region is a
  `look` `sprite` (centred on `pos`, unless the region has a pivot of its
  own), a mesh a `look` `mesh` at `[0 0 0]`, a font a `text` look in that
  font. Ctrl-click picks several, which land a little apart. Sounds can't be
  dropped. Refresh reads the folder again.
  A picker above the thumbnails switches to a plugin's `assets/` (shown
  with its version and licence): the game's `plugins/`, then the
  [built-in plugins](plugins.md#built-in-plugins) its config
  `requires:`, then the other built-in ones, marked *(built-in)*. One the
  game doesn't require shows how to add it instead of its files. Its files are
  read-only (no Slice, Terrains or Clip) and a dropped one names its
  [pack address](plugins.md#plugin-assets), `pack://<plugin>/<path>`. A
  plugin with `exports:` shows only those files unless **internal** is on.
  **Override** (for a `plugins/` plugin's file) copies it, with its
  `.atlas.json`, into the game's `assets/<plugin>/<path>` and adds
  `pack://<plugin>/<path>: <plugin>/<path>` to config()'s
  [`assets: override:`](plugins.md#overriding-a-plugins-files) in
  `main.ys`, so the game reads the copy, which is its own to change. It edits
  a `defn config()::` data block and keeps the rest of the file as written;
  a config written another way (or an `assets:` on one line) is left alone
  and the status line says what to add. A file the game already copied is
  used as it is. An overridden file says what replaces it.
- **Prefabs**: a thumbnail of every prefab in `prefabs/`. Drag one into the
  view to add an entity that uses it (as Add does). Click one to edit it
  below: rotation, scale, colour and tags, with what else it has listed
  under them. The game shows each change at once (with the scene as edited);
  **Save** writes `prefabs/<name>.yaml` and **Revert** goes back to the file.
  Save or revert before opening another prefab or making a new one.
  **Rename** changes the file's name and every `prefab: <name>` in `scenes/` and
  `prefabs/` (their comments stay); code that names it is yours to change.
  **Delete** asks first, and refuses while a scene or a prefab uses it. Undo
  takes back neither.
- **New from selected** makes a prefab from the selected entity and its
  children: everything it has but its id, place and parent (its own prefab's
  fields included) goes into `prefabs/<name>.yaml`, and the children into its
  [`children:`](prelude/scene.md#prefab-children). It asks for the name first,
  offering the entity's id without the trailing number (`crate3` offers
  `crate`, or `crate2` when that is taken); Make or enter makes it. With the name
  of a prefab that is there, the button becomes **Replace**, and a second press
  writes over that prefab.
  The entity then uses the new prefab and keeps only its id, place, parent and
  prefab. Its children come from the prefab, as `<id>/<child>`, and joints,
  `listens` and the camera that named one name that. This is one undo step, though
  the prefab file stays.
- **Unpack** turns the selected instance into plain entities: its prefab's fields
  become its own, and each child an entity `<id>/<child>` under it. To change a
  prefab's parts, unpack an instance, edit it, and save it over the prefab with
  **New from selected** and **Replace**.
- **Clips**: the frame clips in `animations/` (files with `frames`, see
  [sprite](prelude/sprite.md#clip-files); timeline clips are the
  [Timeline](#timeline) panel's), each shown by its first frame. Click one
  to preview it: **Play** runs it in the big frame below (**<** and **>**
  step a frame), with the frame number and region shown. Edit its
  **Frames** (region names, comma separated), its **fps**, or **Durations**
  (one per frame; the toggle switches between the two and keeps the times),
  and **Loop**. The game in the view gets the edited clip at once; **Save**
  writes `animations/<name>.yaml`, **Revert** goes back to the file. A clip
  without a `sheet` is previewed on the sheet whose atlas has its frames;
  missing regions and other problems are listed in red. Drag a clip into the
  view to add an entity that plays it (`look: {sprite, anim}`).
- **Clip** (under Files) makes a frame clip of the regions picked
  (ctrl-click them in the order they should play), at 10 fps, and opens it
  in the Clips tab, unsaved.
- **Text**: the string tables in `lang/` (see [lang](prelude/lang.md)). It
  names the default language (config's `default-locale`) and how many
  strings it has, and lists every other language with how many of those it
  lacks. Click a language for its missing keys, then a key to see the
  default's text; type the translation and **Add** (or enter) adds the line
  `"key": "text"` at the end of `lang/<code>.yaml`, so the file's own layout
  and comments stay. The game in the view shows it at once.
- **Effects**: the particle systems in `particles/` and the effect files in
  `vfx/` (see [vfx](vfx.md)), each a thumbnail that plays it, looped, as an
  entity's `look` would (systems first, then effects, marked "fx"; a system
  with no spawn blocks of its own plays as a burst of 12). Click one to
  preview it in the frame below: **Play**/**Pause**, a speed slider (0.1x to
  3x) and a ruler to scrub (an effect's pass, or 4 s for a system that
  streams for ever). The background button cycles dark, light, checker and
  **scene** (the game's view as it is now); the zoom button cycles 1x, 2x and
  4x. **Gizmos** draws a system's position shape, its velocity cone and its
  gravity and force arrows (an effect's, at each particles cue's `at`). Under
  the preview the engine's count of the particles alive, the peak over a
  pass (for an effect, the most seen while it showed) and what working them
  out costs a frame (desktop only), then what is wrong with the file, in
  red. The preview draws the game's own systems, so a file saved elsewhere
  shows at once. Drag a thumbnail into the view to add an entity that plays
  it (`look: {vfx: name}`, or `{particles: name}` for a system). While the
  game plays, ctrl+click in the view plays the picked effect there, so its
  shake, flash, hitstop and sound are judged in the game (a scene game's
  `scene-edited` plays it; see [scene](prelude/scene.md)).
- **Blocks** (beside Preview, for a particle system) shows its stages
  (`spawn`, `init`, `update`, `output`, `events`) as cards, one a block:
  the box turns a block off (`off: true`), **^** and **v** move it, **-**
  folds it and **x** deletes it; **+ block** under a stage adds one of the
  blocks that stage has. A card's fields follow its values: a number or a
  `[lo hi]` range is two number fields (drag them, or type), **=** locks
  them into one number or unlocks a number into a range; an `[x y]` pair
  is two number fields; a colour is a swatch with a picker; `blend`,
  `kind`, `facing` and `ease` are dropdowns; stops over life are a text
  field (`1, 0.2`, or keys as `0:1, 1:0 in-quad`, enter keeps them) with an
  ease and a picture of them; anything else (a `$param`, an image) is text.
  A sprite card takes an image or a region dropped from Files, or a frame
  clip from Clips. Each change reaches the game in the view and the preview
  at once; **Save** writes `particles/<name>.yaml` in the stage form (a
  flat-shorthand file is shown and saved as stages, without its comments),
  **Revert** goes back to the file. **New ...** makes a system from a
  preset (burst, fountain, fire, smoke, sparks, magic trail, hit), unsaved,
  and opens its blocks. Effect files (`vfx/`) are edited on the
  [Timeline](#cues-of-an-effect).

The thumbnails are drawn from the game's own files with `host-asset` (see
[host](prelude/host.md)).

### Slicing a sprite sheet

Select an image (or one of its regions) in **Files** and press **Slice**. The
view then shows the sheet, zoomed to fit, with its regions (from
`assets/<name>.atlas.json`, if there is one) drawn over it; the panel edits
them:

- **Grid**: cut the whole sheet into cells of **Cell** `w h` pixels, after
  **Offset** `x y` and with **Gap** `x y` between cells, named **Name**`-0`,
  `-1`, ... left to right, then top to bottom. The grid's lines show over
  the sheet as you type. Cutting again with the same name replaces those
  cells (a cell keeps the pivot it had); other regions stay.
- **Drag** on the sheet to draw a region (whole pixels; it gets the next
  free `name-N`), drag a region to move it, click one to select it, click
  nothing to select nothing. **Shift-click** sets the selected region's
  pivot at the mouse, snapped to half pixels. The wheel zooms at the mouse;
  the right or middle button pans.
- **Regions** lists them; the selected one's **Name** (enter renames it),
  **Rect** `x y w h` and **Pivot** `x y` (0 to 1 of its size) are fields.
  **Centre** and **Feet** set the pivot to `[0.5, 0.5]` and `[0.5, 1]`,
  **None** removes it, **Delete** (or the delete key) removes the region.
- **Save** writes `assets/<name>.atlas.json`, one region a line as in the
  [Sprite sheets](drawing.md#sprite-sheets) (anything else the file holds is
  kept). The game's sprites and the thumbnails pick the new regions up at
  once, on the desktop and in the browser. **Revert** goes back to the
  file; **Close** (after Save or Revert) goes back to the browser.

Closing the window with unsaved regions asks first, as for the scene.
The slicer's changes are not on the scene's undo history: Revert is their undo.

### Setting up terrains

Select an image (or one of its regions) in **Files** and press **Terrains**
to say which of its tiles make a terrain and how they join, and save that
as a tileset, `tilesets/<name>.yaml` ([terrains](prelude/terrain.md)). The
Tiles tool's [terrain brush](#terrains) then paints with it. The view shows
the sheet cut into the tileset's tiles:

- **Tileset**: the tilesets drawn from this sheet (`sheet:`), or **New** to
  make one (a name, then Make or enter). **Tile** is the tileset's tile size.
- **Terrains** lists the tileset's terrains; name one below and **Add** it
  (new terrains are `blob`), or **Delete** the selected one. Each terrain
  has its own colour on the sheet.
- **Mode**: `sides` (a tile cares about its 4 side neighbours, 16 tiles),
  `corners` (its 4 corners, 16 tiles) or `blob` (both, 47 tiles). Changing
  it drops the masks the new mode can't have.
- Each tile is drawn in nine parts. The middle says the tile is in the
  terrain; the edges and corners say where the terrain goes on past it
  (Godot calls them peering bits). They are the letters of the tile's mask:
  a grass tile with grass to its north and east is `n e`. **Click** a part
  to turn it on or off, and **drag** to do the same to more parts. Turning
  on any part of a tile outside the terrain puts it in; turning off the
  middle takes it out. Only the parts the mode uses count: corners do
  nothing in `sides`, and in `blob` a corner brings both its sides and
  turning off a side drops the corners next to it, so every tile has a mask
  the mode can produce. Two tiles with the same mask are variants (the
  terrain picks one per cell, always the same one for a cell).
- **Shift-click** selects a tile without changing it; the panel names its
  mask. **Use <layout> here** then fills the terrain from the mode's
  standard layout (`sides-4x4`, `wang-4x4` or `blob-47`, see
  [layouts](prelude/terrain.md)) starting at that tile, and the view
  outlines the layout's block.
- The wheel zooms at the mouse; the right or middle button pans.

The file keeps `layout:` and `at:` while the tiles still follow the layout,
and `tiles:` then holds only the masks that differ (a variant, a moved
tile). Once a mask the layout fills has no tile left, the editor writes the
layout out: every mask under `tiles:`, by its letters, and no `layout:`.
Tiles that the file names by region (`grass-ne`) keep their names.

The tileset is edited as a draft, as the `tileset-*` commands do: the game
in the view draws with it, **Save** writes it, **Revert** goes back to the
file (a tileset never saved goes away), and closing the window with it
unsaved asks first. **Close** goes back to the browser and keeps the draft.

## VFX graph

The **vfx-graph** tool (a plugin shipped with the editor,
`editor/plugins/vfx-graph/`) shows a particle system as a node graph: a
second view over the same file, edited through the same drafts as the
Blocks cards, so an edit in one shows in the other, and in the game, at
once. It shows the Effects tab's current effect, and picking a system in
its list picks it in the tab too.

- The view splits: the game above, the canvas below. The stages (`spawn`,
  `init`, `update`, `output`, `events`) are nodes in a column joined by flow
  wires; each holds its blocks as the Blocks tab's cards, with their fields
  on the node, and **+ block** on its title bar. Drag an empty part of the
  canvas (or with the right or middle button) to pan; the wheel zooms
  around the mouse; **Reset view** goes back.
- Click a block's name to edit it in the side panel at full size (long
  stops, keys); click its line on the canvas to put it back.
- The side panel has the file's **Save** and **Revert**, what is wrong with
  it, and a preview that plays it.
- **Value nodes** feed block fields, each a form the file already has: a
  param node per entry of `params` (left of the stages: its default and
  **live**; its wires go to the fields that read `$name`) and an attribute
  node per entry of `attrs` (right: its start; wires come in from the `set`
  and `rate-of` blocks that change it and go out to what reads it, such as
  `by: heat` or `kill`). Drag **Param**, **Range**, **Curve**, **Gradient**
  or **Attribute** from the palette over the canvas onto a field's port (the
  dot at the node's left edge), or a param's or attribute's own port onto a
  field: Param and Attribute add an entry named after the field, Range,
  Curve and Gradient turn the value into a `[lo hi]` range, keys over life
  or colour stops. A wire the file can't take is refused with the particle
  check's reason, shown at the mouse (a live param in `init`, keys in
  `spawn`, an attribute that isn't declared). Click a port fed by a param
  to unwire it (the field gets the default); **x** on a value node deletes
  it (a param's readers get its default).
- The update node shows the order rule: `gravity`, `force` and `drag`
  (marked `~`) add up in any order; the other blocks are numbered, applied
  in that order.
- The **budget bar** over the canvas says whether the system fits a GPU
  draw, from the engine's own count (`host-particles` `gpu`, asked a few
  times a second over the system's length): how many of each limit the
  fullest output uses (runs, attrs, radial, path) and how much of the
  shader program, or why it is drawn on the CPU. Below that: live and peak
  particles and the time a frame, and a note when this renderer draws on
  the CPU anyway (a software adapter). Each output row gets a **GPU** or
  **CPU** badge, and the blocks that make it miss (a trail output, an
  on-death event, too many spawn blocks, a radial velocity, too many
  attributes) are outlined in red.
- **Effects** (`vfx/` files, listed after the systems as `vfx/<name>`) get a
  graph of where their values come from; timing stays on the Timeline's cue
  strip. The effect's params are nodes on the left; its cues are nodes in
  time order, each with a mini ruler (its moment and how long it lasts over
  the effect's length) and its fields, which edit the cue. A `particles`
  cue also lists the system's own params (the ones the cue sets override
  them; the others show their default), a `vfx` cue the nested effect's.
  Drag a param's dot (or the **Param** chip) onto a field's dot to wire it;
  the effect's check refuses what the file can't take (a live param in a
  `burst`, or where the system reads it in `init`), and so does a colour
  param on a number field or the other way round. Click a wired dot to
  unwire it: a system's param goes back to its own default, any other
  field gets the param's default.
- **open** on a `particles` or `vfx` cue shows that system's or effect's
  graph, and **open** beside a system's `on-death` event the system it
  plays; **Back** in the side panel returns.
- Undo and redo (ctrl+z, ctrl+shift+z, the toolbar's buttons) take back the
  graph's edits of the system or effect shown; a drag of a number is one step.
- Node places are worked out from the file each time: nothing about the
  graph is stored, so the file diffs as before.

## Tiles

Pick **tiles** in the toolbar to paint the scene's tilemap layers
(`layers` entries with `tilemap:`, see [scene files](prelude/scene.md)); the
right panel becomes the tile panel:

- **Layer**: which layer to work on. **New layer** adds an empty tilemap layer
  with the current one's sheet, cell size and `x`/`y`, on top of the others. In a
  scene with none it takes the game's first tileset, or the first sheet in
  `assets/` and 16 px cells.
  It has enough cells to cover the scene: its `size`, else the game's window
  (`width` x `height` in `config`). A layer with `hidden: true` (see
  [layer order and hidden layers](prelude/scene.md#layer-order-and-hidden-layers))
  is listed as "name (hidden)": the game doesn't draw it, so while it is the
  selected layer the view shows it dimmed over the game.
- **Settings**: the layer's own keys, in place of the palette (see
  [layer settings](#layer-settings)).
- **Paint** / **Erase**, and **Rect**: drag in the view to paint or erase the
  cells under the mouse (a stroke is one undo step); with Rect on, drag a
  rectangle and let go to fill it. Painting past an edge grows the grid to
  reach the cell (clicks more than 1024 cells out are ignored). Past the
  left or top edge the layer's `x`/`y` move back by the cells added, so
  nothing else moves. `scene-draw` follows `x`/`y`, but the tilemap
  helpers (`tilemap-move`, `tilemap-hit?`, `world-to-cell`) work in the
  grid's own pixels from 0,0: a game that collides with a moved layer
  subtracts the layer's `x`/`y` first (or uses **+ left** / **+ top**,
  which keep `x`/`y` and move the entities instead).
- **W** / **H**: the grid's width and height in cells. Changing them adds or cuts
  columns at the right and rows at the bottom.
- **The palette**: the layer's tiles, drawn from the game's own sheet. It
  lists the legend's entries (with their characters) and then the sheet's
  atlas regions that the legend doesn't use yet (`+ name`); painting one of
  those adds it to the legend with a free character. Erasing writes a
  character the legend maps to `null` (a space, added to the legend when it
  has none).
- **+ / - top, bottom, left, right**: add or remove a row or column at an
  edge. At the top or the left, the scene's entities move along with the
  cells, so they stay on the same tiles.
- **Path**: shift-click a cell to start a path and shift-click another for
  its goal; the view draws the cheapest path between them (the same search
  as `tilemap-path`, see [tilemap](prelude/tilemap.md#paths)) and the panel
  says how many steps it takes and what it costs, or why there is none (a
  solid end, or no way through). A third shift-click starts a new path.
  **Diagonal** allows diagonal steps (cost √2 times the cell's cost, never
  cutting a closed corner); **Clear** drops the path (and costs a `path`
  command set). What blocks and what costs come from the layer's tileset (`tileset:`, see
  [terrain](prelude/terrain.md), as edited): tiles with `solid: true` block
  and tiles with a number `cost` cost that much, others 1. **Solid** lists
  the values that block (`wall, water`), starting from the tileset's; edit
  it for a layer without a tileset, or to try what-ifs. The path follows
  edits to the layer as you paint.

The view shows the layer's grid, the cell under the mouse with the brush on
it, the rectangle being dragged and the path. `examples/games/maze` is a scene to try
it on: its tileset makes walls solid and mud cost 3, as the ghosts see them.

A layer with `shape: isometric` or `shape: staggered` (see
[Tilemaps](drawing.md#tilemaps)) works the same way on its diamonds: the
mouse picks the diamond it is over, the view outlines diamonds (a dragged
rectangle of an isometric layer is the block of cells between its corners)
and the brush stands on the cell as the game draws it. Growing past the left
or top edge moves the layer's `x`/`y` so the old cells stay put, and **+ / -
top** adds or removes rows in pairs on a staggered layer, so odd rows stay
odd. The path follows the shape's neighbours. The terrain preview around
the brush and LDtk import are for square layers only. `examples/games/hamlet`
has an isometric layer to try.

### Layer settings

**Settings** shows the picked layer's keys as fields; press it again for the
palette. Each change is one undo step, and Enter sets a text field.

- **Name**, **Sheet** (an image in `assets/`), **Tileset** (a file in
  `tilesets/`; picking one takes over its sheet and tile size), **Tile** (a
  tile's size in the sheet) and **Cell** (its size in the scene).
- **At** (`x`/`y`), **Z** (sorted among the entities' looks; empty is under all
  of them), **Parallax** (`0.5`, or `0.5, 1` for x and y), **Shape** and
  **Hidden**, as in [scene files](prelude/scene.md#layer-order-and-hidden-layers).
- **Back** and **Forward** move the layer in the draw order. **Delete** removes it.
- **New image layer** adds a picture behind the other layers
  ([image layers](prelude/scene.md#parallax-and-image-layers)). An image layer has
  no cells to paint, so the panel always shows its settings: its image, place, z,
  parallax and **Repeat**.

A change that would break the layer, such as a name another layer has, is not
made, and the form says why. The keys without a field (an image's `w`, `region` or
`color`, a layer's `filter`) are set with `layer-set` or in the file.

### Terrains

A layer with a `tileset:` ([terrains](prelude/terrain.md)) keeps terrain
names in its cells, and the game draws each one with the edge or corner tile
its neighbours call for. For such a layer the panel has a **Terrains** row
above the palette: one swatch per terrain of the tileset (its `full` tile),
and the palette below lists the other tiles. Pick a terrain and paint, erase
or fill a rectangle as with any tile: the cells get the terrain's name (the
legend gets a key for it, as for any value). Under the mouse the view shows
the cell as the brush would paint it and its eight neighbours with the tiles
they would change to, so a stroke shows its edges and corners at once; the
game in the view then restarts from the scene and draws the whole layer
resolved. A tileset that is missing or wrong is named in the panel instead
of the row (`tileset-check` says what is wrong).

The editor reads `tilesets/` when it starts and again when a file there
changes. Tilesets are set up in the Assets tool
([Setting up terrains](#setting-up-terrains)) or edited by the `tileset-*`
and `terrain-bits` commands below; the view draws with the edited tileset
before it is saved.

## Physics tool

Pick **physics** in the toolbar to see and edit
colliders and joints (with another tool on, a selected entity's collider still
shows, and so does a selected path's line). Every entity's collider (its `body`, merged with its
prefab's) is drawn over the view: blue for dynamic, grey for fixed, purple for
kinematic, green for character bodies, faint for sensors (the theme's info,
dim, primary and success colours). Teal dots and lines
are the joints' anchors. Click a body to select it (the smallest collider
under the mouse wins) and drag it to move it, empty space to deselect.

- **Body** tab: every `phys-add` option of the selected entity's body -
  type, shape (box, ball, capsule, poly, line), size or radius and height,
  density, mass, friction, bounce, gravity scale, damping, sensor, CCD,
  can-sleep, lock-rotation, one-way, **Scale body** (`scale-body`), starting
  vel and spin, the shape's offset, angle and round corner, pack, and the 32
  collision layers and mask as toggles (the panel scrolls; `pos` and `rot`
  are the entity's inspector fields). Add
  body gives an entity without one a collider shaped like its look, and
  **Collider from look** refits an existing one the same way, keeping its
  type and material; a new
  shape keeps the old one's size. White squares on the selected collider
  resize it: box corners (around its pos), the radius of a ball or capsule,
  the height of a capsule, each point of a poly. A look of the same size as
  the collider (`rect`, `circle` or `poly`) is resized with it. Edits go to
  the entity's own `body`, so its prefab's keys stay under it; a body that
  comes from the prefab can't be removed here, and removing a body also
  removes the joints that hold it. A body with several `shapes`
  is drawn but only its material is edited.
- **Joints** tab: the scene's joints. New joint, then click two bodies: they
  are joined at the second click (both anchors there), as a hinge. Drag an
  anchor to move it; it snaps to the body's centre, corners and edge middles
  when near one. Pick a joint in the list or click one of its anchors to edit
  its kind (hinge, fixed, slider, rope, spring), anchors, whether A and B
  collide, and the slider's axis, rope or spring length, spring stiffness and
  damping, hinge and slider limits and motor (speed, target, stiffness,
  damping, force), and break force and torque. Delete removes it. Escape
  stops a new joint.

The Delete key still deletes the selected entity (and its joints) in this
tool; a joint goes with its own Delete button.

**Trace sprite** (2D) outlines the selected entity's sprite look (its atlas
region, or the whole image) and makes the collider from it: the pixels whose
alpha reaches the **alpha cut** (0.5 by default) are followed around their
outside edge, the outline is simplified to within the **tolerance** in pixels
(1 by default; raise it for fewer points), and cut into convex `poly` parts,
since a physics poly is a convex hull: one part becomes `shape: poly`, more
become `shapes`. Holes are filled, specks of under 4 pixels are left out,
and separate blobs each get their own parts. The parts sit where the sprite
is drawn (its `w`/`h`, `pivot` and flips, but not the entity's `scale`:
turn on **Scale body** for that, as for Add body); the body keeps its type and
material, and the trace is one undo step. Regions over 128 pixels a side are
sampled every few pixels, so a trace stays quick. The editor
reads the image with an `fs` read `as: alpha` ([fs](prelude/fs.md)).

In 2D, Add body also sizes a collider from a sprite or atlas region look,
a polygon's edge midpoints add a point when clicked (alt-click a point
removes it), and **One-way up** marks a platform things jump through from
below (chevrons on its top edge).

**Preview** (2D and 3D) runs the scene in a second hosted copy of the game - Play, Pause, Step,
Reset - so the game's own update runs with the bodies (characters it moves with `phys-move`
included), exactly as in Play but paused, with no input, a fixed seed and the scene as written
(unsaved edits included; if the scene changes under it, the panel says so and Reset previews the new
one). Stepping is one fixed-dt game tick at a time, so it is deterministic and Reset (a restart of
the copy) restores it exactly; stopping closes the copy. The collider wireframes and joint anchors
draw at the preview's poses; the sprites and meshes in the view stay at their edit poses. The scene
file is never changed and the copy's save slots are in memory, so nothing is saved. Two limits:
there is no input, so a character that waits for a key doesn't move; and the game must load the
edited scene (`env.edit` names it) for the preview to show the edited scene.

In a **3D scene** the physics tool works in the orbit view: collider
wireframes coloured by body type (box, ball, capsule, cylinder, cone,
and the actual edges of a hull or trimesh - a hull's outline is worked
out from at most 32 of its points and a trimesh draws at most 1200
triangle edges, sampled evenly over the mesh; the Body tab says when an
outline is sampled, and the collider itself is never sampled), white
squares resize the selected one, and the Body
tab has the whole body - every `phys-add` option, as in 2D: type, shape,
size/radius/height, density, mass, friction, bounce, gravity scale,
damping, sensor, CCD, can-sleep, lock rotation, one-way, starting vel
and spin, offset, angle, round, pack, the 32 collision layers and mask
as toggles, and **Scale resizes body** (`scale-body`). **From its mesh** generates a
collider from the mesh itself: Box, Ball or Capsule from its bounds,
Hull from its triangles, Trimesh as the triangles (fixed level geometry).
The Joints tab edits 3D joints (hinge, fixed, slider, rope, spring, ball)
with vector anchors and axis, limits, length, stiffness, damping, the
whole motor (speed, target, stiffness, damping, force) and break
force/torque; anchors drag in the view. **Preview** is the same
hosted-copy preview as in 2D.

## Path tool

The **Path** tool (the curve icon; an editor plugin, `editor/plugins/path/`)
draws an entity's `path:`, the curve a patrol, a moving platform or a camera
rail follows ([scene paths](prelude/scene.md#paths); game code reads it with
`scene-curve`). **Add** has **path**, which makes an entity with an empty path
and switches to the tool; an entity without one gets one with **Add path** in
the panel. With a path entity selected:

- Click empty space to add a node after the selected one; drag before letting
  go to pull its handles out, for a smooth node. Click the line to put a node there.
- Drag a node to move it; shift-drag pulls its handles out. The selected node's
  handles show as small dots: drag one and the other mirrors it, alt-drag moves
  one alone.
- Click the first node while the last one is selected to close the path
  (**Closed** in the panel does the same).
- Alt-click a node, the **Delete** key or **Remove node** removes the selected
  node. In this tool Delete never deletes the entity.
- The panel shows the node count and the length in the world, and the selected
  node's pos and handles as numbers (in the entity's own space).

Clicking another path's line selects that entity; other paths draw faint.
Positions snap to the grid when snap is on, and each drag is one undo step.
The Inspector has a **Path** row (node count, closed, length) with **Edit**,
which switches to the tool. Paths are 2D for now.
`examples/games/gantry` is a level whose lift and hazards ride paths made this way.

## Graphs

The **Graphs** tool (the two-boxes icon; an editor plugin, `editor/plugins/graphs/`)
shows the game's animation state graphs, the files in `animations/` with `states`
that the [anim-graph plugin](plugins/anim-graph.md) plays. It reads them; you edit them
as text in the Code tool, and the tool shows a save at once. The view splits: the game
above, the graph below, its states as boxes (the start state first, **any state** for
transitions from `'*'`) and its transitions as arrows labelled with what fires them
(`on jump`, `when`, `at end`, `after 0.2s`, `then`). The panel lists the graphs (the
selected entity's is shown unless you click another) and the graph's problems, as
`ag/check` names them with the game's clips: unknown states, params it doesn't declare,
states nothing reaches, clips whose length nobody knows.

While playing, select an entity that plays the graph: its state lights up (states
fading out dimmer, each with its share of the pose) and the panel lists the clips it
draws this tick, with their weights and times.

**Bake mesh lengths** fills the graph's `lengths:` for glTF clips (see
[Clip lengths](plugins/anim-graph.md#clip-lengths)): it asks the engine for the clips of
the mesh an entity in the open scene shows while playing the graph, and writes the
lengths of the clips the graph plays into the file's `lengths:` line, over the ones
already there, leaving the rest of the file (comments, order) as it was.

## Pixel art

The **Pixel art** tool (the pencil icon; an editor plugin,
`editor/plugins/pixel-art/`) draws sprites for the game's `assets/` with the
[pixel plugin](plugins/pixel.md)'s editor, the one the sketch's Draw uses. The
view splits: the game above, the picture below, with Pen, Erase, Fill and
Pick, a 16-colour palette, frames (`+` adds a copy of the current one) and an
animated preview. The panel names the picture, makes a new one 8, 16 or 32
pixels a side, and lists the pictures already in `assets/` to open.

**Save to assets/** writes `assets/<name>.png` (the frames side by side), an
`assets/<name>.atlas.json` naming the frames `<name>-1`, `<name>-2` ... when
there are several, and `assets/<name>.pixel.yaml`, the picture to open again.
The game above draws the new PNG at once (`sprite: <name>`). Undo and redo
(ctrl+z, ctrl+shift+z, the toolbar's) take back its strokes.

## Sound effects

The **Sound effects** tool (the speaker icon; an editor plugin,
`editor/plugins/sound-fx/`) makes sound effects for the game's `data/sfx.yaml`
with the [sfx plugin](plugins/sfx.md)'s editor, the one the sketch's Sound
uses. The view splits: the game above, the effects below, with **New**
buttons for each kind (coin, laser, explosion ...), Play, Mutate, the wave,
the name, the waveform and the sliders; a change plays the effect. **Save**
writes them all, as numbers, to `data/sfx.yaml`; a game with
`requires: [sfx, synth]` makes them into sounds with `sfx/sounds(env)` in
`init`. Undo and redo (ctrl+z, ctrl+shift+z, the toolbar's) take back its
changes.

## Model

The **Model** tool (the pyramid icon; an editor plugin, `editor/plugins/modeller/`) builds 3D
models of flat faces for the game's `models/` with the [model plugin](plugins/model.md)'s functions.
The view splits: the game above, the model below in a 3D view of its own, which the editor draws
(the game is not asked for anything). The tool starts with a box 2 units a side standing on the
ground. Drag with the right or the middle button to turn the camera round the model; the wheel
comes closer and goes away. `examples/games/outpost` is a level made with it: a hut, stairs and a
deck, each from a list of the tool's [commands](#commands-for-agents-and-scripts) kept in its
`tools/` folder. **Hide game**, in the model view's corner, gives the model the whole view,
and **Show game** brings the game back. **Edges**, beside it, draws the outline of every face
turned to the camera as a thin line, which tells the faces of a plain model apart; it is on until
it is clicked off. The lines lie over the picture, so those of a solid behind another show through
it.

- **Draw** adds a shape. **Rect** and **Circle** take one drag, corner to corner or centre to
  edge; **Polygon** takes a click a corner, and a click on the first corner (or enter) closes it.
  Escape drops a shape half drawn. The outline lies on the face under the first press, or on the
  ground when there is none, and its corners keep to steps of 0.25 units along that plane. Closed,
  it becomes a solid: 1 unit high on the ground, 0.25 out of a face, a circle with 24 smooth
  sides. Its far face is picked and the tool goes to **Face**, so the next drag pulls the shape to
  its height. The new solid is a piece of its own: it is not joined to the solid it stands on.
  On a face, **Out**, **In** and **Through** choose what the shape becomes: **Out** is that solid;
  **In** pushes the outline into the face as a pocket 0.25 deep, its floor picked to drag deeper;
  **Through** cuts a hole out through the face that lies behind, which makes a window, or a door
  into a hollowed solid. The outline may reach the face's edge or go over it, so a door stands on
  the ground; only its middle must lie on the face. **Through** ends at the face behind the
  outline's middle: a door in a hollowed room leaves the wall across the room alone. **In** cuts
  nothing where the solid is no deeper than the pocket.
- **Cut** cuts a face in two. Click two points on the outline of one face: each lands on the
  edge nearest the mouse, in steps of 0.25 units from the edge's start, and a line shows where
  the cut runs. The faces across those edges get the new points too, so the solid stays closed.
  Escape drops the first click. A face with a hole is not cut. Pulling one of the two pieces then
  makes a step or a ramp.
- **Paint** paints on the model: stains, signs and colour over its materials, on the model's
  [paint layer](plugins/model.md#painting-a-model). Pick a colour and a size (the brush's radius
  in units) and drag over the model; the first swatch of the row opens a picker for any colour.
  The brush is a ball, so a stroke near an edge runs on round the corner onto the next face of
  the same solid, and never onto a face that looks the other way.
  **Erase** rubs paint out, saved paint too. Undo and redo take one stroke back at a time
  while **Paint** is picked. **Save** writes the paint to `assets/<name>.paint.png` beside the
  meshes; the game draws it with `model/draw(model)`. The first stroke gives the model its paint
  layer, at 32 pixels a unit. Paint stays with its face when other faces change. **Union**,
  **Subtract**, **Intersect**, **Join**, **Tidy** and a cut at a face's edge take paint along, and the
  inside of a cut shows the paint of the solid taken away. Any other edit that changes a face's
  outline or place after its paint was saved loses that paint, so model first and paint after. Strokes made since the last save move with the model.
  **Stamp** puts a picture on the model as paint instead of a colour: a region of one of the
  game's sheets, one that `assets/<sheet>.atlas.json` names (the [Assets tool](#slicing-a-sprite-sheet)
  slices a sheet into regions). Pick the sheet and the region beside the button, a width in units
  in the size row (the height follows the region's shape) and click a face. The picture stands
  upright on a wall and reads along x on a floor; **Turn** turns it a quarter at a time. Where it
  reaches over an edge it folds onto the face beyond, so a sign or a crack bends round a corner
  without stretching; it folds once, not on round a second corner. A stamp is paint like a
  stroke: it covers what is under it, the eraser rubs it out, undo takes it back and **Save**
  bakes it into the image, after which it no longer moves. A sheet sliced and saved in the
  Assets tool is in the list when the Model tool is picked again; while the game has no sliced
  sheet the panel says so under the button, with a **Refresh** beside it.
- Three **handles** stand on what is picked in **Face**, **Point** or **Edge**, a face, a point,
  an edge or a whole solid: a red arrow along x, a green one along y and a blue one along z. A drag
  that starts on an arrow's tip moves the pick along that axis alone, in the same steps as any
  drag, so a face can slide sideways as well as push and pull. A face moved off its plane leaves
  its neighbours to be split into triangles, as a moved point does.
  **Move**, **Turn** and **Size**, in the model view's corner, choose what the handles do, and
  their tips show it: a dot, a ring or a square. With **Turn**, a drag from a tip turns the pick
  round that axis through its middle, by the angle the mouse goes round the middle, in steps of 15
  degrees. With **Size**, it stretches the pick along that axis about its middle: the tip's travel
  is added to half the pick's length, so a point, which has no length, stays as it is. One drag is
  one undo step. A whole solid's paint follows a turn or a stretch as it does **Turn** and
  **Scale** in the panel.
- **Whole** makes a pick in **Face** stand for its whole solid, outlined on every face. A drag
  then moves the solid level, or up and down with shift held, and the six move buttons nudge it;
  **Delete** takes the solid out of the model, **Turn** turns it a quarter round the upright line
  through its middle, and **Copy** puts a second one beside it and picks that. Paint not saved
  yet goes along with a move and a turn, and saved paint with a move; a turn loses the solid's
  saved paint, and a copy starts without paint. Undo brings back the model's paint of before with
  the solid; after a **Save** it puts only the solid back.
- **Hole** makes a click pick a hole that **Subtract**, **In** or **Through** cut: click the inside of
  it or its empty middle, and the block that cut it is outlined. A drag slides the hole along the
  face it opens in, in the steps of any drag, and the wall closes behind it; with shift held it gets
  deeper or less deep. The six move buttons nudge it, **Delete** closes the wall, and **Copy** cuts a
  second one beside it and picks that. Each is one undo step. Where the hole can't be, off the
  wall or where it would cut the solid in two, its outline turns orange and it goes back when the
  button is let go; the line under the buttons says why. Paint on the inside of the hole goes along
  with it, and the paint the wall had where the hole was shows again.
- **Some edits settle a hole**: it stays, but can't be moved any more, and the line under the buttons
  says so. Pulling a face the hole goes through does it (a wall made thicker; one made higher
  or longer keeps its holes), and so do **Shell** and a solid that fills part of the hole.
  Moving, turning, scaling or copying the whole solid keeps its holes. The holes of
  a model saved by 0.7 or older are settled ([how it works](plugins/model.md#moving-a-hole)).
- **Scale** makes the picked face as many times its size as the field beside it says, about the
  face's middle: 0.5 on a box's top tapers the box, on a round's top it makes a cone's stump. With
  **Whole** on it scales the solid about the middle of its foot, so the solid stays standing where
  it stood, and its paint follows as it does after a turn. `model-scale` also takes a factor for
  each of the world's axes.
- **Face**, **Point** and **Edge** choose what a click picks: the face under the mouse (only one
  that faces the camera, the nearest first), the point nearest it, or the edge nearest it (two
  points next to each other on a face). The pick is outlined in yellow.
- **Dragging a face** pushes and pulls it along its normal; **dragging a point or an edge** moves
  it level, and up and down with shift held. Pulling one top edge of a box down makes a ramp. All
  of them move in steps of 0.25 units, and one drag is one undo step. The six buttons `x-` to `z+`
  move the pick one step along an axis.
- **Shell** hollows the picked solid into walls 0.25 thick: a second skin inside the first,
  facing in. It works for a solid that bulges out everywhere with three faces to a corner (a box,
  a prism, a cylinder) and has no holes yet, so hollow a room first and cut its doors after.
- **Join** makes the picked solid one with a solid it touches: wherever a face of one lies on a
  face of the other, both faces go and the larger keeps what the smaller doesn't cover, so a
  porch drawn beside a house or a chimney drawn on its roof becomes part of it. The smaller face
  may sit inside the larger, reach its edges or cover it. Solids that only overlap in part, or
  that pass through each other, don't join: use **Union** for those. Unlike **Union**, **Join** also
  takes solids that are open somewhere.
- **Union**, **Subtract** and **Intersect** put two closed solids together where they go through
  each other: they make them one, take the second away from the first, or keep what both have. Pick
  a face of the main solid, press the button, then click the second solid. To cut a door, draw a
  block through the wall, pick the wall, press **Subtract** and click the block. The second solid
  is gone afterwards (press **Copy** first to keep one; **Hole** moves the cut), and the inside of the cut has its
  materials. The result stays picked for the next cut, and one operation is one undo step. While
  the button waits for the second click its name is in brackets; escape or a second press stops it.
  A cut that leaves several parts makes each a solid. When the two don't touch (an edge or a point
  in common doesn't count) or nothing would be left, the line under the buttons says so and the
  model stays as it is. A group put in with **Add** counts as one second solid: with the group picked,
  press the button, then click the main solid. In a **Union** those of the group that touch nothing
  stay solids of their own. Paint that a cut took away can show again where a later **Union** fills
  the same place.
- **Tidy** makes faces that lie in one plane, share an edge and look the same into one face, and
  drops the points left as needless stops on straight edges, in the picked solid or in all of
  them. It gathers up what cuts, bent faces and joins leave behind, and the model bakes to fewer
  triangles. **Join** tidies the solid it makes. Faces and points get new numbers.
- **A face a move bends** is cut into triangles when the drag ends, so every face stays flat: a
  point of a face with four corners moved off its plane, or the piece beside a slanted cut that
  was pulled. The first triangle keeps the face's number.
- **Snapping**: a dragged point jumps onto another point of the model that shows within 10 pixels
  of the mouse, so two solids meet corner to corner; a corner drawn in **Draw** does the same
  with a point that lies on the plane drawn on. Shift (a point held to its axis) turns it off.
- **Delete** (or the delete key) removes the picked face, **Flip** turns it to face the other
  way, and **Double** makes it show from both sides, or from one again. **Fill** puts a face on
  every opening of the picked solid (of every solid when nothing is picked), such as the one a
  deleted face left.
- The line under the buttons is what [`model/check(model)`](plugins/model.md#checking-a-model)
  finds: `closed, every face flat`, or the first problem, such as a solid left open by a deleted
  face.
- **Materials** lists the model's materials: each is a name with an image from the game's
  `assets/` and the size in units one repeat of the image covers. A click makes one the current
  one, shown in brackets; the fields under the list change its name, size and image, `+` adds a
  material and `x` removes one no face has. The image list holds the PNG files in `assets/`;
  **Add** opens the system's file dialog and copies the PNG picked there into `assets/` under its
  own name (a name already there is refused), and **Refresh** reads the folder again after a file
  is put there by hand while the tool is open. Picking the tool reads it again too. **To face** gives the current material
  to the picked face and **To solid** to every face of the picked solid.
  The image repeats by the world's axes, so walls side by side continue each other.
  A name is part of the baked mesh files' names, so it
  keeps to letters, digits, `-` and `_`. The row of colours under the buttons gives the current
  material a colour of its own, which tints its image when it has one; `-` takes it away. The
  first swatch of the row opens a picker for any other colour (a square of shades, a strip of
  hues and a field for six hex digits).
- The wheel scrolls the panel when the window is too low for all of it.
- **Save** writes `models/<name>.yaml` and bakes `assets/<name>.<material>.obj`, one mesh a
  material, which a game draws with `model/draw(model)` or as `mesh: <name>.<material>`. **New
  box** starts another model, and the list under it opens the models already in `models/`. A name
  the tool chose itself is never one a file there has.
- **Add**, beside a saved model in the list, puts its solids in the model being worked on, a step
  past what is there along x, as one undo step, and turns the camera to show it all. They come picked as one, with **Whole** on: a
  drag, the handles, **Turn**, **Scale**, **Copy** and **Delete** take them all together until a
  click picks something else, and from then on each is a solid of its own. Move them face to face
  with the rest and **Join** makes two solids one, or into it for **Union** and **Subtract**. It
  adds a copy, so the saved file stays as it is and later changes to it don't show here. Its
  materials come along (one whose name means something else here gets a number after it), its paint
  does not.
- **To scene**, beside a saved model in the list, puts it in the open scene: one entity at
  `[0, 0, 0]` named after the model, with a look for each of its baked meshes (its materials'
  images and colours, and its paint). The 3D tool ([Finding your way around](#finding-your-way-around)) then takes over with the entity picked,
  to move, turn and size it with its gizmo, and the Entities list holds every model placed. The
  entity shows the meshes as they were last saved, so save a changed model before placing it. A
  game that only places models this way needs no `requires: [model]`.

Undo and redo (ctrl+z, ctrl+shift+z, the toolbar's) take back its edits, 50 steps deep. Arcs
come in a later version. A shape drawn on a face takes that face's material, one on the ground
the model's first.

## Timeline

The **Timeline** toggle in the toolbar shows the Timeline panel along the
bottom of the view, for timeline clips (`animations/<name>.yaml` with
`tracks`, see [timeline](prelude/timeline.md)). Selecting an entity whose
`anim` plays a timeline clip opens it on that clip. It works next to any
tool.

- **The clip**: pick one in the list, **New** makes an empty one (2 s,
  looping), **Dup** copies the one shown, and the name field renames it on
  enter (its file too, and the `anim` of entities in the open scene that play
  it). **Save** (or ctrl+s while the panel is open) writes the file;
  **Revert** goes back to it. **len** and **Loop** are the clip's length and
  loop. An unsaved clip has a `*` in the list, and closing the window asks
  about it as it does for the scene.
- **The rows**: one per track (a track that adds to the entity's own value
  shows `(+)`) and one for events, with a key or event as a diamond. Click or
  drag the ruler, or empty space in the rows, to move the playhead (it
  stops on a key or event a few pixels away; shift snaps to 0.1 s). **Play**
  runs it in real time. The wheel scrolls the rows when there are more than
  fit.
- **Keys**: click one to select it (the playhead jumps to it), then drag it
  in time (shift snaps to 0.1 s), give it an ease (the segment that ends at
  it) or **Del** it (the delete key deletes it too, while it is selected;
  selecting another entity drops the key's selection, and the delete key
  goes back to deleting entities). Click a track's name to select the track: **Add** makes
  it add to the entity's own value; **Del** removes it. **+ Event** adds an
  event called `event` at the playhead; select it to rename it.
- **Curves**: the toggle next to **Revert** turns the rows into a graph of
  the picked track (click its name, or one of its keys) when its keys hold
  numbers or number lists: value up, time across, one line per item of a
  list (x red, y green, then blue and yellow). The panel grows taller while
  it is on. Drag a key in time and value (shift snaps time to 0.1 s). The
  selected key shows its `in` and `out` handles ([timeline](prelude/timeline.md);
  dimmed where the key has none yet and the curve is straight): drag one to
  bend the curve, and the other turns to stay in line so the key stays
  smooth; alt-drag moves one alone. **Smooth** gives the key handles along
  the line between its neighbours (level at the first and last key),
  **Corner** drops them. The value range fits the curve and holds still
  while you drag.
- **The preview**: the selected entity plays the clip shown, held at the
  playhead, in the game in the view. The scene isn't changed by this: the
  game gets the entity with `anim: {clip, t, paused: true}`. Entities that
  play a clip are drawn posed, and their selection box is where they are
  drawn; so are children that a parent's clip moves with `target:` tracks
  ([timeline targets](prelude/scene.md#timeline-targets)).
- **Rec**: with it on, moving the selected entity in the view (or with the
  arrows) or changing a field in the inspector puts a key at the playhead on
  that path (`pos`, `rot`, `scale`, `look.<field>`, `props.<field>`) instead
  of changing the scene; a track is made when there is none. On a track that
  adds, the key is the new value less the entity's own. The inspector shows
  the entity as posed at the playhead. An entity that played another clip (or
  none) gets `anim: {clip: <name>}`.

Undo and Redo take back the last timeline edit when that was the last edit
made; each clip has its own history. [Animation](animation.md) shows how
clip files, scenes, this panel and the `anim-*` commands fit together.

### Cues of an effect

With the Assets tool's Effects tab showing an effect (`vfx/<name>`), the
Timeline panel shows that effect's cues in place of a clip ([VFX](vfx.md)):

- A row for each kind of cue the effect has (particles, sprite, vfx, sound,
  shake, flash, hitstop, slowmo, rumble, post), each cue a diamond at its
  `t`, with a bar for the time it lasts (`for`, `secs`). The playhead is the
  Effects tab's preview: click or drag the ruler or the rows to scrub it.
- Click a cue to select it and drag it along the row to move it in time
  (shift snaps to 0.1 s). Its `t` and its keys show above the rows as fields
  (a map's keys one by one, keys over time as `0:1, 1:0 in-quad`); enter
  keeps a field, `null` removes the key. **Delete** removes the cue.
- **+ Cue** adds a cue of a kind at the playhead, with a starting value
  (a particles or vfx cue names the first file there). **Length** sets the
  effect's `length`.
- Changes are the effect's draft, as in the Effects tab: the preview and
  the game get them at once; **Save** writes `vfx/<name>.yaml`, **Revert**
  goes back to the file.

## Code

Pick **code** in the toolbar to edit the game's files: its YAMLScript
(`main.ys`, `src/*.ys`) and any other text file (scenes, data, Yarn scripts,
notes). The view keeps the top of the window and the code takes the rest,
in a mono text area with line numbers (shift+wheel scrolls long lines
sideways). ctrl+z / ctrl+shift+z undo and redo in the code (not in the
scene), tab and shift+tab indent and outdent selected lines, ctrl+/
comments lines out or back in (`#`, `//` in Yarn scripts), and the bracket
at the cursor and its match are boxed. YS, YAML (and JSON) and Markdown
are coloured (comments, strings, numbers, keys, keywords, the names being
defined), in colours that follow the light or dark theme; Markdown and
`.txt` files wrap. The Files tab is the game's folder as a tree (folders
open with their arrow; dot files are left out): picking a file opens it in
a tab along the top of the code. Each tab keeps its own unsaved text,
cursor and undo, and `*` marks one with unsaved changes; its × closes it
(a tab with unsaved changes asks you to click it again). A binary file
(an image, a sound, a font) opens as a note instead of text, with the
picture of an image under `assets/`. **Save code** or ctrl+s writes the file shown (in this tool,
ctrl+s saves the code, not the scene). The game then reloads it: while it
plays it keeps its state, as under `gay run`; in edit mode it starts
again from the scene with the new code. A YS error in the saved code shows
under **Game error** and the game stays stopped until the file is fixed.
**Format** (or shift+alt+f in the code) lays the file out as
[`gay fmt`](lsp.md#gay-fmt) does (trailing whitespace, line
ends, the end of the file). The result is an unsaved edit; a file that
doesn't compile, or that formatting would change, is left alone and the panel
says why.

A [gay-server app](server.md)'s folder (one with an `app.yaml`) has no game to
play: `gay edit examples/server/hello` opens its program in the Code tool, with
problems, completion and definitions from the server prelude (as
`gay-server lint`), and Play is off. Run the app with `gay-server dev`.

The tool also checks the code as you type, without running it. The engine
reads the game's `main.ys`, `src/*.ys` and plugins (with your unsaved text)
through the same YS front end that loads them, and knows the names the
prelude and clojure.core define:

- **Problems** are underlined in the text and listed in the panel (this file's
  first; pick one to go there): unknown names, a call to one of the game's or
  the prelude's functions with a number of arguments it doesn't take, a local
  (`x =: ...`) nothing uses, a definition that replaces clojure.core's (`list`)
  or the prelude's, a name two files define, and syntax errors.
- **Completions** pop up after two letters of a name, or at once with
  ctrl+space: the locals there, then the game's, the prelude's and
  clojure.core's names, each with its signature. Up / down choose, enter or
  tab takes one, escape closes the list. Typing a
  [plugin address](plugins.md#plugin-assets) (`pack://ui/b`) lists the
  game's plugin files by address instead (images, sounds, fonts, meshes and
  data files of its `plugins/` and the built-in plugins it `requires:`,
  only what a plugin `exports:`), each with what it is and its file.
- The strip under the code shows the **signature** and first doc line of the
  call the cursor is in (`clamp(x lo hi) - Clamp x into [lo, hi].`), or the
  problem on the cursor's line.
- **Fix**: when the lint has a rewrite for the problem on the cursor's line
  (the rules marked "fix" in [docs/lint.md](lint.md#fixes), and a custom
  rule's `fix`), the strip shows a **Fix** button that makes it; mod+. in the
  code does the same. **Fix all** by the Problems title makes every fix in the
  file that keeps the code's meaning (not custom rules' fixes, which go one at
  a time). Like Format, the result is an unsaved edit, and a fix is offered
  only while the problems are for the text as it is.
- **Go to definition**: ctrl+click a name, or put the cursor on it and press
  mod+b. A local or a name in another file of the game opens there; a
  prelude function opens `prelude.ys`, the engine's prelude, read only.
  alt+left goes back. Going to another file opens it in its tab; the file
  you left keeps its unsaved text in its own.

In the browser this works under `serve.py`. On a static host the saves stay
in the tab, and the game keeps running the code it was served.

The same checks, completions and go to definition work in your own editor
through `gay lsp`; see [docs/lsp.md](lsp.md).

### Debug and profile

The Code tool's right panel has five tabs: **Files**, **Debug**, **Profile**,
**Console** and **Log**. The debugger and the profiler are off until used, and
cost nothing while off.

**Console.** Type YS and press enter: it runs in the game, as the browser
REPL does, with the game's functions and the prelude in scope and `S` bound
to its state (`S.snake.count()`). A line with no `key: value` in it is an
expression; anything else runs as the body of a program, so a `defn` replaces
the game's own from its next frame (until the code is saved and reloaded).
`:set EXPR` makes EXPR the game's state (`:set assoc(S "hp" 99)`), `:clear`
clears the console, `:help` lists these, and up / down bring back the inputs
run before. Errors show in red.

**Log.** The game's `{"log" ...}` lines, with the tick of each (the last 500).
Double click a line that names a file and line, as a YS error does, to go
there; **Clear** empties it.

**The dock.** The Console and the Log are also in the dock, a panel under
the view that the terminal button at the right end of the status bar opens with any
tool on, and while playing. It has a tab each, and an editor plugin can add
its own (see [plugins.md](plugins.md)). Drag its top edge to make it taller
(double-click resets; the height is kept with the other pane sizes); the
Timeline, when open, sits above it. A Log line double clicked there opens
its place in the Code tool. While the Code tool shows the Console or Log
tab itself, the dock's same tab points there instead.

**Debug.** Click in the line numbers to put a breakpoint on a line (a red
dot); click again to take it off. A breakpoint on a line without code (a
comment, a blank line, a `defn` header) stops on the next line with code,
marked with a small dot; one with no code after it in its file can't stop
and turns grey. When the playing game reaches one, it
pauses after that tick, and the debugger shows what the tick did from that
line on: the line (a yellow band in the text), the **call stack** (pick a
call to go to its line) and the **locals** of the function there, with the
arguments it was called with. Pick a local to see its whole value.

- **Over**, **Into** and **Out** step to the next line, into the call on this
  line, or out to the caller. **Back** steps back over calls.
- **Continue** goes to the next breakpoint in the tick, or plays on and stops at
  the next one. **Pause**, while the game runs, stops at the start of the next
  tick.
- **Clear all** takes off every breakpoint; **Debugger off** also lets the game
  run at full speed again (with the debugger on, calls run a few times slower, and a
  [kernel](kernels.md) runs as its plain function, so breakpoints work in it).

The game can't stop in the middle of a tick, so the debugger records the
tick from the breakpoint to its end and steps through that recording. The
tick has already finished, and stepping only shows what it did. A local that
the code has used for the last time may show nil, because the compiler moves
a value out at its last use. Breakpoints follow the code when it is saved and
reloaded.

**Profile.** **Start** counts the calls and the time of every YS function the
game runs (its own and the prelude's) while it plays, and the table adds them
up: self time (in the function itself), total time (with what it called) and
calls, sorted by any of them. Pick a row to go to the function. **Reset**
starts the count again. While it counts, the GPU time per frame of the window
shows beside the buttons (`GPU 0.42 ms`: the game is drawn inside that frame;
"no GPU time" on WebGL2 and GPUs without timestamp queries). `gay run --profile`
prints the same table, and the GPU time, when the window closes (see
[performance](performance.md#gpu-time)).

The Profile tab has four views:

- **Table**: the rows above.
- **Flame**: the call tree as a flame graph, callers above the functions they
  call; each box is as wide as its time, so the wide boxes are where the time
  goes. Hover a box for its time, self time and calls; click it to go to the
  function. The same call path in several takes adds up.
- **Frames**: each tick's time as a bar (red: a spike), with the tick budget
  when it fits, and p50, p95, p99 and the slowest tick under it
  ([spikes](performance.md#spikes-each-ticks-time)).
- **Memory**: the state, heap and history sizes, a growth warning, and the
  state's largest parts ([memory](performance.md#what-takes-the-memory)). In the
  browser the heap is the whole page's.

### The game on another machine

To debug the game on a Steam Deck, a second PC or a phone, press **Remote** (the wifi
button at the right of the toolbar). The editor stops running the game itself and waits for
it on the local network (port 7781), and the view says how to link it:

- On a PC or a Steam Deck with GAY Engine, run the command it shows:
  `gay run <game> --remote ws://PC:7781/?token=...` (see
  [commands](commands.md#remote-debugging)).
- On a phone, scan the QR code: it opens the game's browser build, served by the editor
  from the folder you edit as `gay bundle --web` makes it, and the page links back by itself.
  It draws with WebGL2 there (WebGPU wants https), and the editor needs the browser's wasm
  packages (`scripts/build-web.sh`, or this release's, downloaded the first time).

Once the game links, the editor is in play mode on it: **Pause**/**Resume** and **>** (one tick)
reach it, and the Code tool's Debug and Profile tabs, the Console, the Log and the live inspector
work as for the game here. Scene edits go to it as they would to the game playing here, and so do
the files you save after pressing Remote (code, scenes and data, the text files of the folder you
edit, not plugin manifests), also those saved before it linked: the game reloads them as it would
its own. Its moving picture, sound and input stay on its machine; **Picture** shows its frame now in
the view, still, and Pause and **>** show it too. The timeline, scrubbing and Movie are off.
**Stop** goes back to the scene and runs the game here again. The address has a token that changes
each time you press Remote; only machines on the local network with it can link, one at a time.

## Input

Pick **input** in the toolbar to edit the game's input actions file,
`input.yaml` at its root (see [input actions](prelude/input.md#the-input-actions-file)).
The right panel lists every action the game gets from `input-binds`: the
file's, and the `default-actions` it doesn't change, marked **(default)**.
Each row shows the action's keys as players read them (`key-label`). An action
that shares a key with another is marked **!**, and the key says which other
action has it.

- Pick an action to see its keys. **x** takes a key off; **+ Press a key to
  add** waits for the next key, mouse button (click that button again), wheel
  turn or gamepad button. Escape, or a click anywhere else, cancels. While it
  waits, the editor's own keys (delete, the arrows, ctrl+z) are left alone.
- **Name** renames the action (enter keeps it). **Repeat** sets how often a held
  action is pressed again, in seconds (0 turns it off; the action is then a
  plain key list in the file). **Delete action** removes it; for an action
  that overrides a default it reads **Reset to default**.
- A new name and **Add** make an action (a default name starts with the
  default's keys) and wait for its first key. Changing a default action writes
  it to the file.
- **Deadzone** sets the file's `deadzone` for sticks and triggers.
- **Save** (or ctrl+s, which in this tool saves `input.yaml`, not the scene)
  writes the file; **Revert** goes back to it. Undo and redo take back the input
  edits while this tool is the current one.

Until it is saved, the game in the view already gets the file as edited: in
edit mode it starts again with it (as `env.input`), and while playing it gets
it as a live edit (`input.scene-edit`'s `"input"`, which `input-file-edited`
applies). Only what you changed is written again, so the rest keeps its
comments and layout. On-screen touch controls (`touch:`) are
kept as they are; the tool doesn't place them yet.

## Plugins

Pick **Plugins** in the toolbar (the tool `packages` in commands) to see the game's plugins: each one's
version, where it came from and whether its files were changed since
[`gay pkg`](plugins.md#packages) installed it (a folder you made
yourself says so). **Update** fetches a plugin's newest version from its
source, **Remove** takes it out, **Update all** does every one, and
**Install** brings back any whose folder is missing. Type a source (a git URL,
an `https://` `.gay`, `.zip` or `.tgz`, or a folder or `.gay` file on this
machine) and press **Add** to install one. A plugin you changed isn't
replaced unless **Replace changed files** is on, and an update whose new version asks for more
(another kind, more `requires`, an override, or any update of a `kind: source` plugin) stops
with what it asks for unless **Accept what updates ask** is on
([Updates that ask for more](plugins.md#updates-that-ask-for-more)). It runs what `gay pkg`
runs, so a fetch holds the window for a moment; the game reloads with the new
files. It works in the desktop editor only: a page can't fetch from git hosts,
and a game under `gay run` can't send these requests.

**Files editor plugins may touch** shows the editor's own plugins instead, with the files of your
project each may read and write; **No files** takes them away ([Files an editor plugin may
touch](plugins.md#files-an-editor-plugin-may-touch)).

Your own editor plugins (not the game's) are installed with `gay pkg
add --editor`: see [Editor tools](plugins.md#editor-tools).

### Plugins for a file format

An importer for another tool's files can be an official plugin that doesn't come with the engine. When the
project has files that one of them reads ([LDtk](ldtk.md), [Aseprite](aseprite.md)) and it isn't installed, the editor asks once whether to
install it, and names the files. **Install** fetches it and checks its hash and signature;
it works from the next time you open the editor, for every project. **Not now** doesn't ask again for this
project, and **Never ask** not for any. The Plugins tool lists the ones you don't have under
**For the editor**, each with its own **Install**. Nothing is fetched before you press Install, and the
browser's editor has none of this.

A script gets no question: with `--cmd`, a command such a plugin has fails with the line that installs it,
such as `gay pkg add --editor ldtk-import`.

## Cartridge

Pick **cartridge** in the toolbar to export the open scene and every file
it uses as one [cartridge](cartridges.md) (`carts/<name>.gay`), for a shell
game to list and play: give it a title, an author and a line about it, press
**Export cartridge**, then **Save a copy...** to put the file elsewhere. It
packs the scene as saved, so save first. It is an editor plugin
(`editor/plugins/cartridge/`); desktop editor only, like Plugins.

**Publish** packs it the same way and sends it to a cartridge shelf (`examples/server/cart-shelf`):
type the shelf's address under **Shelf**, and log in to it once from a terminal, `gay pkg login
https://carts.example.org` with the account's API token on standard input (or set `GAY_REGISTRY` to
the shelf and `GAY_REGISTRY_TOKEN`), so the token stays in the OS keychain and never in the editor.
With **Private** ticked it goes on a private shelf for one player: the first publish of a cartridge
makes one and the panel shows its address to give them; the next publish of that cartridge goes to
the same shelf. The address and the private shelves' codes are kept in `carts/shelf.yaml`. The
editor waits while it sends.

## What saving does

The scene is written with the engine's YAML writer: short lists on one line,
the same bytes every time. In a file that is already there, a save writes only
what you edited (entities are matched by `id`): the rest keeps its comments,
blank lines, key order and layout, and an entity on one line stays on one line.
Keys the file didn't have (a new entity's, say) go after the others, sorted
with `id` and `name` first, and a new file is written in that order. An entity
you delete takes the comments right above it along; those a blank line sets
apart stay. [YAML out](prelude/fs.md#yaml-out) says which files are written whole.

## What the game knows in the editor

In the view the editor runs the game's `init` for each change, so a game that
starts on a menu shows its title screen while you edit `scenes/level2.yaml`.
`env.edit` tells `init` which scene file is open (it is absent when the game
runs on its own, under `run` or in a page, and before a scene is open):

```text
{"scene" "scenes/level2.yaml"}
```

It changes when you open another scene or rename the open one, and the game
starts again with it. A game can start in that scene:

```yaml
defn init(env):
  if get(env "edit"):
    then: start-level(scene-name(get(env.edit "scene")))
    else: title-screen(env)
```

Here `scene-name` is the game's own function from file path to the name its
`start-level` loads (`scenes/level2.yaml` to `level2`). Playing in the editor
(Play) keeps the state, as under `run`. `env.edit` is read-only data: keep
game code that depends on it small, so what the editor shows is what the
player gets. (The editor itself, as a game, gets a different `env.edit`:
`{"dir" ...}`, its folder.)

## Files changed elsewhere

Other programs can change the game's files while the editor is open: a text editor, `git pull`, or
another agent. The editor watches `scenes/`, `prefabs/`, `animations/`, `tilesets/`, `main.ys`,
`src/` and `input.yaml` (an `fs-watch`, [fs](prelude/fs.md)) and picks the change up within about a
second:

- **The open scene, with no unsaved changes here**, reloads. Undo takes the
  outside change back, as one step.
- **With unsaved changes here**, the two are merged entity by entity: new
  entities from both sides stay, a delete on one side wins over no change on
  the other, and inside an entity each key merges on its own (one side moves
  it, the other recolours it: both stick). The scene stays unsaved.
- **The same thing changed on both sides** (both moved `coin`): the
  editor's change stays, the status bar names it (`entities/coin/pos`), and
  the Scenes panel asks **Mine** (keep it; Save writes it) or **Disk** (take
  the file's version of what clashed; other changes here stay).
- **Save** reads the file first, and merges in the same way if it changed
  since the editor last read or wrote it, so a change made a moment before
  isn't lost. On a clash it doesn't write until you pick Mine or Disk. If the
  file on disk doesn't parse (someone is half way through an edit), Save
  refuses and says why.
- The scene list and the prefabs are read again when their files change. A
  prefab open in the Assets tool follows its file unless you changed it, and
  so do a timeline clip and a tileset.
- The Code tool reloads the file it shows when you haven't changed it, else
  it says the file changed on disk (Save then writes yours over it). The
  Input tool does the same with `input.yaml`.

The editor's own saves don't count as outside changes. In edit mode the
game in the view restarts from the scene after a reload or merge, as after
any edit.

## Commands for agents and scripts

An agent that speaks MCP gets these commands and pictures of the scene from
[`gay mcp --edit`](mcp.md#editing-scenes), and can look into the
[editor window you have open](mcp.md#in-the-editor-window-you-have-open).

```bash
gay edit examples/games/maze --cmd '[{cmd: add, entity: {prefab: gem, pos: [100, 50]}}, {cmd: save}]'
gay edit examples/games/maze --cmd -     # one command per line on stdin
```

These run the editor without a window and drive it with commands. Each command
goes through the same functions as the panels and the view
(`editor/src/90-cmd.ys`), so an agent gets the same ids (`coin`, `coin2`...),
prefab sizes, undo steps and YAML as a person. The game is hosted beside it as
usual, so `shot` shows the edited scene.

`--cmd` takes YAML (or JSON): one command map, or a list run in order that
stops at the first failure (exit code 1). With `--cmd -` it reads one command
per line from stdin, answers each as it comes and goes on after a failure.
Starting takes a few seconds (loading the editor) and then each command tens of
milliseconds (about 60 on a small cloud machine), so send many commands to one
run rather than one per run, and many paths to one `set`.

Every command gets one JSON line on stdout:
`{"ok": true, "cmd": "add", "scene": "main", "dirty": true, "id": "coin2"}`,
or `{"ok": false, "error": "..."}`. `dirty` says the open scene has unsaved
changes: nothing is written until `save` (a run that ends dirty says so on
stderr). A `tag` in a command comes back in its reply.

| Command | What it does |
|---|---|
| `{cmd: scenes}` | the scenes, the prefabs, `no-game` (no `main.ys` yet), the selection, and the files with unsaved changes (`unsaved`) |
| `{cmd: get}` / `{cmd: get, id: x}` / `{cmd: get, prefab: p}` | the open scene's YAML; one entity, as written, `merged` with its prefab, and its `world` pose (under its parents); a prefab |
| `{cmd: view}` | what the person at an [open window](mcp.md#in-the-editor-window-you-have-open) has selected and looks at: `selected`, the whole `selection`, `mode`, `tool`, the view's `camera` and the part of a 2D world it `shows` (`[x, y, w, h]`), or `camera-3d` (`at`, `target`) in a 3D scene; `may` is `look` or `edit`, what an agent may do; while playing also `playing`, `tick` and `live`, the game's values of the selected entity |
| `{cmd: open, scene: s}` | open a scene (refused with unsaved changes unless `discard: true`) |
| `{cmd: new-scene, scene: s}` | make an empty scene file and open it (same rule) |
| `{cmd: rename-scene, to: t}` | rename the open scene and its file. Code that loads it by name needs the new one. Replies `renamed`, the old name |
| `{cmd: delete-scene, scene: s}` | delete a scene's file; there is no undo. Deleting the open one opens another (the same rule for unsaved changes), or a new empty `main` after the last. Replies `deleted` |
| `{cmd: create-game}` | write the starter game in a folder with no `main.ys` |
| `{cmd: add, entity: {...}}` | add an entity; its id is made free, and one with a `prefab` gets the size Add gives. Replies `id` |
| `{cmd: set, id: x, path: look.color, value: '#f00'}` | set a value (`path`: a dotted string or a list; numbers index lists). `set: {pos: [1, 2], props.hp: 3}` sets several in one undo step. A null value drops the entity's own value, so its prefab's shows; `value: {$delete: true}` removes the prefab's value instead (see [prefab overrides](prelude/scene.md#prefab-overrides)) |
| `{cmd: rename, id: x, to: y}` | rename an entity and the joints and children that name it |
| `{cmd: duplicate, id: x}` / `{cmd: delete, id: x}` | copy the entity with its children, as the button does; delete it with its children and their joints |
| `{cmd: attach, id: x, parent: p}` / `{cmd: detach, id: x}` | make x a child of p (not of one inside its own subtree), keeping where it is in the world; make x a root, keeping where it is too. Both work as a drop on the entity list and reply the `entity` and its `world` pose |
| `{cmd: select, id: x}` | select it (a shot shows its box and the inspector); no id deselects |
| `{cmd: prefab-from, id: x, name: p}` | as Assets' New from selected: writes `prefabs/p.yaml` from the entity and its children (the name defaults to the entity's), and the entity keeps its id, place and the prefab. `replace: true` writes over a prefab that is there. Replies `prefab` and the names of its `children` |
| `{cmd: prefab-unpack, id: x}` | as Unpack: x becomes a plain entity, and its prefab's children entities `x/<child>` under it. Replies their ids as `children` |
| `{cmd: prefab-rename, prefab: p, to: q}` | rename the file and every use of it in `scenes/` and `prefabs/`; replies once it is written, with the files that used it and how often (`used`) |
| `{cmd: prefab-delete, prefab: p}` | delete the file; refused while a scene or a prefab uses it (the error says where) |
| `{cmd: paint, layer: ground, cells: [[1, 1], [2, 1]], tile: wall}` | paint a tilemap layer (`layer`: its name or index, optional with one layer). `rect: [[cx, cy], [cx, cy]]` fills a rectangle; `tile: null` or `erase: true` erases. Cells count in the grid before the command; painting past an edge grows it as the Tiles tool does. On a layer with a `tileset`, a terrain's name is a tile like any other |
| `{cmd: layer-get}` | the scene's layers in draw order as `layers`: each with its keys, its name as `layer`, and `cols` and `rows` (counts) in place of a tilemap's cells |
| `{cmd: layer-add, layer: {tilemap: ground, tileset: grass}}` | add a tilemap layer, or an image layer with `layer: {image: sky, parallax: 0.3}`, on top of the others or at place `at` (0 is the furthest back). Its name is made free. A tilemap layer needs a `sheet` or a `tileset`, whose sheet and tile size it takes; without `rows` it gets empty cells that cover the scene. Replies `layer` (the name) and `layers` |
| `{cmd: layer-set, layer: ground, path: z, value: 5}` | set a layer's key (`layer`: its name or its place, optional with one layer). `set: {parallax: 0.5, tilemap: hills}` sets several in one undo step (`tilemap`, or an image layer's `name`, renames it); a null value drops a key. Setting `tileset` takes over its sheet and tile size. A change that makes the layer wrong is refused. Replies as `layer-add` does |
| `{cmd: layer-move, layer: ground, to: 0}` / `{cmd: layer-delete, layer: ground}` | move a layer to a place in the draw order (0 is the furthest back); delete it. Both reply as `layer-add` does |
| `{cmd: path, layer: ground, from: [1, 1], to: [34, 22], diagonal: true}` | find the cheapest path between two cells of a tilemap layer, as the Tiles tool's Path does (`layer` optional with one layer). Replies `found`, `cells` (start to goal), `steps` and `cost`, or `found: false` and `why`, so a script can check that a level is solvable. `solid: [wall, water]` replaces the tileset's solid tiles, `cost: {mud: 1}` overrides its costs. The Tiles tool shows the path, so a `shot` after draws it |
| `{cmd: tileset-get}` / `{cmd: tileset-get, tileset: t}` / `{cmd: tileset-get, layer: ground}` | the tilesets (`tilesets`) and the unsaved ones (`unsaved`); with `tileset`, that tileset as edited (`data`), its `terrains` and `problems` (what [`tileset-check`](prelude/terrain.md#functions) finds); with `layer`, that layer's tileset and its cells as drawn (`drawn`: the tile each cell resolves to), to check edges without a shot |
| `{cmd: tileset-set, tileset: t, path: terrains.grass.at, value: [0, 1]}` | change a tileset (`path` as for `set`; `set: {path: value, ...}` changes several, `data: {...}` replaces all of it). A null value removes the key. A tileset that isn't there yet is made. A change that makes the tileset wrong is refused. The view draws with the change at once; nothing is written until `tileset-save` |
| `{cmd: tileset-save, tileset: t}` / `{cmd: tileset-revert, tileset: t}` | write `tilesets/t.yaml` (replies once it is written); go back to the file (an unsaved new tileset goes away). `tileset` can be left out when there is only one |
| `{cmd: tool, tool: tiles}` | pick a tool, as its toolbar icon does, so a `shot` shows its panel |
| `{cmd: keys}` / `{cmd: keys, open: true}` | the keyboard shortcuts as `keys: [{what, keys}]` (what ctrl+/ lists); `open: true` opens that list, for a `shot` |
| `{cmd: dock, tab: log}` | open the dock on a tab (`console`, `log` or a plugin's); `open: false` closes it. Replies `open`, `tab` and `tabs` |
| `{cmd: play}` / `{cmd: play, on: false}` | Play and Stop, as the toolbar button does. `{cmd: play, ticks: 30, keys: [right, z]}` runs 30 updates with those keys held down and then holds the game there (starting Play when it isn't on), so a list of them plays the game step by step: a key in the next one too stays held, one left out is released. `play` without `ticks` goes on in real time. Replies `mode` |
| `{cmd: live-keep, id: bob}` / `{cmd: live-keep, keys: [pos, props.hp]}` | while playing, write the game's values of the entity's changed rows into the scene, as **Keep all** does (`keys`: only those, dotted). `id` selects it first; the inspector reads it ten times a second, so right after a new selection it answers "no live reading yet": ask again. Replies `kept` |
| `{cmd: slice, image: hero, grid: {cell: [16, 16], name: run}, pivot: [0.5, 1]}` | slice `assets/hero.png` as the Assets tool's slicer does and write `assets/hero.atlas.json`. `grid`: `cell` (needed), `offset`, `gap`, `name` (the image's by default); `pivot` goes on the grid's cells, or without a `grid` on the `regions` here that name none. `regions: {name: [x, y, w, h], other: {pivot: [0.5, 1]}, old: null}` sets a rect, merges into a region, or removes one; `clear: true` drops the regions there first. With none of these it only reads the atlas. Replies `path`, `size` (the image's) and `regions` as written |
| `{cmd: terrain-bits, tileset: ground, terrain: grass, tile: [3, 2], mask: n e}` | a terrain's tiles and their masks, as terrain setup shows them: replies `terrain`, `mode`, `layout`, `at` and `tiles` (`[{tile: [col, row], mask: n e}, ...]`, by row) with the tileset as `tileset-get` gives it. With `tile` and `mask` (`n e`, `full`, `none`; `null` takes the tile out of the terrain) that tile of the sheet gets the mask first, as clicking its parts does (a draft, like `tileset-set`). `tileset` and `terrain` can be left out when there is only one |
| `{cmd: terrain-setup, image: tiles, tileset: ground, terrain: grass, tile: [0, 1]}` | open the Assets tool's terrain setup on `assets/tiles.png` (replies once the image is read), so a `shot` after shows it. `tileset` (one drawn from that sheet), `terrain` and `tile` (selected) are optional |
| `{cmd: timeline, on: false}` | close the Timeline panel, which the `anim-*` commands open, and keep it closed while they work, so a `shot` shows the whole view. `on: true` opens it again |
| `{cmd: anim-get}` / `{cmd: anim-get, clip: c}` | the timeline clips (`clips`) and the unsaved ones (`unsaved`); with `clip`, that clip as edited (`anim`), now the one later commands use |
| `{cmd: anim-new, clip: c, length: 2, loop: true}` | a new timeline clip (2 s and looping unless given; `from: other` copies one), shown in the Timeline panel and unsaved until `anim-save` |
| `{cmd: anim-set, length: 1.5, loop: false}` | the clip's length and loop |
| `{cmd: anim-key, path: pos, t: 0.5, v: [0, -20], ease: out-quad}` | put a key on the track for `path` (`pos`, `rot`, `scale`, `look.<field>`, `props.<field>`; a track is made when there is none). A key at the same `t` is replaced (it keeps its ease and handles unless `ease`, `in` or `out` is given; `in: null` drops a handle). `in: [dt, dv]` and `out: [dt, dv]` are its Bézier handles ([timeline](prelude/timeline.md)). `keys: [{t, v, ease, in, out}, ...]` puts several in one undo step; `add: true` (or false) sets the track's add, with keys or alone |
| `{cmd: anim-unkey, path: pos, t: 0.5}` | delete the key at `t`; without `t`, the whole track |
| `{cmd: anim-event, t: 0.5, name: step, data: {...}}` | add an event (`data` optional). `remove: true` removes the events at `t` (only those called `name`, when given) |
| `{cmd: anim-save}` | write `animations/<clip>.yaml` (replies once it is written) |
| `{cmd: anim-revert}` / `{cmd: anim-rename, to: d}` | go back to the file (an unsaved clip goes away); rename the clip, its file and the `anim` of entities in the open scene that play it |
| `{cmd: anim-scrub, t: 0.5, id: x}` | move the playhead: the panel shows the clip at `t`, and entity `id` (or the selected one) previews it there, so a `shot` after shows it. Replies `posed`, the entity as drawn at `t`. `curves: true` (or false) sets the panel's Curves toggle and `path: pos` picks that track (its key at `t`, when it has one there, so a shot shows the key's handles) |
| `{cmd: vfx-show, vfx: particles/fire, t: 0.4}` | show a particle system (`particles/<name>`) or an effect (`vfx/<name>`) in the Assets tool's Effects tab, its preview paused at `t` (so a `shot` after shows it). `bg: checker` (dark, light, checker, scene), `zoom: 4` (1, 2, 4) and `gizmos: false` change the preview. Replies its `length` (the ruler's), `problems` and `stats`, the engine's last counts (`live`, `peak`, `ms`): a `vfx-show` two commands later has the ones for this `t`, once the game has loaded |
| `{cmd: vfx-new, vfx: particles/boom, preset: fire}` | a new particle system from a preset (`burst` unless given; the presets of **New**), or `{vfx: vfx/pop, length: 1}` a new effect with no cues; unsaved until `vfx-save` |
| `{cmd: vfx-block, vfx: particles/fire, stage: update, add: drag, value: 2}` | change a system's blocks: `add` one to `stage` (`value` its argument), or block `index` of `stage`: `value` sets its argument (with `key`, one key of it; `null` removes that key), `delete: true`, `move: -1` / `1`, `off: true` / `false` |
| `{cmd: vfx-set, vfx: vfx/hit, path: cues.1.shake.px, value: 9}` | set any key of a system or effect (`path` dotted or a list; `null` removes the key) |
| `{cmd: vfx-cue, vfx: vfx/hit, add: {t: 0.2, shake: 4}}` | change an effect's cues: `add` one, or cue `index`: `set: {key: value}` (`null` removes a key) or `delete: true`. Each `vfx-*` command shows the file (a system's blocks in the Effects tab, an effect's cues on the Timeline); each change is the file's draft (the preview and the game get it) and replies the file as it is now (`data`), its `problems` and `dirty`; a change that adds a problem the file didn't have changes nothing, and the error says why |
| `{cmd: vfx-save, vfx: vfx/hit}` | write the file (replies once it is written, with `path`) |
| `{cmd: frame-clip, clip: run, t: 0.2}` | show a frame clip in the Assets tool's Clips tab, its preview at `t` (so a `shot` after shows it). `set: {fps: 12, loop: false}` changes keys (`null` removes one; `frames` makes a new clip), `save: true` writes `animations/<clip>.yaml` (replies once written). Replies the clip as edited (`data`), the frame at `t` (`index`, `frame`), its `sheet`, `problems` and `clip-dirty` |
| `{cmd: lang-get}` | the string tables: the `default` language, every language (`locales`) and the keys each lacks (`missing`, `{de: [menu.quit]}`) |
| `{cmd: lang-add, locale: de, key: menu.quit, text: Beenden}` | add a translation, as the Text tab's Add does: the line goes at the end of `lang/<locale>.yaml` (replies once written, with `path`) |
| `{cmd: input-get}` | `input.yaml` as edited (`input`), every action games get (`actions`: `keys`, `labels`, `from` (`file` or `default`), `repeat`), `deadzone`, `exists`, `conflicts` |
| `{cmd: bind, action: jump, key: space}` | add a key to an action (`keys: [...]` adds several; `replace: true` makes them its only keys; `repeat: 0.15` sets its repeat too). A new name makes the action; a default one is written to the file. An unknown key name is refused |
| `{cmd: unbind, action: jump, key: z}` | take a key off an action; without `action`, off every action |
| `{cmd: input-action, action: fire, to: shoot, repeat: 0.2}` | rename an action (`to`) or set its repeat (0 or null turns it off); alone it makes an empty action; `delete: true` removes it from the file (a default name goes back to the default) |
| `{cmd: input-set, deadzone: 0.25}` | the file's dead zone for sticks and triggers (null: the default, 0.2) |
| `{cmd: input-save}` / `{cmd: input-revert}` | write `input.yaml` (replies once it is written); go back to the file |
| `{cmd: undo}` / `{cmd: redo}` | take back one step (a tool's own edit when the picked tool keeps its own steps, the last clip edit when that was the last edit, as ctrl+z); make one step again. Both reply what they undid or redid |
| `{cmd: scene-set, path: camera.zoom, value: 2}` | set a scene-level value (the twin of `set`): `camera.*`, `size` or any key but `entities`, `layers` (see `layer-set`) and `joints`. `set: {camera.follow: hero, size: [320, 180]}` sets several in one undo step; a null value drops one (and a map left empty). Replies `values` (each path as it is now) and `camera`, the camera as the game starts it (with `limits: tilemap` as numbers, and `target`) |
| `{cmd: view-3d, cut: true, cut-y: 2.5, bright: true}` | the 3D tool's view: Cut above y (`cut`, at `cut-y`), Full bright (`bright`), gizmo `mode` (move/rotate/scale), `space` (world/local), `ortho`, and the snap steps `snap-move`/`snap-angle`/`snap-scale` (remembered between sessions), each optional; a `shot` with the `3d` tool on shows them. Replies the whole view |
| `{cmd: auto-collider, id: crate1, kind: hull}` | generate a collider from the entity's mesh (box, ball, capsule, hull, mesh); replies the `body` once the engine has read the mesh |
| `{cmd: trace-collider, id: ship, tolerance: 1, cut: 0.5}` | trace the entity's sprite look into convex `poly` parts, as the physics tool's Trace sprite does (`tolerance` in pixels, default 1; `cut`, the alpha a pixel needs, between 0 and 1, default 0.5); one undo step. Replies `parts`, `points` and the `body` once the image is read |
| `{cmd: physics-preview, action: step}` | the physics preview (2D and 3D): on, off, play, pause, step, reset; replies the preview state without its poses |
| `{cmd: preview-camera}` | the view shows what the scene camera shows at the start, as Preview camera does (so a `shot` after shows it); `home: true` goes back. Replies `view` |
| `{cmd: save}` | write the open scene, merged with changes made to the file since (replies once it is written; an error when the same thing changed on both sides) |
| `{cmd: lint}` | check the game's YS without running it, as the Code tool does (its unsaved text included): `problems`, each with `file`, `line`, `col`, `end`, `severity` (`error` or `warning`), `kind` (`syntax`, `unknown`, `arity`, `unused`, `shadow`, `duplicate`, `layout`), `rule` (the rule's id, such as `unknown-name`), `group` (see [docs/lint.md](lint.md)) and `msg`. `only: [main.ys]` checks only those files (`prelude.ys` checks the prelude); `layout: true` adds `layout` warnings (trailing whitespace, line ends, the final newline, and lines over `max-line: N`), as `gay lint` does; `defs: true` adds the files' definitions (`defs`: `name`, `kind`, `file`, `line`, `sig`, `doc`) |
| `{cmd: def-of, name: clamp}` | where a name is defined: `file` (`prelude.ys` for the prelude's), `line`, `col`, `kind` (`defn`, `def`, `macro`, `local`, `core`), `sig` and `doc`. With `file` and `line`, a local in scope there comes first |
| `{cmd: refs, name: clamp}` | where what a name means is used: `refs`, each with `file`, `line`, `col`, `end` and `decl` (true at the definition itself). With `file` and `line`, a local in scope there is the one looked for; the prelude is searched too for a prelude definition. `decl: false` leaves the definition out. `col` (1-based) picks the name on a line like `x =: x + 1`. Not in strings, comments or `.key`s (a `.name(` call counts) |
| `{cmd: scripts}` | the game's `defscript`s, read from its code now: `scripts` maps each name to its `file`, `line`, `props` (the schema), `emits`, `listens` and `hooks` |
| `{cmd: check-scripts}` | what the Inspector's **Check scripts** finds in the open scene, as `problems` (strings), with the defined `scripts` |
| `{cmd: complete, prefix: cla, file: main.ys, line: 12}` | the names that start with `prefix` (`items`: `name`, `kind`, `sig`, `doc`), as the Code tool's list: the locals at `file` and `line` first, then the game's, the prelude's and clojure.core's (up to `limit`, 40). A `prefix` starting `pack:` gives the game's package addresses (`kind: address`) |
| `{cmd: ldtk-info, file: ldtk/world.ldtk}` / `{cmd: ldtk-import, file: ..., dry-run: true}` / `{cmd: ldtk-init, file: ...}` | LDtk projects to scenes, from the `ldtk-import` plugin, which you install: see [LDtk](ldtk.md#commands) |
| `{cmd: aseprite-info, file: aseprite/hero.json}` / `{cmd: aseprite-import, file: ..., dry-run: true}` | Aseprite sprite-sheet exports to an atlas and clips, from the `aseprite-import` plugin, which you install: see [Aseprite](aseprite.md#commands) |
| `{cmd: cart-publish, scene: letter, server: https://carts.example.org, private: true}` | pack it as `cart-pack` does (the same keys) and publish it to that shelf (the one in `carts/shelf.yaml` without `server`); replies with the cartridge and `published`: `url`, `shelf` (the address a player plays), `code`, `id`. See [Cartridges](cartridges.md#publishing-from-the-editor) |
| `{cmd: game-publish, server: https://shelf.example.org, category: game, private: false}` | pack the whole game as `gay bundle --out FILE.gay` does (unsigned) into `carts/game.gay` and publish it to that shelf, listed as `kind: game` with `category` (`game`, `app` or `tool`; default `game`) for launchers ([gay-shelf/1](shelf-format.md)); needs no open scene; replies like `cart-publish` |
| `{cmd: cart-pack, scene: letter, title: For Ann}` | pack a scene (the open one without `scene`) and what it uses as a cartridge, `carts/<name>.gay`, from the `cartridge` plugin; replies with its `path`, `files`, `size`, `hash` and `warnings`: see [Cartridges](cartridges.md#packing-one) |
| `{cmd: blender-info, file: blender/robot.blend}` / `{cmd: blender-import, file: ..., dry-run: true}` | Blender `.blend` files exported to glTF (`assets/<name>.glb`) by running Blender, from the `blender-import` plugin: see [Blender](blender.md#commands) |
| `{cmd: debug, break: [main.ys:92], run: 30}` | the debugger, as the Code tool's Debug tab: `break` puts breakpoints (`file:line`, or `{file, line}`), `unbreak` takes them off, `clear: true` takes all off, `run: n` plays n ticks (it stops at a breakpoint), `step: over` (`into`, `out`, `back`, `continue`, `pause`) moves through the paused tick, `value: s` (with `path: [player, pos]`) gives a local's whole value, `off: true` turns it off. They apply in that order. Replies `breakpoints`, `tick`, `value` and `debug`: `on`, `paused`, its `breakpoints` with `at` (the line each stops on: the next line with code for one on a comment or blank line, null when none follows) and the `stop` (`file`, `line`, `func`, `locals`, `stack`, `index` and `count` in the recording) |
| `{cmd: profile, ticks: 120}` | play that many ticks with the profiler on and reply `profile`, the rows by self time (`name`, `file`, `line`, `calls`, `total-ms`, `self-ms`; up to `limit`, 30), and `frames`, each of those ticks' times with a summary and the spikes ([performance.md, For agents](performance.md#for-agents)), and `memory`, the game's memory (state, heap and history bytes, the state's largest parts, a growth warning; [the keys](performance.md#for-agents-the-memory-section)). The Profile tab shows the rows. `view: flame` (`table`, `frames`, `memory`) shows that view of the Profile tab, for a `shot`. `report: true` also replies `report`, every function, the call tree, `frames` and `memory`, as `run --profile-out` writes it ([performance](performance.md#the-report-for-tools-and-agents)) |
| `{cmd: model-get}` | the Model tool's model as edited (`model`), what `model/check` finds wrong with it (`problems`, empty when every solid is closed and flat) and the pick (`selected`). Every `model-*` command replies these and picks the Model tool, so a `shot` after shows the model |
| `{cmd: model-new, name: crate}` / `{cmd: model-set, model: {name: crate, materials: {...}, solids: [...]}}` | start a box, as **New box** does (a free name without `name`); replace the model with one given as data ([the format](plugins/model.md#describing-a-model)). One undo step each |
| `{cmd: model-select, solid: 0, face: 4}` | pick a face, a point with `point: 6`, or an edge with `edge: [6, 7]`, two points next to each other on a face's outline (`solid` defaults to 0; all count from 0); with none, pick nothing |
| `{cmd: model-move, by: [0, 0.5, 0]}` | move the picked face, point or edge by `[x, y, z]` |
| `{cmd: model-move, solid: 1, by: [0, 0, 2]}` | move a whole solid, as a drag with **Whole** on does |
| `{cmd: model-turn, solid: 1, degrees: 90}` | turn a solid round a line through its middle: round y by a quarter without `degrees` and `axis` (`x`, `y` or `z`); `about: [x, y, z]` puts the line through another point |
| `{cmd: model-scale, factor: 0.5}` | scale the picked face about its middle, as **Scale** does; `solid: 1` scales that whole solid about the middle of its foot instead. `factor` is a number or `[x, y, z]` for the world's axes; `about: [x, y, z]` is the point that stays where it is |
| `{cmd: model-copy, solid: 1, by: [3, 0, 0]}` | add a copy of a solid, moved by `by` (beside it along x without it); the copy is the last solid and is picked |
| `{cmd: model-remove, solid: 1}` | take a solid out of the model; the solids after it count one down |
| `{cmd: model-add, name: chair, at: [2, 0, 0]}` | add the solids of `models/chair.yaml` with its origin at `at` (beside what is there along x without it), as **Add** does; the reply's `solid` is the number of the first one added |
| `{cmd: model-face, do: flip}` | `delete`, `flip`, `double` or `single` the picked face |
| `{cmd: model-shape, shape: rect, from: [0, 0], to: [2, 1], height: 1}` | add a solid from an outline, as **Draw** does: `rect` (`from`, `to`), `circle` (`centre`, `radius`, `sides`, 24 without it) or `poly` (`points`), each point `[a, b]` on the plane drawn on: the ground, where it is `[x, z]`, or the face `face` of `solid`. `height` pushes it out of the plane (into it when negative; 1 on the ground and 0.25 on a face without it); `material` and `smooth` as the solid's faces take them. The far face is picked after. On a face, `[a, b]` counts along the plane's own two axes from the point of the plane nearest the world's origin (`model-face-plane` in the [model plugin](plugins/model.md)): `[x, y]` on a wall that faces +z, `[y, z]` on one that faces +x |
| `{cmd: model-cut, solid: 0, face: 4, from: [-1, 2, 0], to: [1, 2, 0]}` | cut a face in two along the line between two points `[x, y, z]` of its outline, as **Cut** does. The first piece keeps the face's number and is picked; the second is the solid's last face |
| `{cmd: model-fill, solid: 0}` | put a face on every opening of a solid, as **Fill** does; of every solid without `solid`. Fails when nothing is open |
| `{cmd: model-pocket, solid: 0, face: 4, shape: rect, from: [0.5, 1], to: [1.5, 2], depth: 0.25}` | push an outline into a face, as **In** and **Through** do: a pocket `depth` deep (0.25 without it) whose floor is picked, or with `through: true` a hole out through the face behind. The outline may go over the face's edge; its middle must lie on the face. The outline is `model-shape`'s, on the face's plane |
| `{cmd: model-shell, solid: 0, thickness: 0.25}` | hollow a solid into walls `thickness` thick, as **Shell** does |
| `{cmd: model-join, solid: 1, with: 0}` | join two solids where a face of one lies on a face of the other, as **Join** does, and tidy the result; without `with`, the first solid it touches. The joined solid takes the lower number and later solids move up one |
| `{cmd: model-boolean, solid: 0, with: 1, op: subtract}` | put two closed solids together where they go through each other: `union`, `subtract` (`with` taken away from `solid`) or `intersect`. Both go and the result takes the place of `solid`; more parts go to the end of the model, and the reply's `solids` are the numbers of all. The inside of a cut has the materials of `with`. It fails and changes nothing when they don't touch or nothing would be left |
| `{cmd: model-hole, do: list}` | the holes that can still be moved, as **Hole** picks them: the reply's `holes` are `[{solid, hole, from, to, faces}]`, the box of what each cut out and the way it looks out |
| `{cmd: model-hole, solid: 0, hole: 1, do: move, by: [0.5, 0, 0]}` | slide a hole along its wall; the part of `by` that goes into the wall makes it deeper. `do: copy` cuts a second one, moved by `by` or beside it, and `do: delete` closes the wall. It fails and changes nothing when the hole would be off the solid or cut it in two |
| `{cmd: model-tidy, solid: 0}` | make faces in one plane one and drop needless points, as **Tidy** does; without `solid`, in every solid |
| `{cmd: model-material, name: brick, texture: bricks, size: 2}` | add a material or change its image (`assets/bricks.png`), size and colour (`color: '#d9772f'`, any six hex digits; `color: null` takes it away), as the **Materials** fields do; `remove: true` takes away one no face has |
| `{cmd: model-assign, material: brick, solid: 0, face: 4}` | give a face a material, as **To face** does; without `face`, every face of the solid, as **To solid** does. A material the model lacks is added |
| `{cmd: model-paint, face: 4, points: [[0, 2, 0], [0.5, 2, 0.5]], color: '#c62828', size: 0.2}` | paint a stroke through points of a face, as dragging the brush in **Paint** does; `erase: true` rubs out. `model-save` then writes the image too, which needs the renderer: take a `shot` first in a run without a window |
| `{cmd: model-stamp, face: 0, at: [0, 1, 1], sheet: tiles, region: gem, width: 1}` | stamp a region of a sheet on a face as paint, as clicking with **Stamp** does: `at` is the picture's centre, a point of the face; `width` is in units (1 without it), `turn` a number of quarter turns. It fails for a sheet with no `assets/<sheet>.atlas.json` or a region that file doesn't name |
| `{cmd: model-save}` | write `models/<name>.yaml` and the meshes in `assets/`, as **Save** does (replies once the model's file is written, with `path`) |
| `{cmd: path-add, id: patrol, at: [120, 40]}` | add a node to an entity's path (the Path tool's click), at the end or before `index`; `at` is a world point, `local` one in the entity's own space; `in` and `out` are handles (`[dx, dy]`, local). An entity without a path gets one. `{cmd: path-move, id, node: 1, at: [130, 40]}` moves node 1 (counted from 0) or changes its `in`/`out`, `{cmd: path-remove, id, node}` removes it, `{cmd: path-close, id, closed: true}` closes the path (3 nodes or more). Each replies the entity, its `path` and `length` in the world, and selects the node, so a `shot` after shows its handles. See [Path tool](#path-tool) |
| `{cmd: graph-get}` / `{cmd: graph-get, graph: hero}` | the animation state graphs in `animations/`: each one's `name`, `path`, `states` and `problems`; for one graph also its `data`, its arrows (`edges`, `{from, to, label}`, `from: '*'` for any state) and, while playing with an entity that plays it selected, `live`: its `state`, `t`, `weights` by state and `layers`. See [Graphs](#graphs) |
| `{cmd: graph-bake, graph: hero}` | write the clip lengths of a mesh into the graph's `lengths:` line, from a mesh pick: the mesh of an entity in the open scene that plays the graph, or `mesh: robot`. Replies the `lengths`, the clips `baked` and those still `missing` a length |
| `{cmd: commands}` | every command's `name` as `commands`, with the `about` and `params` its plugin gives it ([plugins](plugins.md#editor-tools)) |
| `{cmd: shot, out: FILE.png, size: [w, h]}` | render the editor window (default 1200x720) to a PNG; it waits for the hosted game to catch up first. Needs a GPU, or lavapipe as in the cloud containers |

The `anim-*` commands edit timeline clips (`animations/<name>.yaml`, see
[Animation](animation.md#4-authoring-from-an-agent-or-a-script)) as the
Timeline panel does. Each one takes `clip`, the clip's name; left out, it is
the clip the panel shows (the one the last anim command used). Each replies
with the clip as edited (`anim`), `clip-dirty` (it has unsaved changes) and
`problems` (what [`tl-check`](prelude/timeline.md#functions) finds wrong in
it). A change that would make something in the clip wrong (a path that can't
animate, an unknown ease, a key past the clip's length) is refused, and the
clip stays as it was. Clips are written only by `anim-save`; a run that ends
with unsaved clips names them on stderr.

The input commands edit `input.yaml` as the Input tool does. Each replies
with the file as edited (`input`), `input-dirty` (it has unsaved changes) and
`conflicts` (keys on more than one action, as `{key: [action, ...]}`). Nothing
is written until `input-save`; `scenes` lists `input.yaml` under `unsaved` until
then. The game in the view gets the edited file at once, so a `shot` after
shows its effect.

The `tileset-*` commands work the same way on `tilesets/<name>.yaml`: each
reply has the tileset as edited (`data`), `tileset-dirty`, its `terrains` and
its `problems`, and a run that ends with unsaved tilesets names them on
stderr. Saving writes only what changed, as for scenes. For example, to drop the maze grass's second
full tile, paint a field, check its edges and keep both files:

```bash
gay edit examples/games/maze --cmd '[{cmd: tileset-set, path: terrains.grass.tiles.full, value: [[6, 6]]},
  {cmd: paint, layer: ground, rect: [[1, 12], [5, 14]], tile: grass}, {cmd: tileset-get, layer: ground},
  {cmd: tool, tool: tiles}, {cmd: shot, out: out/grass.png}, {cmd: tileset-save}, {cmd: save}]'
```

## Working on the editor

```bash
gay edit examples/games/tumble --editor editor
```

runs the editor from the `editor/` folder instead of the built-in copy, so
saving one of its files hot reloads it like any game.

The editor can edit itself:

```bash
gay edit editor --editor editor
```

opens `editor/` as the game. The inner editor runs as a preview (it has no folder or game of its own
there), and the Code tool edits its files; the outer editor, run from the same folder, hot reloads
each save too and keeps its state. This is desktop only: the browser editor edits
`examples/games/<name>/`. The code is split over `editor/src/*.ys`, loaded in name order before
`main.ys`:

| File | What it does |
|---|---|
| `10-doc.ys` | Pure edits on the scene data: set, add, duplicate, delete, rename. |
| `20-files.ys` | The scene list, open, save, prefabs, and keeping the hosted game in step. |
| `24-icons.ys` | The toolbar's icons (Lucide, sampled to polylines). |
| `25-tools.ys` | Tools: the hooks a tool may define (below). |
| `26-ui.ys` | The colour tokens, icon buttons, panel fold/pin/lock and pane sizes. |
| `30-panels.ys` | Toolbar, lists, inspector (and its filter), splitters, status bar. |
| `32-script.ys` | The Inspector's Script section and Listens rows, and the `scripts` and `check-scripts` commands. |
| `33-looks-list.ys` | An entity with several looks: the Looks row, and the look rows on the picked one. |
| `33-script-shapes.ys` | Script props with `show`, drawn in the 2D view. |
| `35-live.ys` | The Inspector while playing: the game's values, edits and Keep written back to the scene (and the `play` and `live-keep` commands). |
| `38-dock.ys` | The dock under the view: Console, Log and plugin tabs (and the `dock` command). |
| `40-view.ys` | The viewport: camera, select, drag, markers. |
| `50-layers.ys` | The scene's layers: the Tiles tool's Settings form and the `layer-*` commands. |
| `50-terrain.ys` | Tilesets (read, edited by `tileset-*`, saved) and the Tiles tool's terrain brush. |
| `50-tiles.ys` | The Tiles tool: paint tilemap layers, preview paths. |
| `51-physics-trace.ys` | Tracing a sprite's alpha into convex collider parts (Trace sprite, `trace-collider`). |
| `51-physics.ys` | The physics tool in 2D: colliders, joints, one-way platforms. |
| `41-scene3d.ys` | The Scene section of a 3D scene: sun, sky and fog. |
| `52-3d.ys` | The 3D tool: orbit camera, grid, move/rotate/scale gizmos, the View row (cut above y, full bright). |
| `52-3d-lights.ys` | Point lights in the 3D view: bulbs and range rings. |
| `52-3d-cameras.ys` | Camera entities in the 3D view: frustums, the live camera, Set from view, Look through and the inspector's camera rows. |
| `52-3d-pick.ys` | What the mouse ray meets in the 3D view: each mesh's bounds and triangles (asked of the engine once per mesh file), for clicks, hover and Assets drops. |
| `53-assets.ys` | The Assets tool: the asset browser and prefab editing. |
| `53-assets-mesh.ys` | The Assets tool's pictures of meshes. |
| `53-assets-slice.ys` | The Assets tool's sprite sheet slicer (and the `slice` command's helpers). |
| `53-assets-terrain.ys` | The Assets tool's terrain setup (and the `terrain-bits` command's helpers). |
| `53-assets-override.ys` | The Assets tool's Override: a plugin's file copied into the game and mapped in config()'s `assets: override:`. |
| `53-prefabs.ys` | Prefab files: made with children, written over, unpacked, renamed, deleted (and the `prefab-*` commands). |
| `54-code.ys` | The Code tool: the game's files in tabs (YAMLScript saved and hot reloaded), and its file tree. |
| `55-code-intel.ys` | The Code tool's problems, completions, signatures and go to definition (and the `lint`, `def-of` and `complete` commands' requests). |
| `56-input.ys` | The Input tool: `input.yaml`'s actions and keys (and the `input-*`, `bind` and `unbind` commands). |
| `58-console.ys` | The Code tool's Console (YS run in the game: `host-eval`) and Log (`host-logs-of`) tabs. |
| `57-debug.ys` | The Code tool's Debug and Profile tabs (and the `debug` and `profile` commands). |
| `59-physics3d.ys` | The physics tool in 3D: wireframes, colliders from meshes, joints, the preview. |
| `5x-<tool>.ys` | One file per tool. |

### Writing a tool

A tool decides what a click in the view does and what the right panel shows;
the toolbar's **Tool** menu (there once a tool besides Select exists) picks
one. A tool `t` is a file `editor/src/5x-t.ys`, its name in `ED-TOOLS`
(`25-tools.ys`), and any of these functions; whatever it leaves out stays as
the Select tool has it:

| Hook | Returns | What for |
|---|---|---|
| `ed-t-panel(ui s r)` | ui | The right panel, in place of the inspector. |
| `ed-t-edits(s ui in lay)` | `[s fx]` | Read its widgets after the frame, every update. |
| `ed-t-view-input(s ui r in)` | `[s fx]` | The mouse in edit mode, in place of select and drag. Pan and zoom stay the editor's. It runs wherever the mouse is (a drag may leave the view); `ed-in-view?(ui r m)` says whether `m` is over the view and not under a popup. |
| `ed-t-camera?(s)` | bool | false hands the right and middle buttons and the wheel to `view-input` too (an orbit camera). |
| `ed-t-overlay(s r)` | draw commands | Drawn over the view, after the entity markers. |
| `ed-t-markers?(s)` | bool | false hides the entity markers. |
| `ed-t-viewport(s r)` | map | Options merged into the view's `host-viewport` (`camera3d`, `camera`). |
| `ed-t-layout(s lay)` | layout | Changes the window's layout (`view`, `left`, `right`, ...), as the Code tool does to make room. |
| `ed-t-take-back(s redo)` | s or nil | Undo (redo when `redo` is true) the tool's own edits, for ctrl+z and the toolbar's Undo and Redo; nil when it has nothing to take back, and the scene's undo runs. |
| `ed-t-agent-step(s0 s call)` | s | An agent at the [open window](mcp.md#in-the-editor-window-you-have-open) ran a command that took `s0` to `s`: joins it with what the same `call` did before, so that `take-back` takes one step for all of it. |
| `ed-t-agent-back(s redo)` | s or nil | Undo for that agent: takes back a step only when the agent made it and nothing came after. |
| `ed-t-ticking?(s)` | bool | true keeps the editor updating 60 times a second while not playing (a preview that animates). |

A tool keeps its own state in `s.tools.t` (`ed-tool-state(s)`,
`ed-tool-set(s st)`) and changes the scene with `ed-edit(s doc label
merge-key)`: one undo step, joined with the next ones that have the same
merge key until the mouse is let go. `ed-to-game(s r [x y])` and
`ed-from-game(s r [x y])` convert between the window and the game's canvas.
`editor/tests/tools.ys` shows each hook on a test tool.

A tool can also live outside `editor/src`, as a [plugin](plugins.md#editor-tools): a folder
`editor/plugins/t/` whose files define the hooks for `t`. It needs no entry in `ED-TOOLS`; the
toolbar shows it after the built-in tools (`ed-tools()`), with the icon its `plugin.yaml` names
(`editor: {icon: ruler, tip: "Ruler - measure distances"}`, an icon from `editor/src/24-icons.ys`).
`editor/plugins/ruler/` is the example.

A plugin `p` can add [commands](#commands-for-agents-and-scripts) too:
`ed-p-cmds()` returns a map like `ED-CMDS` (`90-cmd.ys`), `{name [f need]}`,
where `f(s c)` returns `[s effects]` with a `cmd-reply` effect
(`ed-cmd-ok`, `ed-cmd-fail`). A command that needs several rounds of file
answers puts `{"plugin" p ...}` in `s.cmd-wait`; `ed-p-cmd-step(s in)` then
runs on each update until it replies and takes `cmd-wait` off.
`editor/plugins/blender-import/91-blender-cmd.ys` does this. For work that goes on
whichever tool is picked, a plugin defines `ed-p-update(s in)` -> `[s effects]`
(`25-tools.ys`), which runs on every update after the command; the same
plugin's panel uses it to run imports and its Watch.

## In the browser

```bash
python3 web/serve.py   # then open http://localhost:8000/web/edit.html#tumble
```

`web/edit.html#<game>` is the browser studio: the same editor, as a whole page, on
`examples/games/<game>/`, the editor in one ysc instance and the game in a second (see
[host](prelude/host.md)), with every tool, the Code tool, Console and Log included. Under
`serve.py`, Save writes the game's files through its `/fs/` endpoints. On a static host
(the website's `/repl/`, which `web/build-artifact.sh --site` makes with `edit.html` as its
`index.html`) saves stay in the browser (IndexedDB), and come back after a reload.

The toolbar's **Games** button (only in the studio) opens a dialog with the games the site
has (`games.json`) and your copies of them:
- **Open** (or a double click) opens the chosen game in place of this one: the page
  reloads with `#<name>`, `#copy/<id>` or `#url:<folder URL>`. With unsaved changes it
  asks you to save first.
- **Make a copy** keeps a copy of the open game, with its saved edits, in this browser,
  and opens it. A copy runs on its game's folder with edits of its own.
- **Open URL** opens any game folder served with `files.json` or `sources.json`
  (another site must allow it: CORS).
- **Download zip** downloads the open game's files, with its saved edits, as a zip.
  **Open zip...** opens a zip, `.gay` or `.tgz` of a game's folder as a copy of its own.
- **Remove copy** forgets the chosen copy and its edits.

The editor asks the page for these with `to-host` messages (`{"studio" "open" "ref" ..}`, `"copy"`,
`"remove-copy"`, `"download-zip"`, `"open-zip"`), and the page answers in `input.from-host`
(`{"studio" "note" "text" ..}`, `{"studio" "copies" ..}`): see `editor/src/27-studio.ys` and
`web/edit.js`. `env.edit.studio` has the list.

A page sends the editor
[commands](#commands-for-agents-and-scripts) with `game.command({cmd: ...})`, which resolves
with the command's reply.

## Limits

- Saving a timeline clip drops the comments in its file, as saving a scene
  does. The Timeline's Curves graph shows one track at a time.
- Only a prefab's rotation, scale, colour and tags are fields. The rest changes on an
  unpacked instance saved over it, or in `prefabs/*.yaml` by hand (a running game picks
  the change up).
- Paths are 2D: the Path tool draws on the 2D view only.
- The Input tool doesn't place on-screen touch controls (`touch:`): it keeps them as they are.
- Several agents (or an agent and a person) editing the same scene file in separate editors
  still overwrite each other on save: each one saves its own copy.

## Tests

`gay test editor` runs the editor's own tests (`editor/tests/`), headless: they drive the panels
and the commands as a person and an agent would. `editor/tests/tools.ys` checks each tool hook,
and the editor plugins' tools and commands have tests there too (`cartridge.ys`,
`blender-import.ys`).
