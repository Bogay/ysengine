# Sharing a game

```bash
gay bundle examples/games/pong --out pong.zip           # desktop: binary + game
gay bundle examples/games/pong --web --out pong-web     # static web export
```

`--out` is a new folder, or a `.zip` holding one folder of the same name.

A bundle takes every file in the game's folder except dotfiles, `saves/` and `user/`. To leave more
out (`tests/`, source art, demos), list it in `bundle.ignore` in the game folder, one pattern per
line in `.gitignore` syntax (`#` comments, `!` to take a match back, `/` at the end for folders
only, `/` at the start or in the middle to anchor it to the game folder, `*`, `?`, `**`, `[a-z]`,
`\` to escape). It applies to `bundle` and `bundle --web` (the web export leaves out ignored `.ys`,
data and scene files too, as the desktop one does), there is no default list, and `bundle` prints
how many files each line removed, so a pattern that matches nothing shows up as 0:

```text
tests/
aseprite/
assets/generated/**
```

`bundle.ignore` itself is not shipped. The `examples/games/` samples that have tests list `tests/`.

- **Desktop**: the `gay` binary and the game in `game/` (without `saves/`); ysc is
  in the binary. Started with no arguments, the binary runs the `game/` next to it, so a
  double-click plays it. Its saves go to the player's data folder (see
  [save](prelude/save.md#where-saves-go)), not the bundle, and so do its
  [`user://` files](prelude/fs.md#the-players-folder-user); its own `game/` folder is
  read-only to `fs`. It is for the platform you bundle on, unless `--engine FILE` names another
  `gay` binary of the same version to ship instead (see below).
  For macOS it is an app, `<game>.app`, with the binary in `Contents/MacOS`, `game/` in
  `Contents/Resources` and an `Info.plist` naming it by the game's `title` and
  [`app-id`](game-api.md#notifications) (read from its `config`), so it opens without a
  Terminal window and can use the notification centre. Bundled into a folder on a Mac, the
  app is signed ad hoc (`codesign --sign -`); bundled elsewhere or into a zip it isn't, and
  `bundle` prints the `codesign` line to run on a Mac before sharing it, as macOS may call an
  unsigned app from the internet damaged. Either way it isn't notarized, so macOS asks the
  player to allow it the first time (System Settings, Privacy & Security, Open Anyway);
  signing it with your Developer ID and notarizing it spares them that.
- **Web**: `index.html` (a player page, `web/play.html`), the browser engine, its wasm module
  (`web/engine/pkg`: ysc and the wgpu renderer), the prelude and driver this binary was built with,
  and the game, with `data/*.json` (and `.yaml`) joined into one `data.json`. Any static host works,
  in current browsers. Run `scripts/build-web.sh` first: it builds the engine's module
  (`web/engine/pkg`) and the physics (`web/physics/pkg`). Every web export needs the engine's
  module, which draws it. A game that uses physics (`phys-` calls, or scene entities with a `body`)
  is not bundled when the physics is missing, rather than exported without it; `--allow-missing`
  bundles it anyway. A folder inside the game with a `main.ys` of its own, a game it opens with
  [`host-open`](prelude/host.md), gets the same lists and built-in plugins, so the page opens it too.
  Games outside the game's folder (`"../tumble"`) are not in the export.

**Another system, Steam Deck and older Linux.** `--engine FILE` ships that binary instead of the one
bundling: the release download for Windows, macOS or Linux, so one machine bundles for all three.
It must be the same version (a binary that runs here is asked with `--version`; another system's is
taken with a note, so check it yourself). For Linux, `bundle` prints the oldest glibc the shipped
binary starts on. A binary built on a new distribution needs that distribution's glibc and may not
start on SteamOS or older systems. The Linux release binary is built on the current Ubuntu (26.04)
and needs glibc 2.43. For older systems, such as Ubuntu 24.04 (2.39), Debian 12 (2.36) or Debian 11
(2.31, the base of Steam's sniper runtime), build gay-engine on the oldest one you want to reach
([CONTRIBUTING.md](../CONTRIBUTING.md) lists the packages it needs), from the source of the same
version (`git checkout v<version>`, then `cargo build --release -p gay-engine`), and bundle with that
binary, `target/release/gay`:

```bash
gay bundle examples/games/pong --out pong-linux.zip --engine ~/old-ubuntu/gay
```

Both kinds carry `LICENSE.txt` (GAY Engine's MIT licence), `THIRD_PARTY_NOTICES.txt` and the same
list as data in `THIRD_PARTY_NOTICES.yaml` (see [Third-party notices](notices.md#third-party-notices)),
and `sbom.cdx.json`, a CycloneDX SBOM of the game's plugins and the engine's parts ([SBOM](plugins.md#sbom)).

## Game packages

```bash
gay bundle examples/games/pong --out pong.gay          # the game alone, as one file
gay bundle examples/games/pong --out pong.gay --sign   # signed by the owner of its id
```

A game package is the game without an engine: what a desktop bundle puts in `game/`
(`bundle.ignore` applied, saves and `user/` left out, the assets of the built-in plugins it
requires in `builtin-plugins/`) as one `.gay`, the format plugins come in
([The .gay file](plugins.md#the-gay-file)). It is small and the same on every system, for a
launcher that already has GAY Engine to download and run. Its `.gay/index.yaml` says
`kind: game`; a game has no `plugin.yaml`, so this is not a plugin kind, and `gay pkg add`
refuses a game package.

The index also copies the game's `id`, `title`, `about`, `version`, `engine` and `requires` from
its `config()` under `game:`, for a launcher to show before it runs anything, and `wants`: what it
will ask its sandbox for, `{"http" [hosts] "net" true}` (the hosts its `http` and `servers` name,
and whether it plays online through a `relay`), so a launcher can say "this game wants net" and
suggest `--allow` words. They are a preview: the index is outside the hash and the signature, so
what a game may do is decided when it runs, by what the launcher allows.

Two `config()` keys name a game for packages:

- `id: <domain>/<name>` in config's `package`, such as `bogay.dev/pong`: the game's full name, in the same form as a
  plugin's `id:` ([Owners and signatures](plugins.md#owners-and-signatures)). Games and plugins
  share their owner's names. Without `app-id`, the system's name for the game is made from it
  (`dev.bogay.pong`; see [Notifications](game-api.md#notifications)).
- `version`, such as `"1.2.0"`: the package's file name is `<name>-<version>.gay`.

`--sign` signs the package with the key of the `id`'s domain, as `gay pkg pack --sign` signs a
plugin: it needs both keys. A game without an `id` can still be packed, unsigned: a launcher can't
tell its versions apart from another game's, so it gets no saves that last from one version to
the next.

A launcher downloads a game package with `http` and `"as" "pack" "game" true`: the engine writes
it to disk, checks it and verifies its signature itself, and keeps it by hash
([Game packages](prelude/http.md#game-packages) in the http guide). In the browser the copy is kept
in the page's private storage, so it lasts across visits (in memory until the page closes where the
browser has none).

An update downloads only what changed: a launcher that passes the kept older version as `"from"`
makes the engine fetch the new package's zip directory and index with `Range` requests, then
only the files the old copy lacks (each checked against the index), and rebuild the package from
them and the old copy's files. The rebuilt files must have the hash asked for and a verified
signature of the same owner as the old copy's, as for a whole download; if anything doesn't
fit, or the server doesn't do ranges, the package is downloaded whole. The shelf's `carts/<n>.gay`
answers ranges. See [Game packages](prelude/http.md#game-packages).

A launcher finds games on a shelf: a `shelf.json` in [gay-shelf/1](shelf-format.md), which any
web server can serve. The gay-server [shelf plugin](plugins/shelf.md) (the app
`examples/server/cart-shelf`) keeps uploaded game packages and cartridges and serves one. The
editor's cartridge tool publishes the open game there with **Publish game** (or
`{cmd: game-publish, server: https://..., category: game}`): it packs the game as `gay bundle --out`
does, unsigned, and uploads it. To publish a signed one, `gay bundle --sign` it and upload the file
(`POST <shelf>/api/carts?category=game` with your API token).

`--sign` also writes the game's [release statement](release-statements.md), `<name>.release.json`
beside the package: the versions bundled into that folder, signed, so that a launcher or a hub
learns of a new version (or a yanked one) from the owner rather than from whoever serves it. Its
own flags, `--migrates-from V` and `--yank V`, are on that page.

### Sandboxed runs

```bash
gay run <kept-package-folder> --sandboxed --allow http=api.example.com,notify
```

`--sandboxed` runs a game someone else made with nothing it wasn't given. Like WASI, nothing is
allowed by default, and the engine enforces it where effects and backends run, whatever the game's
`config()` says:

- no sources: neither the game's own programs (process sources) nor the compiled-in plugins'
  (their effects answer `ok` false);
- the game's folder takes no writes; `user://` files, save slots and secrets go in a folder of its
  own in the player's data folder (`GAY Engine games/<key>/`);
- `http` reaches only the hosts both its config's `http: hosts` and an `--allow http=HOST` name (repeat
  `http=` for more), and never this machine or its network (`localhost`, `*.local`, loopback,
  private and link-local addresses, also when a public name resolves to one), unless
  `--allow http-local`;
- `open`, `notify`, the OS keychain for secrets (without it they stay in the game's own file) and
  online play through a config's `online: relay` only with `--allow open`, `notify`, `secrets`, `net`;
- pictures of its own screen, handles to its files for uploads ([fs](prelude/fs.md#saving-the-screen)),
  movies of its [take](takes.md), and `engine://system.yaml` and `engine://log.txt` only with
  `--allow capture`;
- `pack-forget` does nothing: kept packages are the launcher's;
- its config is read once, at the start;
- files the player picks in a save or open dialog are still the game's to read and write: the
  dialog is the player's say, as a Flatpak portal is.

`--allow all` lifts every limit but keeps the storage, so a game keeps its saves when a launcher
stops sandboxing it. The plugins compiled into the engine (spatial, table, nav, ...) still run:
they are part of the engine. What to allow is the launcher's call; the engine only enforces it.

The storage is keyed by who the game is, as the engine knows it:

- a package whose signature the engine verified when it was downloaded: its signer's DID and `id`,
  so a new version keeps the saves and a game of the same name from someone else doesn't get them.
  The first key it was signed with is kept (did:web has no key history, so a domain that changed
  hands, or a new key, is refused rather than handed the saves), and its version may only go up.
  A hub tries a new version of a world beside the old one before it becomes the floor, and may go
  back one version once ([Trying a new version](prelude/host.md#trying-a-new-version));
- an unsigned or unverified package: its hash, so each version starts afresh;
- any other folder, even one with a `.gay/` folder copied in: its path (only a package the engine
  downloaded and kept is known by its signature or hash).

In the browser a launcher page gets the same limits from a sandboxed frame, with the same `allow`
words: [Running a game in a sandboxed frame](frame.md).

### Launching games

A launcher (a game of its own, made with GAY Engine) runs a game package it downloaded in a window
of its own with `launch`: a `game` `open` effect with `"display" "window"`. To show it inside the
launcher's window instead (a hub whose worlds are downloaded games, sharing a state with them), host
it with `host-open-pack` ([host](prelude/host.md#games-from-game-packages)): the same effect with
`"display" "viewport"` (the default), the same sandbox, drawn in a viewport.

```yaml
fx(s launch("farm" "sha256-..." ["net" "http=api.example.com"]))
# the same as
fx(s {"game" "open" "id" "farm" "pack" "sha256-..." "allow" ["net" "http=api.example.com"] "display" "window"})
```

- Only a game package this game loaded with `"as" "pack" "game" true` (kept on this machine, with
  the engine's verdict on its signature), never a path.
- It runs as `gay run <kept folder> --sandboxed --allow ...`, in a process of its own; `"allow"`
  takes the `--allow` words above, or `"all"` for no limits. What to allow, and whether to ask the
  player first, is the launcher's policy: it has the verified signer in the download's answer.
- It keeps its own window, clock and input. `host-send`, `host-pause`, `host-play`, `host-state`
  and `host-close` reach it as they reach a hosted game; the other host effects (step, scrub,
  keep and recall, scene edits, movies, the debugger) are for viewports only.
- `input.games.farm` = `{"display" "window" "status" "running"}` once it starts (`"paused"` after
  `host-pause`), then `{"status" "exited" "code" 0}`, or `{"status" "failed" "code" n "error"
  text}` with the end of what it printed to stderr. Its `to-host` messages come in `"messages"`
  (`host-messages-of`), the answer to `host-state` in `"state"`.
- One at a time per game (its signer and `id`, else its hash): opening one that runs in another
  window answers `{"status" "running" "already" "<that window's id>"}`.
- It ends with the launcher, however the launcher ended: it reads its stdin, which only the
  launcher holds, and leaves when that closes. The launcher's requests come there, one JSON object
  a line (`send`, `pause`, `play`, `state`, `close`), and its replies go to stdout as lines
  starting with `@gay-window `.
- A sandboxed game can't open games in windows, an online game drops it (every machine runs the
  same update), and replays print `[launch]`.
- In the browser the window is a sandboxed frame laid over the launcher's page, under a strip with
  the game's name, its signer and a Close button: [Running a game in a sandboxed
  frame](frame.md#opening-a-game-in-a-window). The same effects and the same `input.games` entry
  work there; `"code"` is 0 and `"error"` is the game's own error.

A launcher on a page fetches everything across origins, so each server it reads must allow that
with CORS (`Access-Control-Allow-Origin: *`): the shelf's `shelf.json`, the `.gay` files (with
`Range` requests allowed for updates), and the signer's `https://<domain>/.well-known/did.json`.
A signature whose DID document can't be read is not verified, and the launcher's policy sees
that. The launcher's own export needs the same header on its files, which `gay bundle --web`
writes into `_headers` for hosts that read one.
