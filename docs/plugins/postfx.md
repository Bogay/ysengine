# postfx: effects over a 3D picture

An optional plugin for 3D scenes: ambient occlusion, light shafts, depth of field, bloom, tone
mapping and smooth edges, a key each, over the finished picture. It puts them in the order that
suits them and keeps them off the HUD. A game wants it when its 3D looks flat, floating or jagged. It is plain YS in
[`plugins/postfx/`](../../plugins/postfx/): [post passes](../drawing.md#post-processing) that work
on the picture and its depth, so the meshes and their shaders stay as they are.

## Using it

Give `postfx/scene` the commands that draw the 3D, and the effects. Draw the HUD after it:

```yaml
defn config()::
  title: My game
  engine: '0.8'
  requires: [postfx]

defn world(s)::
- camera3d: [5, 4.5, 8]
  target: [0, 0.8, 0]
- light3d: [-0.5, -1, -0.4]
  ambient: [0.5, 0.52, 0.58]
- mesh: plane
  scale: 40
- mesh: cube
  pos: [0, 0.5, 0]
  rot: [0, 0.4, 0]

defn init(env): hash-map()
defn update(s input): s

defn view(s):
  fx =: hash-map("ao" hash-map("radius" 0.6) "fxaa" true)
  =>: vector(postfx/scene(world(s) fx) {"text" "Score 0" "x" 10 "y" 10})
```

`examples/games/postfx` is a hall to walk through with a divider to drag: the plain picture is on
its left and the effects are on its right.

## Choosing the effects

An effect is on when its key is `true`, which takes the defaults, or a map, which changes some of
them. Without the key, or with `false`, it doesn't run and costs nothing. The effects run in this
order, whatever the order of the keys:

| Key | What it does |
|---|---|
| `ao` | Darkens corners, cracks and the ground under things, as in a real room (ambient occlusion). Plain meshes look as if they stand on the floor. |
| `shafts` | Lights the air the sun shines through, between the shadows of what is in its way: beams through a window or between trees. |
| `dof` | Blurs what is nearer or farther than the focus, as a camera's lens does (depth of field). A town seen from above looks like a model on a table. |
| `bloom` | Makes what is bright glow. This is the engine's [`post: bloom`](../drawing.md#bloom). |
| `tonemap` | Brings colours brighter than white back softly. This is the engine's `post: tonemap`, for games with [`graphics: {hdr: true}`](../drawing.md#hdr). |
| `fxaa` | Takes the stair steps off the edges of meshes (anti-aliasing). |

A key the plugin doesn't know stops the game with an error that names it, in `fx` and in an
effect's own map, so a typing mistake doesn't pass for an effect that is off.

## Fitting ambient occlusion to a scene

- `radius` is the size of the shade in world units. About a third of a person's height suits a room;
  a scene in metres takes 0.5 to 1. Too large a radius makes everything grey.
- `distance` keeps it off what is far away, where it would flicker. The shade fades out over the last
  third. Keep `distance` below the camera's `far`, or the empty background counts as a surface.
- In [fog](../3d.md#point-lights-and-fog) the shade fades as the fog gets thicker. That goes for
  meshes with `fog: false` too.
- `tint` gives the shade a colour: a dark blue or purple looks softer than black in a bright scene.

## Letting the sun in

`shafts` needs a sun with [shadows](../3d.md#sun-shadows): it shows where the shadows leave the air
lit. Here it stands behind a row of walls:

```yaml
defn config():: {title: Beams, engine: '0.8', requires: [postfx]}

defn world(s)::
- camera3d: [2, 1.6, 8]
  target: [0, 2.2, 0]
  sky: {top: '#20304c', horizon: '#6a6470'}
- light3d: [0.35, -0.6, 1]
  color: [1.5, 1.2, 0.8]
  ambient: [0.1, 0.12, 0.18]
  shadows: {distance: 40}
- {mesh: cube, pos: [0, -0.5, 0], scale: [60, 1, 60]}
- {mesh: cube, pos: [-6, 4, -3], scale: [2.4, 8, 1]}
- {mesh: cube, pos: [-2, 4, -3], scale: [2.4, 8, 1]}
- {mesh: cube, pos: [2, 4, -3], scale: [2.4, 8, 1]}
- {mesh: cube, pos: [6, 4, -3], scale: [2.4, 8, 1]}

defn init(env): hash-map()
defn update(s input): s

defn view(s): vector(postfx/scene(world(s) {"shafts" {"power" 0.4}}))
```

- Beams show against dark air. In an open field all the air is lit and `shafts` is an even haze, so
  give it a low `power` there.
- They end where the sun's shadows do, at `distance` of its `shadows`, and fade in the camera's fog.
- They are brighter when the camera looks toward the sun. A higher `forward` leaves the view the
  other way clear.

## Focusing on something

`dof` keeps what is at the `focus` sharp and blurs the rest, more the farther it is from there. The
focus is a distance from the camera or a point `[x y z]` in the world, such as the hero's position.
Here the middle cube stays sharp while the camera moves:

```yaml
defn config():: {title: Focus, engine: '0.8', requires: [postfx]}

HERO =:: [0, 0.5, 0]

defn world(s)::
- camera3d:: vector((5 * det-sin(s.t)) 2 (5 * det-cos(s.t)))
  target:: HERO
  sky: {top: '#5f8fd0', horizon: '#ffe9c0'}
- light3d: [-0.5, -1, -0.4]
- {mesh: plane, scale: 40, color: '#7d9a62'}
- {mesh: cube, pos: [-1.5, 0.5, -3], color: '#d08050'}
- {mesh: cube, pos:: HERO}
- {mesh: cube, pos: [1.5, 0.5, 3], color: '#5080d0'}

defn init(env):: {t: 0.4}
defn update(s input): assoc(s "t" (s.t + (input.dt * 0.3)))

defn view(s): vector(postfx/scene(world(s) hash-map("dof" hash-map("focus" HERO "blur" 0.03))))
```

- `blur` is how wide a point far away spreads. About 0.01 looks like a camera in a room. 0.03 to
  0.05 over a scene from above makes it look tiny.
- `sharp` keeps everything within that distance of the focus sharp, so a whole figure or house is.
- Give it to a picture mode, a talk or a title, or keep it faint: a player who looks for something in
  the blur can't find it.

## Adding your own effects

`"custom"` is a list of the game's own [post passes](../drawing.md#post-processing) and where they
go. Each item has `"posts"`, a list of post commands, and `"after"`, the key of the effect they
follow:

```yaml
defn config():: {title: Warm, engine: '0.8', requires: [postfx]}

defshader warm(uv color):
  c =: sample(uv)
  =>: vec4((c.rgb * vec3(1.1 1 0.85)) c.a)

defn world(s)::
- camera3d: [3, 2, 4]
- light3d: [-0.5, -1, -0.4]
- mesh: cube

defn init(env): hash-map()
defn update(s input): s

defn view(s):
  mine =: hash-map("after" "tonemap" "posts" [{"post" "warm"}])
  =>: vector(postfx/scene(world(s) hash-map("bloom" true "fxaa" true "custom" vector(mine))))
```

- `"after"` works also when that effect is off: the passes run where it would have been.
- `"after" "scene"` puts them before every effect, and without `"after"` they run last.
- Items with the same place run in the order of the list.
- What draws lines, such as an outline, goes before `fxaa`, which smooths them. What adds grain or
  bends the picture goes after it, because `fxaa` takes grain for edges.
- Another plugin offers an effect as a function that returns such an item.

## Functions

| Function | What it does |
|---|---|
| `postfx/scene(commands fx)` | One command that draws `commands` (a camera, lights and meshes) with the effects of `fx` over them. |
| `postfx/posts(fx)` | Only the post passes, a list for the end of a [group](../drawing.md#post-processing) the game makes itself, such as one with its own `blend` or `into`. |

`postfx/defaults` holds every option below with its default.

| Effect | Key | Default | Meaning |
|---|---|---|---|
| `ao` | `radius` | 0.8 | How far things shade each other, in world units. |
| `ao` | `distance` | 60 | How far from the camera there is shade, in world units. |
| `ao` | `strength` | 1.5 | How dark the shade is. 0 is none, 0.5 is faint and 3 is heavy. |
| `ao` | `tint` | `[0, 0, 0]` | The colour (linear, 0 to 1) that full shade multiplies the picture by. |
| `ao` | `size` | 0.5 | How big the image is that the shade is worked out in, a share of the picture's. 1 is a little finer on thin things and costs more than twice as much ([Cost](#cost)). |
| `shafts` | `power` | 1 | How bright the lit air is. |
| `shafts` | `density` | 0.06 | How thick the air is: with more, a shorter way through it glows as much. |
| `shafts` | `forward` | 0.65 | How much the light keeps to the sun's way, 0 to 1: 0 is as bright from every side, 1 shows only toward the sun. |
| `shafts` | `tint` | `[1, 1, 1]` | Multiplied with the sun's colour. |
| `dof` | `focus` | 10 | What is sharp: a distance from the camera in world units, or a point `[x y z]` in the world. |
| `dof` | `blur` | 0.012 | How wide a point far away spreads: the radius of its disc, a share of the picture's height, at most 0.1. What is at half the focus spreads as wide. |
| `dof` | `sharp` | 0 | How far before and behind the focus everything stays sharp, in world units. |
| `bloom` | `threshold` | 0.8 | How bright a colour is before it glows. |
| `bloom` | `strength` | 0.8 | How strong the glow is. |
| `bloom` | `radius` | 1 | How far the glow spreads. |
| `tonemap` | `exposure` | 1 | What the colours are multiplied by first: more is a brighter picture. |
| `fxaa` | `soft` | 0.5 | How much single dots and thin lines are softened, 0 to 1. 0 smooths only edges and keeps textures at their sharpest. |

## Cost

The effects cost nothing per mesh: they grow with the window's size and not with the scene. On a GTX
1060 at 1920x1080, `examples/games/postfx` takes 2 ms of GPU time a frame without them, and this much
more with one of them on:

| Effect | ms a frame |
|---|---|
| `ao` | 2.0 (about 2 more with `size: 1`) |
| `shafts` | 2.1 |
| `dof` | 2.6 |
| `bloom` | 1.3 |
| `tonemap` | 0.7 |
| `fxaa` | 1.6 |
| `ao`, `shafts` and `fxaa` | 4.9 |
| all but `dof` | 6.1 |
| all six | 8.2 |

Together they cost less than their sum, because each number holds the cost of having a post pass at
all. Give players a switch for slow graphics cards.

## Limits

- `ao` sees only what is in the picture. A thing just past the edge, or hidden behind another, shades
  nothing, and seen from straight above a wall taller than `radius` doesn't shade the floor.
- `ao` darkens the finished picture, so sunlit and glowing surfaces get darker too, and not only the
  ambient light.
- See-through meshes count as solid for `ao`: a window pane shades and is shaded, and what is behind
  it gets no shade. Meshes with `blend: add` count as not there.
- `shafts` are for a camera with a `fov`. With `ortho` the beams lean the wrong way. Lamps
  (`light3d` with a `pos`) cast no shadows and make no shafts.
- `shafts` leave the picture as it is where nothing is drawn. Give the camera a [sky](../3d.md#sky)
  for beams in front of a window or an open door.
- `dof` blurs by what is nearest in each pixel, so what is seen through a window pane blurs as far as
  the pane does. What a blurred thing in front hides isn't in the picture, so its soft edge shows a
  blur of what is beside it.
- In a game with `hdr: true`, a lamp many times brighter than white gets a slightly ragged rim
  from `dof`. The glow of `bloom` covers it.
- The game's own passes after `dof` see the depth as sharp as it was: an outline from `depth` stays
  crisp over the blur. Give it `"after" "scene"` to blur it too.
- `fxaa` can't join what is drawn in pieces. A thing thinner than a pixel, such as a far fence or
  wire, needs to be thicker far away or left out ([`lod`](../3d.md#simpler-meshes-far-away)).
- Text and pixel art among `commands` are smoothed and shaded too, so draw them after the scene.
