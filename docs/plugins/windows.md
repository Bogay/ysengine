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

| Function | Gives |
| --- | --- |
| `window-moves?(in)` | whether windows can be placed and read here (not on Wayland or in `shot`) |
| `window-box(in id)` | window `id`'s box, or nil while its place is unknown |
| `window-boxes(in)` | every placed window's box, by id |
| `window-closed(in)`, `window-closed?(in id)` | the windows the player closed since the last update |
| `window-under-mouse(in)` | the window the mouse is over, or `"main"` |
| `window-mouse(in)` | the mouse on the desktop, `[x y]`, or nil |
| `window-monitor(in)` | the primary monitor's box |

## Points and boxes

| Function | Gives |
| --- | --- |
| `window-to(in id p)` | desktop point `p` in window `id`'s canvas |
| `window-from(in id p)` | point `p` of window `id`'s canvas on the desktop |
| `window-contains?(b p)` | whether box `b` holds point `p` (its far edges are outside) |
| `window-overlap(a b)` | the box `a` and `b` share, or nil when they don't overlap |
| `window-bounds(boxes)` | the smallest box around them all |
| `window-center(b)`, `window-centered(b c)` | a box's centre; the box moved to centre `c` |
| `window-shrink(b d least)` | `d` smaller on every side around its centre, never under `least` `[w h]` (a negative `d` grows it) |
| `window-push(b side d)` | one side (`"left"`, `"right"`, `"top"`, `"bottom"`) pushed out by `d` |
| `window-follow(b c step)` | moved at most `step` towards having its centre at `c` |
| `window-clamp(b area)` | moved inside `area`, say `window-monitor(in)` |

## Effects

| Function | Effect |
| --- | --- |
| `window-open(id canvas opts)` | opens window `id` showing `canvas`; `opts` holds the other fields (`xy`, `size`, `title`, `transparent`, `decorations`, `always-on-top`, `click-through`, `focus`) |
| `window-set(id opts)` | changes window `id` |
| `window-place(id b)` | puts window `id` at box `b` |
| `window-shut(id)` | closes window `id` |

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
