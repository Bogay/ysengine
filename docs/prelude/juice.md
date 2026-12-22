# juice: screen shake, flash, hitstop and slow-mo

Screen shake, flash, hitstop and slow-mo, plus a camera. Everything is pure:
the juice timers live in your state under `"juice"` (created on first use),
and the screen moves through the engine's `group` draw command. The
`examples/games/juice` sample uses all of it.
The code is in [`crates/gay-core/prelude/60-juice.ys`](../../crates/gay-core/prelude/60-juice.ys).

## Using it

```yaml
defn update(s in):
  s =: juice-tick(s in.dt)        # advance the timers by real time, once per update
  dt =: juice-dt(s in.dt)         # game time: 0 during hitstop, scaled in slow-mo
  # ... move things by dt; on a hit:
  #   s =: juice-shake(s 6 0.25)
  #   s =: juice-hitstop(s 0.05)
  =>: s

defn view(s):
  juice-view(s W H cons(camera-view(s.cam W H world(s)) hud(s)))
```

`juice-view` shakes everything you pass it (HUD included; leave the HUD out of
it and put it after if you want a steady HUD) and draws the flash over the top.
`post` commands among them stay outside the shake, after the flash, so they
cover the whole frame.
Turn-based games get `dt` 0, so timers don't advance there.

## Juice

| Function | What it does |
|---|---|
| `juice-tick(s dt)` | Advances every timer by `dt` seconds. Call it once per update with the real `dt`. |
| `juice-shake(s strength secs)` | Shakes up to `strength` pixels, fading out (quadratically) over `secs`. A weaker shake doesn't cut a stronger one short. |
| `juice-shake-amount(s)` | How far the screen shakes right now, in pixels. |
| `juice-shake-offset(s)` | `[dx dy]` of the shake now. Deterministic: it depends only on the state, not on `roll`. |
| `juice-flash(s color secs)` | Flashes the screen with `color`, fading out over `secs`. |
| `juice-flash-alpha(s)` | Opacity of the flash now, 1 down to 0. |
| `juice-flash-rect(s w h)` | The flash as a full-screen `rect`, or nil. |
| `juice-hitstop(s secs)` | Freezes game time for `secs` (keeps the longer of two stops). |
| `juice-slowmo(s factor secs)` | Runs game time at `factor` (0.5 is half speed) for `secs`. |
| `juice-dt(s dt)` | Game time for this update: 0 in hitstop, `dt * factor` in slow-mo, else `dt`. |
| `juice-stopped?(s)` | True during hitstop. |
| `juice-view(s w h cmds)` | `cmds` in a `group` moved by the shake, plus the flash rect on top. |
| `juice-fade(color a)` | `color` with its alpha multiplied by `a`. Takes `"#rgb"`, `"#rrggbb"`, `"#rrggbbaa"`, `[r g b a]`, `"white"` and `"black"`. |

## Camera

A camera is a map: `"x"`, `"y"` (the world point shown at the screen centre),
and optional `"zoom"` (default 1) and `"rot"` (radians, default 0). The
[camera](camera.md) module steps the same map with a dead zone, limits, a
camera shake (with rotation) and pixel snap, and reads a scene file's
`camera:`; the functions here keep working on it.

| Function | What it does |
|---|---|
| `camera-view(cam w h cmds)` | Draws world-space `cmds` through the camera on a `w` x `h` screen (a `group`). |
| `camera-follow(cam x y rate dt)` | Moves the camera toward `(x, y)`. Higher `rate` catches up faster; the motion is the same at any tick rate. |
| `camera-to-world(cam w h px py)` | Screen point to world `[x y]`, for example for the mouse. |
| `camera-to-screen(cam w h x y)` | World point to screen `[px py]`. |
