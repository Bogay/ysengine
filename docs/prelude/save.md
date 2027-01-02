# save: save slots and data files

Save slots and read-only data files. The code is in
[`crates/gay-core/prelude/80-save.ys`](../../crates/gay-core/prelude/80-save.ys). The engine passes
both to `init` in `env`:

- `env.saves` is every save slot, `{slot: data}`. A slot is any JSON-able value.
- `env.data` is every `data/<name>.json`, `data/<name>.yaml` and `data/<name>.yml` in the game
  folder, `{name: data}`.

A game saves by returning the `save` effect from `update`. `env.saves` is what
the slots held when the game started; to read a slot while the game runs (a
"Load last save" button), return the `load` effect and read the answer in the
next update's input (see below). Or keep what you need in the state (the snake
sample keeps `best` there and saves it when it changes).

## Functions

| Function | What it does |
| --- | --- |
| `save-effect(data [slot])` | The effect `{"save" data "slot" slot}`. The slot is `"main"` unless named. Saving `nil` deletes the slot. Combine it with other effects: `fx(s save-effect({"best" 12}) {"sound" "yay"})`. |
| `save-game(state data [slot])` | `fx(state save-effect(data slot))`. |
| `load-effect([slot])` | The effect `{"load" slot}`: the next update's `input.load` is `{slot: data}` with the slot as it is now, including what the game saved since it started (`nil` for an empty slot). |
| `loaded-data(in [slot])` | `input.load.<slot>` of this update, or `nil`. |
| `saved-data(env [slot])` | What the slot held when the game started, or `nil`. |
| `load-save(env defaults [slot])` | The saved slot merged over `defaults`, or `defaults` with no save. Nested maps merge too and the saved value wins, so keys you add to the game later still get their default in old saves. |
| `game-data(env name)` | `data/<name>.json`, or `nil`. |

```yaml
defn init(env)::
  seed:: env.seed
  best:: load-save(env {"best" 0}).best
  levels:: game-data(env "levels")

defn update(s in):
  if s.score > s.best:
    save-game: assoc(s "best" s.score) {"best" s.score}
    =>: s
```

## Loading while the game runs

```yaml
defn update(s in):
  cond:
    ui-clicked?(ui "load"): fx(s load-effect("world"))
    in.load: assoc(s "world" loaded-data(in "world"))   # nil: nothing was saved
    else: s
```

`{"load" "world"}` answers like the `fs` and `http` effects, in the next update's
input as `input.load`, `{"world" data}` (`nil` for an empty slot); a game that is
turn-based (`tick-rate` 0) wakes for it. It reads the same slots `save` writes,
so it works wherever they are (the folder, a bundle's data folder, `localStorage`
in the browser, the recording's slots in `replay` and `shot --saves`, where
a game's own saves are kept in memory only). On the desktop it reads the file as it is now, so a second
program of the same game (its [wallpaper](../wallpaper.md)) gets what the first one saved. An answer recorded in an input is
kept, so replays stay the same. `load` takes one slot name; names that start with
`_` can be read too. It is off in online games (lockstep and rollback: the machines
would have to hold the same slots), like `fs`: the request is dropped with a
message in the log and no `input.load` comes, so use `env.saves` (empty online) or
the state there.

## Where saves go

| | Saves | Data files |
|---|---|---|
| `gay run` | `<game>/saves/<slot>.json` (gitignored under `examples/games/`) | `<game>/data/*.json`, `*.yaml`, `*.yml` |
| desktop bundle | the player's data folder: `$XDG_DATA_HOME/<name>/saves/` (else `~/.local/share/<name>/saves/`) on Linux, `~/Library/Application Support/<name>/saves/` on macOS, `%APPDATA%\<name>\saves\` on Windows; printed when the game starts | `game/data/*.json`, `*.yaml`, `*.yml` |
| `replay`, `shot` | the slots in the recording's header, or `shot --saves DIR`; never written | same |
| browser | `localStorage["gay-engine:<game>:<slot>"]` | `data.json`, which `web/serve.py` and `web/build-artifact.sh` join from `data/*.json` and `data/*.yaml` |

`<name>` is the game folder's name when it was bundled (the bundle's `name` file).
A bundle keeps saves out of its own folder, which may be read-only, shared by
several players, or replaced by an update. The first time a bundle starts, it
copies any slots an older bundle left in `game/saves/` (the old files stay).

Slot names may use letters, digits, `-` and `_`. **Names that start with `_`
are kept for the engine and the prelude** (the player's rebinds are `_input`,
see [input](input.md#the-input-actions-file)): a game's `save` to one of them
is refused with a message in the log, so a game's slot never collides with
one of theirs. The prelude writes them with the `_save` effect, the same as
`save` but only for `_` slots; games read them in `env.saves` like any other.
`run --record` stores the slots the game started with in the recording, so
replays stay deterministic.
`init` may return save effects too (for example to migrate an old save).

A save slot that isn't valid JSON is skipped with a warning, so the game
starts as if it had no save. Under `run` the file is moved to
`<slot>.json.bad` first, so the next save doesn't overwrite it. A bad data
file is an error, like a bad `main.ys`.

For files rather than one value per slot (levels the player built, many
records, YAML), use the [fs](fs.md#the-players-folder-user) effect's
`user://` folder, which lives beside the saves.

Data files are read when `main.ys` loads (and on hot reload), and passed to the
next `init`. Everything in `env.data` you copy into the state is sent across
the YS boundary every tick, so copy only what you need.
