# The prelude, by task

Every game gets the prelude: about 1,600 functions in 50 files, loaded before `main.ys`
with no `require`. It's big enough that writing your own helper is often quicker than
finding the one that exists. Most of the example games did that at least once, with toasts,
undo, clocks, rect tests and steering. Look here first. For each name's arguments, run
`gay doc` (a searchable HTML reference) or hover the name in the editor or your LSP
client.

## I want to...

### Game state and flow

| ... | Use | Module |
| --- | --- | --- |
| return effects (sounds, saves, logs) with the new state | `fx(state effect...)`, and `fx` again on its result to add more | [core](core.md) |
| take an `fx` result apart into `[state effects]` | `fx-split` | [core](core.md) |
| switch screens (title, play, game over) | `scene-go`, `scene-update`, `scene-view` | [scene](scene.md) |
| push a pause menu over the game and pop back | `scene-push`, `scene-pop` | [scene](scene.md) |
| fade between screens | `scene-fade-to`, `scene-fade-pop` | [scene](scene.md) |
| keep a state machine (idle, run, jump) as data | `fsm-new`, `fsm-send`, `fsm-tick`, `fsm-in?` | [fsm](fsm.md) |
| queue named events and handle them in one place | `emit`, `events-run` | [events](events.md) |
| give an entity a script with props and hooks | `defscript`, `scripts-step`, `scripts-draw` | [script](script.md) |
| let entities hear each other's events (a door and its lamps) | `listens`, `scripts-deliver`, `listen` | [script](script.md#events-between-entities) |
| write `update` as named stages | `tick-stages`, `tick-run`, `tick-after` | [script](script.md#the-tick-pipeline) |
| run steps that wait across ticks (a cutscene, "wait 2 s, then...") | `task-seq`, `task-wait`, `task-run`, `tasks-step` | [task](task.md) |
| count down, repeat, or limit how often something happens | `timer-start`, `timer-every`, `timers-tick`, `cooldown-try` | [timer](timer.md) |
| allow a jump a few ticks after leaving a ledge (coyote time) | `grace-tick`, `grace?` | [timer](timer.md) |
| save and load the game | `save-game`, `load-save`, `saved-data` | [save](save.md) |
| read files the game ships in `data/` | `game-data` | [save](save.md) |
| list, read and write files | `fs-*` | [fs](fs.md) |
| turn data into JSON or YAML text and back | `json/load`, `json/dump`, `yaml/load`, `yaml/dump` | [core](core.md) |

### Input

| ... | Use | Module |
| --- | --- | --- |
| name what the player does ("jump"), not which key | `action-held?`, `action-pressed?`, `input-actions` | [input](input.md) |
| move with keys, a stick or touch as one vector | `input-vec`, `input-axis`, `input-move` | [input](input.md) |
| accept a press a few ticks early (jump buffer) | `action-buffered?`, `action-consume` | [input](input.md) |
| detect a combo (down, forward, punch) | `input-combo?` | [input](input.md) |
| let the player rebind keys | `rebind`, `bind-key`, `ui-rebind-list` | [input](input.md#rebinding-menus) |
| show "press Z" with the player's own key | `key-label` | [input](input.md) |
| read typed text, paste, copy | `typed-text`, `type-into`, `input-paste`, `input-copy` | [input](input.md) |
| on-screen touch buttons and sticks | `touch-controls-view`, `touch-control-at` | [input](input.md) |
| double clicks, the wheel, mouse movement | `input-double-click?`, `mouse-wheel`, `mouse-delta` | [input](input.md) |
| know what was clicked in the view | `pick-mouse`, `pick-at`, `picked-top` | [pick](pick.md) |

### Numbers, randomness and text

| ... | Use | Module |
| --- | --- | --- |
| clamp, lerp, wrap, remap | `clamp`, `lerp`, `wrap`, `remap`, `approach` | [core](core.md), [math](math.md) |
| 2D vectors | `v-add`, `v-sub`, `v-scale`, `v-len`, `v-norm`, `v-dist`, `v-rotate` | [math](math.md), [geom](geom.md) |
| the same results on every machine (online games) | `det-sin`, `det-cos`, `det-atan2`, `det-pow` | [det](det.md) |
| a random number, die, pick or shuffle | `roll`, `roll-int`, `roll-pick`, `roll-shuffle`, `roll-weighted` | [core](core.md), [rng](rng.md) |
| a random roll with no state to pass along (a crit per hit) | `roll-at`, `roll-at?` | [rng](rng.md) |
| randomness that doesn't disturb gameplay rolls | `roll-on` | [rng](rng.md) |
| draw without repeats until the bag is empty | `bag-draw` | [rng](rng.md) |
| smooth random values (terrain, wind, wobble) | `noise2`, `noise-fbm`, `noise-grid` | [noise](noise.md) |
| a timer as `1:05.3`, a score as `1.2M`, `3rd`, `+5` | `fmt-time`, `fmt-compact`, `fmt-ordinal`, `fmt-signed` | [fmt](fmt.md) |
| find, update or remove items in a list | `find-index`, `find-first`, `update-where`, `remove-where`, `sum-by`, `min-by` | [coll](coll.md) |
| measure and wrap text | `text-width`, `text-wrap` | [text](text.md) |
| coloured and styled text (`[b]`, `[color]`) | `rich-text`, `rich-layout` | [rich](rich.md) |
| translate the game | `tr`, string tables in `lang/` | [lang](lang.md) |
| fill text or HTML from `{{ }}` templates | `template/render` (config `requires: [template]`) | [docs/plugins/template.md](../plugins/template.md) |
| write HTML as YAML data (Pug-style), escaped | `html/string`, `html/render` (config `requires: [html]`) | [docs/plugins/html.md](../plugins/html.md) |
| mix, lighten or convert colours | `color-mix`, `color-lighten`, `color-darken`, `hsl` | [color](color.md) |

### Movement, collision and space

| ... | Use | Module |
| --- | --- | --- |
| does a point hit a rect or circle; do two rects overlap | `point-in-rect?`, `point-in-circle?`, `circle-rect-hit?`, `hit?` | [collide](collide.md), [core](core.md) |
| segments, rays and polygons | `seg-hit`, `ray-rect`, `ray-circle`, `point-in-poly?`, `polys-hit?` | [geom](geom.md) |
| move toward a point at a set speed | `v-approach`, `approach` | [move](move.md), [math](math.md) |
| follow smoothly, or spring back | `smooth-damp`, `spring-step` (and `v-` forms) | [move](move.md) |
| turn toward an angle | `angle-approach`, `angle-to`, `angle-diff` | [move](move.md) |
| reach for a point with an arm, a leg or a tail (inverse kinematics) | `scene-ik`, `ik-two-bone`, `ik-two-bone-3d`, `ik-chain` | [ik](ik.md) |
| lay a 3D model along a bone, a rope or a barrel | `m4-along` | [3d](3d.md) |
| chase, flee, arrive, keep apart, wander | `steer-seek`, `steer-flee`, `steer-arrive`, `steer-separate`, `steer-wander` | [move](move.md) |
| move along a curve or a path by distance | `curve-*` | [curve](curve.md) |
| rigid bodies and a platformer character | `phys-*` | [physics](physics.md) |
| a 2D camera that follows, stays in bounds and shakes | `camera-step`, `camera-shake`, `camera-mouse` | [camera](camera.md) |
| pan and zoom a canvas, map or editor with the mouse | `camera-pan-zoom`, `camera-zoom-at` | [camera](camera.md#pan-and-zoom) |
| a 3D camera, vectors and collision | `cam3`, `v3-*` | [3d](3d.md) |

### Grids, tiles and paths

| ... | Use | Module |
| --- | --- | --- |
| a grid of cells: neighbours, flood fill, regions | `grid-new`, `grid-get`, `grid-neighbors`, `grid-flood`, `grid-regions` | [grid](grid.md) |
| match-3 runs, falling blocks, rotating pieces | `grid-runs`, `grid-drop`, `grid-rotate` | [grid](grid.md) |
| field of view on a grid | `grid-fov` | [grid](grid.md) |
| tilemaps with solid tiles | `tilemap-*` | [tilemap](tilemap.md) |
| physics bodies for a tilemap's solid tiles | `tilemap-colliders` | [tilemap](tilemap.md#physics-bodies-for-the-solid-tiles) |
| autotiling (edges and corners from terrain names) | `terrain-*` | [terrain](terrain.md) |
| a path, a flow field, a waypoint graph | `tilemap-path`, `path-*`, `graph-path` | [tilemap](tilemap.md) (and path) |
| fast paths and flow fields for many units | `nav-*` (config `requires: [nav]`) | [docs/pathfinding.md](../pathfinding.md) |
| check data you didn't write (a save, a data file, a message) has the shape you expect | `schema/check`, `schema/fill` (config `requires: [schema]`) | [docs/schema.md](../schema.md) |
| a link or a save in a picture that a phone or the game reads | `qr/encode`, `qr/read` (config `requires: [qr]`) | [docs/qr.md](../qr.md) |
| players share what they made as files | `creation/pack`, `creation/open` (config `requires: [creation]`) | [docs/creation.md](../creation.md) |
| who is near whom, for many entities | `spatial/grid`, `spatial/near` (config `requires: [spatial]`) | [docs/spatial.md](../spatial.md) |
| keep a crowd apart and move units along flow fields | `spatial/separate` (spatial), `nav/move` (nav) | [docs/spatial.md](../spatial.md#keeping-a-crowd-apart), [docs/pathfinding.md](../pathfinding.md) |
| hex grids | `hex-*` (config `requires: [hex]`) | [docs/plugins/hex.md](../plugins/hex.md) |
| pixel art editor | `pixel-*` (config `requires: [pixel]`) | [docs/plugins/pixel.md](../plugins/pixel.md) |
| sound effects as data, and their editor | `sfx-*` (config `requires: [sfx, synth]`) | [docs/plugins/sfx.md](../plugins/sfx.md) |
| generated caves, rooms and scattered points | `procgen-*` (config `requires: [procgen]`) | [docs/plugins/procgen.md](../plugins/procgen.md) |
| which clip plays when, with crossfades (animation state machines) | `ag-*` (config `requires: [anim-graph]`) | [docs/plugins/anim-graph.md](../plugins/anim-graph.md) |
| tools for the AI agents that play the game | `agent-*` (config `requires: [agent]`) | [docs/plugins/agent.md](../plugins/agent.md) |
| several players on one computer, each with their own actions | `couch/*` (config `requires: [couch]`) | [docs/plugins/couch.md](../plugins/couch.md) |
| news from outside the running game: a script, a shortcut of the desktop | `inbox/*` (config `requires: [inbox]`) | [docs/plugins/inbox.md](../plugins/inbox.md) |
| name a drawn stroke (a sigil, a swipe) | `gesture-*` (config `requires: [gesture]`) | [docs/plugins/gesture.md](../plugins/gesture.md) |
| a big world made and dropped chunk by chunk around the player | `chunk-*` (config `requires: [chunk]`) | [docs/plugins/chunk.md](../plugins/chunk.md) |
| rooms, stairs and pillars as solids of flat faces, with meshes, collision and a `.glb` export | `model-*` (config `requires: [model]`) | [docs/plugins/model.md](../plugins/model.md) |
| smooth 2D shapes (signed distance fields) and hit tests on them | `sdf-*` (config `requires: [sdf]`) | [docs/plugins/sdf.md](../plugins/sdf.md) |
| keep the signed worlds a hub hosts up to date while the player is in them | `wu-*` (config `requires: [world-update]`) | [docs/plugins/world-update.md](../plugins/world-update.md) |
| boxes, overlaps and the mouse across a game's windows on the desktop | `window-*` (config `requires: [windows]`) | [docs/plugins/windows.md](../plugins/windows.md) |
| cel-shaded (anime) 3D models with outlines | `toon/mesh`, `toon-*` shaders (config `requires: [toon]`) | [docs/plugins/toon.md](../plugins/toon.md) |
| effects over a 3D picture: darker corners (ambient occlusion), light shafts, bloom, tone mapping, smooth edges (anti-aliasing), the game's own between them | `postfx/*` (config `requires: [postfx]`) | [docs/plugins/postfx.md](../plugins/postfx.md) |
| a sky, sunlight and distance haze worked out from where the sun stands, with sunsets and stars | `atmosphere/*` (config `requires: [atmosphere]`) | [docs/plugins/atmosphere.md](../plugins/atmosphere.md) |
| trailers and films of a game from a recorded run: shots, slow motion, moving type | `film-*` (config `requires: [film]`) | [docs/plugins/film.md](../plugins/film.md) |
| VRM avatars: expressions, borrowed clips, look-at, spring bones | `vrm/avatar`, `vrm/face`, `vrm/retarget`, `vrm/toon`, `vrm/look`, `vrm/spring-step` (config `requires: [vrm]`) | [docs/plugins/vrm.md](../plugins/vrm.md) |

### Looks and feel

| ... | Use | Module |
| --- | --- | --- |
| frame animation from an atlas | `anim-play`, `anim-step`, `anim-frame` | [sprite](sprite.md) |
| keyframe clips on an entity's fields | `tl-*` | [timeline](timeline.md) |
| tween a value or a field in one line | `tween-to`, `tween-seq`, `tweens-step` | [tween](tween.md) |
| easing curves | `ease`, `ease-out-quad`, ... | [ease](ease.md) |
| screen shake, flash, hitstop, slow motion | `juice-shake`, `juice-flash`, `juice-hitstop`, `juice-slowmo` | [juice](juice.md) |
| particles kept in the state | `particle-emitter`, `particle-step`, `particle-view` | [particle](particle.md) |
| particle systems from `particles/*.yaml` | `{particles ...}` draw command | [particle-file](particle-file.md) |
| an effect (particles, sound, shake) fired as one thing | `vfx-play` | [vfx](vfx.md), [docs/vfx.md](../vfx.md) |
| a custom fragment shader, with helpers and loops, and a vertex part for meshes | `defshader`, `defshader-fn`, `defshader-vertex` | [README](../drawing.md#shaders-defshader) |
| play sounds, voices and music | `play-sound`, `sound-*` | [sound](sound.md) |

### Menus, HUDs and tools

| ... | Use | Module |
| --- | --- | --- |
| buttons, sliders, toggles, menus | `ui-begin`, `ui-button`, `ui-slider`, `ui-toggle`, `ui-menu` | [ui](ui.md) |
| text fields, number fields, colour pickers, a text area | `ui-text-field`, `ui-number`, `ui-color`, `ui-text-area` | [ui](ui.md), [ui-fields](ui-fields.md) |
| syntax colours in a text area | `ui-syntax-spans`, `ui-syntax-dark`, `ui-syntax-light` | [ui-code](ui-code.md) |
| panes, panels, tabs, scroll views | `ui-split`, `ui-panel`, `ui-tabs`, `ui-scroll-begin` | [ui-layout](ui-layout.md) |
| a page or dialog that sizes itself to its text | `ui-layout` | [ui-measure](ui-measure.md) |
| lists, trees, drag and drop, popups, context menus | `ui-list`, `ui-tree`, `ui-drag-start`, `ui-context-menu`, `ui-modal` | [ui-lists](ui-lists.md) |
| a message that shows for a few seconds | `ui-toast`, `ui-toasts` | [ui-lists](ui-lists.md) |
| undo and redo | `undo-new`, `undo-do`, `undo-undo`, `undo-redo` | [ui-lists](ui-lists.md) |
| keyboard shortcuts with their labels | `ui-shortcuts`, `ui-shortcut-text` | [ui-lists](ui-lists.md) |
| tooltips | `ui-tooltip` | [ui-lists](ui-lists.md) |
| terminal-style screens | `tui` (config `requires: [tui]`) | [docs/tui.md](../tui.md) |
| tables from CSV, filters, statistics | `table-*` (config `requires: [table]`) | [docs/table.md](../table.md) |
| Markdown | `md-*` (config `requires: [markdown]`) | [docs/markdown.md](../markdown.md) |
| dialogue from Yarn scripts | `dlg-*` (config `requires: [yarn]`) | [docs/plugins/yarn.md](../plugins/yarn.md) |

### Online and the outside world

| ... | Use | Module |
| --- | --- | --- |
| online multiplayer (lockstep or rollback) | `net-*` | [net](net.md), [docs/multiplayer.md](../multiplayer.md) |
| a room browser on the relay | `lobby-*` | [lobby](lobby.md) |
| GET and POST JSON to your backend | `http-get`, `http-post` | [http](http.md) |
| read the machine through a plugin's source (`/proc`, a device, a command) | `source-call`, `source-open` | [source](source.md) |
| run another game inside this one | `host-open` | [host](host.md) |

### Tests

| ... | Use | Docs |
| --- | --- | --- |
| run `update` in a test, with input | `test-input`, `test-step`, `test-run` | [docs/testing.md](../testing.md) |
| check the effects an update asks for | `test-update`, `test-effects` | [docs/testing.md](../testing.md) |
| compare values | `expect`, `near`, `truthy`, `check` | [docs/testing.md](../testing.md) |

## Every module

[core](core.md) · [coll](coll.md) · [math](math.md) · [det](det.md) · [ease](ease.md) ·
[fmt](fmt.md) · [collide](collide.md) · [geom](geom.md) · [curve](curve.md) · [rng](rng.md) ·
[noise](noise.md) · [move](move.md) · [input](input.md) · [pick](pick.md) ·
[physics](physics.md) · [timer](timer.md) · [events](events.md) · [fsm](fsm.md) ·
[scene](scene.md) · [script](script.md) · [ik](ik.md) · [color](color.md) · [particle](particle.md) ·
[particle-file](particle-file.md) · [juice](juice.md) · [grid](grid.md) ·
[tilemap](tilemap.md) (and path) · [terrain](terrain.md) · [3d](3d.md) ·
[sprite](sprite.md) · [timeline](timeline.md) · [camera](camera.md) · [tween](tween.md) ·
[text](text.md) · [lang](lang.md) · [rich](rich.md) · [ui](ui.md) ·
[ui-fields](ui-fields.md) · [ui-code](ui-code.md) · [ui-layout](ui-layout.md) · [ui-lists](ui-lists.md) ·
[ui-measure](ui-measure.md) ·
[save](save.md) · [task](task.md) · [sound](sound.md) ·
[vfx](vfx.md) · [net](net.md) · [lobby](lobby.md) · [fs](fs.md) · [host](host.md) ·
[http](http.md) · [source](source.md)

A name of your own that matches a prelude name replaces it everywhere, the prelude's own
uses included. `gay lint` warns about that (`shadow-prelude`), and so do `run` and `test`.
