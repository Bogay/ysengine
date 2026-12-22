# When to use GAY Engine

GAY Engine is a small personal project, and for many games another engine is the better choice.
This page says which games fit it, and where to look for the rest.

## When it fits

- You want the whole game in text files: scenes and data in YAML, logic in
  [YAMLScript](yamlscript.md). A change reads well in a diff, and a coding agent edits the same
  files you do.
- You want one language for the game and its server ([gay-server](server.md)).
- The game is 2D or small 3D, for the desktop or the browser.
- You want to record a session and replay it exactly. A game is four pure functions, so the same
  seed and inputs give the same game.

## When to use something else

- **You need consoles or phone app stores.** GAY Engine exports to the desktop and the web only.
  Look at Godot or Unity.
- **You are making a large 3D game.** Look at Godot or Unity.
- **Many thousands of things move at once.** Game logic runs in a script runtime, and a few
  thousand simple entities is a comfortable budget ([known limits](known-limits.md)). Look at Bevy.
- **You want an asset store, many tutorials and people to ask.** Look at Godot or Unity.
- **You need an API that stays put.** Before 1.0, each minor release can break a game
  ([versions and stability](stability.md)). Look at Godot or Unity.

## Godot

[Godot](https://godotengine.org) is a complete 2D and 3D engine built around its editor, with far
more features and a far larger community. If you are unsure, start there. GAY Engine has a
[scene editor](editor.md) too, but the text files come first, and the editor is one way to change
them.

## Bevy

[Bevy](https://bevy.org) is a Rust engine built on an entity component system (ECS). Choose it if
you want Rust's speed and types all the way through. GAY Engine is written in Rust too, but a game
on it is scripts and data, with no ECS and no Rust to compile. Bevy's API also changes often, and
its own introduction points people who need a stable engine to Godot.

## LÖVE

[LÖVE](https://love2d.org) is a framework for 2D games in Lua, on the desktop and on phones. It
gives you a small API and leaves the structure of the game to you. GAY Engine decides more: a game
has a fixed shape, and scene files, an editor and online play come with it. If you want a blank
page and a small API, LÖVE is the better fit.
