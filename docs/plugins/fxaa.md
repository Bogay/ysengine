# fxaa: smooth edges in 3D

An optional plugin for 3D scenes: the edges of meshes lose their stair steps. The engine draws 3D
with hard pixels, which shows most on slanted edges, on a big screen and while the camera moves. It
is plain YS in [`plugins/fxaa/`](../../plugins/fxaa/): one
[post pass](../drawing.md#post-processing) (FXAA) that finds the edges in the finished picture and
blends them, so the meshes and their shaders stay as they are.

## Using it

Put the 3D in a group and the post at its end, so the HUD drawn after the group stays sharp:

```yaml
defn config()::
  title: My game
  engine: '0.7'
  requires: [fxaa]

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

defn view(s):
  =>: vector(
    hash-map("group" conj(world(s) fxaa-post()))
    {"text" "Score 0" "x" 10 "y" 10})
```

With other posts, it goes after those that belong to the scene, such as [ao](ao.md), and before
those that add grain or bend the picture: it takes grain for edges.

## Functions

| Function | What it does |
|---|---|
| `fxaa-post(soft=0.5)` | The post pass, one command for the end of the group with the 3D. `soft` (0 to 1) is how much single dots and thin lines are softened: 0 smooths only edges and keeps textures at their sharpest. |

The shader is `fxaa-smooth`; a game can copy the plugin's folder and change it.

## Cost

It costs nothing per mesh. The pass reads each pixel of the picture and about 40 around it, so the
cost grows with the window's size and not with the scene. On a GTX 1060 at 1920x1080 it takes about
1.25 ms a frame, 0.3 of it for having a post pass at all. Give players a switch for slow graphics
cards.

## Limits

- It sees only the finished picture. A thing thinner than a pixel, such as a far fence or wire, is
  drawn in pieces, and the pass softens the pieces but can't join them. Make such things thicker far
  away, or leave them out ([`lod`](../3d.md#simpler-meshes-far-away)).
- Fine detail in textures gets a little softer. `fxaa-post(0)` keeps most of it.
- Text and pixel art inside the group are smoothed too, so draw them after it.
