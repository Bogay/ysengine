# Plugins

A plugin is a folder of YAMLScript files that a game (or the editor) picks up
by having it in its `plugins/` folder. There is nothing to register: drop the
folder in, and the engine loads it, on the desktop, in the browser, in
`test`, `shot`, `bench` and `bundle`, and with hot reload.

```
games/mygame/
  main.ys
  src/10-world.ys
  plugins/
    trail/
      plugin.yaml      # optional: the manifest (see below)
      05-trail.ys      # a library the game uses
      README.md        # anything else is left alone
```

To share a plugin between games, copy its folder into each game's
`plugins/`. A plugin is plain YS, so it works everywhere the game does. It can
use the prelude and draw, return effects and read input like any game code,
but it can't add new native features (see [Native plugins](#native-plugins)).

## Load order

A plugin's `*.ys` files load **together with the game's `src/*.ys`, by file
name**, after the prelude and before `main.ys`. When a file in `src/` and a
plugin's file have the same name, the `src/` one goes first, then plugins
in name order. So number a plugin's files by what they need:

- A **library** that the game's own files call loads first: `05-trail.ys`
  comes before `src/10-world.ys`.
- A plugin that **uses the game's helpers** loads after them: an editor tool
  is `60-ruler.ys`, after the editor's `src/40-view.ys`.

Only the files directly in `plugins/<name>/` load; subfolders are not read.
Errors name the plugin's file and its own line numbers
(`plugins/trail/05-trail.ys: ... L3`).

## Names

Everything shares one namespace with the game and the prelude: a plugin's
`defn trail-push` is a game function like any other, and a game that defines
the same name replaces it. Prefix a plugin's names with the plugin's name
(`trail-push`, `trail-impl-step`) and never define `init`, `update`, `view`,
`config`, or `scene-edited`. The engine warns when a plugin defines one of those,
a name the prelude has, or a name another plugin defines (`warning:
plugins/trail/05-trail.ys defines clamp, which the prelude has too: ...`). The editor's Code
tool lists the same clashes under Problems while you type.

The prelude says which plugins the game has:

```yaml
plugins()          # ["ruler" "trail"], sorted
plugin?("trail")   # true
```

## The manifest

A plugin can say what it is in `plugins/<name>/plugin.yaml`. Every key is
optional, and a plugin without the file works as before:

```yaml
# games/sparks/plugins/trail/plugin.yaml
name: trail          # the folder's name; anything else is an error
version: "1.0"       # the plugin's own version, as text
engine: "0.1"        # the GAY Engine it needs, the same rule as config engine:
kind: ys             # ys (the default): YAMLScript files, as described here;
                     # assets: no code at all, only assets and data (below)
requires: [math]     # other plugins it needs, by folder name
description: A fading trail of points, such as the mouse's path.
```

The engine reads it everywhere plugins load (desktop, browser, `test`, `shot`,
`bench`, `bundle`, hot reload, the editor's plugins), and stops the game with an
error that names the file when:

- `engine` is newer than the running engine (`plugin trail needs GAY Engine 0.3
  or newer, but this is 0.1.0`). One from an older release line warns.
- a plugin in `requires` is not in the game's `plugins/` folder.
- `kind` is not `ys` or `assets`. `kind: component` is kept for WebAssembly component
  plugins ([#101](https://github.com/Bogay/ysengine/issues/101)), which this
  engine can't run yet; any other kind may need a newer engine.
- `format:` is newer than the engine reads, as for scene files
  ([stability rules](stability.md#file-formats)).

Keys the engine doesn't know are kept, so a manifest written for a newer engine
still loads. `plugin-info(name)` gives the manifest with `name`, `kind` and
`requires` filled in, or nil for a plugin without one:

```yaml
plugin-info("trail")   # {"name" "trail" "version" "1.0" "kind" "ys" "requires" [] ...}
```

A folder that has only a `plugin.yaml` is a plugin too: `plugins()` lists it.

### Asset packs: `kind: assets`

A plugin that only carries assets (images, sounds, fonts, prefabs, scenes and
other data) says `kind: assets`. Such a plugin can't have code: a `.ys` file in
its folder stops the game with an error naming the file, so adding an asset
pack can never run anything. A `kind: ys` plugin may carry assets too; only an
asset pack promises it has no code.

A pack's own files don't load yet (see below): for now `kind: assets` only
makes that promise, which the engine checks when the game loads.

## Settings

A game sets up its plugins in `config()`, under `plugins:`, one map per plugin.
Plugin settings never share a name with an engine key that way:

```yaml
defn config()::
  title: Sparks
  plugins:
    trail: {length: 16, color: '#ffd38a', size: 5}
```

The plugin reads its own with `plugin-config(name)`: the map, or `{}` when the
game gave none. It calls `config()`, so read it once (in `init`, or when making
the plugin's state) rather than on every update:

```yaml
defn trail-new():
  cfg =: plugin-config("trail")
  =>: hash-map("points" vector() "length" get(cfg "length" 12))
```

Settings for a plugin the game doesn't have give a warning (a misspelled name,
most often); they never stop the game.

## Editor tools

The [editor](editor.md) is a GAY Engine game too, so its plugins are the
folders in `editor/plugins/`, built into the binary with the rest of the
editor (or read from `gay-engine edit <dir> --editor DIR`).

A plugin that defines any of the tool hooks for its own name (the list is at
the top of `editor/src/25-tools.ys`: `ed-<name>-panel`, `-view-input`,
`-overlay`, `-edits`, `-camera?`, `-markers?`, `-viewport`, `-layout`) is a
tool: it shows in the Tool menu after the built-in ones. `editor/plugins/ruler/`
is the example (with a manifest): drag in the view to measure a distance in
game units. The importers are bigger ones, each a tool with commands
for agents: `editor/plugins/ldtk-import/` ([LDtk](ldtk.md)) and
`editor/plugins/aseprite-import/` ([Aseprite](aseprite.md)).

```yaml
!ys-0
# editor/plugins/ruler/60-ruler.ys (abridged)
defn ed-ruler-view-input(s ui r in): ...   # the mouse in the view
defn ed-ruler-overlay(s r): ...            # draw the line over the view
defn ed-ruler-panel(ui s r): ...           # the right panel
```

A plugin can also define `ed-<name>-update(s in)`, returning `[s effects]`:
it runs on every update whichever tool is picked (the `ldtk-import` plugin's
Watch uses it to keep importing while you use other tools). On its own it
doesn't make the plugin a tool.

Test editor plugins like the rest of the editor: `editor/tests/ruler.ys`,
run with `gay-engine test editor ruler`.

A plugin's own assets don't load yet: images and sounds still go in the
game's `assets/` folder.

`games/sparks/plugins/trail/` is the example game plugin: a library with a
manifest and settings, which the game uses for the mouse's trail.

## Native plugins

Plugins can't add native code yet (tracked in
[#101](https://github.com/Bogay/ysengine/issues/101); if they become
WebAssembly components, their manifest says `kind: component`, with the
interface version and the capabilities it asks for as more keys): a new effect, input field, asset type or
Rust library still goes into the engine itself, once in Rust
(`src/main.rs`, `src/game.rs`) and once in JavaScript (`web/engine.js`), the
way physics does with one Rust crate built natively and to wasm.
