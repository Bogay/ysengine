# Drawing: sprites, text, lights and shaders

The 2D draw commands in detail. The full list of commands is the table under
[`view(state)`](game-api.md#viewstate); 3D is in [3d.md](3d.md).

## Sprite sheets

A sheet is `assets/<name>.png` plus `assets/<name>.atlas.json`, which names
parts of the image:

```json
{"regions": {
  "idle":   {"rect": [0, 0, 16, 16], "pivot": [0.5, 1]},
  "run-1":  {"rect": [16, 0, 16, 16], "pivot": [0.5, 1]},
  "coin-1": [0, 16, 16, 16]
}}
```

A region is `[x y w h]` in pixels of the image, or a map with `rect`, an
optional `pivot` and an optional `slice` (see below). Draw one with `region:`:

```yaml
- sprite: sheet
  region: run-1
  x:: s.x          # where the pivot lands
  y:: s.y
  w: 64            # default: the region's size
  h: 64
  flip-x:: s.facing < 0
```

- `pivot: [px py]` is a point in 0..1 of the drawn size: `[0.5, 1]` is the
  bottom centre. With a pivot, `x y` is where that point lands and `rot` turns
  around it. A command's `pivot` overrides the region's. Without either,
  `x y` is the top-left corner and `rot` turns around the centre, as before.
- `flip-x` / `flip-y` mirror the image around its pivot, so the pivot stays on
  the same pixel of the art (a character turning around keeps its feet in place).
- Without `region`, the whole image is drawn.
- **Filtering.** Sprites are sampled with nearest filtering by default, so pixel
  art stays sharp when scaled. Hand-drawn or high-resolution art that is scaled
  down or rotated looks better smooth: `graphics: {filter: linear}` in `config()` makes it
  the game's default, and `filter: linear` or `filter: nearest` on a `sprite` or
  `tilemap` command (or a scene look or tilemap layer) chooses for that one
  draw. Linear sampling is bilinear between pixels and blends between mipmaps
  (half-size copies made when the image is first drawn smooth), so a big image
  drawn small doesn't shimmer. Transparent pixels take their neighbours'
  colour in the smooth copy, so edges don't get a dark fringe. In a sheet,
  smooth sampling can pick up a little of the next region at a region's edge,
  more so when drawn much smaller; leave a pixel or two of space between
  regions that are drawn smooth. Text and shapes are not affected.
- The desktop engine reads changed PNG and atlas files again when `main.ys`
  hot-reloads. The browser keeps the ones it loaded until the game is reopened.
- The prelude's [sprite](prelude/sprite.md) module plays frame animations
  over regions, written in code or kept as clip files (`animations/<name>.yaml`)
  that scene entities can play from their `look`. `examples/games/sprites` shows all of this.
- The scene editor's Assets tool slices a sheet into regions and sets their
  pivots (grid or hand-drawn), and `gay edit <dir> --cmd` has the same
  as the `slice` command: see [editor.md](editor.md#slicing-a-sprite-sheet).

## Canvases

A `canvas` command draws other commands into an image at run time, which any command that
takes an image name can then use: paint a skin and see it on a model, draw a minimap once and
show it as a sprite, build a tileset in code. `examples/games/easel` paints one and shows it as a
sprite, as a tilemap's sheet and on a turning cube.

```yaml
- canvas: skin             # the image's name, used like assets/skin.png
  size: [32, 32]           # in pixels, 1 to 4096 a side
  background: '#ffffff'    # default: clear
  draw:                    # any 2D or 3D commands, with (0, 0) the image's top left
  - rects: [0, 0, 1, 1,  1, 0, 1, 1]
    colors: ['#e05a47', '#3f6fd8']
- mesh: cube
  texture: skin
```

- The picture comes from the game's state, as the rest of the view does: keep the strokes or
  cells in the state and draw them into the canvas each frame. The engine keeps the image on
  the GPU and draws it again only when the canvas's `draw`, `size` or `background` change, so
  a still picture costs a hash of its commands per frame. Saves, replays, rollback, `shot` and
  `movie` need nothing more.
- Put the canvas before the commands that use it. A frame whose view has no `canvas` of that
  name no longer has the image, so a sprite naming it then looks for `assets/<name>.png`.
- A canvas may use other canvases drawn before it, but not itself, unless it has [`feedback:
  true`](#canvases-that-build-on-their-last-picture). A `post` inside one covers the
  canvas (see [Post-processing](#post-processing)). Shaders that move with `time` are drawn at the
  time the canvas last changed, so to keep one moving, give it the time as a param from the state
  (`params: {now: ...}`), which changes the `draw` list every tick.
- Over a clear background, soft edges (smooth text, `filter: linear` sprites) come out a little
  darker where they are partly clear; give it a `background` when that shows.
- In a hosted game's `viewport`, canvas names are the hosted game's own, as asset names are.
  A hosting game's canvas draws a hosted game's images, meshes and fonts by their `host-asset` names
  (`"sprite" host-asset("game" "paint")`), as its other commands do.
- A canvas is a picture made from its own `draw` list at a fixed `size`. For a screen-sized view of
  the scene (a portal, a mirror, a second camera), draw a group [into an
  image](#draw-a-group-into-an-image) instead: it is the screen's size and uses the 3D camera given
  before it.

### Canvases that build on their last picture

A canvas with `feedback: true` reads the picture it had one tick before by its own name. A
shader in it works out the next picture from the last one, which is how ripples, trails,
reaction-diffusion and Shadertoy's buffers are made. This pond spreads a ripple from each click:

```yaml
# r is the water's height, g the height a tick before.
defshader ripple(uv color):
  at =: param(vec2)
  px =: 1 / size
  c =: image("pond" uv)
  sides =: image("pond" (uv - vec2(px.0 0))).r + image("pond" (uv + vec2(px.0 0))).r
  ends =: image("pond" (uv - vec2(0 px.1))).r + image("pond" (uv + vec2(0 px.1))).r
  drop =: smoothstep(5 0 distance(xy at)) * push
  h =: ((((sides + ends) * 0.5) - c.g) * 0.99) + drop
  =>: vec4(h c.r 0 1)

defshader water(uv color):
  slope =: image("pond" (uv + vec2(0.004 0.004))).r - image("pond" uv).r
  =>: vec4((color.rgb * (1 + (slope * 4))) 1)

defn config():: {width: 240, height: 240, graphics: {hdr: true}}

defn init(env): hash-map("at" [120 120] "push" 0.6)

defn update(s input):
  m =: input.mouse
  =>: hash-map("at" [m.x m.y] "push" if(m.pressed 0.6 0))

defn view(s)::
- canvas: pond
  size: [240, 240]
  background: black
  feedback: true
  draw:
  - rect: [0, 0, 240, 240]
    shader: ripple
    params:: s
- rect: [0, 0, 240, 240]
  shader: water
  color: '#3a86a8'
```

- Any command in the canvas can read the last picture, not only a shader: `sprite: pond` in a
  canvas named `pond` draws it, moved or faded, and a `post` there reads it with `image`. After the
  canvas, its name is the new picture, as for any canvas.
- It is drawn once per game tick, whether its commands changed or not, so it runs at the same
  speed on every screen. While the game is paused it stands still. In a turn-based game
  (`tick-rate: 0`) it moves on one step per update.
- It starts from its `background` in the first frame that shows it, and starts over when a frame
  leaves it out, its `size` changes, the code reloads or the game goes back in time (a rewind or a
  restart). To clear one, leave it out of the view for a tick.
- The picture isn't part of the game's state: saves and replays don't hold it, and the game can't
  read it. What the game must know, such as a wave that moves a boat, is worked out in `update`.
- Give a simulation `graphics: {hdr: true}` in the config. Canvases then hold 16-bit float numbers,
  below 0 and above 1 too. Without it a channel holds 0 to 1 in 256 steps, which is enough for a
  picture that fades but not for small changes: a slow fade stops a little short of black.
- The shader's alpha blends its colour over the `background`, so return 1 for it when `r`, `g`
  and `b` hold numbers. A `post` writes all four channels as they come out.
- When several ticks run before a frame, each of them draws only the canvases up to the view's last
  `feedback` canvas. Put a canvas that holds the scene after it, and it is drawn once a frame.
- It costs two images of its `size` on the GPU and is drawn every tick, so keep it as small as the
  effect allows.

## Pictures from bytes

The `image-make` effect gives the engine a picture that isn't in `assets/`: one that the
[player chose](prelude/fs.md#a-picture-from-the-player), or one that came in somebody's
[creation](creation.md). Everything that draws an image by name then draws it: `sprite`, a `canvas`, a
tilemap's `sheet`, a mesh's `texture` and a `billboard`.

```yaml
defn init(env): fx({"sticker" nil} fs-read-bytes("mine" "user://sticker.png"))

defn update(s in):
  got =: get(fs-answer(in "mine") "bytes")
  =>: if(got fx(assoc(s "sticker" true) image-make("sticker" got)) s)

defn view(s): when(s.sticker vector({"sprite" "sticker" "x" 20 "y" 20 "w" 64 "h" 64 "fit" true}))
```

- `"bytes"` is a PNG or JPEG as base64, at most 8 MiB and 4096 pixels a side. A bad one is a line in the
  log and changes nothing.
- One effect is enough: the picture stays until `image-drop(name)`, also over a restart and a code
  reload. The same name again replaces it.
- It takes the place of `assets/<name>.png`. Give pictures from players names that no asset has, such as
  `sticker-1`, never a name that came with the file.
- It isn't in the state, so rewinding doesn't bring an older one back, and a game that loads a save
  makes its pictures again. Keep their files under `user://` rather than in the save.
- Each takes 4 bytes a pixel in memory and as much on the GPU, a third more when it is drawn smooth.
- Replays, `shot` and `movie` draw it, as they run the same updates. A rollback game makes it once the tick
  is confirmed.
- A game hosted by another ([host](prelude/host.md)) can't make pictures, as it can't fetch any.

## Moving many sprites along paths

Items on a conveyor belt, enemies on a road and cars in a street all slide along a line at one
speed. A `riders` command says when each one set off and where it stops, and the engine works out
where they are now. The game changes its lists only when something happens to a rider, so
thousands can move while its code does nothing for them:

```yaml
!ys-0

ROADS =::
- [0, 40, 120, 40, 120, 90, 240, 90]            # [x y x y ...], in pixels
- [0, 140, 240, 140]

defn config()::
  title: Two roads
  width: 240
  height: 180

defn init(env)::
  tick: 0
  # Eight set off half a second apart on the first road, and one on the second.
  waves:: vector(vec(mapcat(\(vector((_ * 30) 1000)) range(8))) [0 200])

defn update(s in): assoc(s "tick" (s.tick + 1))

defn view(s)::
- riders:: s.waves                              # [start stop start stop ...] for each road
  paths:: ROADS
  now:: s.tick
  speed: 1.5
  sprite: beetle
  size: 12
  turn: true
```

- At `now` a rider's middle is `(now - start) * speed` along its path, no farther than its `stop`
  (measured along the path, in the units of its points) or the path's end. Before its start it isn't
  drawn, so a wave can be listed ahead of time.
- `now` and the starts count by any clock the game keeps: ticks, seconds, beats. `speed` is how far
  a rider goes in one unit of it (default 1), and `speeds` gives each path its own.
- A rider that waits in a queue has a nearer `stop`. To let it go on from there, give it a
  farther one and the start it would have had: `now - (where it is / speed)`.
- `turn: true` turns each rider to face along the path (art drawn facing right), on top of `rot`.
- `colors` and `regions` are lists shaped like `riders`: one list for each path, with one entry for
  each rider, those that haven't started included.
- Riders are cheapest when the lists stay the same values from one frame to the next: keep them in
  the state and replace only the list of a path where something happened. One command with many
  paths costs much less than a command for each.

## Nine-slice and repeating sprites

A sprite can be drawn at any size without stretching its corners, or repeat
across its box instead of stretching:

```yaml
- sprite: ui
  region: panel
  slice: [8, 8, 8, 8]   # left top right bottom, in pixels of the region
  x: 20
  y: 20
  w: 200                # the box the sprite fills
  h: 120
- sprite: hills
  repeat: x             # true (both ways), x or y
  offset:: [s.scroll * 0.5, 0]
  x: 0
  y: 150
  w: 480
  h: 72
```

- `slice: [left top right bottom]` keeps those borders of the image (or region) at
  their pixel size: the corners never scale, the edges stretch along their length
  and the middle stretches both ways. `slice-mode: tile` repeats the edges and the
  middle at their own size instead of stretching them (the last copy is cut off).
  When the box is narrower or shorter than the two borders, they shrink together.
- An atlas region can carry its slice, `{"rect": [0, 0, 24, 24], "slice": [8, 8, 8, 8]}`,
  so every draw of that region is sliced; a command's `slice` overrides it
  (`[0, 0, 0, 0]` turns it off).
- `repeat: true` tiles the image (or region) across `w` x `h` at its own pixel size,
  cut off at the box's edges; `repeat: x` or `y` repeats along one axis and stretches
  along the other. `offset: [u v]` is the image pixel that the box's top left shows,
  so a growing offset scrolls the image left (or up) and wraps around: a scrolling
  background is one command. In scene files, image layers with `repeat` and
  `parallax` do this for you (see [prelude/scene.md](prelude/scene.md#parallax-and-image-layers)).
- `flip-x`, `flip-y`, `rot`, `pivot`, `color` and `fit` work as for any sprite (a flip
  mirrors the whole sliced image). A sprite is drawn as one quad per piece; one command
  may draw at most 16384 pieces (a 1 px image repeated over a big box is an error).
- The ui kit's theme can draw panels and buttons this way (`"panel-sprite"` and
  `"button-sprite"`, see [prelude/ui.md](prelude/ui.md#theme)).
  `examples/games/skyline` shows all of this.

## Tilemaps

A `tilemap` command draws a whole grid of tiles from one sheet in a single
batch, which is much cheaper than a sprite per cell:

```yaml
- tilemap: [[1, 1, 1], [1, 0, 2]]
  sheet: tiles       # assets/tiles.png
  tile: 16           # tiles in the sheet are 16x16 (or [w h])
  size: 32           # each cell is drawn 32x32 (default: the tile size)
  x: 0
  y: 0
```

- A cell is an index into the sheet, counting `tile`-sized tiles left to right,
  then top to bottom; or `[col row]`, the tile at that column and row of the
  sheet (also needs `tile`); or the name of a region in `assets/<sheet>.atlas.json`
  (then `tile` is optional); or `nil`, a negative number or `""` for an empty cell.
- `[col row flip]` and `{region: name, flip: n}` draw a cell mirrored: `flip` is
  0 (none), 1 (in X), 2 (in Y) or 3 (both), the same bits as LDtk's `f`.
- `filter: linear` (or `nearest`) samples the sheet smoothly or not, as for a
  sprite; the default is the game's `config` filter.
- `shape: isometric` lays the cells out as diamonds, `size` wide and high
  (`[64, 32]` for the usual 2:1 diamond): cell `(c, r)`'s box is at
  `x + (c - r) * w/2`, `y + (c + r) * h/2`, so columns run down-right and rows
  down-left from cell `[0 0]` at the top. `shape: staggered` lays diamonds in
  rows `h/2` apart with odd rows half a cell to the right (a rectangular map
  of diamonds). On both, a tile keeps its image's aspect at the cell's width
  and stands on the cell's bottom, so a tile taller than the diamond (a wall,
  a block, a tree) rises out of it, and cells are drawn back to front. The
  default is `shape: square`.

```yaml
- tilemap: [[0, 0, 1], [0, 2, 0]]
  sheet: iso-tiles   # 32x32 tiles: a 32x16 diamond at the bottom, room above
  tile: 32
  size: [32, 16]
  shape: isometric
  x: 160
  y: 40
```

- The [tilemap](prelude/tilemap.md) prelude module parses text grids into
  rows, builds this command with `tilemap-view`, converts between world points
  and cells for every shape, and does tile collision and A*
  pathfinding. The [terrain](prelude/terrain.md) module picks edge and
  corner tiles for terrains (autotiling) from a tileset file.

## Y-sorting

`y-sort: true` on a group draws its children sorted by their feet, lowest on
the screen last, so a character walking below a tree covers it and one walking
above it is covered. A child's feet are its `feet` if it has one, else its `y`:
give sprites `pivot: [0.5, 1]` so `y` is where they stand, and a group (a
character made of several commands) its position. Children with the same feet
keep their order; a child with neither counts as `y` 0. The sort runs every
frame, and only among the group's own children.

```yaml
- group:
  - {sprite: tree, x: 120, y: 90, pivot: [0.5, 1]}
  - {sprite: hero, x:: s.x, y:: s.y, pivot: [0.5, 1]}
  - {group: [{sprite: cart}, {sprite: wheel, x: 4, y: 20}], x: 60, y: 70, feet: 94}
  y-sort: true
```

Scene files have their own switch: `y-sort: true` at the top of a scene file
sorts its entities' looks the same way (see [scene](prelude/scene.md)).

## Text and fonts

Text uses the built-in 8px bitmap font unless the command names a font:

```yaml
- text: Game over
  font: outfit       # assets/outfit.ttf (or .otf)
  size: 32           # the font size in pixels (em size, like CSS font-size); default 16
  x: 320
  y: 40              # the top of the first line
  align: center
```

- `size` means two things. With a `font`, it is the em size in pixels (default 16). With
  the built-in bitmap font, it is a scale: each font pixel is `size` pixels, so letters are
  `8 * size` pixels tall (default 2, 16 px; `size: 16` draws them 128 px tall). The
  prelude's text helpers take `size` the same way.

- Any TTF or OTF file in the game's `assets/` folder is a font, named by its file name.
  A CJK character the font lacks takes one em and draws as the missing glyph, or with an
  installed font after a `font-fallback` effect (see Effects).
- **Fallback fonts.** An entry of the config's `fonts` list can name a font's fallbacks:
  `fonts: [huninn, {name: mono, fallback: [huninn, noto-kr]}]`. A character `mono` lacks
  then comes from the first of those fonts that has it, with that font's advance, on
  `mono`'s baseline, and `text-width` measures it the same way. So `綠茶` in a monospace
  code span draws in the CJK font, and the rest of the span stays monospace. A character
  none of them has falls back as above. The browser loads the fallback fonts too.
  Glyphs are rasterized on first use at the window's real pixel size, so text stays sharp
  when the window is scaled.
- Lines are the font's line height apart. TTF text is shaped (HarfRust): kerning and the
  font's usual ligatures are on, and Arabic, Hebrew and the scripts of India join and reorder
  as they should, right-to-left runs placed by the Unicode bidi rules. `features: ["liga" "-kern"
  "ss01"]` turns OpenType features on or off for the whole text (`-name` is off, `name=2` picks a
  value; a range like `kern[2:4]` is not supported). `text-width` and `text-wrap` shape the same
  way, so widths are what is drawn, in the browser too. The bitmap font is not shaped.
- To measure, wrap or centre text in `update` or `view`, use the prelude's
  [text helpers](prelude/text.md): `text-width`, `text-height`, `text-line-height`
  and `text-wrap`. They know each font's metrics because the engine hands them to the
  prelude when `main.ys` loads.
- **Outline and shadow.** `outline: [width color]` draws a border `width` pixels wide
  around every glyph, and `shadow: [dx dy color]` a copy of the text (with its outline,
  if any) moved by `dx dy`, under it. The colour may be left out (black). The whole
  shadow is drawn first, then the whole outline, then the text, so outlines don't cover
  the next letter. They don't change `text-width` or where the text goes, and they
  don't widen the box `pick` uses. In a TTF font the outline is the glyph grown by
  `width` (anti-aliased, at most 32 screen pixels); the bitmap font draws it as copies of
  the text offset around it. A translucent outline colour shows darker where two
  letters' outlines overlap.

  ```yaml
  - text: SCORE 120
    x: 16
    y: 16
    font: outfit
    size: 28
    outline: [3, '#1b1030']
    shadow: [2, 3, '#00000080']
  ```

  In a flow list, YAML needs commas: `[3, '#1b1030']`, not `[3 '#1b1030']`.
- **Bold and italic.** `bold: true` draws each glyph a second time a little to the right
  (one font pixel in the bitmap font, `size / 16` in a TTF font), and `italic: true` slants
  the glyphs about the baseline (0.2 pixels right per pixel up, about 11 degrees). Both are
  faked from the one font, so neither changes `text-width`; for real bold or italic, add
  the font file (`outfit-bold.ttf`) and name it. They work with outlines and shadows, and
  the same on desktop and in the browser.
- **Rich text.** For several colours, styles, icons or effects in one string, the
  [rich](prelude/rich.md) prelude module reads BBCode-style tags,
  `"Press [key jump] to [color=gold]jump[/color]"`, and builds the text commands.
- In the browser the wgpu renderer draws TTF text as natively. A page can't list a folder, so the
  browser loads only the fonts named in `config()` under `fonts:`. Native runs load every
  font in `assets/` either way.

## 2D lights

A `group` with `ambient: color` is a lit group: everything it draws is multiplied by the
ambient colour plus the `light2d` lights inside it, so the dark parts of a level stay dark
and lamps light up their surroundings. Draw the HUD after the group and it stays unlit.

```yaml
- group:
  - rect: [0, 0, 640, 360]       # the floor, lit
    color: '#8a7a68'
  - light2d: [120, 230]          # a lantern: a point light
    radius: 150
    color: '#ffd59a'
  - light2d: [600, 200]          # a searchlight: a cone pointing left
    radius: 320
    cone: 0.6
    rot: 3.14
    color: '#a8ccff'
  - circle: [60, 300, 5]         # a flame isn't darkened
    color: '#ffc061'
    unlit: true
  ambient: '#262630'
- text: HUD                      # after the group: unlit
```

- A light fades from full at its centre to nothing at `radius`. A cone is lit inside
  `cone` radians around `rot`, its edge fading over `soft` of its half width. Lights add up
  in linear light; `energy` above 1 (or several lights) can brighten past the colour drawn.
- The group's `x`, `y`, `scale` and `rot` move, size and turn its lights with the rest, so a
  camera group with `ambient` lights the world and not the HUD. A light lights only its own
  lit group (the innermost group with `ambient` it is in); a `light2d` outside any is an error.
- `unlit: true` on a command (or a group) inside a lit group draws it unlit. Shapes, text,
  sprites, tilemaps, particles and `defshader` shaders are all lit (a shader's colour is lit
  after it runs); `post` passes, 3D meshes and hosted viewports are not. Particles in a lit
  group are worked out on the CPU.
- A frame can hold up to 128 lights. Every pixel of a lit group adds up all of its group's
  lights, so many big lights over a full screen cost GPU time; WebGPU, WebGL2 and the desktop
  draw them the same.
- Scene files light their entities with light looks and a scene `ambient`: see
  [scene](prelude/scene.md#lights). `examples/games/lantern` is a lit cellar.

### Normal maps

A sprite, `sprites`, `riders` or `tilemap` in a lit group can name a normal map: a second image,
laid out like its own (same size or same proportions, same regions and tiles), whose
colours say which way each pixel's surface faces. Lights then shade its bumps, rims and
bricks from the side they shine from, and the shading turns as the light moves.

```yaml
- group:
  - tilemap: [[0, 1, 0], [1, 0, 1]]
    sheet: bricks
    tile: 32
    normal: bricks-n               # assets/bricks-n.png, laid out like bricks.png
  - sprite: shield
    normal: shield-n
    x: 200
    y: 180
    flip-x: true                   # the normals flip with it
  - light2d: [320, 90]
    radius: 300
    height: 60                     # lower: light rakes across the bumps
  ambient: '#1c1c26'
```

- The map is OpenGL style (also called Y+): red is how much the surface faces right,
  green up and blue out of the screen, each 0..255 for -1..1, so a flat pixel is
  `#8080ff`. Tools such as Laigter and SpriteIlluminator make one from a sprite; pick
  OpenGL, or flip the green channel of a DirectX (Y-) map.
  `scripts/normal-map.py HEIGHT.png OUT.png` makes one from a grey height map.
- A normal-mapped pixel takes each light times how much it faces it: the light sits
  `height` pixels above the canvas (default a quarter of its `radius`), so a surface
  facing the viewer is lit a little less than the same sprite without a normal map,
  except right under the light. The ambient is the same either way.
- Normals turn with the sprite: `rot`, `flip-x`, `flip-y`, regions, tile flips and the
  groups around it all turn or mirror them.
- It is opt-in: a sprite without `normal`, and anything outside a lit group, draws as it
  always did. Sprites with different normal maps (or none) don't share a draw batch,
  and each normal-mapped pixel reads one more texel and does one more dot product per
  light. WebGPU, WebGL2 and the desktop draw them the same.
- Scene files take `normal` on sprite looks, image layers and tilemap layers, and
  `height` on light looks ([scene](prelude/scene.md#lights)). `examples/games/relief` is a
  brick hall with two shields and a lamp you carry.

### Shadows

`occluder: true` on a shape, sprite or tilemap in a lit group makes it block its group's
lights: past it, away from each light, there is only the ambient (and the lights it doesn't
block).

```yaml
- group:
  - tilemap: [[1, 1, 1], [1, null, null]]
    sheet: tiles
    tile: 32
    occluder: true                 # a wall: each tile a box, touching tiles one outline
  - circle: [200, 120, 14]         # a pillar
    occluder: true
  - rect: [300, 200, 40, 40]
    color: [0, 0, 0, 0]            # an invisible occluder
    occluder: true
  - light2d: [320, 90]
    radius: 300
    penumbra: 16                   # a wide lamp: soft shadow edges
  ambient: '#16141c'
```

- What blocks is the command's outline: a `poly`'s points (it may be concave), a `rect`'s
  or `circle`'s shape (`rects` and `circles` each item's), an open `polyline` or a `line`
  as a thin wall that blocks from both sides (a `closed: true` polyline as a polygon), and
  the box each sprite or tile is drawn in for `sprite`, `sprites` and `tilemap` (transparent
  pixels block too). Boxes of a `rects`, `sprites` or `tilemap` that touch share no edge,
  so a wall of tiles is one outline. Groups move, scale and turn occluders as they draw them;
  `occluder: true` on a group is an error (put it on its children).
- An occluder's own body stays lit: its shadow starts at its far side. So a lamp lights the
  faces of the walls and pillars around it, and the floor behind them is dark. A light
  inside a closed occluder lights only that inside.
- An occluder blocks every light of its lit group, those before it in the view too; outside
  a lit group `occluder` does nothing. `shadows: false` on a light lets it shine through.
- `penumbra` on a light is how wide the lamp is, in pixels (default 0, sharp shadows): the
  shadow's edges soften the farther they are from the occluder, as a wide lamp's do.
- Shadows are worked out on the GPU once a frame: each light with occluders gets a ring of
  1024 distances (how far it reaches each way), from up to 4096 occluder edges a frame. They
  cost little per pixel (one or two reads per light, nine more with a `penumbra`), so
  WebGPU, WebGL2 and the desktop draw them the same.
- Scene files take `occluder: true` on rect, circle, poly, polyline, line and sprite looks
  and on tilemap layers, and `shadows` and `penumbra` on light looks
  ([scene](prelude/scene.md#lights)). `examples/games/umbra` is a crypt full of shadows.

## Shaders: `defshader`

A draw command can use a fragment shader that the game writes in plain YAMLScript.
The prelude turns the shader into WGSL when `main.ys` loads, and again on hot reload.

```yaml
defshader glow(uv color):
  d =: distance(uv [0.5 0.5])
  pulse =: 0.75 + (0.25 * sin(time * speed))
  a =: if((d > 0.5) 0 (glow-amt * pulse * pow((1 - (d * 2)) 2)))
  =>: vec4(color.rgb a)

defn view(s)::
- rect: [60, 230, 120, 120]
  shader: glow
  color: '#ff6a3d'
  params: {glow-amt: 1.0, speed: 3}
```

- **Inputs.**
  - The two arguments name the texture coordinate and the vertex colour (the command's `color:`).
  - `xy` is the canvas position in logical pixels.
  - `size` is the canvas size.
  - `time` is game time in seconds, computed as `tick / tick-rate`. It advances once per update, not
    per frame, so `shot` and `replay` give identical pixels. In turn-based games (`tick-rate: 0`) it
    stays 0.
  - `uv` runs 0..1 across a rect, and across the bounding box of a circle, polygon or outline. Text
    and sprites keep their texture coordinates.
- **Parameters.** Any other free name, here `glow-amt` and `speed`, is a float parameter set per
  draw command in `params:`. A missing or unknown parameter is reported, so a typo in a name shows
  up.
  - `name =: param(vec2)` (or `vec3`, `vec4`) declares a vector parameter, given as a list: `params:
    {sun: [0.5, 0.8, -0.6]}`.
  - `name =: param(vec3 8)` declares an array of up to 8 values (or `param(float 8)` for numbers),
    given as a list of lists: `params: {balls: [[0, 0, 1], [1, 0, 0.5]]}`. A shorter list leaves the
    rest 0, so pass the count as another parameter. Index it with `balls.0`, `balls.$i` or
    `get(balls i)`; an index outside the array reads the nearest end. `count(balls)` is its declared
    length.
  - `name =: param(float each)` (or `vec2`, `vec3`, `vec4`) declares one that each item of a
    `meshes` or `billboards` batch can have its own value of (see
    [A value for each item of a batch](#a-value-for-each-item-of-a-batch)).
  - Parameters share 56 floats. A float or vector takes its own size (a `vec3` takes 4 unless a
    float fits after it); each array element takes 4, and a float array 4 per 4 numbers. Too many is
    reported when the shader loads.
- **Expressions.**
  - Arithmetic and comparisons: `+ - * /` (also unary), `== != < > <= >=` (chains like `0 < x < 1`
    work), `&& || not`, `%`, `mod`, `inc`, `dec`.
  - Vectors: `[a b]` literals (2–4 values) and swizzles like `c.rgb` or `v.0`.
  - Local bindings with `=:` (a name can be rebound).
  - `if(c a b)` and `cond` with an `else`, also inside another call's arguments: `vec2(1 if((i < 3) 1 -1))`.
  - `sample(uv)` reads the draw's texture. On plain shapes it returns white.
  - `image("glow" uv)` reads the image of that name, smoothly: a group drawn
    [into it](#draw-a-group-into-an-image), a canvas or `assets/glow.png` (see
    [Shaders that read other images](#shaders-that-read-other-images)).
  - `Math/sin`, `Math/PI` and so on.
  - Any WGSL built-in function: `sin`, `mix`, `smoothstep`, `distance`, ...
  - Helper functions defined with `defshader-fn` (below).
  - Loops of a fixed count, or of a count the shader reads (up to a cap), written as `reduce` over
    `range` or `range-max` (below).
  - `hash` and `noise` (below).
- **Limitations.**
  - `if` and `cond` become WGSL `select`, so both branches are always evaluated and must have the
    same type (except at the end of a loop body, below).
  - Strings (other than an `image` name), maps and recursion are not supported.
  - WGSL's derivative functions (`fwidth`, `dpdx`, `dpdy`) can't run inside a loop that may stop
    early: a `range-max` loop, or one with `reduced` in it. The shader is reported as an error; take
    the derivative before the loop.
  - Inside call arguments, parenthesize infix expressions: `vec4((a * b) 1)`.
  - A number given to `clamp`, `min`, `max`, `pow`, `step`, `smoothstep` or `mix` (its first two
    arguments) beside a vector is made that vector's type, so `clamp(c.rgb 0 1)` works. This needs
    the vector's type, which the compiler knows for inputs, parameters, `[a b]` and `vec3(...)`
    literals, swizzles, bindings, arithmetic and the built-ins that keep their argument's type; for
    anything else (a `defshader-fn`'s result, say) write the vector out, `clamp(f(x) vec3(0 0 0)
    vec3(1 1 1))`, or use `saturate`.
  - Only WGSL built-ins, the forms above, `Math/` names and `defshader-fn` helpers can be called; a
    YS function such as `det-sin` is reported when the shader loads, and by `gay lint`
    (`unknown-shader-fn`).
- **Errors.** A shader that fails to convert or to validate (with naga) is reported on the console,
  and its draw commands fall back to the built-in shader.

A shader already written in GLSL (Shadertoy style) can be used as it is: see
[Shaders in GLSL](#shaders-in-glsl-defshader-glsl).

### Shaders on meshes

`shader` and `params` work on 3D draws too: `mesh`, `billboard`, `meshes`, `billboards`
and `ribbon`. The shader's colour takes the place of the texture's (its `color` argument is
the mesh's vertex colour times `color`, and `sample(uv)` reads its `texture`); the scene's
light and fog then apply as usual, so add `unlit: true` for an emissive look and
`blend: add` for a glow. More inputs exist on meshes only:

- `world-pos`: where the pixel is, in world units.
- `world-normal`: which way the surface faces there (unit length).
- `view-dir`: the way to the camera (unit length).
- `sun-dir`: the way to the scene's sun (unit length: the opposite of the way `light3d`
  says it shines), and `sun-color`, its colour (linear).
- `ambient`: the ambient light on the surface (the `light3d`'s `ambient`, or the sky's with
  `ambient: sky`).
- `sunlit`: how much of the sun reaches the pixel past [sun shadows](3d.md#sun-shadows): 1
  in the sun, 0 in shadow, softened between; 1 when the sun casts no shadows.
- `scene-light`: all the light the surface takes (linear): the ambient light, the sun past its
  shadows, and the point and spot lights. A lit mesh's colour is multiplied by it.
- `sky(dir)`: the colour of the camera's [sky](3d.md#sky) in the direction `dir` (linear; `dir`
  can have any length). `sky(dir blur)` blurs an image sky, from 0 (sharp) to 1 (as smooth as
  `ambient: sky`); a gradient stays as it is. Without a sky it is the `light3d`'s `ambient`.

These let a shader light the mesh its own way, as a toon shader does: draw it `unlit: true`
and work out the light from them. An `unlit` mesh whose shader reads any of them still casts
the sun's shadow (a plain `unlit` mesh casts none).

```yaml
# Two tones: lit or shaded, the line between them a little soft, and the
# shadows of other things (and its own) falling on it as shade.
defshader toon(uv color):
  shade =: param(vec3)       # the shaded colour's tint, linear
  n =: dot(world-normal sun-dir)
  lit =: smoothstep(0 0.05 n) * sunlit
  base =: sample(uv).rgb * color.rgb
  =>: vec4((base * mix(shade (sun-color + ambient) lit)) 1)
```

A shiny surface shows the sky the way a mirror does. The shader lights the mesh with
`scene-light` and mixes in the sky, more where the surface is seen at a slant, so draw it
`unlit: true`:

```yaml
defshader shiny(uv color):
  base =: sample(uv).rgb * color.rgb * scene-light
  slant =: pow((1 - saturate(dot(world-normal view-dir))) 5)
  mirrored =: sky(reflect((view-dir * -1) world-normal) blur)
  =>: vec4(mix(base mirrored mix(shine 1 slant)) 1)

defn view(s)::
- camera3d: [0, 2, 7]
  target: [0, 0.6, 0]
  sky: {top: '#2d5fbf', horizon: '#f3d8b8', bottom: '#4d4f55'}
- light3d: [-0.5, -1, -0.4]
  ambient: sky
- mesh: sphere
  pos: [0, 1, 0]
  scale: 2
  color: '#888888'
  unlit: true
  shader: shiny
  params: {shine: 0.8, blur: 0}      # 0.8: metal; 0.05: water, glass, varnish
```

It mirrors the sky alone: other meshes don't show in it.

```yaml
defshader rim(uv color):
  f =: pow((1 - abs(dot(world-normal view-dir))) power)
  =>: vec4((color.rgb * f) 1)

defn view(s)::
- mesh: sphere
  scale: 1.5
  color: '#9966ff'
  unlit: true
  blend: add
  shader: rim
  params: {power: 3}
```

`xy`, `size` and `time` mean what they do in 2D: `xy` is where the pixel is on the canvas, so
`sample(xy / size)` lays a canvas over the screen as it stands, which is how a window into another
camera's view (a portal, a mirror) is drawn on a mesh. A shader that reads one of the mesh
inputs works only on 3D draws (a 2D shape with it is drawn with the built-in shader, and says so).
It is a fragment shader: the mesh keeps its shape (a [vertex
part](#moving-vertices-defshader-vertex) moves it). A batch's items share one `params`, but for those that are
[each item's own](#a-value-for-each-item-of-a-batch). Draws with a shader are drawn with the see-through meshes (after the opaque ones, in command order), since a
shader may make any pixel see-through.

A mesh shader can read [other images by name](#shaders-that-read-other-images) with
`image("name" uv)`, as a 2D one does: an asset, a canvas, or a group drawn `into` the name
earlier in the frame. With the mesh's own `texture` that makes two images a draw, which is
what toon looks are built from: a ramp image that turns the light into bands, a matcap read
by the normal, a mask that says where the shadow goes.

An asset image that a shader reads with `image("name" uv)` is read through a mip chain (smaller
copies, each half the size, averaged in linear light), with trilinear filtering. A fine pattern
seen small or at a grazing angle, like hatching on a floor, fades to its average grey and does
not shimmer into noise. This costs a second copy of the image with about a third more memory, made
the first time a shader reads it. Sprites and meshes keep their own rule: nearest unless
`filter: linear`, which also uses mip levels. Canvases and groups drawn `into` a name have no mip
levels (they change every frame), so they are read bilinearly at full size.

```yaml
# Cel shading: the light on the surface picks a colour from a ramp image
# (assets/ramp.png, light to dark across), times the mesh's own texture.
defshader cel(uv color):
  sun =: param(vec3)   # the way to the sun
  lit =: (dot(world-normal sun) * 0.5) + 0.5
  band =: image("ramp" vec2(lit 0.5))
  =>: vec4((sample(uv).rgb * color.rgb * band.rgb) 1)

defn view(s)::
- camera3d: [0, 1, 4]
- mesh: hero
  unlit: true          # the ramp is the light
  shader: cel
  params: {sun: [0.4, 0.8, 0.4]}
```

Every shader's mesh pipelines are built the first frame the game draws in 3D (about 10 ms a
shader on a software renderer), not when a draw first uses it, so a spell's first cast doesn't
stall the frame it appears in.

### A value for each item of a batch

A `meshes` or `billboards` command draws many copies in one call, and its `params` are the same
for all of them. A parameter declared with `each` can differ: `params` gives it a list with a
value for every item, so no two blades of grass lean or wither alike:

```yaml
defshader-vertex blade(pos):
  lean =: param(float each)
  =>: pos + vec3((lean * pos.y) 0 0)

defshader blade(uv color):
  dry =: param(float each)
  =>: vec4(mix(vec3(0.1 0.4 0.05) vec3(0.6 0.5 0.1) dry) 1)

defn view(s)::
- camera3d: [0, 1, 4]
- meshes: [-1, 0.5, 0,  0, 0.5, 0,  1, 0.5, 0]
  mesh: cube
  scale: [0.1, 1, 0.1]
  shader: blade
  params:
    lean: [0.1, 0.4, -0.3]
    dry: [0, 0.5, 1]
```

- The list is flat, like `scales`: a `vec3` takes three numbers an item. A list of vectors,
  `[[1, 0, 0], [0, 1, 0]]`, works too. The wrong count is reported, and the parameter reads 0.
- One value in place of the list goes to every item, and that is what a `mesh`, `billboard`,
  `ribbon` or 2D shape with the shader gives.
- Both parts of the shader read it, and declaring it in one is enough. The other parameters stay
  shared.
- The items are still drawn in one call, with 32 more bytes each.
- A shader's `each` parameters take up to 8 floats in all, as two `vec4`s: each parameter has to
  fit in one of them, so two `vec3`s and two floats fit and three `vec3`s don't. An array can't
  be `each`.
- `examples/games/meadow` draws a field of grass this way.

### Moving vertices: `defshader-vertex`

`defshader-vertex name(pos):` adds a vertex part to the mesh shader of the same name. `pos` is
where the vertex is in the world (after the command's `pos`, `rot`, `scale` or `matrix`, and
its 3D groups), and the body gives a `vec3`: where to draw that vertex instead. Grass that
sways, a flag that waves, a mesh that melts, or a whole world bent into curved space:

```yaml
defshader-vertex sway(pos):
  bend =: sin((time * 2) + pos.x) * strength * max(pos.y 0)
  =>: pos + vec3(bend 0 0)

defshader sway(uv color):
  =>: color

defn view(s)::
- meshes: [0, 0, 0,  1, 0, 0.5,  2, 0, -0.3]
  mesh: blade
  shader: sway
  params: {strength: 0.2}
```

- It sees `time`, `size`, `cam-pos` and parameters, which it shares with the fragment part
  (a name used in both is one parameter, declared the same way in both), and its own vertex's
  `world-normal` (unit length), `smooth-normal` (see below), `color` (the mesh's colour times
  the draw's) and `uv`. It can't read `xy`, `world-pos` or `view-dir`, or the mesh's own
  texture with `sample`.
- It reads images by name with `image("name" uv)`: see
  [Moving vertices by an image](#moving-vertices-by-an-image).
- The fragment part's `world-pos` is where the vertex part put the pixel. `world-normal` is
  the mesh's normal before the move, so a shader that bends a mesh a lot works out its own
  light (`unlit: true`), or skips light.
- Without a `defshader` of the same name, the mesh is drawn with its own colours and texture.
- It works on `mesh`, `meshes`, `billboard`, `billboards` and `ribbon` (a billboard turns to
  the camera before its vertices move). A 2D shape can't use it.
- The engine can't tell where moved vertices end up, so draws with a vertex part are never
  left out for being outside the camera's view, and picking (`id`) still sees the mesh where
  it was before the move.

`smooth-normal` is the average of the normals of all the vertices at the same position
(unit length), worked out when the mesh is uploaded, for built-in and loaded meshes alike, and
for an animated mesh's pose when a shader that reads it draws that pose. On
a mesh with hard edges, like the built-in `cube` (one normal per face), `world-normal` pushes
each face its own way and gaps open between them; `smooth-normal` points one way at a corner
and keeps them joined. On a smooth mesh the two are the same. It costs 12 bytes a vertex.

An outline drawn as an inverted hull: the mesh drawn a second time, pushed out along its
smooth normals, with its front faces left out (`cull: front`, docs/3d.md), so only the rim behind the
mesh shows. Scaling the push by the distance to the camera keeps the line the same width on
screen; a vertex colour channel can thin it where the artist wants:

```yaml
defshader-vertex outline(pos):
  far =: length(pos - cam-pos)
  =>: pos + (smooth-normal * width * far * color.a)

defshader outline(uv color):
  ink =: param(vec3)
  =>: vec4(ink 1)

defn view(s)::
- mesh: hero
- mesh: hero
  cull: front
  unlit: true
  shader: outline
  params: {width: 0.004, ink: [0.03, 0.02, 0.05]}   # linear colour
```

The normals are the mesh's own: where a model has hard edges (a cube, seams between parts),
the faces split apart as they move. A model meant for outlines keeps smooth normals, or
carries them in another channel.

#### Moving vertices by an image

A vertex part reads images with `image("name" uv)`, as [any shader
does](#shaders-that-read-other-images): a height map that raises a flat grid, a wind map that
pushes grass, an animation baked into a texture. Here a grid rises by
`assets/heights.png`, and the fragment part colours it by the same image:

```yaml
defshader-vertex hills(pos):
  h =: image("heights" uv).r
  =>: pos + vec3(0 (h * tall) 0)

defshader hills(uv color):
  h =: image("heights" uv).r
  =>: vec4(mix(vec3(0.05 0.3 0.1) vec3(1 1 1) h) 1)

defn init(env):
  =>: fx({} mesh-heightfield("grid" vec(repeat((65 * 65) 0)) 65 0.125))

defn view(s)::
- camera3d: [0, 5, 7]
  target: [0, 0, 0]
- mesh: grid
  pos: [-4, 0, -4]
  shader: hills
  params: {tall: 2}
```

- The two parts share the shader's 4 images: a name read in both counts once.
- The image can be a canvas too. With [`feedback: true`](#canvases-that-build-on-their-last-picture) the
  picture is a simulation that moves the mesh, such as ripples on water (`examples/games/meadow`).
- Each vertex reads one point, smoothed between the pixels around it, from the full-size image
  (no smaller copies, as the fragment part gets far away). A mesh with fewer vertices than the
  image has details misses some of them.
- A map without a vertex's own `uv` can be read by its place in the world:
  `image("wind" (pos.xz / 40))`. Outside 0..1 the image's edge goes on.
- Values are 0..1, in 256 steps; a canvas in a game with `hdr: true` keeps finer ones, below 0
  and past 1 too. Without it, for a push both ways, draw 0.5 as "none" and take it off:
  `image("wind" at).r - 0.5`.
- A PNG's colours are read as linear light, so its middle grey reads about 0.21. Where the file
  holds heights rather than a picture, `pow(h (1 / 2.2))` gives back about what was painted.

### Helper functions and loops

`defshader-fn` defines a helper that any shader can call. It is written like `defn`, and
each call is inlined, so one helper works on floats and on vectors alike. Define it before
the shaders that use it. A helper sees only its arguments and the built-in inputs (`xy`,
`time`, `size`); an array parameter can be passed to it by name.

`reduce(fn([acc i] ...) start range(n))` is a loop that runs `n` times (at most 1024; `range(a b)`
works too, both whole numbers; for a count that is not fixed, see `range-max` below). `i` counts up
as a float, and the body's result is the next `acc`. When the body ends in `if` or `cond`, only the
branch taken runs, and `reduced(x)` there stops the loop with `x`. That makes raymarching a 3D
signed distance field possible:

```yaml
defshader-fn smin(a b k):
  h =: clamp((0.5 + (0.5 * ((b - a) / k))) 0 1)
  =>: mix(b a h) - (k * h * (1 - h))

# The scene's distance: the floor, smoothly joined to n balls [x y z radius].
defshader-fn scene(p balls n):
  =>:
    reduce _ (p.y + 1) range(8):
      fn(d i):
        b =: balls.$i
        =>: if((i < n) smin(d (length(p - b.xyz) - b.w) 0.4) d)

defshader march(uv color):
  balls =: param(vec4 8)
  q =: (xy - (size * 0.5)) / size.y
  ro =: vec3(0 0 -4)
  rd =: normalize(vec3(q.x (- q.y) 1.5))
  t =:
    reduce _ 0 range(96):
      fn(t i):
        d =: scene((ro + (rd * t)) balls n)
        if (d < 0.001):
          reduced: t
          else: t + d
  =>: vec4((color.rgb * clamp((1 - (t / 8)) 0 1)) 1)

defn view(s)::
- rect: [0, 0, 320, 200]
  shader: march
  color: '#ff7a59'
  params:
    n: 2
    balls: [[-0.6, 0, 0, 0.5], [0.6, 0.2, 0, 0.6]]
```

A loop whose count is a parameter, like a slider's steps, is written with `range-max(n cap)`:
it runs `n` times (any number: a param or an expression, cut to a whole number, and below 1
it does not run), and never more than `cap` (a whole number up to 1024). The shader loops
to `cap` in WGSL and breaks when the counter reaches `n`, so it pays for `n` and not for the
cap:

```yaml
defshader blur(uv color):
  # steps: 1..16, from a slider
  s =:
    reduce _ vec4(0 0 0 0) range-max(steps 16):
      fn(acc i): acc + image("scene" (uv + vec2((i * 0.002) 0)))
  =>: s / max(steps 1)
```

That is `let n = i32(steps); for (var k = 0i; k < 16i; k++) { if (k >= n) { break; } ... }`.
`reduced(x)` works in it as in any loop. As with any loop that may stop early, derivatives
can't be taken inside.

`image`, `image-repeat`, `sample` and the derivatives (`fwidth`, `dpdx`, `dpdy`) compare the pixel
with its neighbours, so WGSL has no value for them in a branch that depends on the pixel, or in a
loop that some pixels leave early. The desktop and WebGL2 don't check it; a browser with WebGPU may
refuse the shader and draw nothing. `gay lint` reports them (`shader-branch-read`), also in a
`defshader-fn` called there. Read before the loop and use the value in the branch:

```yaml
defshader shore(uv color):
  waves =: image("waves" (uv * 8)).r      # not in the if below
  =>:
    reduce _ color range(1):
      fn(c i): if((uv.y > 0.6) vec4((c.rgb * waves) 1) c)
```

A test that is the same for the whole draw (a parameter, `time`, the loop's `i`) is no such branch,
and `image-pixel` compares nothing, so it can be read anywhere.

### Hash and noise

Built-ins for the random-looking numbers stylized shaders need. WGSL has no overloads, so
the input's type is in the name:

| Call | Input | Gives |
|---|---|---|
| `hash(x)`, `hash2(p)`, `hash3(p)` | a float, a `vec2`, a `vec3` | a number from 0 up to (not including) 1 |
| `noise(x)`, `noise2(p)`, `noise3(p)` | a float, a `vec2`, a `vec3` | smooth value noise, 0..1 |

- `hash` is a PCG integer hash of the input's bits. It uses no `sin` and no float tricks, so every
  GPU, and WebGPU and WebGL2, give the same numbers for the same input. The same input gives the
  same number: it is a function, not a random generator. Hash whole numbers for a clean
  result, such as a cell: `hash2(floor(uv * 8))`. Inputs that differ by a rounding error hash
  differently.
- `noise` is value noise: the hash at the whole-number points, blended with a smooth curve
  between them (no seams, no visible grid creases). Scale the input to set the size of the
  features: `noise2(uv * 6 + time)`. Its mean is about 0.5.
- For several octaves, add them: `(noise2(p) * 0.5) + (noise2(p * 2) * 0.25)`.
- The helpers are added to the WGSL only in shaders that use them.
- A `defshader-fn` with one of these names is used instead of the built-in.

### Post-processing

A `post` command runs a shader over the whole finished frame:

```yaml
- post: crt
  params: {bend: 0.15}
```

The engine draws the view into an offscreen texture at the canvas's on-screen size, then
draws one canvas-sized quad with the shader, where `sample(uv)` reads the frame and `uv`
runs 0..1 across it. `sample(uv)` there reads linear light, not the sRGB values the screen
shows, so a filter that judges tones (a threshold, posterize, a dither or a luminance curve)
should convert first, `pow(c.rgb (1 / 2.2))`, and back with `pow(x 2.2)` before it returns.
`post` commands can appear anywhere in the view; they run after
everything else is drawn, in view order, each one reading the previous one's output. The F1
overlay and error messages are drawn after them. See `examples/games/pixels` for a CRT effect. In the
browser the wgpu renderer runs `post` too.

#### Post on part of the frame

A `post` among a group's own commands covers only that group. Put the world in a group with
its posts and draw the HUD after it, and the HUD is neither bent nor bloomed:

```yaml
- group:
  - camera3d: [0, 6, 12]
  - mesh: dummy
  - post: bloom
  - post: lens
- text: Hush Star     # after the group: not bent, not bloomed
  x: 30
  y: 30
```

The engine draws the group into a frame of its own (clear where it draws nothing), runs its
posts over that frame in order, then draws the result where the group stands, blended as the
group is (`blend: add` adds it). The group's transform, clip and blend apply to what it draws
as usual; 3D commands in it make a scene of their own that starts from the `camera3d` and
lights given before the group. Groups with posts can nest: the inner one's posts run first.
`post` commands anywhere else (at the top level, or in a group that holds none itself) cover
the whole frame, as above. Each such group costs a frame-sized image or two on the GPU
(about 8 MB each at 1080p) and a pass per post.

Inside a group, `sample(uv)` reads the group alone: `.a` is 0 where it drew nothing, and the
colours are already multiplied by that alpha, so a shader that returns `vec4(c.rgb 1)`
paints black over what is below. Keep the alpha you read, as in
`vec4((vec3(c.a c.a c.a) - c.rgb) c.a)` for an invert. A lit group's lights don't reach into
a group with posts. Picking ignores posts and sees the group's commands where they are drawn.

Inside a `canvas`, a post covers the canvas: it runs each time the canvas is drawn.

#### Draw a group into an image

A group with `into: name` is drawn into an image of that name instead of where it stands.
Commands after it draw the image by name, as they would a canvas or `assets/<name>.png`:

```yaml
- group:                       # the glowing things only
  - circle: [120, 80, 10]
    color: [1.6, 0.8, 0.3]
  - post: blur                 # a defshader of your own
  into: glow                   # or into: {name: glow, size: 0.5}
- sprite: glow                 # the image, drawn over the frame
  blend: add
```

- The image is the canvas's size (`size: 0.5` makes it half as many pixels a side, down to
  1/16, still drawn the canvas's size), clear where the group draws nothing, and drawn
  every frame from the group's commands, in the frame's coordinates and with the 3D camera
  given before the group, as a group with posts is. The group's own posts run over it.
- Draw it with `sprite` (`filter: linear` samples a smaller one smoothly), `sprites`, a
  tilemap `sheet`, or a mesh or billboard `texture`. Its colours are premultiplied, and a
  sprite of it blends as such, so see-through parts come out as they would drawn in place.
- Draw the group before what uses the name. A frame that draws no group into that name has no such
  image, and the name means an asset again. A group whose image nothing drawn reads is not drawn at
  all: no command names it, or only meshes and billboards the camera doesn't see wear it (a portal
  behind the player), or only such an unread image draws it. Inside a canvas the name is the
  canvas's own, and in a hosted game's view it is that game's own (see
  [host](prelude/host.md#the-viewport)).
- The 3D camera given before the group brings its `fog` and `sky` along. For a data pass (world
  normals, ids) put `sky: false` on the group, so the image is clear where no mesh is, and
  `fog: false` on it (or on each mesh) so far meshes keep their colour instead of fading into
  the fog (docs/3d.md, "Point lights and fog" and "Sky").
- Nothing in the group is picked, since it isn't on screen where it stands.
- Each image costs one frame-sized image on the GPU (a quarter of that at `size: 0.5`).

#### Shaders that read other images

`image("name" uv)` in a shader reads an image by name, as a sprite names one: a group
drawn `into` it this frame, a canvas, or `assets/<name>.png`. A post that reads images
composes the frame with them; this one adds what the glowing things drew, blurred, over
the frame:

```yaml
defshader compose(uv color):
  base =: sample(uv)                    # the frame so far
  g =: image("glow" uv)                 # the group drawn into glow
  =>: vec4((base.rgb + (g.rgb * strength)) base.a)

defn view(s)::
- # the world
- group:                                # the glowing things, again
  - # ...
  - post: blur                          # a defshader of your own
  into: glow
- post: compose
  params: {strength: 1.5}
```

- A shader reads up to 4 images by name (each name is one, however often it is read).
  They are sampled smoothly, at `uv` 0..1 across the image.
  Outside 0..1 the image's edge goes on.
- `image-repeat("name" uv)` tiles the image outside 0..1, for a pattern that covers a wide
  surface, such as [painted ground](3d.md#ground-made-of-chunks). An image read both ways counts
  as two of the four.
- `image-pixel("name" uv)` reads the one pixel `uv` falls in, unmixed (outside 0..1, the edge's).
  Use it for an image of numbers, such as which part each pixel shows: a mix of parts 1 and 3
  is not part 2. A step to the next pixel of a screen-sized image is `fwidth(uv)`, not `1 / size`:
  the window can have more or fewer pixels than the canvas.
- The names are looked up where the command using the shader stands, so draw the group
  `into` the image before it. A name with no image reads clear (0 everywhere), and the
  command says so.
- An image drawn `into` is premultiplied (its colour already times its alpha), as
  `sample(uv)` is inside a group with posts.
- It works in post passes, on 2D shapes and on meshes, billboards and ribbons, and in a mesh
  shader's [vertex part](#moving-vertices-by-an-image), which can move vertices by it.

#### Post into an image

A `post` with `into: name` draws its result into an image of that name and leaves the frame as it
is. The posts after it read the image, so a step that costs much can run on fewer pixels and
still see the whole frame and its [depth](#depth-and-the-camera-in-post-shaders):

```yaml
- group:
  - # the 3D world
  - post: find-shade
    into: {name: shade, size: 0.5}      # a quarter of the pixels
  - post: smooth-shade                  # reads image("shade" uv), draws the next one
    into: {name: shade, size: 0.5}
  - post: darken                        # sample(uv) is the frame, image("shade" uv) the shade
```

- `into` takes what a group's does: a name, or `{name: shade, size: 0.5}` with a size from 1/16 to 1.
- In the shader, `sample(uv)`, `depth(uv)` and `image` read what they always do. `fwidth(uv)` is a
  pixel of the image it draws. At half size a pixel's middle lies between four of the frame's.
- A shader that reads the name it draws into gets the image from before it, so steps can take turns
  on one name.
- What is drawn after the group reads the image too (`sprite: shade` shows it, to look at a step).
  At the top level, where posts run last, only the posts after it do.
- The image holds what the shader returns, clear until the shader is ready in the first frames.
  Let 0 mean "nothing" in it.
- Only a `defshader`'s post takes `into`; `bloom` and `tonemap` don't.
- `ao` of the [postfx](plugins/postfx.md) plugin works this way.

#### Render recipes

`hdr`, groups with posts, `into` and `image` are the parts the engine's own steps are made
of, so a game can put a step together its own way. `examples/games/kiln` shows the first two
recipes below in one scene, each behind a key.

**Bloom on chosen things.** `post: bloom` over the frame makes everything bright glow,
pale walls too. Draw the glowing things a second time into an image with bloom, and lay the
image over the world:

```yaml
- group:                       # the world: walls, embers
  - # ...
  - group:                     # the embers again, alone, with bloom
    - # the embers
    - post: bloom
    into: glow
  - sprite: glow               # over the world (premultiplied: it adds the glow)
  - post: tonemap              # with hdr: true
- # the HUD
```

**Heat haze and other distortion drawn as shapes.** Draw where and how much to bend into an
image (`blend: add` so shapes add up), and read it in a post that moves `sample(uv)`:

```yaml
defshader haze(uv color):
  w =: image("warp" uv).r
  =>: sample(uv + vec2((sin((uv.y * 120) + (time * 7)) * w * 0.01) 0))
```

**Bloom built from parts.** The built-in step cuts out what is brighter than a threshold,
blurs it at smaller and smaller sizes and adds it back. The same thing as defshaders,
to change any step (here with `hdr: true`, so "bright" means past white):

```yaml
# Keep what is past white.
defshader bright(uv color):
  c =: sample(uv)
  =>: c * step(1 max(c.r max(c.g c.b)))

# Nine taps along dir (in pixels), weighted as a tent: run it across,
# then down.
defshader blur(uv color):
  dir =: param(vec2)
  d =: dir / size
  =>: reduce(fn([acc i] (acc + (sample(uv + (d * (i - 4))) * ((5 - abs(i - 4)) / 25)))) vec4(0 0 0 0) range(9))

# The frame plus the glow.
defshader add-glow(uv color):
  c =: sample(uv)
  =>: vec4((c.rgb + (image("glow" uv).rgb * strength)) c.a)
```

```yaml
- # the world
- group:
  - # the things that glow
  - post: bright
  - post: blur
    params: {dir: [3, 0]}
  - post: blur
    params: {dir: [0, 3]}
  into: {name: glow, size: 0.5}   # half size: a wider blur for the same taps
- post: add-glow
  params: {strength: 1}
- post: tonemap
```

`post: bloom` itself stays a built-in step: it is the same idea done in about ten small
passes without any YS, and it draws exactly as before.

#### Depth and the camera in post shaders

A post shader can see the 3D under the part of the frame it covers:

- `depth(uv)`: how far the 3D surface at `uv` is in front of the camera, in world units
  (along the way it looks). Where no mesh was drawn it is the camera's `far`.
- `world-at(uv)`: the world point of that surface (`[x y z]`).
- `screen-pos(p)`: where world point `p` shows: `.xy` is its `uv` in the frame, `.z` its
  distance in front of the camera, the same measure as `depth`. A point behind the camera
  has `.z` below 0 and a mirrored `.xy`, so check `.z > 0` before using its place.
- `cam-pos`: where the camera is.
- `depth-size`: how many pixels wide and high the depth is (a vec2). `vec2(1 1) / depth-size` is
  the step from one of its pixels to the next, also in a post that draws into a smaller image.

The 3D they see is the post's own: in a group with posts, the group's 3D (a scene that
starts from the `camera3d` before the group), else the frame's 3D. When that has several
scenes (clipped groups each draw their own), it is the first one that draws anything.
2D shapes have no depth. Fog by distance, a glow that hides behind walls, a lens that
bends only what is behind a star:

```yaml
defshader haze(uv color):
  c =: sample(uv)
  f =: clamp(((depth(uv) - 4) / 16) 0 1)
  =>: vec4(mix(c.rgb [0.8 0.6 0.9] f) c.a)

# A ring round a world point, hidden when something is in front of it.
defshader marker(uv color):
  target =: param(vec3)
  p =: screen-pos(target)
  r =: distance((uv * size) (p.xy * size))
  front =: p.z < (depth(p.xy) + 0.6)
  on =: if((front && (r > 10) && (r < 13)) 1 0)
  c =: sample(uv)
  =>: vec4(mix(c.rgb [1 1 0] on) max(c.a on))
```

Only a frame or group whose posts read `depth`, `world-at` or `depth-size` keeps its depth for them (one
small extra pass); `screen-pos` and `cam-pos` cost nothing. `depth`, `world-at` and
`screen-pos` read 3D in post passes and in mesh shaders (below); on a 2D shape they read nothing
useful. `cam-pos` also works in a mesh's shader, where it is the scene's camera.

#### The sun and the fog in post shaders

A post shader can also ask about the light in the 3D under it, the same scene `depth` sees:

- `sunlit-at(p)`: how much sun reaches the world point `p` past [sun shadows](3d.md#sun-shadows),
  1 lit to 0 in shadow. The point can be anywhere, also in the air. It is 1 where the shadow maps
  don't reach, and everywhere when the sun casts no shadows.
- `sun-range`: how far from the camera the shadow maps reach, in world units (`distance` of the
  sun's `shadows`); 0 when it casts none.
- `fog-at(p)`: how much of the camera's `fog` covers `p`, 0 to 1; 0 without fog.
- `sun-dir` and `sun-color`: the way to the sun and its colour, as
  [on meshes](#shaders-on-meshes).

Sunlit mist, thicker where more of the way to a surface is in the sun:

```yaml
defshader mist(uv color):
  end =: world-at(uv)
  way =: (end - cam-pos)
  far =: min(length(way) sun-range)
  step =: (normalize(way) * (far / 16))
  lit =: reduce(fn([acc i] (acc + sunlit-at((cam-pos + (step * (i + 0.5)))))) 0 range(16))
  c =: sample(uv)
  =>: vec4((c.rgb + (sun-color * (lit * far * 0.0005))) c.a)
```

`sunlit-at` is one look in the shadow map, so a loop of 16 to 32 is fine; it draws into a
smaller image with `into` when that costs too much. `sunlit-at`, `sun-range` and `fog-at` work
in mesh shaders as well (not in their vertex part), for a point other than the surface's own.

#### Depth in mesh shaders

`depth(uv)`, `world-at(uv)`, `screen-pos(p)` and `depth-size` work in a `defshader` that draws meshes,
billboards or ribbons too, for an intersection glow: a shield that lights up where it cuts into
the scene.

- What they see is the **opaque meshes' depth**: the plain meshes (and what the sky leaves
  empty). Every draw with a `shader:` is drawn after them, so none of those, the shield
  itself included, is in it; nor is any see-through mesh.
- `uv` is the place on the screen, `0..1` from the top left of the camera's view: `xy / size`
  is the pixel's own, and `screen-pos(p).xy` is where a world point shows.
- The value is as in posts: the distance in front of the camera along its way, in world
  units, and the camera's `far` where no opaque mesh was drawn. `screen-pos(p).z` is the same
  measure, so `abs(depth(xy / size) - screen-pos(world-pos).z)` is how far the shield is from
  what is behind it at each pixel.
- A draw that is not drawn after the opaque meshes (there is none with a shader) would read
  `far`.

```yaml
defshader shield(uv color):
  p =: screen-pos(world-pos)
  d =: abs((depth((xy / size)) - p.z))
  g =: (1 - clamp((d / 0.3) 0 1))
  =>: vec4([0.2 0.7 1] * g (g * 0.8))
```

The cost is one extra pass (the depth packed, as for posts) and the 3D pass split in two, only
in a frame where a drawn mesh shader reads depth. Frames without one draw as before.
A shader that reads depth can still be used as a post, and the other way round.

#### Bloom

`post: bloom` is a built-in step: what is brighter than a threshold glows, spreading softly
past its edges. It goes in the same list as shader passes, so it can come before or after
them:

```yaml
- post: bloom
  params: {threshold: 0.8, strength: 0.8, radius: 1}   # the defaults
```

- `threshold` (0 to 1): how bright a pixel must be to glow, by its brightest channel (in
  linear light, so 0.8 is about `#e7e7e7`). It starts softly, from half the threshold below.
- `strength` (0 to 10): how much glow is added over the frame.
- `radius` (0 to 1): how far the glow spreads.

The engine cuts the bright parts out at half the frame's size, halves that a few times
(down to a 32nd), blurs as it adds the levels back up and adds the result over the frame:
about ten small passes, so it costs a little GPU time but no YS time. The frame is 8 bits a
channel unless the game asks for [HDR](#hdr), so nothing is brighter than white: lower the
threshold for more to glow, and use `blend: add` (2D or 3D) to push bright parts towards
white. A `defshader` of your own named
`bloom` takes the place of the built-in step. Effect files' `post` cues can name it too
(`{post: bloom, for: 0.5, params: {strength: [{t: 0, v: 2}, {t: 0.5, v: 0.8}]}}`).

#### HDR

With `graphics: {hdr: true}` in `config`, frames are drawn in 16-bit float colour, so colours past white
are kept: a colour channel above 1 (`color: [1.5, 0.4, 0.1]`), shapes and glows added
over each other with `blend: add`, and what a `defshader` returns. Bloom sees how far past
white a pixel is, so a brighter light glows more instead of the same as white, and a
threshold of 1 makes only what is past white glow. Everything else looks as it does in 8 bits.

At the end the frame is copied to the screen clamped: past white is white. To keep the
difference, end with the built-in tone map, which rolls bright colours off towards white
instead of cutting them:

```yaml
- group:
  - # the world, its glows
  - post: bloom
    params: {threshold: 1}
  - post: tonemap
    params: {exposure: 1}   # the default; 2 is twice as bright before the curve
- # the HUD, after the group: not tone mapped
```

`tonemap` uses the ACES curve (Narkowicz's fit), which also darkens mid tones a little,
so put it in a group with the world (see [Post on part of the frame](#post-on-part-of-the-frame))
to leave the HUD's colours exact. A `defshader` of your own named `tonemap` takes its place.

Every frame of the game's own (post passes, layers, canvases, bloom) is drawn in HDR too,
which costs twice the memory of 8 bits. A canvas written to a file (`fs` `write`) is clamped
to 8 bits. Where the GPU can't draw in 16-bit float colour (some WebGL2 browsers), the game
says so and draws in 8 bits.

### Shaders in GLSL: `defshader-glsl`

A fragment shader already written in GLSL, such as one from Shadertoy, can be used as it is.
`defshader-glsl` takes its source, and the engine converts it to WGSL when `main.ys` loads
(and on hot reload), with naga's GLSL front end. After that it is a shader like any
`defshader`: name it with `shader:` on a 2D shape, in a `post`, in a group drawn `into` an
image or in a `canvas`, and give its parameters in `params:`.

```yaml
defshader-glsl plasma: |
  uniform float speed;
  uniform float t;
  void mainImage(out vec4 fragColor, in vec2 fragCoord) {
      vec2 uv = fragCoord / iResolution.xy;
      vec3 col = 0.5 + 0.5 * cos(t * speed + uv.xyx + vec3(0.0, 2.0, 4.0));
      fragColor = vec4(col, 1.0);
  }

defn view(s)::
- canvas: plasma-tex             # a 256x256 image of the shader...
  size: [256, 256]
  draw:
  - rect: [0, 0, 256, 256]
    shader: plasma
    params:: hash-map("speed" 2 "t" s.t)  # a changing param redraws the canvas
- mesh: cube                     # ...on a cube
  texture: plasma-tex
```

- **The entry point** is Shadertoy's: `void mainImage(out vec4 fragColor, in vec2 fragCoord)`.
  `fragCoord` is the pixel's position in logical pixels with (0, 0) at the bottom left, as
  on Shadertoy, so drawn over the whole canvas (or over a whole `canvas` image) the shader
  looks as it does there. Images are the other way up: their (0, 0) is the top left, as
  `iUV` is. Read an image with `iUV`, or flip `y` when you work it out from `fragCoord`:
  `texture(iChannel0, vec2(uv.x, 1.0 - uv.y))` where Shadertoy code has
  `texture(iChannel0, uv)`. A shader drawn into a `canvas` comes out the right way up in the
  canvas's image.
- **Inputs.**
  - `iTime`: game time in seconds, as `time` in a `defshader` (it advances per update).
  - `iResolution`: the canvas's size (a `canvas` image's size inside one), as a `vec3`.
  - `iUV`: the shape's texture coordinate, 0..1 across a rect (top left is 0, 0).
  - `iColor`: the vertex colour, the command's `color:`.
  - `iTexture`: the draw's own texture, read with `texture(iTexture, iUV)`. In a `post` it is
    the frame so far.
  - `iChannel0` to `iChannel3`: images given by name with the map form, below.
- **Parameters.** A `uniform` of type `float`, `vec2`, `vec3` or `vec4` (or an array of `vec3`
  or `vec4`, `uniform vec4 balls[8];`) is a parameter, given in `params:` as for a
  `defshader`: `params: {speed: 2, tint: [1, 0.5, 0]}`. They share the same 56 floats.
  An `int` or `bool` isn't a parameter (declare it `float`), and neither is an array of
  `float` or `vec2` (use a `vec4` array). A parameter has no starting value
  (`uniform float k = 1.0;` is an error): one missing from `params:` is 0, with a
  warning, as for a `defshader`.
- **Images.** `uniform sampler2D glow;` reads the image named `glow`: a group drawn
  [into it](#draw-a-group-into-an-image), a canvas, an image fetched over
  [http](prelude/http.md#images) or `assets/glow.png`. For Shadertoy's channels, or names
  that aren't GLSL names, use the map form and give `channels:`, the images `iChannel0` and
  on read:

  ```yaml
  defshader-glsl warp::
    channels: [noise, glow]       # iChannel0 reads noise, iChannel1 reads glow
    glsl: |
      void mainImage(out vec4 fragColor, in vec2 fragCoord) {
          vec2 d = texture(iChannel0, iUV).rg - 0.5;
          fragColor = texture(iChannel1, iUV + d * 0.05);
      }
  ```

  A shader reads up to 4 images, as a `defshader` does.
- **The language** is GLSL 4.50 as Vulkan has it, which takes most Shadertoy code (functions,
  structs, `const` arrays, loops with `break`, `switch`, `#define`, `texelFetch`,
  `textureSize`). A `#version` line is ignored, and names starting `ys_` are the engine's.
- **Not supported.** Meshes (GLSL shaders draw 2D; draw one into a `canvas` or an image and
  give it to a mesh as its `texture`); Shadertoy's `iMouse`, `iFrame` and `iDate` (declare a
  `uniform vec4 mouse;` and pass it in `params:`); 2D lights, which don't light a GLSL
  shader's colour. A Shadertoy buffer that reads itself is a [`feedback`
  canvas](#canvases-that-build-on-their-last-picture) that names itself in `channels:`.
- **Errors.** A shader that doesn't parse or validate is reported on the console with its
  line in the source you wrote, and its draw commands fall back to the built-in shader.

`examples/games/shadertoy` draws a Shadertoy-style shader over the screen, into a canvas on a
turning cube, and as a post over the scene.
