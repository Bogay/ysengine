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
      05-trail.ys      # a library the game uses
      README.md        # anything that is not .ys is left alone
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
`config`, or `scene-edited`.

The prelude says which plugins the game has:

```yaml
plugins()          # ["ruler" "trail"], sorted
plugin?("trail")   # true
```

## Editor tools

The [editor](editor.md) is a GAY Engine game too, so its plugins are the
folders in `editor/plugins/`, built into the binary with the rest of the
editor (or read from `gay-engine edit <dir> --editor DIR`).

A plugin that defines any of the tool hooks for its own name (the list is at
the top of `editor/src/25-tools.ys`: `ed-<name>-panel`, `-view-input`,
`-overlay`, `-edits`, `-camera?`, `-markers?`, `-viewport`, `-layout`) is a
tool: it shows in the Tool menu after the built-in ones. `editor/plugins/ruler/`
is the example: drag in the view to measure a distance in game units.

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

## Native plugins

Plugins can't add native code yet (tracked in
[#101](https://github.com/Bogay/ysengine/issues/101)): a new effect, input field, asset type or
Rust library still goes into the engine itself, once in Rust
(`src/main.rs`, `src/game.rs`) and once in JavaScript (`web/engine.js`), the
way physics does with one Rust crate built natively and to wasm.
