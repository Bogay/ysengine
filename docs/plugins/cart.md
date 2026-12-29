# cart: play cartridges loaded from a URL

Play a [cartridge](../cartridges.md) that the game loads from a URL while it
runs: a scene, packed with everything it uses by the editor's cartridge tool.
`http` with `"as" "pack"` fetches and checks the `.gay`
([Asset packs](../prelude/http.md#asset-packs)); this plugin turns its answer
into a scene file for `scene-spawn`. `examples/games/cartshell` is a console built on
it: a list of cartridges from a server, and the one you pick playing.
The code is in [`plugins/cart/`](../../plugins/cart/).

```yaml
defn config()::
  title: Shell
  engine: "0.4"
  requires: [cart]
  http: {hosts: [carts.example.org]}

defn init(env):
  fx: hash-map("mode" "loading") cart/load("cart" "https://carts.example.org/letter.gay" "letter")

defn update(s in):
  cond:
    http-ok?(in "cart"):
      r =: fx-split(cart/spawn(s http-answer(in "cart")))
      =>: assoc(r.0 "mode" "play")
    http-error(in "cart"): assoc(s "mode" "failed")
    else: s

defn view(s): scene-draw(s)
```

## Names in a cartridge

A cartridge keeps the game folder's names: its scene says `sprite: hero`
and `prefab: hero` as the game it was made in did. Loaded at
`pack://letter/`, its picture is `pack://letter/hero`, so the plugin rewrites
the names before `scene-file` sees them:

- A string under `sprite`, `sheet`, `normal`, `texture`, `mesh`, `image`,
  `font`, `sound`, `music` or `icon` (in the scene, its prefabs, clips,
  tilesets, effect and particle files), and any string in an entity's
  `props`, that names a file in the cartridge's `assets/` becomes its
  address: `sprite: hero` is `pack://letter/hero`, `ding: sfx/ding` in props
  is `pack://letter/sfx/ding`. A built-in mesh (`cube`) or any other string
  is left alone.
- Prefabs, clips, tilesets and effect files keep their names: the scene file
  the plugin makes looks them up in the cartridge's own files only.
- The scene itself is named by its address, `pack://letter/letter`, so a
  cartridge's scene never takes the place of one of the game's, and entities
  without an `id` get ids under it.

The effect and particle files join `s["vfx"]` on `scene-spawn` as any scene's
do, so one named like the game's own loses to the game's.

## Functions

The [API reference](https://gay-engine-website.bogay.workers.dev/doc/cart/)
lists every function, from the comments in the plugin's source.

`answer` is the http answer as it came (`{"ok" true "pack" ... "files" [...]
"data" {...}}`); anything else is an error.

## Limits

- In the browser a cartridge lasts until the page closes, and a replay
  doesn't have its files.
- Fonts in a cartridge aren't measured or drawn yet: a scene's text uses the
  game's fonts.
- A cartridge carries no code: the shell game decides how its scene plays
  (what keys do, whether there is physics). `cartshell` only shows it.
