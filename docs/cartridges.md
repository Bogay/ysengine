# Cartridges

A cartridge is one scene and every file it uses, packed as one `.gay` file:
make a scene in the [scene editor](editor.md), export it as a cartridge, put it
somewhere a game can fetch it, and a small "shell" game lists cartridges and
plays the one a player picks (a console and its cartridges). Tracking issue:
[#847](https://github.com/Bogay/ysengine/issues/847).

What exists so far:

- **Packing** a scene as a cartridge: `gay cart pack` and the editor's
  Cartridge tool (this page).
- Loading a cartridge at run time from a URL, a cartridge server on Cloudflare
  Workers and publishing from the editor are planned
  ([#844](https://github.com/Bogay/ysengine/issues/844),
  [#845](https://github.com/Bogay/ysengine/issues/845),
  [#846](https://github.com/Bogay/ysengine/issues/846)). Until then a game can
  `gay pkg add` a cartridge like any package and use its files by
  `pack://<name>/...` addresses ([Package assets](plugins.md#package-assets)).

## What is in a cartridge

A cartridge is an [asset pack](plugins.md#asset-packs-kind-assets)
(`kind: assets`), so it can never carry code: a `.ys` file in one is refused.
Beside its `plugin.yaml` it has `cart.yaml`:

```yaml
format: 1
title: For Ann          # shown in a shell's list (default: the scene's name)
scene: letter           # the scene to play: scenes/letter.yaml
author: Bo              # optional
description: A letter   # optional, one line
thumb: thumb.png        # optional, a PNG for lists
```

The other files keep the game folder's layout (`scenes/`, `prefabs/`,
`animations/`, `tilesets/`, `particles/`, `vfx/`, `assets/`), so every name in
the scene means the same in the cartridge as in the game. The files are
hashed (`.gay/index.yaml`), and the same scene packs to the same bytes.

## What goes in

`gay cart pack` reads the scene and follows what it names, file after file:

| Key | Takes |
|---|---|
| `prefab` | `prefabs/<name>.yaml` |
| `tileset` | `tilesets/<name>.yaml` |
| `vfx` (a look, a clip event) | `vfx/<name>.yaml` |
| `anim`, `clip` | `animations/<name>.yaml`, when there is one (a mesh's own clips are not files) |
| `particles`, `particle` | `particles/<name>.yaml`, when there is one |
| `sprite`, `sheet`, `normal`, `texture`, `mesh` | `assets/<name>.*` (a sheet's `.atlas.json` too; a `.gltf`'s buffers and pictures; an `.obj`'s `.mtl` and its pictures). Built-in meshes (`cube`, `sphere`, ...) need no file |
| `image`, `font`, `sound`, `music`, `icon` | `assets/<name>.*`, when there is one (built-in fonts need no file) |
| any other string | `assets/<name>.*` when one has that name, so a sound named in an entity's `props` comes along |

Only files a running game reads are taken from `assets/` (pictures, sounds,
meshes, fonts, JSON): a `.aseprite` or `.blend` beside them stays out.

A name under `prefab`, `tileset`, `vfx`, `sprite`, `sheet`, `normal`,
`texture` or `mesh` with no file is an error that names the file, the place
and the key:

```
1 named file(s) missing:
  scenes/letter.yaml: entities[id hero].prefab names ghost, but there is no prefabs/ghost.yaml
```

A file the walk can't see (a sound the shell's code picks by name, a folder of
music) is added with `--include`. `--allow-missing` packs anyway, with a
warning. A `pack://` address is left as it is, with a warning that a game
playing the cartridge needs that package.

## `gay cart pack`

```bash
gay cart pack games/letters letter --title "For Ann" --author Bo --out ann.gay
```

| Option | |
|---|---|
| `--out FILE.gay` | where to write it (default `<name>-<version>.gay` here) |
| `--name N`, `--version V` | its package name (default: the scene's name) and version (default `1.0.0`) |
| `--title T`, `--author A`, `--description D` | what `cart.yaml` says |
| `--thumb FILE.png` | a picture for lists, packed as `thumb.png` |
| `--include PATH` | a file or folder of the game to add (repeat for more) |
| `--allow-missing` | a missing named file is a warning, not an error |

`gay pkg show ann.gay` lists what is in it.

## In the editor

Pick **cartridge** in the Tool menu. The panel packs the open scene: fill in
**Title** (the scene's name when empty), **Author** and **About**, and press
**Export cartridge**. It writes `carts/<name>.gay` in the game folder and says
how many files went in; **Save a copy...** then offers the file to save
wherever you like. The file on disk is what is packed, so the panel says when
the scene has unsaved changes. It works in the desktop editor (as the
[Packages](editor.md#packages) tool does).

For agents and scripts, `{cmd: cart-pack}` does the same
([editor commands](editor.md#commands-for-agents-and-scripts)):

```bash
gay edit games/letters --cmd '[{cmd: cart-pack, scene: letter, title: For Ann}]'
```

It takes `scene` (the open one without it), `title`, `author`,
`description`, `name`, `version`, `include` (a list) and `allow-missing`, and
replies with the cartridge's `path`, `files`, `size`, `hash` and `warnings`.
