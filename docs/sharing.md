# Sharing a game

```bash
gay-engine bundle games/pong --out pong.zip           # desktop: binary + game
gay-engine bundle games/pong --web --out pong-web     # static web export
```

`--out` is a new folder, or a `.zip` holding one folder of the same name.

A bundle takes every file in the game's folder except dotfiles, `saves/` and `user/`. To leave
more out (`tests/`, source art, demos), list it in `bundle.ignore` in the game folder, one
pattern per line in `.gitignore` syntax (`#` comments, `!` to take a match back, `/` at the end
for folders only, `/` at the start or in the middle to anchor it to the game folder, `*`, `?`,
`**`, `[a-z]`, `\` to escape). It applies to `bundle` and `bundle --web` (the web export leaves out
ignored `.ys`, data and scene files too, as the desktop one does), there is no default list, and `bundle` prints
how many files each line removed, so a pattern that matches nothing shows up as 0:

```
tests/
aseprite/
assets/generated/**
```

`bundle.ignore` itself is not shipped. The `games/` samples that have tests list `tests/`.

- **Desktop**: the `gay-engine` binary and the game in `game/` (without `saves/`); ysc is
  in the binary. Started with no arguments, the binary runs the `game/` next to it, so a
  double-click plays it. Its saves go to the player's data folder (see
  [save](prelude/save.md#where-saves-go)), not the bundle, and so do its
  [`user://` files](prelude/fs.md#the-players-folder-user); its own `game/` folder is
  read-only to `fs`. It is for the platform you bundle on, unless `--engine FILE` names another
  `gay-engine` binary of the same version to ship instead (see below).
- **Web**: `index.html` (a player page, `web/play.html`), the browser engine, its wasm
  module (`web/engine/pkg`: ysc and the wgpu renderer), the prelude and driver this binary was built with, and the game,
  with `data/*.json` (and `.yaml`) joined into one `data.json`. Any static host works, in current
  browsers.
  Run `scripts/build-web.sh` first: it builds the engine's module (`web/engine/pkg`)
  and the physics (`web/physics/pkg`). Every web export needs the engine's module, which
  draws it. A game that uses physics (`phys-` calls, or scene entities with a `body`) is
  not bundled when the physics is missing, rather than exported without it;
  `--allow-missing` bundles it anyway.

**Another system, Steam Deck and older Linux.** `--engine FILE` ships that binary instead of the one
bundling: the release download for Windows, macOS or Linux, so one machine bundles for all three.
It must be the same version (a binary that runs here is asked with `--version`; another system's is
taken with a note, so check it yourself). For Linux, `bundle` prints the oldest glibc the shipped
binary starts on. A binary built on a new distribution needs that distribution's glibc and may not
start on SteamOS or older systems. The Linux release binary is built on Ubuntu 22.04 and needs glibc
2.35 (Ubuntu 22.04, Debian 12 and newer); for systems older than that, such as Debian 11 (2.31, the
base of Steam's sniper runtime), build gay-engine on one of them and bundle with that binary:

```bash
gay-engine bundle games/pong --out pong-linux.zip --engine ~/Downloads/gay-engine-0.3.0-linux-x86_64/gay-engine
```

Both kinds carry `LICENSE.txt` (GAY Engine's MIT license), `THIRD_PARTY_NOTICES.txt` and the same
list as data in `THIRD_PARTY_NOTICES.yaml` (see [Third-party notices](notices.md#third-party-notices)),
and `sbom.cdx.json`, a CycloneDX SBOM of the game's plugins and the engine's parts ([SBOM](plugins.md#sbom)).
