# camera: a 2D camera that follows a target

A 2D camera that follows a target, waits inside a dead zone, keeps the view
inside the level, shakes and snaps to whole pixels. It is the same camera map
[juice](juice.md)'s `camera-view` already draws through, so `camera-view`,
`camera-follow`, `camera-to-world` and `camera-to-screen` keep working on it;
this module adds the settings and the step. Everything is pure and
deterministic (the shake noise comes from the camera's own clock), so the same
steps give the same camera in replays and online games. `examples/games/maze` shows it.
The code is in [`crates/gay-core/prelude/73-camera.ys`](../../crates/gay-core/prelude/73-camera.ys).

## The camera map

| Key | What it is |
|---|---|
| `x`, `y` | The world point shown at the screen centre. |
| `zoom` | Default 1; 2 shows everything twice as big. |
| `rot` | Radians, default 0. |
| `offset` | `[dx dy]` added to the target: look ahead, or a bit above the player. |
| `smoothing` | How fast the camera catches up, per second (the `rate` of `camera-follow`). 0 or none: locked to the target. The motion is the same at any tick rate. |
| `drag` | `[hx hy]` (or one number): a dead zone, half-size in world pixels. The camera doesn't move while the target is inside it, then keeps the target on its edge. |
| `limits` | `[x0 y0 x1 y1]` in world pixels: the view's edges stay inside. A level narrower (or shorter) than the view at this zoom is centred on that axis. In a scene file, `tilemap` means the bounds of the tilemap layers. |
| `snap` | `true`: round the camera so world pixels land on whole screen pixels (pixel art). |
| `shake` | `{max rot decay freq}` for `camera-shake`; any key left out comes from `camera-shake-defaults`: `max` 12 px and `rot` 0.05 rad at full trauma, `decay` 1.5 trauma per second, `freq` 18 (how often the noise changes direction per second). |
| `follow` | An entity id; only the scene glue below reads it. |

`camera-step` also keeps these runtime keys in the map: `trauma` (0..1),
`clock` (seconds stepped, for the shake noise) and `shift` (`[dx dy drot]`: what
shake and snap added to `x`, `y` and `rot` this step; the next step takes it
off again). So between steps a game may still set `x`, `y`, `zoom` or `rot`
itself, say to cut to another room.

## Functions

| Function | What it does |
|---|---|
| `camera-step(cam target w h dt)` | Steps the camera by `dt` toward `target` (`[x y]` in world pixels, or `nil` to stay put) on a `w` x `h` screen: drag zone, then smoothing, then limits, then shake, then snap. |
| `camera-shake(cam trauma)` | Adds `trauma` (capped at 1). The shake is trauma squared times `shake.max` (offset) and `shake.rot` (rotation); trauma falls by `shake.decay` per second, so small hits shake a little and big ones a lot. |
| `camera-shake-amount(cam)` | How strong the shake is now, 0..1 (trauma squared). |
| `camera-limits-of(file)` | The bounds `[x0 y0 x1 y1]` of a scene file's tilemap layers (their `x`, `y`, cell `size` and longest row), or nil when it has none. |
| `camera-shake-defaults` | The `shake` settings used for keys a camera leaves out. |
| `camera-pan-zoom(cam in w h opts)` | Pans and zooms a canvas with the mouse, as an editor or map view does: dragging with the middle or right button pans, the wheel zooms about the pointer. See below. |
| `camera-zoom-at(cam w h x y zoom)` | Sets the zoom and keeps the world point under screen point `x`,`y` where it is. |

```yaml
defn update(s in):
  hero =: move-hero(s.hero in)
  cam =: camera-step(s.cam vector(hero.x hero.y) W H in.dt)
  cam2 =: if(in.pressed.space camera-shake(cam 0.5) cam)
  =>: merge(s hash-map("hero" hero "cam" cam2))

defn view(s):
  cons: camera-view(s.cam W H world(s)) hud(s)    # the HUD stays on the screen
```

`juice-shake` ([juice](juice.md)) is still there for a shake of the whole
screen, HUD and all; `camera-shake` moves only what is drawn through the camera.

## Pan and zoom

`camera-pan-zoom` gives a canvas, a map or a level editor the usual mouse
controls in one call per tick:

```yaml
defn update(s in):
  merge s:
    cam: camera-pan-zoom(s.cam in W H {"area" [0 40 W (H - 40)]})
```

- A drag with any button in `pan` pans, so the world moves with the pointer at any
  zoom. A drag must start with a press inside `area`, but goes on when the pointer leaves it;
  the camera keeps `panning` true meanwhile.
- The wheel zooms about the pointer (the world point under it stays put), by
  `step` per notch, within `zoom`. It works only inside `area`.

| Option | Default | What it does |
|---|---|---|
| `area` | the screen | `[x y w h]` on the screen where the mouse counts, so a toolbar or panel beside the canvas keeps its clicks and wheel. |
| `pan` | `["mouse-middle" "mouse-right"]` | The keys whose drag pans. |
| `space` | false | Space + left drag pans too, as in drawing apps. |
| `zoom` | `[0.25 8]` | The smallest and largest zoom. |
| `step` | 1.15 | How much one wheel notch zooms. |
| `on` | true | false ignores the mouse and ends a drag, say while a dialog is open. |

Draw through it with `camera-view` and turn clicks into world points with
`camera-to-world`, as for any camera.

## Scene camera

A [scene file](scene.md#scene-files) may have a top-level `camera:` with any of
the keys above, all optional:

```yaml
# scenes/level.yaml
camera:
  follow: player          # entity id; its posed pos (body, timeline) is the target
  offset: [0, -24]        # look a bit above the player
  zoom: 2
  smoothing: 6            # 0 = locked
  drag: [48, 32]          # dead zone half-size in world px
  limits: tilemap         # or [x0, y0, x1, y1]
  snap: true
  shake: {max: 12, rot: 0.05, decay: 1.5, freq: 18}
```

The camera lives in `s["camera"]`. The scene glue:

| Function | What it does |
|---|---|
| `scene-camera-init(s file w h)` | Puts the camera of `file` (a spawned file, or its name) into `s["camera"]` for a `w` x `h` screen, centred on its `follow` target plus `offset` (else on its `x`/`y`, else on the middle of its limits) and inside its limits. `limits: tilemap` becomes the tilemap layers' bounds here. It also keeps `"file"` (the file's name), `"screen"` (`[w h]`) and `"home"` (`[x y]` where it started, which parallax measures from). |
| `scene-camera-step(s in)` | Steps `s["camera"]` by `in.dt` toward its `follow` entity as `scene-posed` gives it (so a body or a timeline clip moves the target too). The screen is `in.screen` (resizable games), else the size `scene-camera-init` got. A missing entity leaves the camera where it is; no camera, no change. |
| `scene-camera-view(s w h cmds)` | World-space `cmds` through `s["camera"]`: one `group` command (a plain group without a camera). A command with `parallax` is shifted by `(1 - p)` times how far the camera is from its `home`, and a repeating image layer is drawn across the view (see [scene](scene.md#parallax-and-image-layers)). |
| `scene-camera-shake(s trauma)` | `camera-shake` on `s["camera"]`. |
| `camera-mouse(s in w h)` | The world point `[x y]` under the mouse through `s["camera"]` (the mouse itself without one). |

```yaml
defn init(env):
  s =: first(fx-split(scene-spawn({} scene-file(env "level"))))
  =>: scene-camera-init(s "level" W H)

defn update(s in):
  scene-camera-step(move-player(s in) in)   # after the player has moved

defn view(s):
  cons: scene-camera-view(s W H scene-draw(s)) hud(s)
```

Notes:

- Write the followed entity's `pos` when it moves (or give it a body, or a
  timeline clip): the camera follows the entity, not a separate player map.
  `examples/games/maze` writes its player's centre into `s["entities"]["player"]["pos"]`.
- Picking works through the camera as it is: picks follow `group` transforms,
  so `pick-mouse` finds what is under the mouse in the world. Use
  `camera-mouse` for the world point itself (to click a tile, say).
- A live edit of the scene file doesn't change a running camera. Call
  `scene-camera-init` again from your `scene-edited` to pick up new settings
  (`examples/games/maze` restarts the level, which does that).
- Limits ignore `rot`; a turned view can show past them.
- Snap rounds `x * zoom - w / 2` to a whole number. It only lines pixels up
  while `rot` is 0, and the shake still moves by whole pixels.
- The camera is per scene file; entities have no camera field.
- The [editor](../editor.md) edits `camera:` in the inspector's Scene section
  (nothing selected) and draws it over the view; Preview camera shows the
  game's start view. `--cmd` has `scene-set` (`{cmd: scene-set, path:
  camera.zoom, value: 2}`). While editing, it takes `s["camera"]` back out of
  the view so scene coordinates line up, so keep the scene camera there.
