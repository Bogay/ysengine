# Versions and stability

What a GAY Engine release promises, so you know what an update can break.

## The engine version

The engine follows [Semantic Versioning](https://semver.org) the way Cargo reads it:

- Before 1.0, the **minor** number is the breaking one. `0.1.x` releases only fix
  things and add things; a game made for `0.1.0` runs on every `0.1.x`. A change that
  can break a game waits for `0.2.0`.
- From 1.0 on, the **major** number is the breaking one.

Every change that a game author could notice goes into [CHANGELOG.md](../CHANGELOG.md),
with breaking ones marked and a note on what to change. Until its release it is a file in
[changelog.d/](../changelog.d/README.md).

`gay --version` prints the version and the file formats it reads. A game sees
the version as `env.engine` in `init`, and can say which one it was made for. `env.platform` is
`"desktop"` for the engine binary (`run`, `shot`, `test`, `replay`, `dump`, bundles) and `"web"` in
the browser (the studio, the sketch and `bundle --web`), for hiding a Quit button on the web, say. `test`
and `replay` run on the binary, so they see `"desktop"`: a recording made in a browser replays the
same on desktop only if the game does not branch on it:

```yaml
defn config()::
  title: My Game
  engine: "0.1"     # or "0.1.2": the oldest release with what the game uses
```

| The running engine is | What happens |
|---|---|
| the same release line, same or newer (`0.1.0` runs `engine: "0.1"`) | The game runs. |
| older than `engine` (`0.1.0` runs `engine: "0.2"` or `"0.1.3"`) | The game doesn't start: *this game needs GAY Engine 0.2 or newer, but this is 0.1.0: update the engine to play it*. |
| a newer release line (`0.2.0` runs `engine: "0.1"`) | The game runs, with a warning that it was made for 0.1 and something it uses may have changed. |

Without `engine`, nothing is checked.

Every config key records the release it arrived in (`crates/gay-formats/src/config_keys.rs`). When a game
uses a key newer than its `engine:`, it gets a warning telling it to raise `engine:`, so an
older engine refuses the game instead of quietly ignoring the key. A key that an older engine
can't ignore without playing the game wrongly warns even when the game has no `engine:`.

A config key the engine doesn't know, or a value of the wrong type, is a warning, never an
error: a game made for a newer engine keeps running on an older one, without what it can't do.
The one exception is a key that moved into a group (`zoom:`, now `window: {zoom: ..}`): the game
stops with an error that names the new place, because a game that ran on without its `netcode` or
its `http` hosts would go wrong later and say nothing.

A game can also list the capabilities it can't run without, so it is refused with a
clear message where one is missing instead of running without it:

```yaml
  requires: [webgpu, physics]
```

The names are `webgpu`, `shaders`, `3d`, `physics`, `net`, `http`, `audio`, `gamepad` and
`clipboard` ([`config()`](game-api.md#config-optional) says what each means in the browser). A name
the running engine doesn't know stops the game too (*config requires: unknown capability or plugin
"x"; a newer GAY Engine may have it*). The same list names built-in plugins (`plugins/<name>/`,
docs/plugins.md) and native plugins (`spatial`, `tui`, `nav`, `yarn`, `table`), which follow the
same rule, so a new capability needs no format change: name the engine that added it in `engine` as
well. Names are public: one is never removed or renamed within a major version.

## What is public

These are covered by the promise above. Anything not listed is internal and may change
in any release.

- **The game contract:** the four functions `config()`, `init(env)`, `update(state
  input)` and `view(state)`, plus `scene-edited(state edit)`, and the keys of `config`,
  `env` and `input` documented in [the game API](game-api.md).
- **Effects and draw commands:** the keys documented in [the game API](game-api.md),
  [drawing.md](drawing.md), [3d.md](3d.md) and in [docs/prelude](prelude/) (`save`, `sound`, `log`,
  `physics`, `fs`, `net`, `rect`, `sprite`, `text`, `group`, `mesh`, and the rest).
- **The prelude:** every function and value that `gay doc` lists without
  `--private`. Names with `-impl-`, `defn-` functions, the `engine-*` names that the
  driver uses, and anything only `--private` shows are internal.
- **Command-line commands and flags** listed by `gay` with no arguments.
- **The file formats below.**

Not covered: the Rust code (the crate is a program, not a library), the editor's own
`editor/src/*.ys` functions, the web page's JavaScript, and draw output down to the
pixel (renderers may round differently). Performance can get better or worse.

The [relay protocol](multiplayer.md) has its own version number (`relay::VERSION`),
checked when a player connects, and changes only with a new relay protocol version.

## File formats

Each kind of file the engine reads has a format number, separate from the engine
version, so a file can stay readable across many engine releases.

| Files | Format now | Where the number is |
|---|---|---|
| `scenes/*.yaml`, `prefabs/*.yaml` | 2 | an optional top-level `format:` key |
| `animations/*.yaml`, `tilesets/*.yaml`, `particles/*.yaml`, `vfx/*.yaml` | 1 (2 reads the same) | an optional top-level `format:` key |
| plugin manifests (`plugins/<name>/plugin.yaml`, see [plugins](plugins.md#the-manifest)) | 1 (2 reads the same) | an optional top-level `format:` key |
| recordings (`run --record`, read by `replay` and `shot`) | 1 | `"format"` in the header line |
| save slots (`saves/<slot>.json`) | the game's own | see [Save data](#save-data) |
| `data/*.json`, `data/*.yaml` | the game's own | the engine doesn't look inside |

These data files share one number (`gay --version` prints it), so a kind whose
meaning didn't change reads its newer number exactly as its older one.

What each format changed:

| Format | Change |
|---|---|
| 2 | Prefab overrides: lists of named maps merge by name, keys starting with `$` are merge directives (`$delete`, `$replace`), and `null` is a plain value instead of dropping the prefab's key. Format 1 scenes are upgraded as they are read (each `null` in an entity becomes `{$delete: true}`); the editor saves format 2. See [Prefab overrides](prelude/scene.md#prefab-overrides). |

The rules:

1. **A file without a format number is format 1.** Files written before format numbers
   existed keep working, and you don't need to add `format: 1` by hand.
2. **An engine reads every format up to its own.** When a format changes, the engine
   upgrades older files as it reads them; the old format stays readable for the rest
   of that engine's major version (for 0.x, at least until the next minor).
3. **A file newer than the engine reads is refused by name.** The game doesn't start
   (`scenes/level1.yaml is format 2, but GAY Engine 0.1.0 reads up to format 1: update
   the engine to open it`), `replay` and `shot` stop, and the editor won't open the
   file, so an old engine never half-loads a newer file or saves it back in an older
   format.
4. **Adding a new optional key is not a format change.** Old engines ignore keys they
   don't know, so a format number only goes up when an old engine would misread a file.
   The engine never adds or removes keys in your files on its own. For every kind above
   an unknown key is at most a warning: particle and effect files, which check their
   keys closely, list it as a warning (it may be a typo) and still play. A new particle
   block or effect cue kind is a new feature, not a key: an older engine refuses the
   file with "unknown block" or "has no kind", so a game that uses one should set
   `engine:` to the release that added it.

Inside a format, the meaning of the documented keys (the `entities` list with `id`,
`prefab`, `pos`, `rot`, `scale`, `look`, `body`, `tags`, `props`, and `layers`, `joints`,
`camera`, `size`) is part of the public API above.

Recordings are for replaying the same game on the same engine: the format number
promises the file can be read, not that a game plays out the same after you change its
code, its scene files or the engine. `replay`, `shot` and `movie` warn when the code, data or
scene files have changed since the recording; the header also notes the engine version that wrote it.

### Save data

A save slot holds exactly the value the game saved, as JSON, and nothing else: its shape
belongs to the game, so the game decides how to version it. The [save](prelude/save.md)
prelude has two helpers for that:

- `load-save(env defaults)` merges a slot over defaults, so keys added since the save
  was made still get a value. That covers most changes without a version number.
- For a change that renames or reshapes data, put a `version` in what you save and
  upgrade older saves when they're loaded:

```yaml
defn upgrade(data):
  cond:
    nil?(data): data
    (get(data "version" 1) == 1): upgrade(assoc(data "version" 2 "coins" get(data "gold" 0)))
    else: data

defn init(env):
  saved =: upgrade(saved-data(env))
```

With [cloud-save](plugins/cloud-save.md#a-save-from-a-newer-version-of-the-game) an older version of the game on
another device could overwrite the new saves: raise its `"save-version"` together with the `version` here.

## Making a format change (for engine developers)

1. Raise the number in `crates/gay-formats/src/version.rs` (the browser runs the same file) and
   `scene-format` in `crates/gay-core/prelude/45-scene.ys` (a test checks they match).
2. Teach the reader to upgrade the previous format as it loads, and add a test with a
   file in the old format.
3. Have the editor write the new number into files it saves.
4. Note it in a file in [changelog.d/](../changelog.d/README.md).
