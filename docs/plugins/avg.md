# avg: stories built and verified by avgc

Adventure and visual-novel stories written for [avgc](https://github.com/Bogay/avgc),
played by the game. Writers author the story in Typst with avgc's language (scenes,
`#say` and `#narrate` with rich text, choices with guards, typed variables, `#branch`,
`requires`/`ensures` contracts, `#external`s the engine writes, events with a
`#dispatch` hub, endings, characters and staging). `avgc build` links it and **verifies
every path through it** (no loose ends or soft locks, contracts hold, no name is used
before the player knows it, every value the engine can write is handled), then writes
the story as data: `story/<name>.ir.json`. The game plays that file with avgc's own VM,
so it runs exactly the code the verifier and avgc's scenarios checked.

It comes in two halves with the same name, both loaded by `requires: [avg]`:

- the **avg native plugin** (`crates/gay-avg`, Rust): reads a story IR and steps
  avgc's VM, one call per player action. It keeps nothing between calls: the story's
  state goes back into the game's state.
- the **avg package** (`plugins/avg/`, YS): keeps that state in `s["avg"]` and draws
  it: a stage of backgrounds and characters, a typewriter text box with avgc's rich
  text, choice and dispatch menus and an ending screen (`avg-update`, `avg-view`).

`examples/games/avg-tutorial` plays avgc's own tutorial, "The Workshop", with a dice roll as
the game's own mode.

The VM is avgc's crate `avg-vm`, copied into
[`crates/avg-vm`](../../crates/avg-vm) at the avgc commit in its `UPSTREAM` file (MIT,
see its `LICENSE`), so building the engine needs no access to the avgc repository.
`scripts/sync-avgc.sh REV` refreshes it, avgc's test stories and scenarios
(`crates/gay-avg/tests/avgc/`) and the tutorial's IR.

## Using it

```yaml
defn config()::
  title: My story
  requires: [avg]

defn init(env):
  s =: avg-load(hash-map("seed" env.seed) env "tutorial")   # story/tutorial.ir.json
  =>: avg-begin(s)                                         # run to the first line

defn update(s in): avg-update(s in)    # Space, Enter, Z, click, Up/Down, digits
defn view(s): avg-view(s)              # background, characters, text box, menus
```

Stories go in the game's `story/` folder as `<name>.ir.json`, written by
`avgc build ops.json -o story/<name>.ir.json --script-id <name>` (avgc's README has the
Typst step before it). The engine never reads Typst: the IR is the contract, and its
`ir_version` must be the one this engine's VM plays (`avg-story` says when it isn't).
They reach `init` as `env.story` (`{name text}`), ship in bundles and the browser like
the rest of a game's files, and reload while the game runs (below).

## The default views

`avg-update(s in opts)` and `avg-view(s opts)` take the same opts:

