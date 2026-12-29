# input: actions instead of keys

Name what the player does (`"jump"`, `"left"`) instead of which key they press,
and keep the keys for each action in a binding map. Bindings are plain data, so
a game can keep them in its state, read them from `config()`, and change them
while it runs (a key-remapping menu, or the browser REPL).
The code is in [`crates/gay-core/prelude/30-input.ys`](../../crates/gay-core/prelude/30-input.ys).

```yaml
binds =:: {"jump": ["space", "z"], "left": ["left", "a"], "right": ["right", "d"]}

defn update(s in):
  act =: input-actions(in s.binds)
  vx =: input-axis(act.held "left" "right") * 120
  if act.pressed.jump: jump(s) s
```

## Bindings

- A binding map gives each action a list of key names, using the same names as `input.keys` (see
  "Key names" in [the game API](../game-api.md#updatestate-input)). Mouse buttons (`mouse-left`,
  `mouse-right`, `mouse-middle`), gamepad buttons (`pad-a`, `pad-start`, the d-pad as `pad-up` ...,
  a stick pushed past halfway as `pad-lstick-left` ...) and the wheel (`wheel-up`, `wheel-down`,
  which are only ever pressed) are key names too: `{"fire" ["space" "mouse-left" "pad-rb"]}`.
- `default-actions` binds `left right up down` to the arrows, WASD, the d-pad and
  the left stick, `confirm` to enter, space and `pad-a`, and `cancel` to escape,
  backspace and `pad-b`. Add your own with
  `merge(default-actions {"jump" ["z"]})`.
- To make bindings rebindable, put them in the state in `init`, for example
  `binds:: env.binds || default-actions`. Passing the old state to `init` on a
  restart then keeps them. To take them from `config()` instead, add a
  `binds:` entry there and read it with `config().binds`.

## Reading actions

| Function | What it does |
| --- | --- |
| `input-actions(in binds)` | `{"held" {...} "pressed" {...} "released" {...}}`. Each inner map holds only the actions that are on, as `"action" true`, so `act.pressed.jump` is nil (falsy) when jump was not pressed. |
| `action-held?(in binds action)`, `action-pressed?(...)`, `action-released?(...)` | Check one action. An unknown action is never on. |
| `input-axis(m neg pos)` | Turns two opposite actions in one of those maps into -1, 0 or 1. When both are on they cancel out to 0. Use `act.held` for movement and `act.pressed` for one step per key press. |
| `input-vec(m left right up down)` | `[x y]` from four actions. Diagonals give `[1 1]` and so on; it is not normalized. |

## Changing bindings

| Function | What it does |
| --- | --- |
| `rebind(binds action keys)` | Replaces an action's keys. `keys` is one key name or a list. |
| `bind-key(binds action key)` | Adds a key to an action and takes it off every other action, so one key never triggers two actions. |
| `unbind-key(binds key)` | Removes a key from every action. |
| `pressed-key(in)` | The key pressed in this update (the first by name when there are several), or nil. Mouse and gamepad buttons count, so a remap menu can bind them too. Pair it with `bind-key` in a "press a key" menu: |

```yaml
defn update-remap(s in):
  k =: pressed-key(in)
  if k:
    merge s::
      binds:: bind-key(s.binds s.remapping k)
      remapping: null
    =>: s
```

## The input actions file

A game can keep its actions in `input.yaml` at its root instead of in code. The
engine reads it with the scene files and passes it to `init`, raw, as
`env.input` (`{}` when there is none). It ships in bundles and the browser.

```yaml
# input.yaml (examples/games/inputs/input.yaml is a fuller one)
format: 1                  # optional; a newer format than the engine reads is an error
deadzone: 0.2              # sticks and triggers below this give 0 strength (default 0.2)
actions:
  left:  [left, a, pad-left, pad-lstick-left]
  right: [right, d, pad-right, pad-lstick-right]
  jump:  [space, z, pad-a]
  fire:  {keys: [x, mouse-left, pad-rt], repeat: 0.15}   # held: pressed again every 0.15 s
```

The scene editor's **Input** tool edits this file (press a key to bind it), and
so do its `bind` / `unbind` / `input-*` commands for agents: see
[the editor](../editor.md#input).

An action is a list of key names, or a map with `keys` and `repeat` (seconds).
A `touch:` section places on-screen touch controls; see
[Touch controls](#touch-controls).

| Function | What it does |
| --- | --- |
| `input-binds(env)` | The binding map to start with: `default-actions`, then the file's actions (each replaces the default of the same name), then the player's rebinds saved in the reserved `"_input"` save slot (games saved before 0.2 kept them in `"input"`, which is read while there is no `"_input"`). Keep it in the state: `binds:: input-binds(env)`. When the file sets `deadzone`, the map holds it as `"deadzone"`, a number rather than an action; every function here skips it. |
| `input-file-binds(file)` | The same without the saved rebinds. `file` is the file's data or the env. |
| `input-save-binds(binds env)` | The save effect that keeps the player's rebinds: only the actions that differ from the file (so a later change to the file still reaches the rest), as `{"_save" ... "slot" "_input"}`. With no differences it saves no actions. The second argument is the env `init` got, or the file's data if the game keeps that instead (env isn't around in `update`, so keep `env.input` in the state). |
| `input-file-edited(binds old new)` | While `run` is going, a change to `input.yaml` reaches `scene-edited` as the edit's `"input"` (the whole new file, `{}` when deleted). This gives the new file's bindings with the player's rebinds kept over them. A game that leaves it out sees the file on the next start. |

```yaml
defn init(env)::
  binds:: input-binds(env)
  file:: env.input
  act: null

defn scene-edited(s edit):
  if contains?(edit "input"):
    then: assoc(s "binds" input-file-edited(s.binds s.file get(edit "input")) "file" get(edit "input"))
    else: s
```

## Strength and repeat

- `input-actions(in binds)` also returns `"strength"`: how far each action is on,
  0..1, for the actions that are on at all. Keys and buttons give 1. Stick
  directions (`pad-lstick-left`, `pad-rstick-down` ...) and triggers (`pad-lt`,
  `pad-rt`) give their analog value past the dead zone, rescaled so it starts at
  0 there and still reaches 1. An action takes the strongest of its keys. A
  stick only counts as held at halfway, so its strength starts before `held` does.
- `action-strength(in binds action)` is one action's strength.
- `input-axis` and `input-vec` take the strength map too, and then give analog
  values: `input-axis(act.strength "left" "right")` is -1..1, like Godot's
  `get_axis`.
- `input-actions(in binds prev)`, with the last update's result as `prev` (nil
  at first), counts how long each action has been held (`"time"`, seconds, from
  `input.dt`) and honours `repeat`: a held action with `repeat: 0.15` is in
  `"pressed"` again (and in `"repeated"`) each time its held time passes a
  multiple of 0.15 s. Keep the result in the state:

```yaml
defn update(s in):
  act =: input-actions(in s.binds s.act)
  s =: assoc(s "act" act)
  if act.pressed.fire: shoot(s) s
```

## Buffered presses and combos

With `prev`, the result also keeps `"recent"`: the presses of the last second, oldest
first, as `[action age]` (age in seconds, at most 16 entries; presses in the same tick go
in name order). Three helpers read it:

| Function | What it does |
| --- | --- |
| `action-buffered?(act action secs)` | Was `action` pressed within the last `secs` (this tick included), and not consumed since? This is a **jump buffer**: a jump pressed a few frames before landing still jumps when the player lands. |
| `action-consume(act action)` | Forget the buffered presses of `action` (and its press this tick), so one press does one thing. Keep the returned act in the state. |
| `input-combo?(act actions window)` | Did the last presses spell out `actions`, in order, each at most `window` seconds after the one before, ending this tick? Any other press in between breaks it, as in a fighting game. Only real presses count, not `repeat`s: `input-combo?(act ["down" "right" "punch"] 0.3)`. |

Pair the buffer with **coyote time**, `grace-tick` and `grace?` from the
[timer](timer.md) module, so a jump also works just after running off a ledge:

```yaml
binds =:: {"jump": ["space", "up", "pad-a"]}

defn hero(s in):
  act =: input-actions(in binds s.act)
  s =: grace-tick(s "ground" on-ground?(s) in.dt)
  jump =: action-buffered?(act "jump" 0.12) && grace?(s "ground" 0.1)
  act =: if(jump action-consume(act "jump") act)
  s =: if(jump grace-end(s "ground") s)
  s =: assoc(s "act" act)
  =>: if(jump assoc(s "vy" -430) s)
```

`examples/games/tumble`'s hero jumps this way.

## Rebinding menus

- `input-binds-conflicts(binds)` lists keys bound to more than one action, as
  `{key [action ...]}`. `bind-key` never makes one; a hand-written file can.
- `key-label(key)` is how a key reads in a menu or a prompt: `"Space"`, `"W"`,
  `"Left arrow"`, `"Left click"`, `"Wheel up"`, `"A (pad)"`, `"D-pad up (pad)"`,
  `"L stick left (pad)"`, `"Jump (touch)"`.
- `ui-rebind-list(ui id rect binds opts)` (in `79-ui-rebind.ys`, on the
  [ui](ui.md) kit) draws one row per action, its name on the left and its keys
  on the right, and returns `[ui binds]`. Click a row, or focus it and press
  confirm, then press the new key: `bind-key` moves it there. Escape cancels.
  Mouse and pad buttons bind too. It emits `"change"` when the binds changed, so
  that is the time to save. `opts`: `"actions"` (which, in order; default every
  action, sorted), `"labels"` (`{action text}`), `"row"` (row height; default the
  rect split evenly), `"font"`, `"size"`. `ui-rebind-waiting(ui id)` is the action
  waiting for a key, or nil: leave your own Escape alone while it is set.

```yaml
defn update(s in):
  ui =: ui-begin(s.ui in)
  r =: ui-rebind-list(ui "keys" [40 60 400 240] s.binds {"actions" ["left" "right" "jump" "fire"]})
  ui =: ui-end(r.0)
  s =: assoc(s "ui" ui "binds" r.1)
  if ui-changed?(ui "keys"): fx(s input-save-binds(r.1 {"input" s.file})) s
```

## Gamepad sticks and triggers

`input.pads` lists the connected gamepads (see "Gamepads" in [the game
API](../game-api.md#updatestate-input)). Their buttons already work through bindings; these read the
analog values from whichever pad is in use. For a player on each pad, use the
[couch](../plugins/couch.md) plugin.

| Function | What it does |
| --- | --- |
| `input-stick(in side)` | `[x y]` for the `"left"` or `"right"` stick of the first pad that is pushing it past `stick-deadzone` (0.2), or `[0 0]`. Values are rescaled so they start at 0 at the dead zone and still reach 1, and y is positive down. |
| `input-trigger(in side)` | How far the `"left"` or `"right"` trigger is pulled, 0 to 1, on any pad. |
| `input-move(in binds)` | `[x y]` for walking: the left stick when it is pushed, otherwise the held `left right up down` actions of `binds` as -1, 0 or 1. |

```yaml
mv =: input-move(in default-actions)
merge s::
  x:: s.x + (mv.0 * SPEED * in.dt)
  y:: s.y + (mv.1 * SPEED * in.dt)
```

## Mouse wheel, motion and typing

| Function | What it does |
| --- | --- |
| `mouse-wheel(in)` | How far the wheel turned since the last update, in lines, positive toward you. It is 0 when the input has no mouse. |
| `mouse-delta(in)` | How far the mouse moved since the last update, `[dx dy]` in canvas pixels (`[0 0]` in an input from before it existed). |
| `mouse-locked?(in)` | True while the pointer is locked: `input-cursor("lock")` hides it and holds it in the window, the position stays put and `mouse-delta` keeps coming at the window's edge, for mouse look. Any other cursor lets it go. In the browser the lock takes hold only after a click, and Escape lets it go until the next click on the canvas, so read `mouse-locked?` rather than remembering that you asked: |

```yaml
yaw =: if(mouse-locked?(in) (s.yaw - (mouse-delta(in).0 * 0.006)) s.yaw)
look =: when(in.pressed.mouse-right input-cursor(if(mouse-locked?(in) "default" "lock")))
```
| Function | What it does |
| --- | --- |
| `typed-text(in)` | The text typed since the last update, or `""`. Enter is in it as `"\n"`, in its place among the letters typed in the same update (it is also pressed as `enter`); other control keys (backspace, tab, escape) are only keys. A letter typed with Ctrl, Alt or Cmd held is a shortcut and types nothing (AltGr, and Option on a Mac, still type). |
| `type-into(s in)` | Edits a one-line string the way a text box does: backspace (pressed, or held down so it repeats) removes the last character, then the typed text is added without line breaks. Enter is left to the game. |

```yaml
name:: if(in.pressed.enter s.name type-into(s.name in))
```

## Tools: clipboard, cursor, clicks and tick rate

For editors and other tools. The effects go back with the state, as in
`fx(s input-copy(s.text))`.

| Function | What it does |
| --- | --- |
| `input-copy(text)` | The effect that puts text on the system clipboard. |
| `input-paste(in)` | The text pasted with Ctrl+V (Cmd+V on a Mac) in this update, or `""`. The same update also has `v` pressed, with `ctrl` held on Ctrl+V, so don't let a text box type the `v` too: `type-into` doesn't, since Ctrl+V types no text. |
| `input-preedit(in)` | The text an IME (input method) is composing on the desktop and in the browser, or `""`; `input-preedit-cursor(in)` is `[from to]`, the cursor or selection in it as character indexes, or nil. It is a level (it stays until the IME changes it), not shared online, and the text it commits arrives in `input.text`. The IME is off until the game returns the effect `{"ime" {"x" x "y" y "w" 2 "h" line-height}}` (the caret's canvas rect, where the candidate window goes; `{"ime" false}` ends it). `ui-text-field` and `ui-text-area` do all of this; a hand-made text box draws `input-preedit` at its caret. The browser works the same: while the effect is on, a hidden text area at the caret has the focus (its `cursor` is the end of the text); game keys work again when it is off. |
| `input-cursor(name)` | The effect that sets the mouse cursor: `default pointer text move grab grabbing crosshair ew-resize ns-resize not-allowed`, `none` to hide it over the game, or `lock` (see `mouse-locked?`). It stays until the next one, so emit it when the shape should change, not every update. |
| `input-cursor-image(name hot)` | The effect that makes `assets/<name>.png` the mouse cursor; `hot` is the pixel `[x y]` that points, from the image's top left (`[0 0]` when left out). Keep cursor images small (32 x 32 is common; browsers ignore cursors over 128 x 128). In the browser it is a CSS `cursor: url(...)`. |
| `input-rumble(pad strong weak secs)` | The effect that shakes gamepad `pad` (its `id` in `input.pads`, or `"all"`): `strong` drives the big low-frequency motor and `weak` the small high one, each 0 to 1, for `secs` seconds (at most 5). A new rumble replaces the one playing, and 0 secs stops it. Pads that can't rumble ignore it; `shot` prints it. `examples/games/juice` buzzes the pads with its screen shake, and `examples/games/inputs` rumbles on pad A and B. |
| `input-clicks(in)` | 1, 2 or 3 when a mouse button went down in this update as a single, double or triple click (presses of the same button within 500 ms and 4 pixels of each other), and 0 otherwise. A fourth quick click is 3 again. |
| `input-double-click?(in)` | True on the second click of a left-button double click (and not on the third). |
| `input-tick-rate(n)` | The effect that changes the update rate while the game runs, until the next `init`; 0 is turn-based. A turn-based tool can go real-time while something is dragged and back when it is let go. |
| `input-update-again()` | The effect that runs one more update of a turn-based game straight away (`input-woke(in)` is then `"again"`), and `input-wake-in(secs)` one after `secs` seconds (`"timer"`; `nil` cancels it). Neither does anything in a game that ticks, or online. |

A turn-based game (`tick-rate: 0`) updates only on presses, typing and pastes.
With `wake: [mouse-move]` in `config()` it also updates when the mouse moves (at
most once a frame) or a mouse button is let go, which is what hover highlights
and drags need without running 60 updates a second.

```yaml
defn config():: {tick-rate: 0, wake: [mouse-move]}

defn update(s in):
  cond:
    input-double-click?(in): open-item(s in)
    (input-paste(in) != ""): insert-text(s input-paste(in))
    else: s
```

`examples/games/inputs` shows all of it, with its actions in `examples/games/inputs/input.yaml` and
a rebinding screen (R) whose changes survive a restart. `examples/games/snake` uses the bindings:
its bindings live in the state, and the browser REPL can rebind them with `:set assoc(S "binds"
bind-key(S.binds "left" "j"))`.

## Touch

`input.touches` lists the fingers on the screen (see "Touch" in [the game
API](../game-api.md#updatestate-input)): `{"id" "x" "y" "pressed" "released"}` in canvas pixels,
sorted by id, with a finger that came up showing once more with `released`. Read the list directly
for gestures of your own:

```yaml
# Fingers that went down in this update.
taps =: filter(fn([t] t.pressed) get(in "touches" []))
# Fingers still down.
held =: remove(fn([t] t.released) get(in "touches" []))
```

Mouse UIs work on a touch screen without this: on the desktop the first
finger down moves the mouse and holds `mouse-left`, and the browser clicks
the mouse on a tap. `examples/games/inputs` draws a circle under each finger.

### Touch controls

For a phone, `input.yaml` can put buttons and a stick on the screen. The
prelude draws them and hit-tests the fingers, so they look and work the same
on the desktop, in the browser and in a replay (there are no HTML overlays).

```yaml
touch:
  jump: {button: [-70, -70, 44], anchor: bottom-right, label: A, action: jump}
  menu: {button: [10, 10, 80, 30], label: Menu}            # [x y w h]: a rect
  move: {stick: [90, -90, 60], anchor: bottom-left, actions: [left, right, up, down]}
```

- `button: [x y r]` is a circle around (x, y); `button: [x y w h]` is a rect
  with its top left at (x, y). `stick: [x y r]` is a stick around (x, y).
- x and y count from the `anchor`: `top-left` (the default), `top`,
  `top-right`, `left`, `center`, `right`, `bottom-left`, `bottom` or
  `bottom-right`, so `[-70, -70, 44]` from `bottom-right` stays 70 pixels in
  from that corner on any canvas size. The size is `input.screen` for a
  resizable game, else the env's `width` and `height`: `input-binds(env)`
  keeps them in the binding map as `"touch-screen"`. A game that rebuilds
  its bindings later from the file (a Reset button) should keep the env's
  size along with it: `file:: select-keys(env ["input" "width" "height"])`,
  then `input-file-binds(s.file)`. Without either it is 640 x 480.
- `label` is drawn on a button.
- A button holds the key `touch-<name>` while a finger is on it (a finger
  sliding onto it presses it too, and sliding off releases it).
- A stick takes a finger that goes down on it and keeps it until it lifts,
  even outside the circle. It holds `touch-<name>` meanwhile, and
  `touch-<name>-left`, `-right`, `-up` and `-down` once pushed past halfway.
  Their strength in `act.strength` is how far it is pushed that way (0..1,
  past the binding map's dead zone), like a gamepad stick, so
  `input-axis(act.strength "left" "right")` moves slower when the stick is
  pushed part way.
- These keys bind like any other: `jump: [space, pad-a, touch-jump]`. A
  button's `action` and a stick's `actions` (the actions for left, right, up
  and down, in that order) add them to those actions for you.
  `key-label("touch-jump")` is `"Jump (touch)"`.

`input-file-binds` and `input-binds` keep the section in the binding map as
`"touch"` (like `"deadzone"` and `"touch-screen"`, not an action: rebinding, saving and the
rebinding menu skip it). `input-actions(in binds)` then reads `input.touches`
too, and adds `"touch"` to its result: what `touch-controls-view` draws.
Pass the last result as `prev` (`input-actions(in s.binds s.act)`) for exact
presses and releases and a stick that keeps its finger; without it a stick
only follows a finger over it.

| Function | What it does |
| --- | --- |
| `touch-controls-view(act)` | The draw commands for the controls, with the stick's knob where the finger pushes it and held buttons brighter. They show only after the player has touched the screen (kept in `act` through `prev`), so desktop players never see them. Put them last in the view, over the game. `touch-controls-view(act {"always" true})` shows them anyway; `"color"` (a `"#rrggbb"`, default white) tints them. |
| `touch-control-at(act x y)` | The name of the control at a canvas point, or nil. The mouse emulation also reaches the game (a tap clicks), so a game that reacts to clicks can skip the ones on a control: `when-not touch-control-at(act in.mouse.x in.mouse.y): ...` |
| `touch-controls-used?(act)` | True while a finger is on a control. |

```yaml
defn update(s in):
  act =: input-actions(in s.binds s.act)
  s =: assoc(s "act" act)
  # ... act.held.left, act.pressed.jump, input-axis(act.strength "left" "right")

defn view(s):
  concat: draw-game(s) touch-controls-view(s.act)
```

`examples/games/inputs` has a stick and three buttons: open it in the browser on a
phone (or with the browser's device toolbar) and touch the screen.
