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
  `input.keys` (see "Key names" in the README).
- `default-actions` binds `left right up down` to the arrows and WASD, `confirm`
  to enter and space, and `cancel` to escape and backspace. Add your own with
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
  when there are several), or nil. Pair it with `bind-key` in a "press a key"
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

`games/snake` uses these: its bindings live in the state, and the browser REPL
can rebind them with `:set assoc(S "binds" bind-key(S.binds "left" "j"))`.