| opts | |
| --- | --- |
| `"box"` | `[x y w h]` of the text box (default: the bottom third) |
| `"font"`, `"size"`, `"color"`, `"pad"` | the text, as for a text command |
| `"name-color"`, `"name-bg"`, `"bg"`, `"border"`, `"hot-bg"` | the speaker's tab, the box, the picked menu row |
| `"cps"` | characters typed a second (40; 0 shows lines at once). A `#pause(ms)` holds there. |
| `"names"` | `{who shown-name}` for speakers the story has no `#character` for |
| `"backgrounds"` | `{name look}`: a colour, or a sprite command's fields; default a muted colour from the name, as avgc's player draws placeholders |
| `"show-bg"` | false: draw no background |
| `"characters"` | `{who {pose sprite}}`, overriding the pose images in the IR (`assets/<path without .png>`); a character with neither is a placeholder in its colour |
| `"endings"` | `{ending title}` for the ending screen |
| `"next"` | the keys that go on (Space, Enter, Z, the gamepad's A) |

`avg-view-stage(s opts)` and `avg-view-ui(s opts)` are its two layers, for a game that
draws between them (`examples/games/avg-tutorial` draws Ada there). Rich text comes from the
story as spans and is drawn with [rich text](../prelude/rich.md): bold, italic, code (a
tint), `#shake` as `[shake]`, `#whisper` dimmed, any other `#fx` kind as the rich tag
of that name (define it in `rich-tags`).

The stage follows avgc's staging commands: `#bg`, `#enter` (`show`) at one of the five
positions with a fade or slide, `#leave` (`hide`), `#move`, `#pose` and
`#say(..., mood:)`; the speaker is drawn at full brightness and the others dimmed.
`#anim` adds the animation to `avg-stage(s)` for the game to draw; with `wait: true` the
story waits its frames / fps. Other stage commands (`#stage("music", ...)`) reach the
game as events named `avg.<kind>` with `{"args" "with"}` (run them with `events-run`).

## Running the story yourself

| Function | |
| --- | --- |
| `avg-load(s src name opts?)` | load story `name` from env (or a map of names to text); opts `"debug"` false skips contract, term and rule checks (on by default: a broken one stops the game with avgc's message) |
| `avg-begin(s)` | run to the first stop |
| `avg-restart(s)` | the story from the top with fresh variables (a new game) |
| `avg-status(s)` | `"line"`, `"choice"`, `"dispatch"`, `"anim"`, `"mode"`, `"input"`, `"end"` (or `"start"`) |
| `avg-suspend(s)` | what the story waits on (below) |
| `avg-line(s)` | the line shown, or the last one while a menu waits under it |
| `avg-advance(s)` | past a line or a waiting animation |
| `avg-choose(s i)` | option i of a choice |
| `avg-go(s event)` | fire a dispatch's event, or nil to idle |
| `avg-provide(s v)` | the value for an `#await-input` |
| `avg-mode(s)`, `avg-finish(s values)` | the game's own modes (below) |
| `avg-done?(s)`, `avg-ending(s)` | the end and its name |
| `avg-vars(s)`, `avg-var(s name)` | the story's variables |
| `avg-meta(s)`, `avg-stage(s)`, `avg-warnings(s)` | the story's metadata, the stage, the last step's warnings |

`avg-suspend(s)` is one of:

```yaml
{"kind" "line" "speaker" "ada" "name" "Ada" "color" nil "mood" "happy" "line-id" "L..." "text" "Hi!" "spans" [{"text" "Hi" "bold" true} {"text" "!" "pause" 400}]}
{"kind" "choice" "options" ["Left door" "Right door"]}    # only the visible ones
{"kind" "wait" "mode" "dice" "args" {...} "with" {...}}   # a waiting stage command
{"kind" "input" "var" "dice" "values" ["none" "low" "high"]}
{"kind" "dispatch" "hook" "day" "title" "Morning" "idle" true "options" [{"name" "forge.meet" "at" "forge" "title" "..."}]}
{"kind" "end" "ending" "graduate"}
```

### Modes

A story hands control to the game with a waiting stage command and reads the result
from an external variable, as avgc's player runs its dice and battle modes:

```typ
#stage("dice", wait: true)   // the game runs its "dice" mode
#await-input("dice")         // the result is written here
```

The package stops there with `avg-status` `"mode"`; `avg-mode(s)` is
`{"mode" "dice" "args" {...} "with" {...}}`. The game runs its own screen (the views
draw nothing for a mode) and ends it with `avg-finish(s values)`: the story goes on,
and the values go in order to its next `#await-input`s. The result must be a value of
the external's type; avgc's verifier has checked that the story handles every one. A
value from the game's seed (`roll-on`) keeps replays and rollback exact.

### Hot reload

While the game runs, a changed `story/<name>.ir.json` (avgc writes it again after an
edit) reaches `avg-edited`, which `scene-edited` calls. The state is avgc's plain-data
state: the position is an **op id** and the variables go **by name**, so the game stays
on the same line when it still exists (with its new words). When it doesn't, the story
goes back to the start of its scene, a variable the story no longer declares is
dropped, and a value that no longer fits takes its default, each with a warning in
`avg-warnings(s)`. A file that doesn't read keeps the old story and shows the error.

## The native functions

| Function | |
| --- | --- |
| `avg-story(ir)` | the story's metadata: `{"script-id" "content-hash" "ir-version" "vars" {name {"type" "init" "external" "values"}} "characters" "animations" "scenes" "endings" "events"}`, or an error saying why the IR can't be played |
| `avg-start(ir)` | the state before the first line: `{"script_id" "content_hash" "at" nil "scene" nil "vars" {...} "stack" []}` |
| `avg-step(ir state answer? opts?)` | resume `state`, answer (nil: run to where the state is; `"advance"`; `{"choose" i}`; `{"provide" v}`; `{"go" event}`; `"idle"`) and run to the next stop: `{"state" "suspend" "stage" [commands since the last stop] "warnings" [...]}`, plus `"chose"` (the option's text). opts `{"debug" false}` skips the checks. |

Each call reads the IR text again: about 0.2 ms for the tutorial (45 KB) and 1.4 ms
for avgc's 230 KB stress story, only on a player action, never every tick.

## Tests

- `crates/gay-avg/tests/scenarios.rs` plays every scenario in avgc's `scenarios/` (25,
  over six stories) through the native functions as the package calls them, the state
  going out to YS data and back on every step. Each gives the scenario's expected ending,
  variables, lines or error, and the same transcript as avgc's VM run uninterrupted.
  It also edits the tutorial's IR at a few hundred places and checks that every broken
  IR is an error, never a panic (`AVG_MUTATIONS=N` for more).
- `story/*.ir.json` is an outside input (`InputKind::Story`, fuzz target `story`).
- `examples/games/avg-tutorial/tests` plays the tutorial through the package's views.

## Not built yet

Modes declared by the game for avgc's linker (`story/modes.yaml`, avgc #54): until
then a story uses avgc's built-in `dice` and `battle` modes. Line ids into `lang/`
string tables for translations, voice-over by line id, a history log, skip and auto,
and an editor tool that runs `avgc verify` are later steps.
