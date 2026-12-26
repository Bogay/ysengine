# ao: darker corners and contact shadows

An optional plugin for 3D scenes: corners, cracks and the ground under things get a little less
light, as they do in a real room (ambient occlusion). It makes plain meshes look as if they stand on
the floor. A game wants it when its scenes have much even light and few shadows. It is plain YS in
[`plugins/ao/`](../../plugins/ao/): three [post passes](../drawing.md#post-processing) that work on
the finished picture and its depth, so the meshes and their shaders stay as they are.

## Using it

Put the 3D in a group and the posts at its end, so the HUD drawn after the group stays clean:

```yaml
defn config()::
  title: My game
  engine: '0.7'
  requires: [ao]

defn world(s)::
- camera3d: [5, 4.5, 8]
  target: [0, 0.8, 0]
- light3d: [-0.5, -1, -0.4]
  ambient: [0.5, 0.52, 0.58]
- mesh: plane
  scale: 40
- mesh: cube
  pos: [0, 0.5, 0]

defn view(s):
  =>: vector(
    hash-map("group" vec(concat(world(s) ao-posts({"radius" 0.6}))))
    {"text" "Score 0" "x" 10 "y" 10})
```

## Fitting it to a scene

- `radius` is the size of the shade in world units. About a third of a person's height suits a room;
  a scene in metres takes 0.5 to 1. Too large a radius makes everything grey.
- `distance` keeps it off what is far away, where it would flicker. The shade fades out over the last
  third. Keep `distance` below the camera's `far`, or the empty background counts as a surface.
- With [fog](../3d.md#point-lights-and-fog), set `distance` to where the fog gets thick: the shade is
  drawn over the fog.
- `tint` gives the shade a colour: a dark blue or purple looks softer than black in a bright scene.

## Functions

| Function | What it does |
|---|---|
| `ao-posts(opts=nil)` | The post passes, a list of three commands for the end of the group with the 3D. `opts` has any of the keys below. |

| Key | Default | Meaning |
|---|---|---|
| `radius` | 0.8 | How far things shade each other, in world units. |
| `distance` | 60 | How far from the camera there is shade, in world units. |
| `strength` | 1.5 | How dark the shade is. 0.5 is faint and 3 is heavy; keep it above 0. |
| `tint` | `[0, 0, 0]` | The colour (linear, 0 to 1) that full shade multiplies the picture by. |

`ao-defaults` holds the defaults. The shaders are `ao-find` and `ao-smooth`; a game can copy the
plugin's folder and change them.

## Cost

It costs nothing per mesh and three passes over the picture: the first reads the depth 18 times a
pixel, the other two 6 times each. The cost grows with the window's size and not with the scene.
On a
GTX 1060 at 1920x1080 it takes about 2.8 ms a frame with the default `radius`: 1.9 ms to find the
shade and 0.9 ms to smooth it. Give players a switch for slow graphics cards.

## Limits

- It sees only what is in the picture. A thing just past the edge, or hidden behind another, shades
  nothing, and seen from straight above a wall taller than `radius` doesn't shade the floor.
- It darkens the finished picture, so sunlit and glowing surfaces get darker too, and not only the
  ambient light.
- See-through meshes count as solid: a window pane shades and is shaded, and what is behind it gets
  no shade. Meshes with `blend: add` count as not there.
- The surfaces it covers come out solid. A half see-through edge of a mesh in a group without a sky
  turns opaque.
