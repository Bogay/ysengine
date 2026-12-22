# Testing a game: `gay test`

```bash
gay test examples/games/snake          # every examples/games/snake/tests/*.ys
gay test examples/games/snake steer    # only files whose name contains "steer"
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
| `test-with-world(state from)` | `state` with a copy of `from`'s physics world, or `state` as it is when `from` has none (see [Physics](#physics)) |
| `test-view(state)` | the draw commands `view` returns |
| `test-picks(state effects)` | the answers to the `pick` effects among `effects` against `state`'s view, as the next update's `input.picks` gets them without a GPU: point picks find ids by shape (meshes by their rest bounds), and `{"pick" "mesh" ...}` reads `assets/` for clips, bounds, nodes, joints and geometry as the GPU answers. `r =: test-update(s {})` then `test-step(r.0 {"picks" test-picks(r.0 r.1)})` |
| `test-edit-update(state edit opts)` | `[new-state effects]` after a scene file edit, the way the engine delivers it: `scene-edited(state edit)`, then one `update` with `test-input(opts)` carrying `scene-edit`. `edit` is `{"scenes" {name file} "prefabs" {...}}` (see [Scene files](game-api.md#scene-files)) |
| `test-edit(state edit)` | the new state only, after the edit and one update with no keys |
| `test-init-lobby(seed lobby)` | the state `init` returns in a game started in a relay's lobby; `lobby` is env.lobby, such as `{"relay" "ws://host"}` (see [lobby](prelude/lobby.md)) |
| `test-init-net(seed me players)` | the state `init` returns in an online game, as player `me` of `players` (env.net, see [multiplayer](multiplayer.md)) |
| `test-net-update(state list-of-opts)` | `[new-state effects]` after one online update: one `test-input` opts per player, in player order |
| `test-net-step(state list-of-opts)` | the new state only: `test-net-step(s [{"keys" ["up"]} {}])` |
| `test-net-run(state ticks)` | the state after one online update per entry of `ticks` |
| `test-net-guess(opts)` | the guess `netcode: rollback` makes for a player whose input has not arrived (held keys stay, edges go), as opts: `test-net-step(s [{} test-net-guess({"pressed" ["space"]})])` |

Any other key in `opts` goes into the input as given, so an answer to an `http` request comes in the
way the engine delivers it (see [http](prelude/http.md)): `test-step(s {"http" {"top" {"ok" true
"status" 200 "body" [...]}}})` passes it to `update` as `input.http`, and `{"ok" false "status" 0
"error" "connection refused"}` is a failed request. `examples/games/leaderboard/tests/board.ys` does
this. A `shot --input` recording keeps the answers it recorded the same way (a replay never sends
requests, and `shot` runs faster than real time, so a live answer would not arrive). A plugin's
source answers the same way, in `input.sources` (see [source](prelude/source.md)): `test-step(s
{"sources" {"cpu" {"ok" true "value" {...}}}})`; `test` never calls a source.

Write `{}` for "no input": `test-step(s {})`. In YS code mode a bare `{}` as a
whole value is read as YAML, so use `hash-map()` there.

See `examples/games/snake/tests/` and `examples/games/pong/tests/` for examples. `cargo test`
runs them too.

## Physics

A game's physics world runs in its tests the way it runs in `shot` and `run` (see
[physics](physics.md)): init's `physics` effects build it, and each `test-step` first steps it
by the input's `dt`, passes what moved as `input.physics`, then applies the update's `physics`
effects. So a test can hold a key and read where the bodies ended up:

```yaml
s0 =: test-init(1)
walked =: test-run(s0 repeat(60 {"keys" ["right"]}))

=>: check(
  truthy("the hero is on the ledge" \(_ > 300) get(phys-body(walked "hero") "x")))
