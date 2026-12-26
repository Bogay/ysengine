# Cartridges

A cartridge is one scene and every file it uses, packed as one `.gay` file:
make a scene in the [scene editor](editor.md), export it as a cartridge, put it
somewhere a game can fetch it, and a small "shell" game lists cartridges and
plays the one a player picks (a console and its cartridges). Tracking issue:
[#847](https://github.com/Bogay/ysengine/issues/847).

Cartridges are a plugin, not part of the engine: the editor's `cartridge`
plugin (`editor/plugins/cartridge/`) decides what goes in one and writes its
`cart.yaml`, and the engine only packs the files it is given into an asset
pack. What exists so far:

- **Packing** a scene as a cartridge, in the editor or with `gay edit --cmd`
  (this page).
- **Loading** an asset pack, such as a cartridge, from a URL while a game
  runs: `http` with `"as" "pack"` ([http](prelude/http.md#asset-packs)),
  on the desktop and in the browser. Its files are then `pack://<name>/...` and its YAML
  files come in the answer.
- **Playing** one: the built-in [`cart` plugin](plugins/cart.md)
  (`requires: [cart]`) turns a loaded cartridge into a scene file for
  `scene-spawn`, its names rewritten to the pack's addresses, and
  [`examples/games/cartshell`](games.md) is a console that lists cartridges from a
  server (`shelf.json`) and plays the one you pick.
- **A shelf server**: the gay-server [shelf plugin](plugins/shelf.md) and
  the app `examples/server/cart-shelf` (gay-server or Cloudflare Workers)
  keep uploaded cartridges and serve `shelf.json` for `cartshell`, with
  private shelves by code (a cartridge for one player).
- **Publishing** from the editor: **Publish** in the cartridge tool (or
  `{cmd: cart-publish}`) packs the scene and uploads it to a shelf; **Publish game**
  (`{cmd: game-publish}`) packs and uploads the whole game for launchers
  ([Game packages](sharing.md#game-packages)). A game can also
  `gay pkg add` a cartridge like any package
  ([Plugin assets](plugins.md#plugin-assets)).

## What is in a cartridge

A cartridge is an [asset pack](plugins.md#asset-packs-kind-assets)
(`kind: assets`), so it can never carry code: a `.ys` file in one is refused.
Beside its `plugin.yaml` it has `cart.yaml`:

```yaml
format: 1
title: "For Ann"        # shown in a shell's list (default: the scene's name)
scene: "letter"         # the scene to play: scenes/letter.yaml
author: "Bo"            # optional
description: "..."      # optional, one line
thumb: "assets/thumb.png"   # optional, a PNG in the cartridge for lists
```

The other files keep the game folder's layout (`scenes/`, `prefabs/`,
`animations/`, `tilesets/`, `particles/`, `vfx/`, `assets/`), so every name in
the scene means the same in the cartridge as in the game. The files are
hashed (`.gay/index.yaml`), and the same files pack to the same bytes.

## What goes in

The plugin reads the scene and follows what it names, file after file:

| Key | Takes |
|---|---|
| `prefab` | `prefabs/<name>.yaml` |
| `tileset` | `tilesets/<name>.yaml` |
| `vfx` (a look, a clip event) | `vfx/<name>.yaml` |
| `anim`, `clip` | `animations/<name>.yaml`, when there is one (a mesh's own clips are not files) |
| `particles`, `particle` | `particles/<name>.yaml`, when there is one |
| `sprite`, `sheet`, `normal`, `texture`, `mesh` | the files in `assets/` with that name and any ending: a sheet's `.atlas.json` with its `.png`, a `.gltf` with a `.bin` of the same name, an `.obj` with its `.mtl`. Built-in meshes (`cube`, `sphere`, `plane`, `cylinder`) need no file |
| `image`, `font`, `sound`, `music`, `icon` | the same, when there is such a file (built-in fonts need none) |
| any other string | the files in `assets/` with that name, if any |

The last row brings along a sound named in an entity's `props`. It can take a
little too much: a string that happens to be a picture's name comes along
with that picture. Strings under `id`, `name`, `tags`, `title`, `text`,
`label`, `parent`, `bone` and `layer` never name a file. Only files a running
game reads are taken from `assets/` (pictures, sounds, meshes, fonts, JSON): a
`.aseprite` or `.blend` beside them stays out. A `.gltf`'s pictures with other
names, or a sound the shell's code picks by name, are not seen: add them with
`include`.

A name under `prefab`, `tileset`, `vfx`, `sprite`, `sheet`, `normal`,
`texture` or `mesh` with no file is an error that names the file, the place
and the key:

```text
1 named file(s) missing - scenes/letter.yaml: entities[id hero].prefab names ghost, but there is no prefabs/ghost.yaml
```

`allow-missing` packs anyway, with a warning. A `pack://` address is left as
it is, with a warning that a game playing the cartridge needs that plugin.

## Packing one

Pick **cartridge** (the disk icon) in the editor's toolbar. The panel packs the open
scene: fill in **Title** (the scene's name when empty), **Author** and
**About**, and press **Export cartridge**. It writes `carts/<name>.gay` in the
game folder and says how many files went in; **Save a copy...** then offers
the file to save wherever you like. The file on disk is what is packed, so
the panel says when the scene has unsaved changes. It works in the desktop
editor (as the [Plugins](editor.md#plugins) tool does).

From a shell or an agent, `{cmd: cart-pack}` does the same
([editor commands](editor.md#commands-for-agents-and-scripts)):

```bash
gay edit examples/games/letters --cmd '[{cmd: cart-pack, scene: letter, title: For Ann, author: Bo}]'
```

It takes `scene` (the open one without it), `title`, `author`,
`description`, `name` (the package name; default the scene's), `version`
(default `1.0.0`), `thumb` (a PNG in the game folder), `include` (a list of
more files in the game folder) and `allow-missing`, and replies with the
cartridge's `path`, `name`, `version`, `files`, `size`, `hash` and
`warnings`. `gay pkg show carts/letter.gay` lists what is in it.

## Playing one

A game loads a cartridge with `http` and `"as" "pack"`, and the
[`cart` plugin](plugins/cart.md) spawns its scene:

```yaml
defn config()::
  requires: [cart]
  http: {hosts: [carts.example.org]}

defn init(env):
  fx: hash-map() cart-load("cart" "https://carts.example.org/letter.gay" "letter")

defn update(s in):
  if http-ok?(in "cart"): cart-spawn(s http-answer(in "cart")) s

defn view(s): scene-draw(s)
```

The cartridge's names (`sprite: hero`) become the pack's addresses
(`pack://letter/hero`), so they never meet the game's own files, and its
scene is named `pack://letter/letter`. A cartridge carries no code: the
game playing it decides what keys do and whether there is physics.

`examples/games/cartshell` is a console: it fetches `<server>/shelf.json`, a
[gay-shelf/1](shelf-format.md) shelf (`{"format" "gay-shelf/1" "games" [{"kind"
"name" "url" "title" "author" "hash"}]}`; `url` relative to the shelf, `hash`
pins the file), lists the cartridges on it (`kind: assets`; whole games are
for a launcher) and plays the one you pick. Any web server with those files is a shelf
(examples/games/cartshell/README.md shows one with `python3 -m http.server`).

## A shelf server

`examples/server/cart-shelf` is a shelf on gay-server or Cloudflare Workers,
built on the [shelf plugin](plugins/shelf.md): an account uploads
cartridges with an API token, and games read the shelf with no account.

```bash
gay-server dev examples/server/cart-shelf            # http://127.0.0.1:8787
curl -X POST localhost:8787/api/accounts -H 'content-type: application/json' \
  -d '{"name": "bo", "password": "correct horse"}'   # {"ok": true, "token": "gh_..."}
curl -X POST localhost:8787/api/carts -H 'authorization: Bearer gh_...' \
  --data-binary @examples/games/letters/carts/letter.gay      # on the public shelf
gay run examples/games/cartshell --server carts=http://127.0.0.1:8787
```

`?shelf=new` on the upload puts the cartridge on a new private shelf
instead, and answers its `code`; `?shelf=<code>` adds more to it. A private
shelf's address is `<server>/s/<code>`: give that to one player
(`--server carts=https://host/s/<code>`), and only they see what is on it.
The server checks every upload as `gay pkg` would (an asset pack, files
that match its index, a `cart.yaml` naming a scene that is in it).

## Publishing from the editor

The cartridge tool's **Publish** packs the open scene as **Export** does and
uploads it to a shelf server. Log in to the shelf once, from a terminal:

```bash
echo gh_... | gay pkg login https://carts.example.org     # the token from POST /api/accounts or /api/tokens
```

The token is kept in the OS keychain (for a machine without one, set
`GAY_REGISTRY` to the shelf's address and `GAY_REGISTRY_TOKEN`: that token is
sent to that server only) and the engine adds it to the upload, so it never
enters the editor. Type the shelf's address under **Shelf** and press
**Publish**: the panel shows the cartridge's address. With **Private**
ticked, the first publish of a cartridge makes a private shelf, and the
panel shows the address to give that player (`<server>/s/<code>`); the next
publish of the same cartridge (by its name) goes to the same shelf, so a
player's shelf can hold a new letter each time. `carts/shelf.yaml` keeps the
server and the codes:

```yaml
server: https://carts.example.org
private: {letter-ann: 84406b215735d910, letter-bo: 1f0c9e2a7b3d4c55}
```

From a script: `gay edit examples/games/letters --cmd '[{cmd: cart-publish, scene:
letter, name: letter-ann, private: true}]'`.

## How it is split

- `editor/plugins/cartridge/20-cart-walk.ys`: what a scene uses (pure
  functions: `cart-refs`, `cart-take`, `cart-yaml`...).
- `editor/plugins/cartridge/60-cartridge.ys`: the panel and the job that lists
  the folders, reads the files and asks for the pack;
  `91-cartridge-cmd.ys`: `{cmd: cart-pack}`.
- The engine: `{"fs" "pkg" "op" "pack" "name" n "files" [...] "add" {path text}
  "out" "carts/n.gay"}` packs those game files (and texts) as a `kind: assets`
  package and knows nothing of cartridges (`crates/gay-packages/src/pkg.rs` `pack_assets`). Any
  editor plugin can use it. `{"fs" "pkg" "op" "upload" "file" "carts/n.gay"
  "server" url "path" "/api/carts"}` POSTs a game file to a server with the
  token `gay pkg login` kept for it, and answers `{"uploaded" {"status" "ok"
  "body"}}`; it doesn't know what it sends either.
- `plugins/shelf/` (a gay-server plugin): the shelf, on the server's
  generic `package-check` (which reads a `.gay`'s top-level YAML, such as
  `cart.yaml`).
- `plugins/cart/` (built in, `requires: [cart]`): reads a loaded
  cartridge's `cart.yaml` and makes its scene file. The engine's part is
  `http` `"as" "pack"` (`crates/gay-packages/src/runtime_packs.rs`), which knows nothing of
  cartridges either.
