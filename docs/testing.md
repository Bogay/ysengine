# Testing a game: `gay-engine test`

```bash
gay-engine test games/snake          # every games/snake/tests/*.ys
gay-engine test games/snake steer    # only files whose name contains "steer"
```

Each file in `<game>/tests/` is plain YS. It is evaluated after the prelude and
the game's `main.ys`, so it can call `init`, `update`, `view` and any helper the
game defines. Nothing opens a window or touches the GPU, and no save slots are
read or written, so the same test gives the same result every time.

A test file builds some states and ends with `=>: check(...)`:

```yaml
!ys-0

s0 =: test-init(7)
moved =: test-idle(s0 8)

=>: check(
  expect("starts with three cells" count(s0.snake) 3)
  expect("idle ticks move right" moved.snake.0 [11, 7])
  expect("reversing is ignored" test-step(s0 {"pressed" ["left"]}).next [1, 0]))
```

The runner prints `ok` or `FAIL` for each file, with one line per failed check,
and exits with status 1 if any file failed or could not run. A YS syntax error
is reported with its line number in the test file.

Each file runs against a freshly loaded game, so definitions in one file do not
change what the game does in the next. Names a test file defines may still be
visible to later files, so do not rely on a name being undefined.

## Assertions

Each returns nil when it passes and a message when it fails. `check` collects
the messages (nested lists are flattened, so a helper can return several).

| Function | Passes when |
|---|---|
| `expect(label got want)` | `got == want` |
| `near(label got want)` | numbers within 1e-6, also inside lists and maps |
| `truthy(label pred got)` | `pred(got)` is truthy, e.g. `truthy("alive" pos? s.hp)` |
| `check(results...)` | returns the list of failures; the file's last value |

`(0.0 == 0)` is false in YS, so compare computed floats with `near`.

## Running the game

| Function | Returns |
|---|---|
| `test-init(seed)` | the state `init` returns for that seed. The env matches the engine's (size from `config`, `data/*.json` and `data/*.yaml`, `scenes/` and `prefabs/`) with no save slots. |
| `test-input(opts)` | a full input map. `opts` may give `"keys"`, `"pressed"`, `"released"`, `"repeated"` as lists of key names, and `"dt"`, `"tick"`, `"mouse"`, `"text"`, `"pads"`. Pressed keys are also held. `dt` defaults to `1 / tick-rate` (0 for turn-based games). |
| `test-update(state opts)` | `[new-state effects]` after one `update` with `test-input(opts)` |
| `test-step(state opts)` | the new state only |
| `test-effects(state opts)` | the effects only, e.g. `[{"sound" "eat"}]` |
| `test-run(state list-of-opts)` | the state after one update per entry |
| `test-idle(state n)` | the state after `n` updates with no keys |
| `test-view(state)` | the draw commands `view` returns |
| `test-edit-update(state edit opts)` | `[new-state effects]` after a scene file edit, the way the engine delivers it: `scene-edited(state edit)`, then one `update` with `test-input(opts)` carrying `scene-edit`. `edit` is `{"scenes" {name file} "prefabs" {...}}` (see [Scene files](../README.md#scene-files)) |
| `test-edit(state edit)` | the new state only, after the edit and one update with no keys |
| `test-init-lobby(seed lobby)` | the state `init` returns in a game started in a relay's lobby; `lobby` is env.lobby, such as `{"relay" "ws://host"}` (see [lobby](prelude/lobby.md)) |
| `test-init-net(seed me players)` | the state `init` returns in an online game, as player `me` of `players` (env.net, see [multiplayer](multiplayer.md)) |
| `test-net-update(state list-of-opts)` | `[new-state effects]` after one online update: one `test-input` opts per player, in player order |
| `test-net-step(state list-of-opts)` | the new state only: `test-net-step(s [{"keys" ["up"]} {}])` |
| `test-net-run(state ticks)` | the state after one online update per entry of `ticks` |
| `test-net-guess(opts)` | the guess `netcode: rollback` makes for a player whose input has not arrived (held keys stay, edges go), as opts: `test-net-step(s [{} test-net-guess({"pressed" ["space"]})])` |

Write `{}` for "no input": `test-step(s {})`. In YS code mode a bare `{}` as a
whole value is read as YAML, so use `hash-map()` there.

See `games/snake/tests/` and `games/pong/tests/` for examples. `cargo test`
runs them too.
