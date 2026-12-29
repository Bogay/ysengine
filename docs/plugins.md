# Plugins

Everything a game loads besides its own code is a **plugin**: a folder of
YAMLScript files in the game's `plugins/`, a built-in plugin that ships
with the engine, a [WebAssembly module](#webassembly-plugins), a
[program that reads the outside world](#sources), or a
[native plugin](#native-plugins) compiled into the engine. What a plugin is
made of is its `kind` (`ys`, the default; `assets`, `wasm`, `source`,
`native`). A **package** is the shippable form of a plugin: the `.gay` file
that [`gay pkg`](#packages) fetches, pins and publishes.

```text
examples/games/mygame/
  main.ys              # config() says requires: [trail]
  src/10-world.ys
  plugins/
    trail/
      plugin.yaml      # optional: the manifest (see below)
      05-trail.ys      # a library the game uses
      README.md        # anything else is left alone
```

## Turning plugins on

A game loads exactly the plugins its config `requires:` names, and what
those require in their own `plugin.yaml`, in turn. There is no other switch:
a folder in `plugins/` that nothing requires doesn't load (the engine warns,
and `gay lint` says so as `unused-plugin`).

```yaml
defn config()::
  title: Sparks
  requires: [trail, hex, physics]   # plugins and capabilities, on one line
```

- Write the list **on one line in config() in main.ys**. The engine reads it
  from main.ys before running any of the game's code, so it knows which
  plugins to load first.
- Each name is a capability (`physics`), a native plugin (`spatial`), a
  folder in the game's `plugins/`, or a [built-in plugin](#built-in-plugins),
  looked up in that order. A folder of the game's own stands in for the
  built-in plugin of that name.
- `gay pkg add` adds the name it installs to the list for you.
- `requires: [plugins/*]` turns on every folder in `plugins/`. The editor
  uses it, so its tools and the editor plugins you install load without
  being named one by one.

The same holds on the desktop, in the browser, in `test`, `shot`, `bench`
and `bundle`, and with hot reload. To share a plugin between games, install
it with [`gay pkg`](#packages), which also remembers where it came
from and can update it, or copy its folder. A `ys` plugin is plain YS, so it
works everywhere the game does. It can use the prelude and draw, return
effects and read input like any game code, but it can't add new native
features: for work too slow in YS, use a [WebAssembly module](#webassembly-plugins)
built from Rust, C, Zig or anything that compiles to one, or a
[native plugin](#native-plugins) built into the engine.

## Load order

Plugins load after the prelude and before the game's own code. **Each plugin
loads after the plugins it requires** (its `plugin.yaml` `requires:`); plugins
that don't depend on each other go by name. Then the game's `src/*.ys` load
by file name, then `main.ys`. Inside one plugin its files load by file name.

So a plugin needs no `05-` prefix to load before the game or before the
plugins that use it: say what it needs in `requires:` and the engine puts it
first. Plugins that require each other, in a circle, stop the game with an
error that names the circle (`plugins a -> b -> a require each other`).

The editor is the one exception: its `requires: [plugins/*]` keeps every
file, its tools' and its own, in one file-name order (`src/` first on a
tie), so a tool such as `60-ruler.ys` loads after the editor's
`src/40-view.ys` whose helpers it uses ([Editor tools](#editor-tools)).

The code tools (`gay lint`, `gay lsp`, the editor's Code tool)
read the files in the same order, so a name a plugin uses before its
definition loads is flagged where the engine would fail.

Only the files directly in `plugins/<name>/` load; subfolders are not read.
Errors name the plugin's file and its own line numbers
(`plugins/trail/05-trail.ys: ... L3`).

## Dependencies

A game names only the plugins it uses itself. What they need comes along:

- **One copy of each plugin.** A game never loads two versions of one
  plugin: all YS code shares one namespace. A plugin that changes in a way
  that breaks its users ships under a new name (`hex2`) with new function
  names (`hex2-...`), so the two can load side by side.
- **Minimum versions.** `requires: [{name: math, version: "1.2"}]` in a
  plugin's manifest asks for math 1.2 or newer. The one copy must be at
  least the newest version any plugin asks for; if it isn't, the error names
  every plugin that asked.
- A manifest's `requires:` can name capabilities (`physics`) and native
  plugins too, like config's. A capability a loaded plugin requires gets
  the same check at startup as one the game names: on an engine or browser
  without it, the game stops with an error that names the plugin that asked.
- **What a dependency can't turn on.** A `kind: source` or `kind: wasm`
  plugin, and a native plugin, load only when the game's own `requires:`
  names it: a plugin you add can't start a program or load native code the
  game didn't ask for. The error says what to add.
- **Names stay put.** A folder in `plugins/` named like a capability or a
  native plugin is an error, so a new engine feature never changes what a
  folder means. A folder of your own may stand in for a built-in plugin of
  the same name (a copy you edit), but one `pkg` fetched may only when its
  `plugin.yaml` says `override: true`.
- `gay pkg add` fetches what a plugin requires too (see
  [Packages](#packages)), and `pkg list` says who pulled each one in.

## Names

A plugin's public names share one namespace with the game and the prelude: its
`defn trail/push` is a game function like any other. So each plugin's public
names start with its **prefix**, the plugin's name unless its `plugin.yaml`
says otherwise:

```yaml
# plugins/trail/05-trail.ys
defn trail/push(t p): conj(t p)     # a slash name: trail/push(t p) to call it
defn trail-len(t): count(t)         # a dash works too
trail/max =: 64                     # values as well
defn- step(t): t                    # defn- is private: no prefix needed
```

- **A `defn-` function is visible only in its own plugin**, in every file of it.
  Another plugin or the game can have a `step` too: each calls its own, and neither
  replaces the other. A game that calls a plugin's private function stops with an error
  that says whose it is, and `gay lint` finds the call before. In the game's own
  files `defn-` does the same as `defn`.
- A private function handed over as a value works anywhere (`map(step pts)`). Its name
  as text does not: `call("step")` and `resolve` find public names only. What a plugin's
  `defmacro` expands to is compiled where the macro is used, so it may name public
  functions only.
- `defn trail/push(...)` and `trail/max =: 64` define slash names (GAY
  Engine's YAMLScript takes a `prefix/` in a definition's name; upstream YS
  doesn't), and the game calls `trail/push(t p)`. The built-in plugins are moving to slash
  names (`hex/distance`), so a new plugin takes one too; `trail-push` names work as before.
  A constant may shout it: `trail/MAX` or `TRAIL-MAX`.
- In a string, a slash name goes in brackets: `"$(trail/max)"`. `"$trail/max"` reads `trail`
  and leaves `/max` as text, so that a web address like `"$base/page"` works.
- `prefix:` in `plugin.yaml` sets another prefix, or a list of them:
  `prefix: [ase, ed-aseprite-import]` lets the aseprite-import editor tool
  use `ase-...` for its own names and `ed-aseprite-import-...` for its
  [editor hooks](#editor-tools).
- `gay lint` warns about a public name in the game's own plugins that
  doesn't take a prefix (`plugin-prefix`), and `gay pkg publish`
  refuses one.
- **Two plugins that define the same public name stop the game** with an error that
  names both files, instead of one silently replacing the other. A plugin
  that defines `init`, `update`, `view`, `config` or `scene-edited`, or a
  name the prelude has, gets a warning (`warning: plugins/trail/05-trail.ys
  defines clamp, which the prelude has too: ...`). The editor's Code tool
  lists the same clashes under Problems while you type.

A plugin's short name (`trail`) is what the game and its prefix use. Its
full name, `id: bogay.dev/trail` in `plugin.yaml`, adds the domain of its
owner, so two people's `trail` plugins are told apart
([Owners and signatures](#owners-and-signatures)). `requires:` may name a
plugin either way: `requires: [bogay.dev/trail]` loads `plugins/trail/` and
stops the game when that folder's `id:` is another owner's (`trail requires
bogay.dev/trail, but plugins/trail/ is other.org/trail: two plugins named
trail can't both be in a game`).

A plugin that breaks its users ships under a new name with a new prefix
(`hex2`, `hex2/...`), so both can load in one game ([Dependencies](#dependencies)).

The prelude says which plugins the game has:

```yaml
plugins()          # ["ruler" "trail"], sorted
plugin?("trail")   # true
```

## The manifest

A plugin can say what it is in `plugins/<name>/plugin.yaml`. Every key is
optional, and a plugin without the file works as before:

```yaml
# examples/games/sparks/plugins/trail/plugin.yaml
name: trail          # the folder's name; anything else is an error
id: bogay.dev/trail  # optional: <owner's domain>/<name>, its full name (Names); pack --sign needs it
version: "1.0"       # the plugin's own version, as text
engine: "0.2"        # the GAY Engine it needs, the same rule as config engine:
kind: ys             # ys (the default): YAMLScript files, as described here;
                     # assets: no code at all, only assets and data (below)
                     # source: a program that answers source effects (Sources)
requires: [math]     # other plugins (and capabilities) it needs; they load first
description: A fading trail of points, such as the mouse's path.
license: MIT         # optional, for packages: an SPDX licence id
license_file: LICENSE   # optional: the file in the folder with its licence and notice text
repository: https://github.com/someone/gay-trail   # optional: where it lives
renamed: {old/path: new/path}   # optional: files the plugin moved (below)
exports: [buttons/**, click]    # optional: its public files (below); without it, all are
override: true       # optional: a fetched plugin that stands in for the built-in of its name
prefix: trail        # optional: what its public names start with (Names, above); a list for more
opens: [.ldtk]       # optional, for an importer: how the names of the files it reads end, in lower case
wants: {files: {read: [data/**], write: [assets/**]}}   # optional, for an editor plugin: the files it may touch (below)
```

An entry in `requires` can also ask for the oldest version it works with:
`requires: [{name: math, version: "1.2"}]`. The game stops with an error that
names every plugin that asked when `plugins/math` is older than the newest
of them, or has no version ([Dependencies](#dependencies)).

The engine reads it everywhere plugins load (desktop, browser, `test`, `shot`,
`bench`, `bundle`, hot reload, the editor's plugins), and stops the game with an
error that names the file when:

- `engine` is newer than the running engine (`plugin trail needs GAY Engine 0.3
  or newer, but this is 0.1.0`). One from an older release line warns.
- a plugin in `requires` is not in the game's `plugins/` folder (nor a
  built-in plugin, a capability or a native plugin), or plugins require
  each other in a circle ([Load order](#load-order)).
- `kind` is not `ys`, `assets`, `source` or `wasm`. `kind: component` is kept for
  WebAssembly component plugins ([#489](https://github.com/Bogay/ysengine/issues/489)),
  which this engine can't run yet (plain modules run: [`kind: wasm`](#webassembly-plugins));
  any other kind may need a newer engine.
- `format:` is newer than the engine reads, as for scene files
  ([stability rules](stability.md#file-formats)).

Keys the engine doesn't know are kept, so a manifest written for a newer engine
still loads. `plugin-info(name)` gives the manifest with `name`, `kind` and
`requires` filled in, or nil for a plugin without one:

```yaml
plugin-info("trail")   # {"name" "trail" "version" "1.0" "kind" "ys" "requires" [] ...}
```

A folder that has only a `plugin.yaml` is a plugin too: `plugins()` lists it.

`license_file` names a file in the plugin's own folder (no `..`); `pkg pack` and
`pkg add` stop when the package doesn't have it. Credits screens show its text
next to the plugin's `license`.

A native plugin compiled into the engine ([below](#native-plugins)) has no
manifest, but `plugin-info` gives what it says about itself, with `kind: native`,
and `native-plugins()` lists them:

```yaml
native-plugins()        # ["avg" "creation" "csg" "explore" "markdown" "nav" "qr" "schema" "shape" "slice" "spatial" "synth" "table" "tui" "yarn"]
plugin-info("spatial")  # {"name" "spatial" "kind" "native" "version" "0.2.0" "license" "MIT"
                        #  "description" "A spatial hash: ..." "functions" ["spatial/grid" ...]}
```

`"notice"` is there too when the plugin ships notice text (avg's is the licence
of the avgc VM it includes). A built-in plugin with a native half (`yarn`,
`avg`) gives its manifest, with the native half's info under `"native"`.

## Packages

A package is how a plugin travels: `gay pkg` fetches one **into** the
game's `plugins/` folder, writes down where it came from in `plugins.lock`,
next to `main.ys`, and adds its name to config's `requires:`. Commit them all: the engine reads only the
folder, so a game with packages runs the same on the desktop, in the browser,
in a bundle and in a replay, with no network.

```bash
gay pkg add examples/games/mygame github:someone/gay-trail@v1.2   # the .gay file of a GitHub release
gay pkg add examples/games/mygame reg:bogay.dev/trail@^1.2       # the newest 1.x from a registry (below)
gay pkg add examples/games/mygame git+https://github.com/someone/gay-trail#main
gay pkg add examples/games/mygame git+https://github.com/someone/tools#main --subdir plugins/trail
gay pkg add examples/games/mygame https://example.org/trail-1.2.gay --hash sha256-...
gay pkg add examples/games/mygame ../shared/trail       # a folder, or a .gay file
gay pkg pack plugins/trail                     # writes trail-1.2.gay to share
gay pkg list examples/games/mygame      # each plugin: version, where from, [changed] / [missing], who requires it
gay pkg update examples/games/mygame    # every package (or name some) to the newest of its branch or tag
                                        # (asks first when a version wants more: Updates that ask for more)
gay pkg update examples/games/mygame --fix-addresses   # and write moved files' new addresses (renamed:, below)
gay pkg verify examples/games/mygame    # do the folders still match the lock?
gay pkg install examples/games/mygame   # fetch the locked version of any missing folder
gay pkg remove examples/games/mygame trail
```

Sources, the first two the usual ones:

| source | what it fetches |
| --- | --- |
| `github:someone/gay-trail@v1.2` | the package file of the GitHub release tagged `v1.2` (no `@tag`, or `@latest`: the newest release): its one `.gay` asset, else its one `.zip` or `.tgz`; with several, the one named after the repository (`gay-trail-1.2.gay`), else an error that lists them (add that one by its URL). One download over https, no git needed. The lock keeps the asset's URL as `resolved`; `pkg update` looks for a newer release only for a source without a tag. `GITHUB_TOKEN`, when set, raises GitHub's limit of 60 lookups an hour; `GAY_GITHUB_API` names another API server (GitHub Enterprise). A private repository's releases need `git+https://` instead. |
| `reg:bogay.dev/trail@^1.2` | the newest version of `bogay.dev/trail` (a full id: owner and name) in a registry that fits the range, and what it `requires` (below). |
| `git+https://host/repo#ref` | a branch, tag or commit (the default branch without `#ref`) of a git repository; `git+ssh://` and `git+file://` too (`git+http://` only from this machine). Runs your `git`, so private repositories work with your own credentials; with `--subdir`, only that folder is read. Files come out as committed, whatever your `core.autocrlf`, so the hash is the same on every machine. |
| `https://host/file.gay` (or `.zip`, `.tgz`, `.tar.gz`) | an archive, such as a GitHub release asset. A `.gay` file is a zip, made by `pkg pack`. One folder at the top of it (`trail-1.2/`, npm's `package/`) is dropped. `http://` only from this machine, and an `https://` download never follows a redirect to `http://`. |
| `path:../shared/trail`, or just the folder or file | a folder or a `.gay` (or other archive) on this machine, written in the lock from the game's folder. |

What a package requires comes with it. A built-in plugin, a capability or a
native plugin needs nothing, and a folder the game already has is kept. Any
other comes from the same source when it has a folder of that name beside
the package (`plugins/geom` next to `--subdir plugins/trail` in a git
repository, or `../shared/geom` next to `../shared/trail`), else from the
game's registry when it names one, each with its own entry in
`plugins.lock`. Only the package you add goes into `requires:`; the others
load because it requires them. `pkg list` shows `(required by trail)` beside
them, and `(off: not in requires:)` beside a folder nothing turns on.

To share a plugin, `gay pkg pack <plugin-folder>` checks its manifest
and writes `<name>-<version>.gay` (`--out` names another file): a zip of the
folder under `<name>-<version>/`, the same bytes every time for the same files.
It prints the files' hash, which others can pass to `pkg add --hash`, and
warns when public definitions have no doc comment ([`gay doc`](doc-comments.md#plugins)
makes the plugin's reference pages). On
GitHub: tag the release, `pkg pack`, and attach the `.gay` to the release;
others then add it with `github:<you>/<repo>@<tag>`. `git+https://` is for
what has no release yet, such as a branch.

### The `.gay` file

A `.gay` is a zip, so any zip tool opens it, and it can be renamed `.zip`
(some mail filters block unknown extensions): `pkg add` tells it by its bytes.
`pkg pack` writes it the same way every time:

- every file under `<name>-<version>/`, in path order, with fixed timestamps;
- images, sounds, meshes and archives (`png`, `jpg`, `webp`, `ogg`, `mp3`,
  `glb`, ...) stored as they are, the rest compressed, so a file can be read
  straight out of the archive;
- `.gay/index.yaml`: the format, the package's name, version and kind, its
  hash, and each file's path, size and SHA-256;
- the zip comment `gay-package 1`, which tells a `.gay` from a renamed zip.

`pkg add` and `pkg show` check a `.gay` against its index and name the first
file that was changed or is missing. The index is not trusted for the hash:
the lock's hash is always worked out from the files, and the `.gay/` folder
is not installed. A `.gay` from a newer engine (`gay-package 2`) is refused
with a message that says so.

`gay pkg show <source>` shows what a package holds without installing
it: its name, version, kind, licence, description, hash and every file with
its size. It takes anything `pkg add` takes, such as a `.gay` file or URL.

An asset pack (`kind: assets`, above) with a `.ys` file in it is refused by
`pkg add`, `pkg pack` and `pkg show`, so adding one never brings in code.

`--subdir DIR` takes a package that is one folder of a bigger repository or
archive. The package's name is the `name` in its `plugin.yaml`, else the last
part of the source (without `.git`, the archive's extension such as `.gay`,
or a `-1.2` version); `--name` gives one.

The lock keeps, for each package, the `source` you asked for, what it
`resolved` to (the exact commit, so `install` gets the same files on another
machine), the `subdir`, the package's `version`, a `hash` of its files
(`sha256-...`: SHA-256 over every file's path and bytes in path order, the
same however the files were fetched) and its `purl` ([below](#package-urls)):

```yaml
# plugins.lock
format: 2
packages:
  "trail":
    source: "git+https://github.com/someone/gay-trail#v1.2"
    resolved: "git+https://github.com/someone/gay-trail#3f2c9a0e..."
    version: "1.2"
    hash: "sha256-evMxv6q9BKSA3GHdDhX2/TzATXXbXEeoqOoDCAStVsE="
    purl: "pkg:github/someone/gay-trail@v1.2?vcs_url=git%2Bhttps://github.com/someone/gay-trail%403f2c9a0e..."
```

A format 1 lock (no `purl`) still reads; the next `pkg` command that writes
it adds each purl, without the git tag (an old git entry gets its commit as
the version until `pkg update` fetches it again).

### Package URLs

Each package's `purl` is its [package URL](https://github.com/package-url/purl-spec)
(ECMA-427): one line that says what it is and where it came from, for
notices, SBOMs and vulnerability scanners. It is only an output: `source` is
what fetches. The type says where from:

| Plugin from | purl |
| --- | --- |
| a registry | `pkg:gay/trail@1.2.0?repository_url=https://registry.example` |
| a GitHub release | `pkg:github/someone/gay-trail@v1.2?download_url=https://github.com/.../trail-1.2.gay` |
| git on GitHub or Bitbucket, by tag | `pkg:github/someone/gay-trail@v1.2?vcs_url=git%2Bhttps://github.com/someone/gay-trail%40<commit>#plugins/trail` |
| the same, by branch or commit | `pkg:github/someone/gay-trail@<commit>#plugins/trail` |
| git on another host | `pkg:git/<host>/<path>/<repo>@...`, the same way |
| any other archive, a folder, git on this machine | `pkg:generic/trail@1.2`, with `download_url` or `vcs_url` |
| a built-in or native plugin | `pkg:gay/hex@1.0?engine=0.4.0` |

`--subdir` becomes the `#subpath`. Built-in and native plugins list theirs in
`engine://packages.yaml` and `engine://notices.yaml`. `gay` is not a
registered purl type yet.

### SBOM

`gay sbom <game>` prints a [CycloneDX](https://cyclonedx.org/) 1.6
JSON software bill of materials (`--out FILE` writes it): every plugin the
game loads, its own and the built-in and native ones it requires, each with
its version, licence, purl, kind (`gay:kind`), where it came from
(`gay:from`: `local`, `package`, `built-in` or `native`) and the SHA-256 of
its files (for a package, the lock's `hash` in hex); a plugin's `.wasm`
module and a source plugin's program files with their own SHA-256; and GAY
Engine with the third-party crates and files it is built from
(notices.yaml; `--web`: the browser module's). `dependencies` says who
requires what, starting from the game. The same files give the same SBOM:
there is no timestamp, and the serial number comes from the content.

`gay bundle` puts the game's SBOM in every bundle as `sbom.cdx.json`,
and `gay sbom --engine` (`--web`) describes the engine alone; each
release has both as `gay-engine-<version>.cdx.json` and
`gay-engine-<version>-web.cdx.json`. Matching an SBOM against vulnerability
databases (OSV) is for later.

### Owners and signatures

A plugin's owner is a domain: the `bogay.dev` of `id: bogay.dev/trail`,
or a `you.github.io` page. Its DID is `did:web:bogay.dev`, and its key is
published at `https://bogay.dev/.well-known/did.json`; no registry or
GitHub account decides who owns a name. The owner signs a package when
packing it, and `pkg add` checks the signature against that file:

```bash
gay pkg key new bogay.dev        # an Ed25519 key, kept in the OS keychain
gay pkg key show bogay.dev       # the did.json to put at https://bogay.dev/.well-known/did.json
gay pkg pack plugins/trail --sign    # adds .gay/signature.json
```

`GAY_SIGNING_KEY` (the key's 32-byte seed, base64url) signs in place of the
keychain, for CI. `pkg publish` always signs: a registry takes only signed
packages ([Registries](#registries)). The
signature (`.gay/signature.json`) signs the id, the version and the hash of
the files, so it fits only the files it came with.

`pkg add` and `pkg update` check a signed package (a signature that doesn't
fit the files, the id or the owner's key stops them) and write who signed it
into the lock:

```yaml
# plugins.lock
    owner: did:web:bogay.dev
    key: z6Mk...                 # the key that signed, as the DID document gave it
```

After that, `pkg update` refuses a version that is unsigned or signed by
another owner (`pkg remove` it first to take it anyway), and warns when the
owner signs with a new key. The lock pins the DID, not the domain's web
server's word of the day: a domain that changes hands changes the key, and
you are told. Unsigned packages still install, as before.
`GAY_DID_WEB` asks another server for DID documents, as `<it>/<domain>/did.json`
(tests, mirrors).

Rules worth knowing:

- **Installing runs nothing from the package.** There are no install or build
  scripts: a package is the files it holds. A plugin's code
  can only do what game code can, through effects (ysc has no host interop).
- **Local edits are yours.** You can edit a package's folder; `list` and
  `verify` show it as changed, and `add` or `update` stop rather than
  overwrite it unless you give `--force`. A folder that `pkg` didn't install
  is never replaced without `--force`.
- **One copy of each.** Every plugin shares one namespace with the game, so a
  game has one version of a package. `pkg add` warns about plugins a package
  `requires` that the game doesn't have yet; add them with `pkg add` too (a
  `reg:` package brings them from its registry).
- **A package is plain files:** no links, at most 10,000 files and 64 MB.
- `npm:` and `oci://` sources (`oci://` would take packages from ghcr.io and
  other OCI registries) are reserved for later engines, which will name
  what they can't fetch.

### Updates that ask for more

`pkg update` compares the new version's `plugin.yaml` with the installed one before it writes
anything, and stops for a yes when the new one asks for more:

- another `kind` (a `ys` package that becomes `source` or `wasm`),
- names in `requires` the old one didn't have: capabilities it may now use (`http`, `net`) or
  packages that come with it,
- `override: true`, so that it stands in for the built-in plugin of its name,
- files in `wants:` the old one didn't list, or no `wants:` any more ([Files an editor plugin may
  touch](#files-an-editor-plugin-may-touch)),
- anything at all from a `kind: source` package, a program that runs on your machine: every update
  of one asks.

```text
$ gay pkg update examples/games/mygame trail
trail 1.2 asks for more than the version installed:
  - it now requires net (capabilities it may use, or packages that come with it)
update trail anyway? [y/N]
```

Without a terminal (CI, a script) it skips that package with an error instead (the others still
update, and the command fails at the end): give `--accept` to take what it
asks for. The editor's Plugins tool shows what it asks for and has **Accept what updates ask**
for the same (its `{"fs" "pkg" "op" "update"}` request takes `"accept" true`).
The new side is the fetched files' own `plugin.yaml`, inside their hash and signature, not what a
registry's index says. The old side is the installed one, which `pkg update` won't replace when
you changed it (without `--force`). `pkg add` prints the same list for the package it adds (and
for each dependency it brings), without asking: adding it is the yes.

### Registries

A registry lists packages by their full id and version, so a game can ask
for `reg:bogay.dev/trail@^1.2` instead of a URL. Every name in a registry has
its owner's domain in front ([Owners and signatures](#owners-and-signatures));
names without one (`hex`, `synth`) are the built-in plugins'. The package
installs as its short name, `plugins/trail/`. The engine names no registry for games (the
[official editor plugins](#editor-tools) have one of their own): a registry is
a server you run (`examples/server/registry` is one, a gay-server app built on the
[registry package](plugins/registry.md)) or a
folder with the same layout, for a team share or tests, which any static host
can serve read-only: a GitHub repo is one, at
`https://raw.githubusercontent.com/<you>/<repo>/main`.

```bash
gay pkg add examples/games/mygame reg:bogay.dev/trail@^1.2 --registry https://reg.example.org
GAY_REGISTRY=https://reg.example.org gay pkg add examples/games/mygame reg:bogay.dev/trail
gay pkg search "particle trail" --registry https://reg.example.org
gay pkg login https://reg.example.org < token.txt    # keep your API token in the OS keychain
gay pkg publish plugins/trail --registry https://reg.example.org
gay pkg publish plugins/trail --registry ../team-registry           # a folder
```

The registry is `--registry`, else `GAY_REGISTRY`, else `registry:` in the
game's `plugins.yaml` (a folder there is from the game's folder):

```yaml
# plugins.yaml
registry: https://reg.example.org
```

Ranges follow Cargo: `^1.2` is 1.2.0 up to 2.0.0 (`^0.2` stays in 0.2.x),
`~1.2.3` is 1.2.x from 1.2.3, `>=1.2` that or newer, `1.2.3` (or `=1.2.3`)
exactly that and `1.2` any 1.2.x; no range is any version. `pkg add` takes the
newest version that fits, isn't yanked and runs on this engine (a version's
`engine`), checks its files against the hash the registry lists, and then adds
what the package `requires` by full id that the game doesn't have, from the
same registry: `requires: [bogay.dev/geom]` takes the newest `bogay.dev/geom`,
`{name: bogay.dev/geom, version: "1.1"}` the newest from 1.1 (a short name is
a built-in plugin). A plugin the game already has is kept, with a warning
when it is older than a package needs. Every registry package is signed by
its owner, and `pkg add` checks that against the owner's DID document, as for
any signed package. The lock keeps the range as the `source`, the
file it resolved to and the registry:

```yaml
  "trail":
    source: "reg:bogay.dev/trail@^1.2"
    resolved: "https://reg.example.org/files/bogay.dev/trail/1.4.0.gay"
    version: "1.4.0"
    hash: "sha256-..."
    "owner": "did:web:bogay.dev"
    "key": "z6Mk..."
    "registry": "https://reg.example.org"
```

`pkg install` fetches `resolved`, so it never needs the registry again (a
yanked version still installs from a lock); `pkg update` asks the registry for
the newest version in the range.

`gay pkg yank bogay.dev/trail@1.2.0` takes a version back (`--undo` puts
it back). Like a publish, it is signed with the owner's key, and the registry
checks the signature against the owner's DID document, so only the owner can
yank, from any account; the signature is good for a few minutes.

`pkg publish <plugin-folder>` packs and signs the folder as `pkg pack --sign`
does and sends it. The package needs a `plugin.yaml` with a name, an `id:`
(`bogay.dev/trail`) and a whole version (`1.2.0`), and a version is published
once. The registry checks the signature against the owner's DID document
before it keeps the file, so only whoever holds `bogay.dev`'s key can publish
`bogay.dev/...`; an account and its token only say who sent it. A new id that
matches another once case, `-`, `_` and `.` are left out (`bogay.dev/tra-il`
next to `bogay.dev/trail`) is refused. An `https://` registry wants an
API token: `pkg login <registry>` reads it from standard input into the OS
keychain, or set `GAY_REGISTRY_TOKEN`. (The editor's cartridge tool publishes to a
[cartridge shelf](cartridges.md#publishing-from-the-editor) with a token kept the same way.) A folder registry needs none: publish
writes the file, its index entry and the list of all packages, `index.json`. When two branches of a
registry kept in git both published, their `index.json` clash: `gay pkg index <folder>` writes it again
from the index entries.

What a registry serves, from its top URL or folder:

| path | what |
| --- | --- |
| `index/<owner>/<name>.json` | `{"name" "description" "versions" [{"version" "file" "hash" "requires" "engine" "opens" "yanked"}]}`: `name` is the full id, `file` is from the registry's top (or a full URL), `hash` the files' `sha256-...` |
| `files/<owner>/<name>/<version>.gay` | each version's `.gay` |
| `index.json` | `{"packages" [{"name" "version" "description" "hash" "opens"}]}`: every package with its newest version that isn't yanked (a pre-release only when it has no other). A folder has it; a server needs none |
| `search?q=words` | `{"packages" [{"name" "version" "description"}]}`. When it answers 404, as on a static host, `pkg search` looks in `index.json`; a folder is searched by its index files |
| `PUT packages/<owner>/<name>` | publish: the signed `.gay` as the body, with `Authorization: Bearer <token>`, `x-gay-version` and `x-gay-hash`; answers `{"ok" true}` or `{"error" ..}` |

### Packages online and in replays

A package's files reach the game's state like the game's own, so players in
one room, and a replay, need the same ones. The engine sums up the packages
in `plugins.lock` that the game loads (a folder `requires:` leaves off
doesn't count) as one id (16 hex digits from each package's name and hash,
in name order), the same wherever the packages were fetched from:

- **Online**, each `hello` carries it as `packs` (desktop and browser), and
  the relay turns away a player whose id differs from the room's, naming
  both ([multiplayer](multiplayer.md)). The lobby's `list` carries it too,
  so the room list leaves out rooms the player couldn't join. A game
  without packages, and an engine from before 0.3, send none and play as
  before.
- **Recordings** keep it in the header line (`"packs"`, null without
  packages). `replay` and `shot --input` warn, and play on, when the game's
  packages changed since the recording was made.

### Asset packs: `kind: assets`

A plugin that only carries assets (images, sounds, fonts, prefabs, scenes and
other data) says `kind: assets`. Such a plugin can't have code: a `.ys` file in
its folder stops the game with an error naming the file, so adding an asset
pack can never run anything. A `kind: ys` plugin may carry assets too; only an
asset pack promises it has no code.

Games use a pack's files by address, `pack://<name>/<path>` (see
[Plugin assets](#plugin-assets)).

A [cartridge](cartridges.md) is an asset pack too: one scene and what it uses,
packed by the editor's cartridge plugin, with a `cart.yaml` naming the
scene.

## Built-in plugins

Some optional modules ship with the engine as **built-in plugins**: plugin
folders in the repository's `plugins/<name>/`, built into the engine (and the
browser's files), that load only into a game that asks for them in config's
`requires:`, next to the capabilities:

```yaml
defn config():
  title: Hexes
  requires: [hex]      # loads plugins/hex/ before the game's own files
```

- **Write the list on one line in main.ys** (`requires: [hex, procgen]`). The
  engine reads it before running any of the game, so it can load the
  plugin's code first; a `requires:` that config() builds some other way stops
  the game with an error that says so.
- A built-in plugin loads exactly like a plugin in `plugins/<name>/`: its
  files load in the plugins' [order](#load-order), `plugins()` and `plugin-info` list it,
  and `plugins:` in config holds its settings. The built-in plugins it
  `requires` in its own `plugin.yaml` load too.
- **The game's own copy wins:** a game with a `plugins/hex/` folder (say, a
  vendored copy, or one with local changes) uses that and not the built-in.
- Asking for a name that is neither a capability nor a built-in plugin is
  an error, as for any unknown capability: a newer engine may have it.
- The same works in the browser and in bundles (`bundle` and `bundle --web`).

A built-in plugin is laid out as any plugin: `plugin.yaml` (name, version,
description), top-level `NN-name.ys` files, and `tests/` and a README beside
them (subfolders don't load). Keep its public names prefixed with its name.
Copied into a game's `plugins/`, it works there too.

## Plugin assets

A plugin can carry art, sounds, fonts and data files,
laid out as a game's are:

```text
plugins/kenney-ui/
  plugin.yaml
  assets/buttons/blue.png      # subfolders are fine in assets/
  assets/click.ogg
  assets/future.ttf
  prefabs/button.yaml
  lang/en.yaml
```

Anything that takes an asset name takes a **pack address**,
`pack://<plugin>/<path>`, which reads `<path>` from that plugin's folder
with the usual rules for the kind: a sprite `pack://kenney-ui/buttons/blue`
is `assets/buttons/blue.png` (and its `.atlas.json`), a sound
`pack://kenney-ui/click` tries `.wav`, `.ogg` and `.mp3`. That covers
`sprite`, `sprites`, `text`'s `font`, `sound`, `music`, `mesh`, cursor
images, config's `window: icon`, tile sheets and particle sprites. In code,
`pack-asset("kenney-ui" "buttons/blue")` builds one.

- **Data files** (`scenes/`, `prefabs/`, `animations/`, `tilesets/`,
  `particles/`, `vfx/`) join `env` under their address:
  `env.prefabs["pack://kenney-ui/button"]`, and a scene's `prefab:
  pack://kenney-ui/button` uses it. The game's own `prefabs/button.yaml` stays
  `button`, so nothing clashes.
- **String tables** (`lang/<locale>.yaml`) go under the game's: the game's
  keys win. Start a plugin's keys with its name (`kenney-ui.ok`).
- **Fonts** at the top of its `assets/` are measured for `text-width` as
  `pack://<plugin>/<stem>`. In the browser, list them in config's `fonts:`
  as for the game's own.
- Inside a plugin, files name each other by full address
  (`sprite: pack://kenney-ui/buttons/blue` in its prefab).
- **`exports:`** in `plugin.yaml` lists the plugin's public files as globs
  over paths without extensions (`buttons/**`, `click`, `prefabs/button`; `*`
  is part of a name, `**` any folders). Without it every file is public. It
  isn't enforced when the game runs; the editor's Assets tab shows only
  exported files unless its **internal** toggle is on.
- The editor's Code tool and the [LSP](lsp.md) complete `pack://` addresses
  from the game's plugins (only what each `exports:`).
- The plugin is the game's `plugins/<name>/`, or a built-in plugin the game
  `requires:`. An address naming any other plugin is an error that says
  which, and how to add it. A built-in plugin's files are found next to the
  game (where `bundle` puts them), next to the engine binary, or in the
  engine's source tree.
- It works the same in the browser, in hosted games (`host-asset("edit"
  "pack://kenney-ui/blue")`) and in `bundle` and `bundle --web`, which ship
  the plugins' files. `pack` can't be a hosted game's id.

### Overriding a plugin's files

To change one of a plugin's files, don't edit the plugin (`pkg verify`
would call it changed, and `pkg update` would stop): map its address to the
game's own file in `config()`, like a JS import map:

```yaml
defn config()::
  assets:
    override:
      pack://kenney-ui/buttons/blue: blue-recoloured   # the game's assets/blue-recoloured.png
      pack://kenney-ui/click: pack://other-sfx/tick    # or another plugin's file
      pack://kenney-ui/button: my-button               # a data file: the game's prefabs/my-button.yaml
```

- Every use of the address reads the replacement, also from the plugin's
  own files (its prefab's `sprite: pack://kenney-ui/buttons/blue`). An image
  brings its `.atlas.json` from the replacement too; a sound, font or mesh
  is found with the usual endings.
- A data file (scene, prefab, clip, tileset, particle or vfx file) under the
  address is the replacement's when the game has a file of that kind by that
  name; otherwise the plugin's stays. So a sprite and a prefab of the same
  address can be replaced on their own.
- One step only: a replacement that is itself overridden isn't looked up
  again.
- An entry that isn't a `pack://` address, a replacement that isn't a plain
  name or an address, and an address of a plugin the game doesn't have each
  give a warning when the game loads.
- The editor's Assets tool does this for you: **Override** on a plugin's
  file copies it into the game's `assets/<plugin>/` and adds the entry
  ([editor](editor.md)).

### Moving a plugin's files: `renamed:`

A plugin's addresses are its public API: a game that names
`pack://kenney-ui/buttons/blue` breaks when the file moves. Moving or
deleting one is a breaking change (a new major version), unless the
plugin's `plugin.yaml` says where it went:

```yaml
renamed:
  buttons/blue: ui/buttons/blue      # old path: new path, as in the addresses
```

A game that still uses `pack://kenney-ui/buttons/blue` then reads
`ui/buttons/blue`'s files and gets one warning naming the new address. A
data file (prefab, scene, ...) moved this way is in `env` under both
addresses. The game's own override of the old address (above) comes first,
and its override of the new address applies to the old one too.

`gay pkg update <game> --fix-addresses` (naming plugins or not)
updates them and then writes the new addresses into the game's own files
(main.ys, and the `.ys` and `.yaml` files in `src/` and the data folders),
printing each changed line as a diff:

```text
--- prefabs/door.yaml
+++ prefabs/door.yaml
@@ line 1 @@
-sprite: pack://kenney-ui/buttons/blue
+sprite: pack://kenney-ui/ui/buttons/blue
```

It goes by the installed plugin's `renamed:`, so it also works on a
plugin that is already up to date. An ending such as `.png` is kept, and
nothing else in the files changes; commit first to have the old text to
compare with.

Keep earlier moves in the list when a file moves again: `a: b` then `b: c`
sends `a` straight to `c`. A list that goes in a circle (`a: b, b: a`) stops
the game with an error, since no file is the latest.

### Public and internal files: `exports:`

A plugin can say which of its files are its public API; the rest are
internal, and it may move them in any version without a `renamed:` entry:

```yaml
exports:
  - buttons/**        # every file under buttons/
  - prefabs/button    # one data file: the prefab button
  - click
```

`*` is any part of one name and `**` any number of folders. A pattern may
start with a kind's folder (`assets/`, `prefabs/`, `scenes/`, ...). Without
`exports:` every file is public.

This is checked, not enforced: the engine still loads an internal file when
asked, since a plugin's own prefabs and code name its files the same way a
game does. Instead, loading the game and `gay pkg verify` warn about
each internal address the game's own files name (its code, scenes, prefabs
and other data, and the override map in `config()`):

```text
warning: prefabs/door.yaml: pack://kenney-ui/secret is internal to the plugin kenney-ui (not in its plugin.yaml exports:): it may move or go in any update
```

Overriding an internal file is allowed, with the same warning: it's the way
to patch a plugin without forking it, and the lock pins the version.

An old path in the plugin's `renamed:` doesn't count as internal: it gets
the renamed warning instead, which names the new address.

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
editor (or read from `gay edit <dir> --editor DIR`). The editor's
config says `requires: [plugins/*]`, so every folder there loads, and its
plugins keep loading by file name among the editor's own files.

**Your own editor plugins** (an importer you got from someone, say) go in the
editor's folder in your data folder, where every `gay edit` loads them
too, and an engine update leaves them alone. `pkg` takes `--editor` in place
of a game folder for that:

```bash
gay pkg add --editor git+https://github.com/someone/gay-tiled-import#v1
gay pkg list --editor
gay pkg update --editor
```

**Official editor plugins** that don't come with the engine are in the registry
[gay-plugins](https://github.com/Bogay/gay-plugins), a GitHub repo served as plain files. An
engine has a copy of its `index.json` from when it was built
(`crates/gay-packages/official.json`), so `gay pkg add --editor NAME` needs only the short name, and
installs exactly the version and hash listed there (what the plugin itself `requires` from a registry comes
in its newest version that fits, as for any package). `gay pkg update --editor` brings an official
plugin up to the version in your engine's list, so a newer engine can bring a newer importer. The editor offers one when the project has
files that the plugin's `opens:` names ([Plugins for a file
format](editor.md#plugins-for-a-file-format)). To try a plugin before it is published there, publish it to a folder and
name the folder in `GAY_EDITOR_PLUGINS`: `gay edit` then offers what that folder's `index.json` lists.

The folder is `<data>/GAY Engine editor/plugins/` (with its `plugins.lock`
beside it), where `<data>` is `~/.local/share` on Linux (`$XDG_DATA_HOME`),
`~/Library/Application Support` on macOS and `%APPDATA%` on Windows. One named
like a plugin the editor ships with is left out, with a warning. They load
into the stock editor only: `--editor DIR` runs DIR's plugins as they are.

An editor plugin without `wants:` can read and write everything in the folder you edit ([Files an
editor plugin may touch](#files-an-editor-plugin-may-touch)), so install only ones you trust. Each `gay edit` says on the terminal which of them
`pkg` didn't install, or were changed since it did (`gay pkg verify
--editor` checks them against the lock).

A plugin that defines any of the tool hooks for its own name (the list is at the top of
`editor/src/25-tools.ys`: `ed-<name>-panel`, `-view-input`, `-overlay`, `-edits`, `-camera?`,
`-markers?`, `-viewport`, `-layout`, `-take-back`, `-ticking?`, `-delete-key`) is a tool: it gets a
button in the editor's toolbar after the built-in ones. Its `plugin.yaml` picks the button's icon
and tooltip with `editor: {icon: ruler, tip: "Ruler - measure distances"}` (an icon name from
`editor/src/24-icons.ys`); without one it gets a generic icon and its name. `key: "ctrl+shift+m"`
gives the tool a key of its own (a combo as the editor's shortcut table writes them), in place of
Ctrl+<its place>; the tooltip and the Keyboard shortcuts list show it. `editor/plugins/ruler/` is
the example (with a manifest): drag in the view to measure a distance in game units. The importers
are bigger ones, each a tool with commands for agents: `editor/plugins/blender-import/`
([Blender](blender.md), which runs Blender through the `blender` native plugin's source), and in
gay-plugins the ones for [LDtk](ldtk.md) and [Aseprite](aseprite.md). `editor/plugins/vfx-graph/` ([VFX Graph](editor.md#vfx-graph)) splits the
view for a node canvas and has its own undo. `editor/plugins/path/` ([Path
tool](editor.md#path-tool)) edits an entity's `path:` and shows the hooks below.
`editor/plugins/graphs/` ([Graphs](editor.md#graphs)) uses a game plugin in the editor
(`anim-graph`, in the editor's own `requires`) and keeps its files from answers the editor already
gets (`ed-graphs-update`).

```yaml
!ys-0
# editor/plugins/ruler/60-ruler.ys (abridged)
defn ed-ruler-view-input(s ui r in): ...   # the mouse in the view
defn ed-ruler-overlay(s r): ...            # draw the line over the view
defn ed-ruler-panel(ui s r): ...           # the right panel
```

A plugin can also define `ed-<name>-update(s in)`, returning `[s effects]`:
it runs on every update whichever tool is picked (the `blender-import` plugin's
Watch uses it to keep importing while you use other tools). On its own it
doesn't make the plugin a tool.

Likewise `ed-<name>-sel-overlay(s r ids)` returns draw commands for the
selected entities (`ids`), drawn over the view in edit mode while another
tool is picked: the path plugin draws a selected path's line in the Select
tool this way, and the physics tool a selected collider. The plugin's own
tool keeps drawing with `-overlay`.

A plugin can add to the rest of the editor too (these don't make it a tool either):

- `ed-<name>-add-item(s)` returns `{"label" "path" "entity" {...}}`: an entry in
  the toolbar's Add menu, after "light". Picking it adds the entity at the view's
  centre and, when the plugin is a tool, switches to it.
- `ed-<name>-insp?(s m)` (m is the selected entity merged with its prefab) puts a
  row in the Inspector, before Body; `ed-<name>-insp-row(ui s e r)` draws it in
  the row rect `r` and `ed-<name>-insp-edits(s ui id)` reads its widgets.
- `ed-<name>-dock(ui s r)` gives the plugin a tab in the dock under the view
  (beside Console and Log, named after the plugin), drawn in the rect `r`;
  `ed-<name>-dock-edits(s ui in)` reads its widgets while that tab shows and
  returns `[s fx]`.
- `ed-<name>-cmds()` adds `--cmd` commands: `{name [handler needs]}`, as in
  `editor/src/90-cmd.ys`. With a third item, `{"about" text "params" {name schema}}`, the command is
  also a tool of its own for agents in [`gay mcp --edit`](mcp.md#editing-scenes); the schemas are those
  of [`schema/check`](schema.md). `"sends" true` marks one that sends something to a server: it runs
  only with `--live`. `"looks" true` marks one that only tells something: an agent connected to an
  [open editor window](mcp.md#in-the-editor-window-you-have-open) may run it. `"edits" "scene"` marks
  one that changes the open scene with `ed-edit` and writes no file, which an agent that may edit can
  run too; `"edits" "tool"` one that makes undo steps of the plugin's own tool, and runs only while
  that tool is picked. An agent gets no command without either.
- A tool's `ed-<name>-delete-key(s)` takes the Delete key: returning a state
  keeps it from deleting the selected entities (the Path tool removes a node).

### Files an editor plugin may touch

`wants: files:` in an editor plugin's `plugin.yaml` lists the files it reads and writes, as globs
under the edited folder. The engine refuses its `fs` requests for any other:

```yaml
# plugins/tile-import/plugin.yaml
name: tile-import
wants:
  files:
    read: ["**/*.tmx", data/tiles.yaml]
    write: [assets/**]
```

```text
the plugin tile-import may not write "scenes/one.yaml": its plugin.yaml lists assets/** (wants: files: write)
```

- `*` is any part of one name and `**` any number of folders, so `assets/**` is everything in
  `assets/`. Quote a pattern that starts with `*`.
- What a plugin may write it may read too.
- A folder can be listed or watched when a file the plugin may read can be in it. The list has every
  name in that folder.
- A list left out is empty: `wants: {}` is a plugin that touches no files. A plugin with no `wants:`
  at all keeps the whole folder, as before.
- A package request (`{"fs" "pkg"}`) counts as the files it reads and writes: an `upload` reads the
  file it sends, a game package reads `**`, and `add` or `remove` writes `plugins`.
- Whatever its list says, a plugin can't change these lists or install a plugin for the editor. Only
  the Plugins tool does either, when you ask for it.
- A file the user picks in a dialog, and the engine's own (`engine://`), need no entry.

You can change what a plugin may touch, whatever its own list says. In the editor's Plugins tool,
**Files editor plugins may touch** shows each plugin's list, with **No files** to take it away and
**Reset** to go back to what the plugin asks for. A list of your own goes in by command:

```bash
gay pkg allow --editor                        # what you have set so far
gay pkg allow --editor tile-import --read '**/*.tmx' --write 'assets/tiles/**'
gay pkg allow --editor tile-import --reset    # what its plugin.yaml wants
```

They are kept in `plugins.yaml` in the editor's own folder, beside its `plugins/`, so a project you
downloaded can't change them and an update of the plugin leaves them as they are:

```yaml
# ~/.local/share/GAY Engine editor/plugins.yaml
allow:
  tile-import: {files: {read: ["**/*.tmx"], write: [assets/tiles/**]}}
```

The editor doesn't open while that file has a mistake in it, rather than give a plugin back what you
took away. A change by command counts the next time the editor opens, one in the Plugins tool at once.
In the browser's editor a plugin's own list holds, and there is none of yours to set.

It covers the requests a plugin's hooks return. A change to the open scene (`ed-edit`) is the editor's to
save, but one of the editor's own functions that a hook calls for its effects counts as the plugin.
A program that a source runs (Blender) opens files by itself. The list keeps a plugin to what it
says it does, but it is no sandbox: the editor and its plugins run as one program, so code that means
harm can get round it. In a game the engine can't tell which plugin made a request, and `wants:` has
no effect.

Test editor plugins like the rest of the editor: `editor/tests/ruler.ys`,
run with `gay test editor ruler`.

An editor plugin's own assets don't load yet; a game plugin's do (see
[Plugin assets](#plugin-assets)).

`examples/games/sparks/plugins/trail/` is the example game plugin: a library with a
manifest and settings, which the game uses for the mouse's trail.

## WebAssembly plugins

A **WebAssembly plugin** is a module (`.wasm`) a game ships in its `plugins/`
folder, with functions YS calls like its own: for work that is too slow in YS,
written in Rust (or C, Zig, AssemblyScript, anything that builds a plain
WebAssembly module). It needs no engine build, and it runs the same on the
desktop and in the browser. Its plugin.yaml says `kind: wasm` and lists the
module's functions:

```yaml
# examples/games/terrace/plugins/terra/plugin.yaml, next to terra.wasm
name: terra
version: "1.0"
kind: wasm
functions:
  fbm:
    args: x y octaves
    doc: Fractal value noise at (x, y) in 0..1, octaves layers (0-16).
  hull:
    args: points
    doc: The convex hull of a list of {x y} points, going round counter-clockwise.
```

YS calls them by the plugin's name, a `/` and the function's, with `_` as `-`:
`terra/fbm(x y 5)`, `terra/hull(points)`; a module function `grid_near` in
plugin `noise` is `noise/grid-near`. `functions:` can also be a plain list
(`functions: [fbm, hull]`); `args` and `doc` are what the editor and
`gay lsp` show, and `args` also gives lint the number of arguments (a
word each; any other `args`, or none, takes any number). The module is
`<name>.wasm` in the plugin's folder unless `module:` names another file there
(`module: bin/terra.wasm`). `examples/games/terrace` is a whole example, the plugin's
Rust source in `examples/games/terrace/plugin-src`. A gay-server app loads the same plugins
([server.md](server.md#webassembly-plugins)).

- **Numbers.** A function whose parameters and result are all numbers (`i32`,
  `i64`, `f32`, `f64`) is called straight, with no copying: the cheapest kind,
  about as fast to call as a YS function. An int argument for an `i32` must fit
  one; a float for an int parameter is an error.
- **Data.** Any other function takes YS data and gives some back: nil, booleans,
  ints, floats, strings, keywords, lists (vectors, lists and sets all arrive as
  lists) and maps, which keep their order. It goes through three functions the
  module exports, `gay_alloc`, `gay_exports` and `gay_call`, and the values cross
  in a small byte format (`crates/gay-guest-abi`); in Rust, `gay_guest_abi::plugin!`
  writes all three. Every map and list is copied in and out, so give such a
  function small values, or call it once with a batch instead of once per item.
- **Nothing outside.** A module may import nothing: the engine refuses one that
  does. So it can't read files, reach the network, read the clock or make up
  random numbers. That is what makes its answers the same everywhere: on every
  machine, in the browser and on the desktop (the engine runs every module on
  [wasmi](https://github.com/wasmi-labs/wasmi), the same code everywhere, with
  NaNs made canonical), in replays and online. Pass a seed in, as YS code does.
- **Pure functions.** A function must give the same answer for the same
  arguments: rollback and time travel run ticks again, and a function that kept
  state between calls in the module's memory (a counter, a random generator)
  would answer differently the second time and desync. `gay test` calls
  every plugin function twice and fails the test file when the second answer
  differs (`plugin function tally/next gave 1 and then 2 for the same arguments`).
  A cache that gives the same answers is fine.
- **Limits.** A call runs in slices, and the game's time limit is looked at
  between them, so an endless loop in a plugin stops the way one in YS does. A
  module's memory stops growing at 64 MB, its tables at a million entries, and
  its start function may run a moment only.
- **Hot reload.** Building the module again is a hot reload that keeps the
  state on the desktop; the functions the game holds call the new code. (The
  browser editor loads it again on the next reload.)
- **Names.** A plugin function named like one the game already has (the
  prelude's, a native plugin's) stops the game with an error saying so: rename
  the plugin's folder.
- **Sharing.** A WebAssembly plugin is a package like any other: `gay-engine
  pkg pack` packs the module with it (and refuses a `kind: wasm` folder that
  lacks it), and bundles ship it.

Size and speed, from the spike (`fbm` with 4 octaves, per call): 0.7-1 µs on
the desktop and 3.5-4 µs in the browser, against 23 µs for the same code in
YS; a call into a module costs about what a call to a YS function does
(0.6-0.7 µs on the desktop).
The engine's WebAssembly runtime adds about 0.3 MB (gzip) to the browser's
module. Plugins themselves are small: terra.wasm is 30 KB.

### Writing one in Rust

A plugin is a `cdylib` crate built for `wasm32-unknown-unknown` (std is
fine: on that target it imports nothing). Functions of numbers are plain
exported functions; functions of data take `&[Val]` (their arguments) and
answer `Result<Val, String>` (an `Err` is an error in the game, with the
plugin's name):

```toml
# Cargo.toml
[lib]
crate-type = ["cdylib"]

[dependencies]
gay-guest-abi = { path = "<engine checkout>/crates/gay-guest-abi" }

[profile.release]
opt-level = "s"
lto = true
panic = "abort"
strip = true
```

```rust
use gay_guest_abi::Val;

#[unsafe(no_mangle)]
pub extern "C" fn fbm(x: f64, y: f64, octaves: i32) -> f64 {
    // ...
}

fn hull(args: &[Val]) -> Result<Val, String> {
    let Some(Val::Vec(points)) = args.first() else { return Err("hull wants a list of points".into()) };
    // p.get("x").and_then(Val::as_f64) ...
}

gay_guest_abi::plugin!(hull);
```

```bash
rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/terra.wasm ../plugins/terra/
```

A file's bytes are `Val::Bytes`, which only gay-server's `plugin-file` gives a function and takes from it
([Working on stored files](server.md#working-on-stored-files)). YS has no such value, so a function that
gives one to a game, or to a call in `main.ys`, is an error.

In another language, export `memory` and the functions of numbers by name. For
functions of data, export `gay_alloc(len: i32) -> i32` (room for the
arguments, which the module owns from then on), `gay_exports() -> i64` (where
the list of names is: pointer in the high 32 bits, length in the low) and
`gay_call(index: i32, ptr: i32, len: i32) -> i64` (the arguments as a list, its
answer where it put it, one status byte first: 0 and the value, or 1 and an
error message); the format is in `crates/gay-guest-abi/src/lib.rs`.

## Native plugins

A **native plugin** is Rust code built into the engine that YS calls like any
function, and that answers in the same tick: for work that is too slow in YS
and needs nothing but its arguments, such as a spatial query. A game names the
ones it uses in config `requires:`, next to the capabilities and built-in
packages:

```yaml
defn config():
  title: Swarm
  requires: [spatial]      # spatial/grid, spatial/near, spatial/pairs
```

This engine has these:

| Name | Functions | Docs |
| --- | --- | --- |
| `spatial` | `spatial/grid(ents cell)`, `spatial/near(g x y r)`, `spatial/pairs(g r)` | [spatial.md](spatial.md) |
| `explore` | `explore/states(start next opts)` | [explore.md](explore.md) |
| `slice` | `slice/mesh(mesh point normal opts)`, `slice/islands(mesh)`, `slice/center(mesh)`, `slice/hulls(mesh opts)` | [slice.md](slice.md) |
| `csg` | `csg/triangles(solid)`, `csg/boolean(a b op)` | [csg.md](csg.md) |
| `shape` | `shape/lathe(profile opts)`, `shape/sweep(path section opts)`, `shape/loft(rings opts)`, `shape/extrude(outlines height opts)`, `shape/blend(solid opts)`, `shape/move(mesh opts)`, `shape/join(parts)` | [shape.md](shape.md) |
| `nav` | `nav/grid(rows passable opts)`, `nav/path(nav from to opts)`, `nav/flow(nav goals opts)`, `nav/step(flow cell blocked)`, `nav/dist(flow cell)`, `nav/cuts?(nav cells goals starts opts)`, `nav/reach(nav from budget opts)`, `nav/set(nav cells cost)`, `nav/cost(nav cell)` | [pathfinding.md](pathfinding.md) |
| `tui` | `tui/draw(ui opts)`, `tui/hit(r x y)`, `tui/row(r id x y)`, `tui/buffer(ui opts)`, `tui/view(g opts)`, `tui/text(g)` | [tui.md](tui.md) |
| `yarn` | `yarn/compile(files)`, `yarn/line(template values locale)`, `yarn/command(template values)`, `yarn/str(v)` | [plugins/yarn.md](plugins/yarn.md) |
| `table` | `table/csv(text opts)`, `table/of(data)`, `table/query(t q)`, `table/page(t idx from n cols)`, `table/row(t i)`, `table/column(t col idx)`, `table/stats(t col idx)`, `table/group(t idx by opts)`, `table/hist(t col idx opts)`, `table/xy(t idx x y opts)`, `table/csv-out(t idx cols)`, `table/text(v)` | [table.md](table.md) |
| `synth` | `synth/sfx(params)`, `synth/preset(kind seed)`, `synth/mutate(params amount seed)`, `synth/tone(opts)`, `synth/mix(parts opts)`, `synth/echo(samples opts)`, `synth/freq(note)` | [synth.md](synth.md) |
| `avg` | `avg/story(ir)`, `avg/start(ir)`, `avg/step(ir state answer opts)` | [plugins/avg.md](plugins/avg.md) |
| `blender` | none: a source (`find`, `inspect`, `export`) that runs Blender to export `.blend` files to glTF, for the editor's Blender import | [blender.md](blender.md) |
| `schema` | `schema/check(schema value)`, `schema/fill(schema value)` | [schema.md](schema.md) |
| `qr` | `qr/encode(text level?)`, `qr/read(bytes)` | [qr.md](qr.md) |
| `creation` | `creation/pack(work)`, `creation/open(bytes accepts)`, `creation/from(opened)` | [creation.md](creation.md) |
| `video` | none: draws the frames of the `video` effect's AV1 videos (off by default: build with `--features video`) | [video.md](video.md) |
| `markdown` | `md/parse(text)`, `md/search(notes query opts)`, `md/outline(text)`, `md/plain(text)`, `md/html(text)`, `md/page(text opts?)`, `md/words(text)` | [markdown.md](markdown.md) |

A native plugin can come with a built-in plugin of the same name, its YS half:
`requires: [yarn]` loads both, the Rust parser and `plugins/yarn/`'s `dlg-*`
functions that run what it parses, and `requires: [avg]` loads avgc's story VM and
`plugins/avg/`'s `avg-*` runner.

- They run on the desktop and in the browser alike. A plugin that has a YS
  reference (the spatial hash's is `crates/gay-spatial/reference.ys`) can be
  copied into the game's `plugins/` instead, to read or change it.
- Their functions are there in every game, but name the plugin in
  `requires:` anyway: an engine without it then says so before the game starts,
  instead of failing in the middle of a tick.
- They are the runtime's own functions, as `map` and `str` are: a game or plugin
  that defines a function of the same name uses its own, and a hot reload keeps
  them. The editor completes them like the rest of the core.
- They keep nothing between calls. What a game keeps goes into its state, so
  saves, replays, rollback and hot reload work as they do for YS code, and their
  results are the same on every machine (lockstep and rollback peers agree).

### Writing one

A native plugin is a crate in this repository, or one of an app's own built
in without changing the engine's files ([A plugin of your
own](#a-plugin-of-your-own)). Make `crates/gay-<name>/` and:

1. Implement `gay_plugin::NativePlugin` (`crates/gay-plugin`): its `name` for
   `requires:`, a `description`, and `functions`, each a `NativeFunction` with
   its YS name, its arguments as the docs show them, the fewest it takes, a line
   of docs and a `fn(&[Value]) -> R<Value>` on ysc's values
   (`crates/gay-spatial/src/lib.rs` is the example). Prefix the names with the
   plugin's subject, as for any plugin.
2. Add it to the workspace (`Cargo.toml`), as an optional dependency and a
   feature of `crates/gay-ys-host` (on by default), and to the list in
   `crates/gay-ys-host/src/plugins.rs`. The desktop engine and the browser's module
   (`web/engine`) both get it from there: no JavaScript to write.
3. Test it in its crate, and against a YS reference if it has one
   (`crates/gay-ys-host/tests/spatial.rs`; `crates/gay-ys-host/tests/nav.rs` loads the
   prelude and a built-in plugin to test against those).
4. Say what it is: `gay_plugin::crate_info!()` in the `impl` writes `version`
   and `license` (an SPDX id) to give back its crate's; a plugin can also write
   the two methods itself. `notice` gives any text it must ship with that the
   build's third-party notices don't have, such as the licence of code it
   vendors (`Some(include_str!("../LICENSE"))`). All three default to None.
   Games read them with `plugin-info(name)`, and credits screens list them.
5. Optionally, give it lint rules for mistakes in calls to its functions:
   `rules` returns `NativeRule`s, each an id (named `<plugin>/<id>` in the lint),
   a group, a pattern in YS saying which forms to look at (empty: every form),
   a summary, an explanation, and a `fn(&Value, &LintCtx) -> Option<LintHit>`
   that checks one match. `crates/gay-yarn/src/lint.rs` is the example; see
   [lint.md](lint.md#rules-that-come-with-a-native-plugin).

Keep each function pure and deterministic: no clocks, files or randomness of
its own, the same float maths everywhere, lists in a fixed order. A function
that reads outside input (a file format, say) parses it through `crates/gay-formats/src/load.rs`'s
`InputKind`s like the engine does (see CLAUDE.md). A plugin that reads the live
machine (a system monitor reading `/proc`, a serial port) gives a **source**
instead of a function, so its answers are recorded: see [Sources](#sources).
Other effects whose answer comes in the next tick's input (a new kind of
`http`, `physics`) are the engine's own, in `crates/gay/src/app/` and `web/engine.js`.

### Sources

A **source** reads the outside world for a game: the machine's load, a device,
a local database, a command's output. A function can't do that, since its
answer would differ on every replay. So a game asks a source with a `source`
effect and gets the answer in a later input, the way `http` works: `--record`
keeps the answers, and `replay`, `shot`, `movie` and `test` never call a source
(`shot` answers every call `{"ok" false "off" true ...}`, so the game falls back
to sample data). The game's side is [the source module](prelude/source.md):

```yaml
defn config():: {requires: [sysstat]}
defn update(s in):
  cond:
    source-ok?(in "cpu"): assoc(s "cpu" source-value(in "cpu"))
    in.pressed.r: fx(s source-call("sysstat" "sample" "cpu"))
    else: s
```

A call answers once (`{"ok" true "value" v}`); a stream, opened with
`source-open` and closed with `source-close`, sends events in each input that
has some (`{"ok" true "events" [...]}`) until it is closed or fails.

A native plugin gives a source with two more methods of `NativePlugin`, both
optional, so a plugin can have functions, a source, or both:

```rust
use gay_plugin::source::{Events, Json, SourceBackend, SourceOp, SourceOpKind};

impl NativePlugin for SysStat {
    // name, description, functions as above ...
    fn source(&self) -> Option<Box<dyn SourceBackend>> {
        Some(Box::new(Sampler::default()))       // a new one for each game
    }
    fn source_ops(&self) -> &'static [SourceOp] {
        &[SourceOp { name: "sample", kind: SourceOpKind::Call, args: "", doc: "cpu and memory now" }]
    }
}

impl SourceBackend for Sampler {
    fn call(&mut self, op: &str, args: &Json) -> Result<Json, String> {
        match op {
            "sample" => Ok(read_proc()?),
            _ => Err(format!("sysstat has no call {op}")),
        }
    }
    // A stream: open(id, op, args, out) keeps `out` (an `Events`) and sends
    // with out.emit(event) from a thread of its own or from poll(); close(id)
    // stops it; out.fail(error) ends it.
}
```

- Values are `serde_json` values: a backend runs off the game's thread. On the
  desktop each source has a thread of its own, started the first time the game
  uses it and stopped with the game, so a call may block (it holds up only that
  source's other calls). `poll()` is called about every 10 ms while it is idle,
  for a backend that streams without a thread of its own.
- In the browser the same backend runs on the engine's worker between ticks:
  keep its calls quick, and leave out with `#[cfg(target_arch = "wasm32")]` what
  the browser can't do, answering an error there instead.
- `source_ops` is what the lint (`unknown-source-op`), the docs and
  `plugin-info(name)` (under `"sources"`) know of it.
- A panic in a backend answers the call (or ends the stream) with an error.
- `requires:` names the plugin, as for its functions. A game only reaches the
  sources it requires.
- An answer, or one input's events of a stream, is at most 256 KB as JSON, and
  at most 16 calls are out at once. A stream should send changes, not a sample
  every tick: its events go into recordings.
- `echo` (`cargo build --features echo-source`) is a source for tests: `echo`
  answers its args, `fail` fails with them, and the stream `count` sends 1 to
  `args.n`.

A source can also be a program, in any language, in the game's own
`plugins/` ([Process sources](#process-sources)), and later a WebAssembly
component ([#490](https://github.com/Bogay/ysengine/issues/490)).

### Process sources

A source doesn't have to be Rust built into the engine: a **process source** is
a program in a plugin's folder that answers JSON lines on stdin and stdout, so
a released engine runs it with nothing to compile. Its manifest says
`kind: source`, the program to run and its operations:

```yaml
# plugins/tail/plugin.yaml
kind: source
version: 0.1.0
license: MIT
run: [python3, tail.py]       # relative to the plugin's folder
ops:
  lines: {kind: call, args: "{file n}", doc: "the last n lines of a file"}
  follow: {kind: stream, args: "{file}", doc: "each line added to a file"}
```

The game uses it as any source, with `requires: [tail]` and
`source-call("tail" "lines" "last" {"file" "log.txt"})`. The program reads one
JSON object per line and writes one per line:

```text
engine -> {"n":1,"call":"lines","args":{"file":"log.txt","n":10}}
source <- {"n":1,"ok":true,"value":["a","b"]}     or {"n":1,"ok":false,"error":"..."}
engine -> {"n":2,"open":"follow","id":"f","args":{"file":"log.txt"}}
source <- {"id":"f","event":"c"}                   (any number, any time)
source <- {"id":"f","error":"file gone"}           (ends the stream)
engine -> {"close":"f"}
```

- A call's answer carries the call's `n`; answers may come in any order. Flush
  after each line. A call waits at most 30 seconds.
- The engine starts it the first time the game uses the source, in the plugin's
  folder, and stops it when the game ends: its stdin closes, and one still
  running a second later is killed. Its environment is only `PATH`, `HOME`,
  `LANG` and `GAY_GAME_DIR` (the game's folder, absolute). What it writes on
  stderr goes to the engine's log as `[source tail] ...`.
- When it exits, its open streams end with an error and a call out fails; the
  next call starts it again, at most three times a minute.
- `run:` is the program and its arguments: `[python3, tail.py]`, one name
  (`bin/tail`), or one per platform, `{linux: bin/tail, macos: bin/tail-mac,
  windows: bin/tail.exe}`, for a compiled program the author built beforehand.
  The program is one in the plugin's folder (a bare name found there, or a path
  inside it) or a bare name on PATH (`python3`, `node`); a path outside the
  folder is an error.
- Only the game's own `plugins/` run programs. `pkg add` copies one like any
  plugin (nothing is installed or built), and a bundle carries it.
- In the browser, a process source answers `{"ok" false "error" "source tail
  runs a program, which only the desktop engine does (not the browser)"}`.
- The engine doesn't sandbox it: a process source can do what its program can.
  Use ones you trust, as with any program, or run the game [in a nono sandbox](nono.md),
  which holds its programs too.

`examples/games/logtail` is the example: a Python source that reads and follows
`log.txt`, a stream the game shows as lines arrive.

### Pictures

A native plugin can also make pictures for the renderer (#908): the `video`
plugin's frames. `NativePlugin::pictures` gives a new
`gay_plugin::picture::PictureBackend` for each game that requires the plugin,
with three methods: `open(id, bytes)` reads a file the game named (the video
effect's) and says its size, its length and whether it has a sound track the
engine plays (`Opened { width, height, length, sound }`: `sound` true for Opus
in a WebM file, played when no sound file is beside the video), `close(id)` forgets it, and
`picture(id, time, exact)` gives the picture for that time when it changed.
The engine keeps the clock (the `video` effect's state, on the game's ticks)
and draws each picture under its id, like an image file; `exact` asks for the
very picture of that time (`shot`, `movie`), else the newest one ready, so a
slow machine drops frames. `plugin-info(name)` says `"pictures" true` for such
a plugin. See [video.md](video.md).

### A plugin of your own

An app's native plugin doesn't need to be in this repository (#489). Write its
crate as above, anywhere, depending on this repository's `gay-plugin`. Then make
one more crate, named `gay-extra`, that lists the app's plugins:

```toml
# my-plugins/Cargo.toml
[package]
name = "gay-extra"
version = "0.2.0"            # the engine's crates/gay-extra version
edition = "2024"

[dependencies]
gay-plugin = { path = "../../ysengine/crates/gay-plugin" }  # the checkout you build
gay-sysstat = { path = "../native/gay-sysstat" }
```

```rust
// my-plugins/src/lib.rs
use gay_plugin::NativePlugin;
pub static PLUGINS: &[&dyn NativePlugin] = &[&gay_sysstat::SysStat];
```

The engine has an empty `gay-extra` (`crates/gay-extra`) and adds its `PLUGINS`
after its own. Cargo's `[patch]` builds the engine with yours in its place, so
nothing in the engine changes:

```bash
git clone https://github.com/Bogay/ysengine && cd ysengine && git checkout REV
export GAY_PLUGINS=../my-app/my-plugins                 # the gay-extra crate's folder
just build                                              # the engine
scripts/build-web.sh engine                             # the browser's module
cargo install --path . $(scripts/plugins.sh)            # or install it
cargo test $(scripts/plugins.sh)                        # any cargo command
```

`scripts/plugins.sh` prints the `--config 'patch."file://<checkout>/crates/gay-extra"...'`
flag the others pass to cargo. Build from a checkout: `cargo install --git` reads the
engine's repository as a workspace of its own in cargo's cache, so a patch for one
of its crates is left unused there.

- `gay-plugin` (and `ysc`, if a plugin names it) has to be the checkout's own,
  by path as above, in the plugin crates too. A copy from git or another folder
  is another crate to Rust, and the build fails. So the plugin crates come by
  path; their own dependencies (`procfs`) can come from anywhere.
- The engine's own plugins come first: a plugin with one of their names is
  left out.
- In a checkout, cargo writes the app's crates into `Cargo.lock` and
  `web/engine/Cargo.lock` while it builds with them; `git checkout` the two to
  go back.
- The third-party notices of an engine and a browser module built this way
  (`gay licenses`, bundles' `THIRD_PARTY_NOTICES`, `engine://notices.yaml`)
  are made while they build, from the lockfile with the app's crates, so the
  plugin crates and their dependencies are listed with their licences, and the
  plugins under `plugins:` with what `version`, `license` and `notice` say.
  `scripts/plugins.sh` hands the build scripts the folder for this
  (`GAY_PLUGINS_DIR`, through cargo's `[env]`), so use its flags rather than
  writing the `[patch]` by hand.
- An engine and its browser module built this way have the plugins everywhere:
  `requires:`, the editor's completion and lint rules, and `gay bundle
  --web`, which copies the module built last. A stock engine still stops a game
  that `requires:` one with *unknown capability or plugin*.

Native plugins are compiled in, not loaded at run time. For code a game ships
itself, without building an engine, write a [WebAssembly plugin](#webassembly-plugins).
