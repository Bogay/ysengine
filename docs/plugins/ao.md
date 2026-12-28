# ao: darker corners and contact shadows

An optional plugin for 3D scenes: corners, cracks and the ground under things get a little less
light, as they do in a real room (ambient occlusion). It makes plain meshes look as if they stand on
the floor. A game wants it when its scenes have much even light and few shadows. It is plain YS in
[`plugins/ao/`](../../plugins/ao/): [post passes](../drawing.md#post-processing) that work on the
finished picture and its depth, so the meshes and their shaders stay as they are.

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

`ao-posts(opts=nil)` returns the post passes, a list of commands for the end of the group with the 3D
([API reference](https://gay-engine-website.bogay.workers.dev/doc/ao/)). `opts` takes these keys:

| Key | Default | Meaning |
|---|---|---|
| `radius` | 0.8 | How far things shade each other, in world units. |
| `distance` | 60 | How far from the camera there is shade, in world units. |
| `strength` | 1.5 | How dark the shade is. 0 is none, 0.5 is faint and 3 is heavy. |
| `tint` | `[0, 0, 0]` | The colour (linear, 0 to 1) that full shade multiplies the picture by. |
| `size` | 0.5 | How big the image is that the shade is worked out in, a share of the picture's. 1 is a little finer on thin things and costs more than twice as much ([Cost](#cost)). |

`ao-defaults` holds the defaults. The shaders are `ao-find`, `ao-smooth` and `ao-darken`; a
game can copy the plugin's folder and change them.

## Cost

It costs nothing per mesh. Three passes work on an image of half the picture's size (`size`), and one
puts the shade on the whole picture. The cost grows with the window's size and not with the scene.
On a GTX 1060 at 1920x1080 all of it takes about 1.6 ms a frame, and about 3.5 ms with `size: 1`.
Give players a switch for slow graphics cards.

## Limits

- It sees only what is in the picture. A thing just past the edge, or hidden behind another, shades
  nothing, and seen from straight above a wall taller than `radius` doesn't shade the floor.
- It darkens the finished picture, so sunlit and glowing surfaces get darker too, and not only the
  ambient light.
- See-through meshes count as solid: a window pane shades and is shaded, and what is behind it gets
  no shade. Meshes with `blend: add` count as not there.
