# input actions (`src/prelude/30-input.ys`)

Name what the player does (`"jump"`, `"left"`) instead of which key they press,
and keep the keys for each action in a binding map. Bindings are plain data, so
a game can keep them in its state, read them from `config()`, and change them
while it runs (a key-remapping menu, or the browser REPL).

```yaml
binds =:: {"jump": ["space", "z"], "left": ["left", "a"], "right": ["right", "d"]}

defn update(s in):
  act =: input-actions(in s.binds)
  vx =: input-axis(act.held "left" "right") * 120
  if act.pressed.jump: jump(s) s
```

## Bindings

- A binding map gives each action a list of key names, using the same names as
  `input.keys` (see "Key names" in the README). Mouse buttons (`mouse-left`,
  `mouse-right`, `mouse-middle`), gamepad buttons (`pad-a`, `pad-start`, the d-pad
  as `pad-up` ..., a stick pushed past halfway as `pad-lstick-left` ...) and the
  wheel (`wheel-up`, `wheel-down`, which are only ever pressed) are key names too:
  `{"fire" ["space" "mouse-left" "pad-rb"]}`.
- `default-actions` binds `left right up down` to the arrows, WASD, the d-pad and
  the left stick, `confirm` to enter, space and `pad-a`, and `cancel` to escape,
  backspace and `pad-b`. Add your own with
  `merge(default-actions {"jump" ["z"]})`.
- To make bindings rebindable, put them in the state in `init`, for example
  `binds:: env.binds || default-actions`. Passing the old state to `init` on a
  restart then keeps them. To take them from `config()` instead, add a
  `binds:` entry there and read it with `config().binds`.

## Reading actions

- `input-actions(in binds)` returns `{"held" {...} "pressed" {...} "released" {...}}`.
  Each inner map holds only the actions that are on, as `"action" true`,
  so `act.pressed.jump` is nil (falsy) when jump was not pressed.
- `action-held?(in binds action)`, `action-pressed?(...)` and
  `action-released?(...)` check one action. An unknown action is never on.
- `input-axis(m neg pos)` turns two opposite actions in one of those maps into
  -1, 0 or 1. When both are on they cancel out to 0.
  Use `act.held` for movement and `act.pressed` for one step per key press.
- `input-vec(m left right up down)` returns `[x y]` from four actions. Diagonals
  give `[1 1]` and so on; it is not normalized.

## Changing bindings

- `rebind(binds action keys)` replaces an action's keys. `keys` is one key name
  or a list.
- `bind-key(binds action key)` adds a key to an action and takes it off every
  other action, so one key never triggers two actions.
- `unbind-key(binds key)` removes a key from every action.
- `pressed-key(in)` returns the key pressed in this update (the first by name
  when there are several), or nil. Mouse and gamepad buttons count, so a remap
  menu can bind them too. Pair it with `bind-key` in a "press a key"
  menu:

```yaml
defn update-remap(s in):
  k =: pressed-key(in)
  if k:
    merge s::
      binds:: bind-key(s.binds s.remapping k)
      remapping: null
    =>: s
```

## Gamepad sticks and triggers

`input.pads` lists the connected gamepads (see "Gamepads" in the README). Their
buttons already work through bindings; these read the analog values from
whichever pad is in use.

- `input-stick(in side)` returns `[x y]` for the `"left"` or `"right"` stick of the
  first pad that is pushing it past `stick-deadzone` (0.2), or `[0 0]`. Values are
  rescaled so they start at 0 at the dead zone and still reach 1, and y is
  positive down.
- `input-trigger(in side)` returns how far the `"left"` or `"right"` trigger is
  pulled, 0 to 1, on any pad.
- `input-move(in binds)` returns `[x y]` for walking: the left stick when it is
  pushed, otherwise the held `left right up down` actions of `binds` as -1, 0 or 1.

```yaml
mv =: input-move(in default-actions)
merge s::
  x:: s.x + (mv.0 * SPEED * in.dt)
  y:: s.y + (mv.1 * SPEED * in.dt)
```

## Mouse wheel and typing

- `mouse-wheel(in)` is how far the wheel turned since the last update, in lines,
  positive toward you. It is 0 when the input has no mouse.
- `typed-text(in)` is the text typed since the last update, or `""`.
- `type-into(s in)` edits a string the way a text box does: backspace (pressed,
  or held down so it repeats) removes the last character, then the typed text is
  added. Enter is left to the game.

```yaml
name:: if(in.pressed.enter s.name type-into(s.name in))
```

## Tools: clipboard, cursor, clicks and tick rate

For editors and other tools. The effects go back with the state, as in
`fx(s input-copy(s.text))`.

- `input-copy(text)` is the effect that puts text on the system clipboard.
- `input-paste(in)` is the text pasted with Ctrl+V (Cmd+V on a Mac) in this
  update, or `""`. The same update also has `v` pressed, with `ctrl` held on
  Ctrl+V, so don't let a text box type the `v` too: `type-into` doesn't, since
  Ctrl+V types no text.
- `input-cursor(name)` is the effect that sets the mouse cursor: `default pointer
  text move grab grabbing crosshair ew-resize ns-resize not-allowed`. It stays
  until the next one, so emit it when the shape should change, not every update.
- `input-clicks(in)` is 1, 2 or 3 when a mouse button went down in this update as
  a single, double or triple click (presses of the same button within 500 ms and
  4 pixels of each other), and 0 otherwise. A fourth quick click is 3 again.
- `input-double-click?(in)` is true on the second click of a left-button double
  click (and not on the third).
- `input-tick-rate(n)` is the effect that changes the update rate while the game
  runs, until the next `init`; 0 is turn-based. A turn-based tool can go
  real-time while something is dragged and back when it is let go.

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

`games/inputs` shows all of it. `games/snake` uses the bindings: its bindings live in the state, and the browser REPL
can rebind them with `:set assoc(S "binds" bind-key(S.binds "left" "j"))`.

## Touch

`input.touches` lists the fingers on the screen (see "Touch" in the README):
`{"id" "x" "y" "pressed" "released"}` in canvas pixels, sorted by id, with a
finger that came up showing once more with `released`. There are no
`touch-*` key names yet; read the list directly:

```yaml
# Fingers that went down in this update.
taps =: filter(fn([t] t.pressed) get(in "touches" []))
# Fingers still down.
held =: remove(fn([t] t.released) get(in "touches" []))
```

Mouse UIs work on a touch screen without this: on the desktop the first
finger down moves the mouse and holds `mouse-left`, and the browser clicks
the mouse on a tap. `games/inputs` draws a circle under each finger.
