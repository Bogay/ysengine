# windows: helpers for games with several windows

An optional plugin, not part of the prelude, for games that open more windows
or read where their windows are ([Windows](../game-api.md#windows)): each
window's box on the desktop, the mouse on the desktop, points between the
desktop and a window's canvas, overlaps, shrinking, pushing and following
windows, and the `window` effects. It is plain YS in
[`plugins/windows/`](../../plugins/windows/).

## Using it

Name it in `config()`'s `requires:` (as [`examples/games/portholes`](../../examples/games/portholes/)
does), usually with `window: {moves: true}`:

```yaml
defn config()::
  title: My game
  window: {moves: true}
  requires: [windows]
```

Every name starts with `window-`. A **box** is `[x y w h]` in desktop pixels, the
units of `input.windows` and the `window` effect. The helpers assume a window's
canvas is the size of the window (one canvas pixel per desktop pixel), as when
a game sizes each canvas from `input.windows`.

## Reading windows

`window-box(in id)` is a window's box, `window-boxes(in)` every window's, and `window-moves?(in)` says
whether windows can be placed and read here (not on Wayland or in `shot`). The
[API reference](https://gay-engine-website.bogay.workers.dev/doc/windows/)
lists every function, from the comments in the plugin's source.

## Points and boxes

Functions such as `window-overlap(a b)`, `window-push(b side d)` and `window-clamp(b area)` work on
boxes, and `window-to(in id p)` and `window-from(in id p)` turn a point of the desktop into one of a
window's canvas and back.

## Effects

`window-open(id canvas opts)` opens a window, `window-set(id opts)` changes it, `window-place(id b)`
puts it at a box and `window-shut(id)` closes it.

A shrinking arena, where the main window closes in a little each second unless
the player pushes a side back out:

```yaml
defn update(s in):
  b =: window-box(in "main")
  cond:
    not(b): s
    get(in.pressed "right"): fx(s window-place("main" window-push(b "right" 40)))
    else: fx(s window-place("main" window-shrink(b (10 * in.dt) [200 150])))
```

Positions come back as input a frame later, so read the box from `in` each
update rather than keeping your own copy. Where `window-moves?(in)` is false
the boxes are nil and `window` effects can't place windows, so give the game a
way to play in one window too.
