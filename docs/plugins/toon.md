# toon: cel-shaded 3D models

An optional package, not part of the prelude: shaders that draw 3D meshes the
way anime-style games do, and a helper that draws a model with them. It is plain YS in
[`plugins/toon/`](../../plugins/toon/), built on mesh `defshader`s
([docs/drawing.md](../drawing.md#shaders-on-meshes)): they read the scene's sun
(`sun-dir`, `sun-color`, `ambient`, `sunlit`) and light an `unlit: true` mesh
themselves, so the sun's shadows still fall on it.

## Using it

```yaml
defn config()::
  title: My game
  engine: '0.5'
  requires: [toon]

defn view(s):
  =>: concat(
    [{"camera3d" [0.5 1.35 1.6] "fov" 30 "target" [0 1.3 0]}
     {"light3d" [0.6 -0.5 -0.6] "ambient" [0.1 0.1 0.12] "shadows" true}]
    toon-mesh("hero" {"rot" [0 3.14159 0] "anim" "Idle" "time" s.t
                      "parts" {"Hair" "hair" "Face" "face" "Eyes" "plain"}}))
```

`toon-mesh(name opts)` returns a list of commands: the mesh, drawn `unlit` with a toon shader, and
its outline (the same mesh again, pushed out along its smoothed normals (`smooth-normal`, so a
cube's faces stay joined), with its front faces left out). Put them in the view where the mesh goes.

- `opts` takes the `mesh` command's own keys (`pos`, `rot`, `scale`, `matrix`,
  `color`, `anim`, `time`, `loop`, `morph`, `pose`, `retarget`, `attach`, `id`, ...). The outline gets
  the pose keys (`anim` to `retarget`), not `id` or `attach`.
- `"look"`: how the whole mesh is drawn, default `"toon"` (see Looks).
- `"parts"`: `{material look}`, a look per material of a glTF model (see
  [Parts by material](../3d.md#parts-by-material)). A look can be a name, a map of
  params for the mesh's own look (`{"shade" [0.4 0.4 0.7]}`), or a map with `"look"`
  and params (`{"look" "face" "round" 0.3}`).
- `"outline"`: the outline's width (default 0.0025, a share of the distance to the
  camera, so the line keeps its width on screen), 0 or `false` for none. Hidden
  parts and `plain` ones (painted on the face) have no outline.
- Any param name below changes it for every look that takes it (`"shade"`,
  `"ink"`, ...). `toon-defaults` holds the defaults.

## Looks

| Look | Shader | What it is |
| --- | --- | --- |
| `toon`, `skin`, `cloth` | `toon` | Two tones: lit, or the colour times `shade` where the sun doesn't reach, with a soft edge; the shadows of other things (and its own) fall on it as shade; a rim of light along its edge. |
| `hair` | `toon-hair` | `toon` plus a highlight band where the surface turns between the sun and the camera ("angel ring"). |
| `face` | `toon-face` | No shadows of its own (a nose's or a fringe's look dirty on a toon face), a softer edge, and normals bent toward a ball around `center`, so the light moves across the face as one shape. |
| `ramp` | `toon-ramp` | The light picks a colour from the image `toon-ramp`, left (dark) to right (lit), times the mesh's own. |
| `plain` | the built-in | The mesh's own colours, unlit: eyes, highlights drawn in the texture. |
| `hide` | | Not drawn. |

## Params

Colours are linear, as `params` always are. Distances are world units.

| Param | Default | Used by | Meaning |
| --- | --- | --- | --- |
| `edge` | 0.02 | toon, hair, face | Where the light turns to shade, on n . sun (-1 .. 1). |
| `soft` | 0.04 | toon, hair, face | How wide the edge is: 0 a hard line. |
| `shade` | [0.55 0.5 0.72] | toon, hair, face | The shade's tint, times the colour (a cool purple keeps shade from looking dirty). |
| `rim` | [1 0.95 0.9 0.18] | toon, hair, ramp | The rim light's colour and strength. |
| `shine` | 0.35 | hair | The highlight's strength. |
| `gloss` | 0.94 | hair | How narrow the highlight is (closer to 1, narrower). |
| `center` | [0 1.45 0] | face | The middle of the head, in the world: set it to where the head is. |
| `round` | 0.6 | face | How far the face's normals bend toward the ball (0 not at all). |
| `width` | 0.0025 | outline | The outline's width (toon-mesh's `"outline"`). |
| `ink` | [0.04 0.03 0.06] | outline | The outline's colour. |

## A ramp image

The `ramp` look reads an image named `toon-ramp`: an asset `assets/toon-ramp.png`,
a group drawn `into` that name, or `toon-ramp-canvas(colors)`, which returns a
canvas command with hard bands of the colours (sRGB, as a rect's), dark to lit.
Draw it before the meshes:

```yaml
toon-ramp-canvas(["#6a5a8a" "#c8b8d8" "#ffffff"])
```

## Inner lines

The outline only shows where nothing of the mesh is behind it, so it leaves out the
lines inside the shape: where a sleeve ends over an arm, both sit at about the same
depth and the outline's rim is hidden behind the arm. `toon-edges` finds those lines
in the drawn picture instead, the way many toon games do it: a post pass inks the
pixels where the depth jumps, the surface turns sharply, or one part meets another.

```yaml
defn view(s):
  cam =: hash-map("camera3d" [0.5 1.35 1.6] "fov" 30 "target" [0 1.3 0] "sky" SKY)
  hero =: hash-map("rot" [0 3.14159 0] "parts" {"Hair" "hair" "Face" "face" "Eyes" "plain"
                                                "Body" "skin" "Shirt" "cloth"})
  =>: concat(
    [cam {"light3d" [0.6 -0.5 -0.6] "shadows" true}]
    toon-mesh("hero" hero)
    toon-edges(cam [["hero" hero]] {"reach" 2})
    hud-view(s))
```

`toon-edges(camera meshes opts)` returns two commands: a group that draws the meshes
once more into the image `toon-gbuf` (each pixel's normal and which part it shows),
and the post pass `toon-edges` that reads it with the frame's depth. Put them after
the meshes and before 2D drawn on top.

- `camera` is the scene's `camera3d` command (its sky and fog are left out), `meshes`
  a list of `[name opts]` with the same options as `toon-mesh` (the pose keys and
  `parts` matter).
- Parts meet with a line where their looks differ. Give each look a part of its own
  to get its line (in the example `Body` and `Shirt` are both lit as `toon`, but
  `skin` and `cloth` keep them apart); `"group"` in a look map
  (`{"look" "cloth" "group" "skirt"}`) splits a look, or joins two. Parts drawn
  `plain` (eyes, brows and mouths painted on the face) make no part or normal lines.
  Where a mesh's image is clear (the card a lash is painted on) there is no line either.
- opts: `"ink"` (default the outline's), `"reach"` (2: canvas pixels to each side,
  so the line is about twice that wide, in a window of any size), `"tags"` (1, 0 for no part lines),
  `"normals"` (0.45: how sharp a turn makes a line, 0 for none) and `"depths"`
  (0.04: how big a jump, a share of the distance; 0 for none).
- The line keeps its width on the canvas: lower `reach` when the character is far away.
- It costs one more draw of the meshes (no shadows, no outline) and a post pass that
  reads the image and the depth five times a pixel.

## Using the shaders yourself

The shaders are ordinary `defshader`s, so a mesh command can name them directly
(`shader: toon`, `params: {edge: 0.02, soft: 0.04, shade: [...], rim: [...]}`), and
a game can copy one and change it. `toon-params(shader opts)` fills a shader's
params from the defaults and `opts`.

## Limits

- The outline moves vertices along the mesh's own normals. Where a model has hard
  edges or split seams (a cube's corners, the seams between a character's parts),
  the faces part as they move and the line shows gaps or lines across the
  surface. A model made for outlines keeps smooth normals there.
- `center` is one point in the world: a face that moves far (a walking
  character) needs it moved along, for example from the head bone's place
  (`{"pick" "mesh" ... "nodes" [...]}`).
- No SDF face shadow maps, ILM masks or matcaps yet: write a shader of your own
  with `image()` for those (mesh shaders read images by name).
