# Sample games

- **`examples/games/delve`**: a turn-based dungeon crawl with sound effects and looping music
  (M turns the music off, V lowers the volume; both are saved). Levels are written as YAML text blocks.
  `config()` sets `tick-rate: 0`, so `update` runs once per key press.
  `examples/games/delve/demo.jsonl` is a recorded playthrough:
  `gay replay examples/games/delve examples/games/delve/demo.jsonl`. An AI agent can play it with
  [`gay mcp`](mcp.md): it has a `go-to` tool ([agent](plugins/agent.md)) and a skill for checking levels.
- **`examples/games/pong`**: real-time at 60 ticks/s, with a computer-controlled opponent, or a second
  player online (`--net`). Its sounds pan to the side they come from.
- **`examples/games/sprites`**: a sprite sheet with named regions, a run animation, flipping and a
  pivot, and one HD image drawn with `filter: nearest` and `filter: linear` side by side.
- **`examples/games/easel`**: a [canvas](drawing.md#canvases). Paint a 16x16 picture with the mouse;
  the view draws it into a canvas image that shows as a big sprite, as a tilemap's sheet and as a
  turning cube's texture.
- **`examples/games/skyline`**: parallax, nine-slice and repeating sprites: a scene camera scrolls over
  image layers that repeat forever, each at its own `parallax`, and a ui panel and buttons are
  drawn from one small sheet whose regions carry a `slice`.
- **`examples/games/juice`**: screen shake, flash, hitstop, slow-mo and a following camera from the
  [juice](prelude/juice.md) prelude module, fired as [effect files](vfx.md) (`vfx/*.yaml`):
  sparks off each wall, a big hit with a ring of embers, a swelling glow and a post-shader punch,
  and a trail that follows the ball. Its HUD pops and slides with [tweens](prelude/tween.md).
- **`examples/games/pebble`**: a desktop pet in a see-through window that floats above the others
  ([floating windows](game-api.md#floating-windows)): drag it around the desktop, click it to make it
  hop, right-click to close it.
- **`examples/games/portholes`**: one small world seen through three windows ([windows](game-api.md#windows)):
  a comet flies around the desktop, and each window shows the part of it the window covers.
  Drag the windows apart and the comet passes from one to the next.
- **`examples/games/glow`**: shaders written with `defshader`: a plasma background, CRT-style text
  and pulsing glows.
- **`examples/games/kiln`**: [render recipes](drawing.md#render-recipes): embers brighter than white
  (`hdr`) that alone glow (drawn `into` an image with bloom), heat haze drawn as shapes and
  read by a post (`image("warp" uv)`), and a tone map, all in the world's group so the HUD
  stays sharp. B, H and T switch each one.
- **`examples/games/lava`**: a lava lamp raymarched in 3D: wax blobs as a signed distance field, drawn by one
  `defshader` with helper functions, loops and an array parameter. Up and Down change how many
  blobs there are; the mouse moves the light.
- **`examples/games/keepsake`**: a small garden whose save follows you, with the
  [cloud-save](plugins/cloud-save.md) plugin and `apps/gaymeroom` (run with
  `gay-server dev apps/gaymeroom`): sign up, link a second machine with a code, and pick
  which garden to keep when both changed.
- **`examples/games/putty`**: 2D shapes as data from the [sdf](plugins/sdf.md) plugin: a ball you
  drag, a turning box and a triangle melt together, and a nut has a hole cut out. The shapes are
  drawn by generated shaders and measured on the CPU, so hovering and dragging match the pixels.
  Up and Down change how much they melt.
- **`examples/games/lantern`**: [2D lights](drawing.md#2d-lights) from a scene file: a dark cellar, a lantern
  that follows the hero, flickering torches and a sweeping searchlight cone. Space toggles
  the daylight. Open it in the editor to see and drag the light gizmos.
- **`examples/games/relief`**: [normal maps](drawing.md#normal-maps) on 2D lights: a brick wall and two
  shields (one turning, one flipped) whose bumps catch a lamp you move with the mouse.
  W and S raise and lower it, N switches the normal maps off to compare.
- **`examples/games/umbra`**: [shadows](drawing.md#shadows) on 2D lights: a crypt whose walls (a tilemap
  layer), pillars, crates, statue and railing cast shadows from your lantern, a wide
  hanging lamp with soft shadows and a sweeping searchlight. H switches shadows off to compare.
- **`examples/games/typeset`**: TTF text at any size, wrapped to fit a box with `text-wrap` and `text-height`.
- **`examples/games/polyglot`**: one screen in five languages from `lang/*.yaml` string tables, with a
  language menu (saved), placeholders and plural forms; `--locale fr` starts it in French.
- **`examples/games/dialogue`**: a conversation in a [Yarn-compatible](plugins/yarn.md) script
  (`dialogue/intro.yarn`): options that need enough coins, variables, a `<<once>>` option and
  a `<<shake>>` command, drawn with [rich text](prelude/rich.md): colours, bold and
  italic, inline icons, the bound key, wave and shake and a typewriter, in English and
  Spanish (L switches).
- **`examples/games/avg-tutorial`**: avgc's tutorial "The Workshop", a story written in Typst and
  verified by [avgc](plugins/avg.md), played from `story/tutorial.ir.json`: lessons
  on a hub menu, rich text with bold, italic, shaky and quiet words, a quiz, three endings
  and a dice roll that is the game's own mode.
- **`examples/games/inputs`**: every kind of input on one screen: mouse buttons, the wheel, a gamepad's
  stick and buttons, and a text box that uses `type-into`.
- **`examples/games/pixels`**: the window options. A 160x90 pixel-art scene at a whole-number zoom
  (`scale: integer`) in a resizable window that shows more of the world as it grows, with a CRT
  `post` shader over the whole frame. C toggles the CRT, F fullscreen.
- **`examples/games/shadertoy`**: [GLSL shaders](drawing.md#shaders-in-glsl-defshader-glsl) written as on
  Shadertoy (`mainImage`, `iTime`, `iResolution`): one fills the screen, one paints a canvas that a
  turning cube wears as its texture, and one is a `post` over the frame. Up/Down change the
  background's speed, P toggles the post.
- **`examples/games/timeline`**: keyframe clips from the [timeline](prelude/timeline.md) prelude
  module, played on scene entities (`anim: {clip: ...}` in `scenes/main.yaml`, clips in
  `animations/`): a platform that slides and fires events, a bobbing coin, a sign that steps through
  words and a one-shot pop. [animation.md](animation.md) shows how clip files, scenes, the editor's
  Timeline panel and its commands fit together.
- **`examples/games/sparks`**: particles two ways: a fountain from the
  [particle](prelude/particle.md) module, kept in the state, and a fire, embers and fireworks from
  [particle files](prelude/particle-file.md) drawn with `{particles ...}`.
- **`examples/games/maze`**: a tilemap with atlas regions, sliding along walls with `tilemap-move`, and
  two ghosts that share one flow field (`tilemap-flow`) where mud costs 3. Click a cell to see
  the cheapest smoothed path (`scene-path`). The level is a scene file with a tilemap layer:
  paint it with `gay edit examples/games/maze` (the Tiles tool). Its grass is a terrain of
  `tilesets/ground.yaml`, so each grass cell draws the edge or corner tile that fits its neighbours.
- **`examples/games/hamlet`**: an isometric village: a scene tilemap layer with `shape: isometric`
  (stone tiles stand up out of their diamonds) and `y-sort: true`, so the walker passes in front
  of a tree below it and behind one above it. The walker moves in grid space with `tilemap-move`
  and is drawn at `grid-to-world`; the mouse outlines the diamond under it (`world-to-cell` with
  the layer as origin), and a click walks there along `scene-path`. Its art comes from
  its `tools/make-art.py`.
- **`examples/games/ldtk-demo`**: a top-down world of three rooms made in [LDtk](https://ldtk.io) (its
  "Typical TopDown" sample) and imported with the `ldtk-import` editor plugin: IntGrid walls for
  `tilemap-move`, doors that need a key or a button (LDtk fields and entity references), items,
  and walking off a room's edge into its LDtk neighbour. See [ldtk.md](ldtk.md).
- **`examples/games/aseprite-demo`**: a hero drawn as an [Aseprite](https://www.aseprite.org) sprite sheet
  and imported with the `aseprite-import` editor plugin: a clip per tag (ping-pong idle, run,
  a reversed moonwalk, a one-shot attack), pivots from a slice at its feet, and a panel and
  button from 9-patch slices. See [aseprite.md](aseprite.md).
- **`examples/games/widgets`**: a title menu and a settings page built from the [ui](prelude/ui.md)
  widgets: sliders, toggles, a text field and buttons, with the mouse, keys or a gamepad. Its
  Layout page shows split panes, panels, tabs and a scroll view ([ui-layout](prelude/ui-layout.md)),
  its Play page is placed by its content ([ui-measure](prelude/ui-measure.md)), and its Accessibility
  page a text size and a high-contrast theme ([accessibility](accessibility.md)).
- **`examples/games/inspector`**: an entity inspector built from the [ui fields](prelude/ui-fields.md):
  number fields you drag or type into, vector fields, a dropdown, a colour picker and a text area.
- **`examples/games/outliner`**: a level outline built from the [ui lists](prelude/ui-lists.md) widgets:
  a tree with drag and drop, a colour grid, a context menu, dialogs, toasts, undo and shortcuts.
- **`examples/games/tumble`**: 2D physics. A character runs and jumps (`phys-move`), pushes crates, crosses
  a bridge of hinged planks under a pendulum, aims a ray at the mouse, drops crates and balls
  with a click and blasts them with a right click (an area query).
  `gay replay examples/games/tumble examples/games/tumble/demo.jsonl` plays a recording.
- **`examples/games/gantry`**: a platformer level made only in the scene editor (`gay edit --cmd`), whose
  lift, crawler and drone follow paths drawn with the [Path tool](editor.md#path-tool): an entity with
  `props: {track: <path entity>, speed: n}` rides that path (`scene-curve`, `curve-at`), back and forth,
  or round a closed one. Edit a path while it runs and the mover follows it.
  `gay replay examples/games/gantry examples/games/gantry/demo.jsonl` plays the level through.
- **`examples/games/rig`**: parent and child entities. A tank (a physics body) carries a turret that
  aims at the mouse, a muzzle that fires, wheels, a plow that pushes crates (a kinematic child
  body) and a name tag that follows without turning; click a gem to attach it to the turret,
  right click to drop them all. An arm reaches for the gem with inverse kinematics (`scene-ik`),
  X bashes: a clip whose `target:` tracks swing the arm and ram the plow. The tank's idle, drive
  and bash clips are an [animation graph](plugins/anim-graph.md) (`animations/tank.yaml`): the game
  sets the tank's `speed` and fires `bash`, and `ag/animate` crossfades the timeline clips. A shot
  that hits the rival flashes its `tint`, children and all. A second tank comes from
  `prefabs/tank.yaml` with its children.
- **`examples/games/ledge`**: a sprite platformer whose hero is animated by an
  [animation graph](plugins/anim-graph.md) (`animations/hero.yaml`). The game keeps its own mode
  (idle, run, air) in the hero's props and the graph follows it (`follow: mode`), picks the jump
  or fall frame by `rising` (`by`), finishes the stride before stopping (`at: 0.5`), and sends a
  `step` event on each footfall, which puffs dust. F9 sends a clip and F8 a bug report
  (the [share](plugins/share.md) plugin).
- **`examples/games/cleave`**: mesh cutting with the [slice](slice.md) plugin. Space cuts the biggest
  piece of a stone block along a new slanted plane; each half gets a capped cut face and falls
  as a physics body made of convex hulls.
- **`examples/games/potter`**: a potter's wheel made with the [shape](shape.md) plugin. Drag beside the
  pot to push its wall in or out: the line down its side is turned into a new mesh in the same
  update. S changes the number of sides, H adds handles and R takes new clay.
- **`examples/games/landslip`**: terrain cutting with the slice plugin's YS half. Space cuts a hill
  (a solid heightfield) along a leaning line that steps across it; the cut-off slab slides away.
- **`examples/games/brickfall`**: joints that break. A wall of 80 bricks, each welded to its
  neighbours with a weld that breaks past 300 N (`break-force`). Space throws a heavy ball:
  the welds it overloads snap, and what they held falls. B rewinds 2 seconds, welds and all.
  The bricks are two packs (one per row colour), drawn as two `meshes` batches with no YS
  work per brick.
- **`examples/games/rampart`**: the physics stress game. A fort of 2,000 bricks and about 5,700
  welds built with the [structure](plugins/structure.md) plugin: four round towers and the walls
  between them. Space hurls a boulder from the camera, and the welds it overloads snap. H opens a
  black hole over the courtyard and T sets a tornado on the far wall (force fields, six seconds
  each). B rewinds 3 seconds, R builds the fort again. Every brick is packed, so YS does almost
  nothing per brick.
- **`examples/games/cartshell`**: a console for [cartridges](cartridges.md). It fetches a shelf
  (`shelf.json`) from a server, lists the cartridges on it and plays the one you pick: the
  `.gay` loads while the game runs (`http` with `"as" "pack"`) and the [cart](plugins/cart.md)
  plugin spawns its scene. Its README shows a shelf served with `gay server static`.
- **`examples/games/sigils`**: drawn gestures with the [gesture](plugins/gesture.md) plugin. Draw a
  shape with the mouse or a finger (circle, triangle, square, star, zigzag, v, caret or line)
  and it is cast, with its name and score; L learns the last stroke as a rune of your own.
  The cast sounds are made from samples at `init`.
- **`examples/games/bumpers`**: a party game for two to four on one computer, with the
  [couch](plugins/couch.md) plugin. Space, Enter or A on a gamepad joins and dashes; knock the
  others off the table, and the last one on it scores.
- **`examples/games/dominoes`**: 3D physics. A spiral of dominoes drawn as meshes straight from the
  bodies' positions and quaternions; space tips the first one, a click throws a ball, T
  stops time (every body freezes, then thaws as it was) and B rewinds the last 2 seconds.
- **`examples/games/cubes`**: 3D. A glTF robot walks a yard of OBJ crates (pushed out with
  `box3-push`) collecting gems, with a drone of six meshes posed by nested 3D `group`s, a following
  orbit camera, a HUD label projected over the nearest gem, and click-to-zap picking with `cam3-ray`
  and `ray3-sphere`.
- **`examples/games/outpost`**: a level made in the editor's [Model tool](editor.md#model). A brick hut
  with a door, a window and a doorstep, a flight of stairs and a deck on round posts are three
  [models](plugins/model.md) in `models/`, each written by the tool's commands in `tools/`
  (`gay edit examples/games/outpost --cmd "$(cat examples/games/outpost/tools/hut.yaml)"` makes
  the hut again). The signs and the crack are stamps, the lines and the soot are paint. The game
  reads the models, draws them with `model/draw`, stands the stairs in two places and gives
  physics their faces with `model/collider`; a ball rolls in at the door and up the stairs for
  three gems.
- **`examples/games/mesh-terrain`**: a 3D mesh made at run time. A heightfield becomes a `mesh-make`
  effect (`mesh-heightfield`), drawn by name with a grass texture under an orbiting camera and an
  evening `sky:` the far hills fade into, with `billboard` trees standing on it; space raises a hill
  and makes the same name again, which replaces the mesh.
- **`examples/games/meadow`**: grass and a pond moved by shaders. The pond's ripples are a
  [`feedback` canvas](drawing.md#canvases-that-build-on-their-last-picture) that lifts the water
  mesh ([vertices moved by an image](drawing.md#moving-vertices-by-an-image)), a wind picture leans
  the grass, and each blade of the one `meshes` command has
  [values of its own](drawing.md#a-value-for-each-item-of-a-batch) for how stiff and dry it is.
  Click the pond to drop ripples; W toggles the wind, R the rain.
- **`examples/games/lamps`**: 3D point lights, a spot light and fog. A dark hall lit by four flickering
  lamps on posts and a drone that carries a searchlight in a 3D group; fog fades the far walls. F toggles the fog,
  L the lamps.
- **`examples/games/postfx`**: the [postfx](plugins/postfx.md) plugin over a sunlit hall. The plain picture
  is on the left of a divider and the one with ambient occlusion, light shafts, bloom, tone mapping and smooth
  edges on its right; hold the mouse to drag it, 1 to 6 switch the effects, of which depth of field (3) starts off.
  The divider and the outline (7, drawn before or after the smooth edges) are the game's own passes among the plugin's.
- **`examples/games/atmosphere`**: the [atmosphere](plugins/atmosphere.md) plugin over a mountain valley.
  The time of day says where the sun stands, and the sky, the light, the haze between the ridges and the
  stars follow. Drag or left and right move the clock, A and D look round, up and down change the dust.
- **`examples/games/lines`**: concave `poly` shapes (a star, an L, an arrow) and `polyline` with each joint
  and cap, a closed line and a rope with a colour per point; hover to see picking follow the shapes.
- **`examples/games/gauges`**: [`arc` and `dash`](game-api.md#arcs-and-dashes) on a small turret: a ring for
  its heat, a pie that fills while it loads, a flowing line to the target and dashes walking round it.
- **`examples/games/hexes`**: the optional [hex plugin](plugins/hex.md) on a small walled map:
  point at a hex to see the way there, click to walk it, Tab switches pointy and flat tops.
- **`examples/games/swarm`**: the [spatial hash](spatial.md) native plugin (`requires: [spatial]`):
  a thousand dots, every touching pair from `spatial/pairs` each tick, and the dots by the mouse
  from `spatial/near`.
- **`examples/games/terrace`**: a [WebAssembly plugin](plugins.md#webassembly-plugins) written in
  Rust (`examples/games/terrace/plugins/terra`, source in `plugin-src`): land drawn from its fractal noise, 2304 calls a
  frame, and the convex hull of the flags you plant, worked out from YS data.
- **`examples/games/horde`**: the [pathfinding](pathfinding.md) native plugin (`requires: [nav]`):
  three hundred chasers on one flow field find their way to you around walls and mud. Point at
  a cell to see the path there, click to build or knock down a wall.
- **`examples/games/sfxlab`**: the [synth](synth.md) native plugin (`requires: [synth]`): sound
  effects on the number keys (coin, laser, explosion, ...), each new press a new one of that kind,
  `m` to nudge it into a cousin, and a little looping tune of synth notes and drums, with no sound files.
- **`examples/games/terminal`**: a terminal-style dashboard drawn with ratatui's widgets by the
  [tui](tui.md) native plugin (`requires: [tui]`): keys, clicks and the wheel pick a job,
  enter or a double click opens a popup with a note field.
- **`examples/games/picking`**: draw commands with an `id` and the `pick` effect: hover and click shapes,
  text, a spinning group and 3D cubes to see which ids are under the mouse, topmost first.
- **`examples/games/clipping`**: `group` with `clip`: a scrolling list cut to its panel, and four 3D
  thumbnails, each with its own camera, light and depth, over the view's own 3D scene.
- **`examples/games/leaderboard`**: the `http` effect. Mash space for five seconds, then send the
  score to a leaderboard and show its top ten: [examples/server/server-leaderboard](leaderboard.md)
  on gay-server, or as a Worker under `npx wrangler dev`. Sending is
  a [task](prelude/task.md): post, wait for the answer, fetch the board again.
- **`examples/games/logtail`**: a process source ([plugins.md](plugins.md#process-sources)):
  a Python program in `examples/games/logtail/plugins/tail/` reads `log.txt` and streams each line added to it
  (`echo hi >> examples/games/logtail/log.txt`), answered in later inputs, so recordings replay it.
  Desktop only; `shot`, `test` and the browser show sample lines.
- **`examples/games/studio`**: hosted games. Tumble, Sprites and Picking run beside it in viewports, each
  in its own process; play, pause, step, keep and recall Tumble, zoom it, and pick through it.
- **`examples/games/waypost`**: a hub that opens other games as worlds in its own window
  (`worlds/meadow`, `worlds/cave`, each an ordinary game) and shares a global state with
  them through messages ([host](prelude/host.md#messages-and-shared-state)): the key
  found in the Meadow opens the chest in the Cave. 1/2 enter a world, Tab goes back to
  the hub; a world left behind is paused, so going back finds it as it was. M opens the
  Map (`worlds/map`) in a window of its own instead: Waypost downloads it as a game package
  and `launch`es it ([Launching games](sharing.md#launching-games)); it shows where you are
  and what you carry, and its 1/2/H move the hub. Serve the package first (see the top of
  `main.ys`). 3 enters the Orchard, a world someone else signs (`worlds/orchard`,
  `worlds/orchard-2`): the [world-update](plugins/world-update.md) plugin keeps it up to
  date. Publish 2.0.0 while you play (`examples/games/waypost/orchard.sh 2`) and the hub asks,
  since it wants to write a shared key 1.0.0 didn't; Y swaps it in where you stand, with 1.0.0's
  state.
- **`examples/video/cutscene`**: an intro cutscene ([video.md](video.md)): a 6-second AV1 video
  with its own Opus sound plays full screen, then the title. Space, Enter or a click skips it,
  P pauses and the arrows seek. It needs the video plugin, so it is outside `examples/games`:
  `gay run examples/video/cutscene` in a build with `--features video`.
