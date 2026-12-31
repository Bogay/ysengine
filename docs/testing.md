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
is reported with its line number in the test file. A file still running after 60 s
(`--limit SECONDS`) stops and counts as failed, so an endless loop can't hang the run.

`gay test <dir> NAME` runs the files whose name contains NAME, or only the one called NAME, as in
`gay test mygame ship.ys`.

Each file runs against a freshly loaded game, so definitions in one file do not
change what the game does in the next. Names a test file defines may still be
visible to later files, so do not rely on a name being undefined.

A name a test file defines replaces the game's or the prelude's for the game's code too:
`clamp =: 3` breaks every function that calls `clamp`. One of clojure.core's is replaced for the rest
of the test file: after `ge =: 3`, every `>=` there calls the 3. Under a file that fails, the runner
names what the file replaced:

```text
FAIL  tests/combat.ys
      src/20-hits.ys:12:3: can't call a int (3) — expected a function
      note: tests/combat.ys:9: clamp replaces the prelude's for the game's code too while this file runs
```

The lint rule `test-shadow` finds them all ([lint.md](lint.md)). A `# shadow-ok` comment above a
definition that is meant to replace one leaves it out.

## Many slow files: `--jobs`

`--jobs N` runs N files at once, each in a process of its own with the game's whole
[memory limit](game-api.md#config-optional). The files print as they end, not by name:

```bash
gay test mygame --jobs 4 --limit 240
```

Files that share the processor each take longer, so give one that takes most of its 60 s alone a
higher `--limit`. It doesn't go with `--coverage`.

## What no test calls: `--coverage`

`--coverage` marks the functions the tests call, and lists the functions of `main.ys` and
`src/*.ys` that none of them called:

```bash
gay test examples/games/delve --coverage
```

```text
ok    tests/agent.ys
ok    tests/levels.ys
ok    tests/settings.ys
3 passed, 0 failed
coverage: the tests call 26 of 43 functions (60%)
not called:
  main.ys:284: log-say
  main.ys:285: sfx
  main.ys:288: dice
  ...
```

- A function is called or not: a call that takes only one side of an `if` counts like any other.
- The game's load calls `init` and draws a first `view`. That doesn't count, as no test looks at
  what they return. `config` is left out of the list.
- `defn`s count, and not a `defscript`'s hooks, a `defshader` or a plugin's functions.
- With NAME, only the files that ran count. The exit status stays the tests' own.

A function that is called can still be wrong without a test noticing. [`gay mutate`](#what-no-test-notices-gay-mutate)
looks for that.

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

## How much work a frame is: `expect-steps`

A game can get slow a little at a time, and a test that measures milliseconds passes on one machine
and fails on the next. `test-steps` counts work in place of time: a step is a call of a function
written in YS or a round of a loop, and the count is the same on every machine. A budget for a
frame then fails when a change makes it much more work:

```yaml
!ys-0
s =: test-idle(test-init(1) 60)

=>: check(
  expect-steps("an idle frame" \(test-frame(s {})) 4000)
  expect-steps("a frame of walking" \(test-frame(s {"keys" ["right"]})) 6000))
```

| Function | What it does |
|---|---|
| `test-steps(f)` | Calls `f()`, works out everything lazy in what it returns, and gives the number of steps. |
| `test-frame(state opts)` | One frame: `[new-state draw-commands]`, from an update and a `view`. |
| `expect-steps(label f most)` | Passes when `f()` takes at most `most` steps. A failure says how many it took. |

To set a budget, start with 0, read the number in the failure, and leave about a quarter of room so
that small changes pass. When a budget fails, `gay shot <dir> --profile --out out/x.png` lists the
calls of each function, which shows where the new steps are.

A function of the engine counts nothing for the data it goes through (`sort` of a thousand items),
only for the YS functions it calls (`mapv` calls yours once for each item), so a budget doesn't
replace [`gay bench`](performance.md#regression-check).
`editor/tests/steps.ys` has a budget for each tool of the scene editor.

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
`net`, `scenes`, `code`, `packs`, `version`, `runtime`, `locales`, `platform`), and each further line is one tick's input map, the one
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
FAIL  update(): main.ys:118:14: index 5 out of bounds  (update 96, shortened from 214)
      out/fuzz/ledge/update-main-ys-118-14-index-5-out-of-bou-a41c.jsonl
      replay: gay replay examples/games/ledge out/fuzz/ledge/update-main-ys-118-14-index-5-out-of-bou-a41c.jsonl
fuzz ledge: 60 s, 412,000 updates, 1,930 runs, 1 problem
```

It exits with 1 when it found a problem. This is not `cargo xtask fuzz`, which feeds broken files
to the engine's own parsers ([fuzz/README.md](../fuzz/README.md)).

A run starts at a start point, at first the tick after `init`, and makes up to `--depth` updates, or
fewer when the game quits.
[`fuzz-key`](#going-deeper-fuzz-key) and [`--input`](#starting-from-a-recording) add start points
farther into the game. Its input is a set of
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
- The game's own [`fuzz-check`](#the-games-own-rules-fuzz-check) names something wrong.
- The engine itself panicked.

A problem is then played again from a freshly opened game. When it happens again it is a `FAIL`:
its inputs up to the failing update are [shortened](#a-short-recording) and saved, as the
answered inputs a `run --record` file holds, so `gay replay` shows it in a window and
`gay shot --input` checks it in a script. The same
error at another index or tick is the same problem and is saved once. A problem that does not
happen again is a `warn`, saved as `<name>.differs.jsonl`.

Two more things are a `warn` and not a failure: an infinite number in the state (a best time
may start at infinity), and a state that keeps growing: it ends a run over 1 MB, over four times
its size at the run's start, and half as big again as half way through the run. A world loaded
once from a title screen grows the state once and is not warned about.

Nothing the game does leaves the process while it is fuzzed: saves stay in memory, `fs` reads
the game's folder but does not write, and `http`, `open`, notifications and sounds are not sent.
The game sees `env.mode` as `"test"`.

### Going deeper: `fuzz-key`

Random keys from the start seldom get past the first room. A game that defines
`fuzz-key(state)` tells the fuzzer where it is:

```yaml
defn fuzz-key(s):
  vector: s.level quot(s.player.x 64) quot(s.player.y 64) count(s.keys)
```

Each value `fuzz-key` returns is a cell. The first time a run reaches a new cell, that tick
becomes a start point, and later runs set out from it: from the second room, then from the
third. Start points few runs started from are picked more often, and the newest ones most. The
last line of the output counts the cells found.

A good key is coarse: the level, the player's position in steps the size of a room or a
platform, the flags and items that open new places. A key with too much in it (the exact
position, a timer) makes every tick a cell, and the fuzzer spends its time keeping start points.
A game without `fuzz-key` is fuzzed from `init` alone, and the output says so.

Start points live in memory, which counts against the game's own limit. `--memory` is their
budget; past it, or past 5,000 of them, the ones most runs started from are dropped.

### The game's own rules: `fuzz-check`

An error stops the game by itself. A rule only the game knows, it can state in
`fuzz-check(state)`, which returns nil when all is well and a message when it is not:

```yaml
defn fuzz-check(s):
  cond:
    (s.hp < 0): str("hp is " s.hp)
    (count(s.enemies) > 500): "more than 500 enemies"
```

The fuzzer asks after every update, and the message is the problem's name: `FAIL  fuzz-check: hp
is -3`. A `fuzz-key` or `fuzz-check` that fails itself gets a `warn` and is not called again; it
is not a problem of the game.

### Starting from a recording

`--input FILE` plays a [recording](#input-recordings-run---record-shot---input) first and keeps
a start point every 60 updates along it (and at each new cell), so the runs set out from where
you played to:

```bash
gay run examples/games/ledge --record out/level3.jsonl   # play to the third level, close the window
gay fuzz examples/games/ledge --input out/level3.jsonl
```

The session uses the recording's seed and save slots. A problem found after it is saved with the
recording's inputs in front, so it plays back from the start.

### A short recording

A run finds its problem after hundreds of updates of wandering, most of which have no part in
it. Before a recording is saved, the fuzzer leaves out stretches of its inputs, halves first and
then ever smaller ones down to single updates, and keeps each cut after which the same problem
still shows. The input after a cut gets the presses and releases that fit what was held before
it. The line says how far that went: `(update 96, shortened from 214)`.

It works on one problem for `--shrink` seconds at most, which do not count against `--time`.
`--shrink 0` saves the recording as it was found.

### Output for a script

With `--json` the output is one JSON object a line and no text:

```text
{"event":"start","game":"ledge","seed":1,"fuzz-seed":7,"keys":["left","mouse-left","right","space"],"guided":false}
{"event":"problem","kind":"error","message":"update(): main.ys:118:14: index 5 out of bounds","update":96,"found-at":214,"file":"out/fuzz/ledge/update-main-ys-118-14-index-5-out-of-bou-a41c.jsonl","replay":"gay replay ..."}
{"event":"end","seconds":60.2,"updates":412000,"runs":1930,"cells":1,"starts-dropped":0,"problems":1}
```

| Event | Keys |
| --- | --- |
| `start` | `game`, `seed`, `fuzz-seed`, `keys`, and `guided`: the game has a `fuzz-key`. |
| `problem` | `kind` (`error`, `hang`, `memory`, `nan`, `fuzz-check` or `panic`), `message`, `update` (the recording's length), `found-at` (its length before shortening), `file`, `replay`. |
| `warn` | `message`, and `file` and `update` for a problem that did not happen again. |
| `end` | `seconds`, `updates`, `runs`, `cells`, `starts-dropped`, `problems`. |

The exit code is 1 when a problem was found, as without `--json`.

### Options

| Option | Default | Meaning |
| --- | --- | --- |
| `--time SECONDS` | 60 | How long to fuzz. |
| `--depth TICKS` | 600 | The most updates in one run, before the next starts. |
| `--input FILE` | none | Play this recording first and start runs along it. |
| `--memory MB` | 256 | The most memory the start points may take. |
| `--seed N` | 1, or the recording's | The game's seed, as for every command. |
| `--fuzz-seed N` | random, printed | The fuzzer's own seed. The same two seeds try the same inputs. |
| `--keys NAME,..` | found in the game | The keys to press, such as `left,right,space,mouse-left`. |
| `--saves DIR` | none, or the recording's | Start with the save slots in DIR (`<slot>.json` files), as `shot --saves` does. |
| `--out DIR` | `out/fuzz/<game>` | Where the recordings go. |
| `--step-limit MS` | 1000 | An update that runs longer is a problem. The limit is wall-clock time, so a loaded machine needs a higher one. |
| `--shrink SECONDS` | 30 | The longest one problem's recording is worked on to shorten it; 0 turns it off. |
| `--json` | off | Print JSON lines instead of text. |

### What it does not do

- It finds crashes and broken numbers. It does not see a picture that looks wrong or a level
  that can't be finished.
- What needs minutes of exact play is out of reach without a `fuzz-key` or a recording that
  gets there.
- `fuzz-key` and `fuzz-check` see the state only, not the input or the view.
- Going back to a start point puts the state, the physics and the save slots back, but not what
  a game keeps in an atom of its own. Such a game carries it from run to run, which shows as a
  `warn`.
- It makes no text input, gamepad input, touches or `http` answers, and file dialogs go
  unanswered.
- A game that opens other games (`host-open`, `launch`) is refused when it does so in `init`,
  and gets a warning when it does so later: those games do not run.
- A game that reads `input.music` gets no music position while fuzzed, so its replay in a
  window may differ.

## Every state: `explore`

`gay fuzz` plays at random, so it can miss the one order of moves that leaves a player stuck.
Where a piece of logic is small enough to list (an adventure's flags, a puzzle room), the
[`explore` plugin](explore.md) visits every state its moves lead to from a test file. It says
whether a rule holds in all of them and whether the game can still be won from everywhere, with
the shortest way to the state where it can't.

## What no test notices: `gay mutate`

`gay mutate` makes one change at a time to the game's code, such as `==` to `!=`, and runs the
tests that reach the changed place. A test that fails has noticed the change. A change that no test
notices is a rule of the game that could break without anyone hearing of it:

```bash
gay mutate examples/games/delve
```

```text
mutate delve: 107 changes to make, 81 of them where a test reaches

the game plays differently, and no test notices:
  main.ys:203:7: dissoc(..) does nothing in update (by update 20)
      apply fx: dissoc(s "sfx") play-music("ambient" 0.5) concat(s.sfx.map(\(play-sound(_))) vol when(answer [answer]))
  ...

no test notices, and the played input shows no difference:
  main.ys:174:7: == becomes != in carve-level
      (k == 1): procgen/caves(st COLS ROWS {"fill" 0.4 "steps" 3 "keep" "connect"})
  ...

no test reaches:
  main.ys:297: attack (3 changes)
  ...

mutate delve: 11 s, the tests notice 61 of 81 changes (75%)
```

These changes are made to the functions of `main.ys` and `src/*.ys`, never to the files on disk:

- A comparison turns around (`==` and `!=`, `<` and `>=`, `>` and `<=`), and `&&` and `||` swap.
- `not(..)` goes, and the condition of an `if`, `when` or `cond` turns around.
- `assoc`, `assoc-in`, `dissoc`, `conj`, `disj`, `update`, `update-in` and `merge` do nothing.

Numbers stay as they are, since most of them are a matter of feel that no test needs to hold.

What no test notices is then played beside the unchanged game, on three random runs like
[`gay fuzz`](#random-input-gay-fuzz)'s and on the recordings given with `--input`. The list starts
with the changes that stop the game or change its state, then those that only change the picture.
"By update 20" is where the difference was first seen; the two games are compared every 20 updates.
The rest may need input the runs didn't have, or make no difference at all, so read them last.

The tests must pass before anything is changed. A change that stops the game or makes a test run
far longer than before counts as noticed. The exit status is 0 whatever is found: aim for tests of
the rules that matter, not for 100%.

| Option | Default | Meaning |
|---|---|---|
| `--only FILE` | every file | Only change files with this in their path (`src/40`). |
| `--input FILE` | none | A recording to play the changes on too (`gay run --record`); may be given several times. |
| `--time SECONDS` | 600 | How long the run may take, about. The changes are tried in a mixed order, so a run cut short has looked everywhere. |
| `--jobs N` | the machine's cores | How many changes are tried at the same time. |
| `--json` | off | Print a line of JSON for each missed change (`missed`) and each function no test reaches (`unreached`), then the counts (`end`). |

## In a browser

`gay test <dir> --web` checks the game's browser build in a real browser against the desktop
engine. It serves the build, opens it in Chrome, plays a recording there and on the desktop, and
compares the two states:

```bash
gay test examples/games/tumble --web                      # the game's demo.jsonl
gay test examples/games/pong --web --ticks 300 --seed 7   # 300 updates with nothing pressed
gay test examples/games/tumble --web --renderer webgpu --out out/tumble-gpu
```

```text
Gl, ready in 2.16 s, 300 updates at 1.27 ms each, to tick 300
pictures out/web-test/tumble/web.png and out/web-test/tumble/desktop.png, states ...
ok    the browser ends in the desktop's state
```

It fails (status 1) when the states differ, saying where (`the state differs at /ball/x`), when
the page logs an error or the game stops with one. A file the page asked for and did not get is
printed as a note. Numbers are compared by value, so the page's `1` is the desktop's `1.0`.

| Option | Default | Meaning |
|---|---|---|
| `--input FILE` | the game's `demo.jsonl` | The [recording](#input-recordings-run---record-shot---input) both sides play, from its seed. |
| `--ticks N` | 120 | Without a recording: this many updates with nothing pressed. |
| `--seed N` | 1 | Without a recording: the seed both sides start from. |
| `--renderer NAME` | the page's choice | `webgl` or `webgpu`. The page then draws off screen, as a browser without a window needs for WebGPU. |
| `--settle SECONDS` | 0 | The page plays this long before the recording, so what the game loads is there when it starts. See [A game that loads as it starts](#a-game-that-loads-as-it-starts). |
| `--out DIR` | `out/web-test/<game>` | Where the pictures (`web.png`, `desktop.png`) and the states (`web.json`, `desktop.json`) go. |

It needs what the [webdriver](plugins/webdriver.md#using-it) package needs: Chrome, the
`chromedriver` of its version, and `CHROMEDRIVER`, `CHROME` and `CHROME_ARGS` when they are not
where the driver looks. The build is the one `gay bundle --web` makes, so the browser's wasm
packages must be there (`scripts/build-web.sh`, or a release's). The test is a
[`gay script`](scripts.md#playing-a-game-from-a-script) built into the engine
(`crates/gay/src/tools/web-test.ys`): the page links back to it, and the inputs, the state and
the picture go over that link.

### A game that loads as it starts

A game that waits for its pictures or meshes ([`pick-preload`](prelude/pick.md)) starts later on a
page than on the desktop: the page fetches them over several updates, and the desktop has them
at once. The recording then presses its keys at different moments of the two games and the
states differ. `--settle SECONDS` plays the game on the page for that long first, so the
browser holds the files, and then starts it again for the recording.

```bash
gay test halcyard --web --input out/walk.jsonl --settle 5
```

- A recording that starts from save slots is played without them.
- The two pictures are saved and not compared.
- The game's `tests/*.ys` don't run in the browser: they call `update` and `view` on the same
  runtime, and `gay test <dir>` runs them.
