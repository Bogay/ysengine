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

`toon-mesh(name opts)` returns a list of commands: the mesh, drawn `unlit` with a
toon shader, and its outline (the same mesh again, pushed out along its normals,
with its front faces left out). Put them in the view where the mesh goes.

- `opts` takes the `mesh` command's own keys (`pos`, `rot`, `scale`, `matrix`,
  `color`, `anim`, `time`, `loop`, `morph`, `attach`, `id`, ...). The outline gets
  the pose keys, not `id` or `attach`.
- `"look"`: how the whole mesh is drawn, default `"toon"` (see Looks).
- `"parts"`: `{material look}`, a look per material of a glTF model (see
  [Parts by material](../3d.md#parts-by-material)). A look can be a name, a map of
  params for the mesh's own look (`{"shade" [0.4 0.4 0.7]}`), or a map with `"look"`
  and params (`{"look" "face" "round" 0.3}`).
- `"outline"`: the outline's width (default 0.0025, a share of the distance to the
  camera, so the line keeps its width on screen), 0 or `false` for none. Hidden
  parts have no outline either.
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