```

The same seed and inputs give the same bodies as a `shot --input` recording of them. Queries
(rays, areas) are answered in the next step's `input.physics`, as in the engine.

Each state a helper returns keeps its own copy of the world (a state that is a map; a game
whose state is a list or a number has no physics in tests), so `test-step(s0 a)` and
`test-step(s0 b)` both start from `s0`'s world, even when `update` hands back the state it was
given or a constant start state twice.

A state the test built or changed itself, such as `assoc(s "player-pos" [3 1])` or a state from
one of the game's own functions, has no world: it steps without physics, as every test did
before, so placing things by hand still works (the world would move them back). Its update's
physics effects are dropped until one of them is a `phys-world` (a level loaded in `update`):
from that one on they build a new world, which the states after it keep.
`test-with-world(s from)` gives such a state a copy of the world of `from`:
`test-step(test-with-world(assoc(s "hp" 1) s) {})`. When `from` has no world, `s` comes back
as it is.

To try a fake report instead, give `"physics"` in the opts: the world is then not stepped for
that update. `test-effects` still lists the `physics` effects an update asks for. Every step's
`dt` is the one in its opts, or `1 / tick-rate` from `config`: a `tick-rate` effect does not
change it, so a game that changes its rate as it runs steps differently in a test than in `run`
(a recording keeps each tick's `dt`).

## Input recordings: `run --record`, `shot --input`

To check a run you played yourself, or the pixels it draws, replay an input recording and read
the final state. To record one, play in a window:

```bash
gay run examples/games/ledge --record out/jump.jsonl   # play, close the window
gay shot examples/games/ledge --input out/jump.jsonl --out out/jump.png --state out/jump.json
```

`shot` plays every recorded input (`--ticks N` stops sooner), saves the last frame and, with
`--state`, the final state as JSON, so a script can compare it with what it expects. `replay`
shows the same recording in a window, and `movie` makes a GIF or video of it. A recording may be
packed with gzip (`jump.jsonl.gz`), as a player's [take](takes.md) is.

A recording is a jsonl file: the first line is a header with the `seed` (it may also carry `saves`,
`net`, `scenes`, `code`, `packs`, `version`, `runtime`, `locales`), and each further line is one tick's input map, the one
`update` gets (see [`update(state input)`](game-api.md#updatestate-input)). Numbers and keys not
written are filled in (`dt`, `tick`), so a hand-written recording can be short:

```text
{"seed": 7}
{"keys": {"right": true, "space": true}, "pressed": {"right": true, "space": true}}
{"keys": {"right": true}}
{"keys": {"right": true}}
```

`keys` holds the keys held that tick, `pressed` and `released` the ones that changed, and
`mouse`, `text`, `pads` and `http` work as in `test-input`. A script can write "60 ticks of
right plus space" as 60 such lines.

## Random input: `gay fuzz`

`gay fuzz` plays the game without a window, pressing keys at random, and stops at what breaks it.
It needs no tests: it finds the error nobody thought to write one for, such as an index past the
end of a list three rooms in. Each problem is saved as an input recording that plays back.

```bash
gay fuzz examples/games/ledge                      # 60 seconds
gay fuzz examples/games/ledge --time 300 --fuzz-seed 7
```

```text
fuzz ledge: seed 1, fuzz-seed 7, keys left mouse-left right space
FAIL  update(): main.ys:118:14: index 5 out of bounds  (update 214)
      out/fuzz/ledge/update-main-ys-118-14-index-5-out-of-bou-a41c.jsonl
      replay: gay replay examples/games/ledge out/fuzz/ledge/update-main-ys-118-14-index-5-out-of-bou-a41c.jsonl
fuzz ledge: 60 s, 412,000 updates, 1,930 runs, 1 problem
```

It exits with 1 when it found a problem. This is not `cargo xtask fuzz`, which feeds broken files
to the engine's own parsers ([fuzz/README.md](../fuzz/README.md)).

A run starts at the tick after `init` and makes up to `--depth` updates, or fewer when the game quits. Its input is a set of
keys held for 1 to 40 updates, then another set, with the mouse now and then moved to another
point: other keys every update would only make the game twitch in place. A turn-based game
(`tick-rate: 0`) gets a press in every update. The keys are the ones the game's `input.yaml`
binds and the key names its `.ys` files use (`in.keys.left`, `key-down?(in "q")`), always with
`mouse-left`; `--keys` names them instead. The first line of the output lists them.

After each update the fuzzer looks for these problems:

- The game stopped with an error, in `update` or in `view`.
- An update ran longer than `--step-limit`.
- The game's memory went over its [limit](game-api.md#config-optional).
- A number in the state is NaN (searched every 16 updates and at the end of a run).
- The engine itself panicked.

A problem is then played again from a freshly opened game. When it happens again it is a `FAIL`:
its inputs up to the failing update are saved, as the answered inputs a `run --record` file
holds, so `gay replay` shows it in a window and `gay shot --input` checks it in a script. The same
error at another index or tick is the same problem and is saved once. A problem that does not
happen again is a `warn`, saved as `<name>.differs.jsonl`.

Two more things are a `warn` and not a failure: an infinite number in the state (a best time
may start at infinity), and a state that ends a run over 1 MB and over four times its size after
`init`.

Nothing the game does leaves the process while it is fuzzed: saves stay in memory, `fs` reads
the game's folder but does not write, and `http`, `open`, notifications and sounds are not sent.
The game sees `env.mode` as `"test"`.

| Option | Default | Meaning |
| --- | --- | --- |
| `--time SECONDS` | 60 | How long to fuzz. |
| `--depth TICKS` | 600 | The most updates in one run, before it starts over. |
| `--seed N` | 1 | The game's seed, as for every command. |
| `--fuzz-seed N` | random, printed | The fuzzer's own seed. The same two seeds try the same inputs. |
| `--keys NAME,..` | found in the game | The keys to press, such as `left,right,space,mouse-left`. |
| `--saves DIR` | none | Start with the save slots in DIR (`<slot>.json` files), as `shot --saves` does. |
| `--out DIR` | `out/fuzz/<game>` | Where the recordings go. |
| `--step-limit MS` | 1000 | An update that runs longer is a problem. The limit is wall-clock time, so a loaded machine needs a higher one. |

### What it does not do

- It finds crashes and broken numbers. It does not see a picture that looks wrong or a level
  that can't be finished.
- Every run starts after `init`, so what needs minutes of exact play is out of reach.
- It makes no text input, gamepad input, touches or `http` answers, and file dialogs go
  unanswered.
- A game that opens other games (`host-open`, `launch`) is refused when it does so in `init`,
  and gets a warning when it does so later: those games do not run.
- Going back to the start puts the state, the physics and the save slots back, but not what a game
  keeps in an atom of its own. Such a game carries it from run to run, which shows as a `warn`.
- A game that reads `input.music` gets no music position while fuzzed, so its replay in a
  window may differ.
