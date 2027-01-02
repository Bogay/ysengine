# fs: list, read and write files

List, read and write files: for tools like the scene editor, and for games that
keep their own files (a level editor inside the game, a settings file).
The code is in [`crates/gay-core/prelude/87-fs.ys`](../../crates/gay-core/prelude/87-fs.ys).

A game returns an `fs` effect with an `id`, and the **next** update's input
answers it in `input.fs`, keyed by that id:

```yaml
defn init(env):
  fx: {"level" nil} fs-read("level" "scenes/level1.yaml")

defn update(s in):
  s =: if(fs-data(in "level") assoc(s "level" fs-data(in "level")) s)
  cond:
    get-in(in ["pressed" "s"]): fx(s fs-write("saved" "scenes/level1.yaml" s.level))
    fs-error(in "saved"): fx(s {"log" fs-error(in "saved")})
    else: s
```

## Where files are

Paths are relative and `/`-separated, with no `..` and no absolute paths. They
are inside the **root**:

- `gay run <dir>`: the game's own folder.
- `gay edit <dir>`: `<dir>`, the folder being edited (the editor game
  gets it as `env.edit.dir`).
- In the browser: the game's folder through `python3 web/serve.py` (it serves
  `examples/games/` at `/fs/`, on this machine only); a folder the player picked with the
  File System Access API (`game.useFolder(await HandleFolder.pick())`, Chrome and
  Edge); or else the game's files kept in memory (static hosts, the artifact),
  where `game.folder.download()` saves what was written. A `bundle --web`
  export (and the artifact) ships the game folder as it is, so reads and lists
  there see the same files and names as `run`: `data/x.yaml` stays
  `data/x.yaml`, and folders like `decks/` or `seed/` are there. Not `saves/`,
  `user/`, `tests/`, `out/` or what `bundle.ignore` leaves out. A file is
  fetched on its first read.

### The player's folder: `user://`

A path that starts with `user://` is in the **player's own folder** for this
game instead: the place for what the game keeps for the player, like levels
they built, replays they saved or a settings file. `user://levels/a.yaml` is a
file there, and `user://` is the folder itself. It appears with the first
write; until then a `list` of `user://` is empty.

| | `user://` is |
|---|---|
| `gay run` (and `replay`, `shot`, `test`, a game hosted by the editor) | `<game>/user/` (gitignored under `examples/games/`, like `saves/`) |
| desktop bundle | `user/` beside the saves in the player's data folder: `$XDG_DATA_HOME/<name>/user/` (else `~/.local/share/<name>/user/`) on Linux, `~/Library/Application Support/<name>/user/` on macOS, `%APPDATA%\<name>\user\` on Windows; printed when the game starts |
| browser, through `web/serve.py` | `<game>/user/`, as under `run` |
| browser, elsewhere (static hosts, a web bundle, the artifact) | the page's private storage (OPFS), under `gay-engine/<game>/user`; it stays across visits, like the save slots. Where the browser has none (Safari before 26), memory |
| the editor game under `gay edit` | none: `user://` paths answer an error |

**A bundle's own folder is read-only to `fs`**: it may be read-only, shared by
several players or replaced by an update, so writes, renames and deletes there
answer an error, and only `user://` paths take them. Reads work everywhere.
`bundle` leaves `user/` out, as it does `saves/`.

### The engine's own files: `engine://`

`engine://notices.yaml` is the engine's list of third-party software and licences (what `gay
licenses --yaml` prints), for a credits screen. It is built into the engine, so a `read` works in
`run`, `replay`, `shot`, bundles and the browser alike, with `"as" "yaml"` giving the data
(`{"native" {"crates" [{"name" "version" "license" "repository" "files"}] "texts" [{"id" "text"}]
"other" [...]} "web" {...}}`; a crate's `files` name its licence texts by `text` id; `"engine"` is
GAY Engine's own name, version, licence and LICENSE text, and `"plugins"` the native plugins
compiled in) or as text. The [credits plugin](../plugins/credits.md) draws it as a credits screen.

`engine://packages.yaml` lists the [built-in plugins](../plugins.md#built-in-plugins)
this engine has (what the editor's Assets tool offers): `{"packages" [...]}`,
each one's `plugin.yaml` with its `name`, its `files` (`{"name" "size"}`, the
images, atlases, meshes, fonts and sounds under its `assets/`, by `/` path)
and its `atlases` (each `.atlas.json`'s data by path without the ending).

`engine://performance.json` is how the game has run on this machine, for a game with
`run: {performance-record: true}` in `config()`
([A record from a player](../performance.md#a-record-from-a-player)).

`engine://system.yaml` and `engine://log.txt` are for a bug report, and say how things are when they
are read:

```yaml
defn update(s in):
  cond:
    in.pressed.f8: fx(s fs-read("system" "engine://system.yaml") fs-read("log" "engine://log.txt"))
    fs-text(in "log"): fx(s fs-write-text("kept" "user://report/log.txt" fs-text(in "log")))
    else: s
```

- `system.yaml` is `{"engine" version "os" "linux" "arch" "x86_64" "gpu" {"name" "driver" "backend"}
  "window" [w h] "language" "zh-TW"}`, with the window's size in pixels. `gpu` and `window` are nil
  without a window, and `language` when the system names none. In the browser `os` is `web`, and
  `browser` is its user agent.
- `log.txt` has the last 2000 lines of the game's `{"log" ...}` effects and `say`, and of what the
  engine said: a refused request, a missing picture or sound, a draw command it could not read, a
  reload, a player who dropped out of an online game. Lines are cut at 2000 characters.
- Some messages go to the terminal only: addresses the game opens, relays and room names, the names
  of game controllers, each sound on a computer without a sound device, and what a plugin's own
  program or a game in a window of its own prints.
- Neither names the player or the computer, and the player's home folder is `~` in the log. What the
  game itself logs is there as it wrote it, so tell the player what a report sends.
- A [sandboxed game](../sharing.md#sandboxed-runs) reads them only with `--allow capture`.

`engine://` files take no other operation, and no others exist.

`rename` and `copy` keep a file in its folder: both paths are under `user://`, or neither.
Watches work on `user://` paths too, and report changes under those names.

Save slots or `user://`? A save slot is one JSON value that `init` gets in
`env.saves`, with nothing to ask; it suits progress and settings. `user://` is
for files: many of them, YAML, text or [bytes](#binary-files), listed, read when the game wants them.

## Effects and answers

| Effect | Answer |
|---|---|
| `{"fs" "list" "id" i "path" p}` | `{"entries" [{"name" n "dir" bool "size" bytes} ...]}`, sorted by name |
| `{"fs" "read" "id" i "path" p "as" "text"}` | `{"text" s}` |
| `{"fs" "read" "id" i "path" p "as" "yaml"}` (or `"json"`) | `{"data" d}` |
| `{"fs" "read" "id" i "path" p "as" "json" "ordered" true}` (or `"yaml"`) | `{"data" d}`, its maps' keys in the file's order |
| `{"fs" "read" "id" i "path" p "as" "json" "age" true}` (or any other `"as"`) | the same, with `"age"`: whole seconds since the file was written. Not in the browser, and not for `engine://` files |
| `{"fs" "read" "id" i "path" p "as" "bytes"}` | `{"bytes" b64 "size" n}`: any file as it is, base64 (see [Binary files](#binary-files)) |
| `{"fs" "read" "id" i "path" p "as" "image"}` (a PNG) | `{"data" {"size" [w h]}}` |
| `{"fs" "read" "id" i "path" p "as" "alpha"}` (a PNG, at most 1048576 pixels) | `{"data" {"size" [w h] "alpha" ["00f8..." ...]}}`: one string per row, one hex digit per pixel (its alpha over 16, `f` opaque); the editor traces colliders from it |
| `{"fs" "read" "id" i "path" p "as" "picture" "side" 512}` (a PNG or JPEG) | `{"bytes" b64 "size" [w h]}`: a clean PNG (see [A picture from the player](#a-picture-from-the-player)) |
| `{"fs" "write" "id" i "path" p "text" s}` | `{"ok" true}` |
| `{"fs" "write" "id" i "path" p "yaml" d}` (or `"json" d`) | `{"ok" true}` |
| `{"fs" "write" "id" i "path" p "yaml" d "header" h}` | `{"ok" true}`; the file starts with each line of `h` as a `# ` comment |
| `{"fs" "write" "id" i "path" "user://ghost.bin" "bytes" b}` | `{"ok" true}`: bytes as they are, `b` a base64 string or a list of integers 0 to 255 (at most 64 MiB) |
| `{"fs" "write" "id" i "path" "user://board.png" "canvas" c}` | `{"ok" true}`: canvas `c` as a PNG (see [Saving a canvas](#saving-a-canvas)) |
| `{"fs" "write" "id" i "path" "user://shot.png" "screen" true}` | `{"ok" true}`: the whole picture as a PNG (see [Saving the screen](#saving-the-screen)) |
| `{"fs" "write" "id" i "path" "user://a.wav" "sound" {"bus" "master" "secs" 16}}` | `{"recording" true}` once it records, then `{"ok" true "secs" 16.0}` once the file is there (see [Recording a bus](#recording-a-bus)) |
| `{"fs" "stop-sound" "id" i}` | none of its own: the recording of that id ends and answers |
| `{"fs" "handle" "id" i "path" "user://shot.png"}` | `{"name" n "file" handle "size" bytes}`: a handle that an http upload sends the file by (see [http](http.md#uploading-files)) |
| `{"fs" "rename" "id" i "path" p "to" q}` | `{"ok" true}` |
| `{"fs" "copy" "id" i "path" p "to" q}` | `{"ok" true}`: a file's bytes as they are (an image, a sound), to a new path |
| `{"fs" "copy" "id" i "file" handle "to" q}` | `{"ok" true}`: a file the player picked (open-file `"as" "file"`), its bytes as they are, to a new path; they never pass through the game (at most 64 MB) |
| `{"fs" "delete" "id" i "path" p}` | `{"ok" true}` (files, and empty folders only) |
| `{"fs" "mkdir" "id" i "path" p}` | `{"ok" true}` (parents too; fine if it exists) |
| `{"fs" "watch" "id" i "paths" [p ...]}` | `{"ok" true}`, then `{"changed" [path ...]}` whenever watched files change (see below) |
| `{"fs" "code" "id" i "op" o ...}` | the game's YS checked without running it (see below) |
| `{"fs" "save-as" "id" i "name" "board.yaml" "yaml" d}` (or `"text"`, `"json"`) | once the player chose: `{"ok" true "name" n}` or `{"cancelled" true}` (see [The player's own files](#the-players-own-files)) |
| `{"fs" "save-as" "id" i "name" "board.png" "canvas" c}` | the same, for canvas `c` as a PNG |
| `{"fs" "offer" "id" i "path" "user://exports/a.svg" ["name" n]}` | the same, for a file the game wrote |
| `{"fs" "open-file" "id" i "accept" [".yaml"] "as" "yaml"}` | once the player chose: what a read answers, with `"name"`, or `{"cancelled" true}` |
| `{"fs" "open-file" "id" i "accept" [".bin"] "as" "bytes"}` | once the player chose: `{"bytes" b64 "size" n "name" n}`, any file as it is (see [Binary files](#binary-files)) |
| `{"fs" "open-file" "id" i "accept" [".png" ".jpg"] "as" "picture" "side" 512}` | once the player chose: `{"bytes" b64 "size" [w h] "name" n}`, a clean PNG of the picture (see [A picture from the player](#a-picture-from-the-player)) |
| `{"fs" "open-file" "id" i "accept" [".png"] "as" "file"}` | once the player chose: `{"name" n "file" handle "size" bytes}`, a handle an http upload sends (see [http](http.md#uploading-files)) |

A map read from YAML or JSON keeps the file's key order, as `env.data` and saves
do, so a table shows a file's columns in the order the file has them (`keys`,
`map` and `for` go through them in that order). The order is part of the answer,
so recordings and replays keep it. In a browser, an answer that goes through the
page lists number-like keys (`"10"`) first; with `"ordered" true`
(`fs-read-ordered`) they stay in place there too.

A write, rename, copy or delete under `assets/` makes the engine load that file
again: the sprite, atlas, font or mesh it holds (the editor's slicer saves an
atlas and the game shows it; a game writes a mesh and draws it). Everything
else stays loaded.

Any failure answers `{"error" "message"}` instead. Several requests can go out
in one update; they run in order, and a later one with the same id wins.
Writes make missing parent folders, and go to a temp file that is then renamed
over the target, so a crash never leaves half a file. `rename` and `copy`
refuse to replace an existing file.

## Checking code

`{"fs" "code" ...}` is what the scene editor's Code tool (and `gay edit
--cmd` `lint`, `def-of` and `complete`) asks: the engine reads the folder's
`main.ys`, `src/*.ys` and `plugins/<name>/*.ys`, puts `"files"` ({path text},
unsaved edits) over them, and works out with the YS front end and the prelude,
without running anything:

| `"op"` | Answer |
|---|---|
| `"lint"` (`"only"` [paths]) | `{"problems" [{"file" "line" "col" "end" "severity" "kind" "msg"} ...]}` |
| `"complete"` `"prefix"` (`"file"` `"line"`, `"limit"`) | `{"items" [{"name" "kind" "sig" "doc"} ...]}` |
| `"def-of"` `"name"` (`"file"` `"line"`) | `{"name" "kind" "file" "line" "col" "sig" "doc"}` |
| `"prelude"` | `{"text" s}`, the prelude `"prelude.ys"` lines refer to |
| `"scripts"` | `{"scripts" {name {"file" "line" "props" "emits" "listens" "hooks"}}}`: the game's `defscript`s ([script](script.md)) |

`"root"` (a folder of the game, or `user://...`) checks that folder instead of the game's own,
for a hosted game, a mod or a player's program: its `main.ys`, `src/*.ys` and `plugins/` are the
files, and `"files"` paths are relative to it. Like any other path it stays inside the game's
folder (or `user://`): a root that leads out through a symlink is refused, and a source file that
does is skipped. A `"files"` path that would not be checked (not `main.ys`, `src/*.ys` or
`plugins/<name>/*.ys`) is an error, not silently ignored. A name defined in two files is reported
on both: the earlier file's problem says the later one wins, the later one's says it replaces the
earlier (`"only"` keeps either).

The desktop and the browser give the same answers (crates/gay-ys-host/src/code.rs).

## Watching files

`fs-watch(id paths)` asks to hear about files that something else changes: another
program, an agent, `git pull`. Each path is a file, or a folder whose files (not
its subfolders) are watched; a path that doesn't exist yet is fine. When a watched
file is added, changed or removed, a later input has
`input.fs.<id>` = `{"changed" ["scenes/level1.yaml" ...]}`, and a turn-based game
gets an update for it. `fs-changed(in id)` reads the list.

- The game's own writes, renames and deletes are not reported.
- The desktop looks at modification times and sizes about three times a second;
  the browser compares the files' text about once a second.
- A new watch with the same id replaces the old one; `fs-watch(id [])` stops it.
  A restart (or a new `init`) drops every watch.
- `replay`, `shot` and `test` never report changes (the recorded inputs have them).

The scene editor watches `scenes/`, `prefabs/`, `main.ys` and `src/` this way
(docs/editor.md).

## Saving a canvas

A `canvas` view command (docs/drawing.md) draws into an image that lives on the GPU. `"canvas" name` in place
of `"text"`, `"yaml"` or `"json"` in a `write` or `save-as` saves that image as a PNG, as it was last drawn
(the GPU's pixels, read back): a drawing app's "export as image" needs no second renderer of its own.

```yaml
fx(s fs-save-canvas("export" "board.png" "board"))       # ask the player where
fx(s fs-write-canvas("snap" "user://snaps/1.png" "board"))   # or into the game's own files
```

The canvas must be in the view the frame before (a canvas lives while the view draws it); otherwise, and where
there is no renderer (`gay test`, `edit --cmd` without a GPU), the answer is `{"error" ...}`. In the
browser the PNG comes from the page's renderer (WebGPU or WebGL2) the same way.

## Saving the screen

`"screen" true` in a `write` saves the whole picture as a PNG: a bug report's screenshot, a photo
mode, a thumbnail for a save slot. It shows the last update's view at the game's own size (its
`width` and `height`, or a resizable game's canvas), without the F1 overlay.

```yaml
defn update(s in):
  cond:
    in.pressed.f10: fx(s fs-write-screen("shot" "user://shots/bug.png"))
    fs-ok?(in "shot"): fx(s fs-handle("up" "user://shots/bug.png"))
    fs-file(in "up"): fx(s http-upload("sent" "https://bugs.example.com/shots" fs-file(in "up")))
    else: s
```

`fs-handle(id path)` gives a file under `user://` a handle, so an http upload sends it without its
bytes passing through the game ([Uploading files](http.md#uploading-files)). Leave the file as it
is until the upload is answered: the desktop reads it as the request goes out.

- Without a renderer (`gay test`, `edit --cmd` without a GPU) the `write` answers `{"error" ...}`.
- A [sandboxed game](../sharing.md#sandboxed-runs) gets both only with `--allow capture`, and a
  hosted game gets no fs answers.

## Recording a bus

`"sound"` in a `write` records what an [audio bus](sound.md#buses) plays as a WAV file: a music
app's export button, a player's jam, a voice line made from the game's own sounds.

```yaml
defn update(s in):
  cond:
    in.pressed.e: fx(s fs-write-sound("bounce" "user://song.wav" 16))
    fs-recording?(in "bounce"): fx(s play-music("song"))
    fs-ok?(in "bounce"): fx(s fs-offer("save" "user://song.wav" "My song.wav"))
    fs-error(in "bounce"): fx(s {"log" fs-error(in "bounce")})
    else: s
```

It takes as long as it lasts, since it records the sound as it plays. The answer comes twice:
`{"recording" true}` once it records, which is when to start the song, and
`{"ok" true "secs" 16.0}` once the file is there. `fs-stop-sound("bounce")` ends it early, and the
file has what played so far.

- The file is 16-bit PCM, at the rate the machine plays at (48,000 Hz on most), in stereo (mono on
  a mono device). It starts with the few milliseconds before the game's first sound.
- The sound is taken at the end of the bus, after its effects, volume, level and ducking; `master`
  is what the speakers get. What is over 1 clips, as it does there.
- A recording lasts up to 300 seconds, which is 58 MB at 48,000 Hz. Two may run at once under two
  ids; a second request under the id of one still going answers an error.
- With no sound (`--mute`, no output device, a page before its first click or key press) the
  answer is an error. `gay movie` renders a whole recording's sound without playing it.
- A restart drops the recording and writes nothing. A hot reload that moves the bus to another
  parent ends it there.

## Binary files

A game's own binary data (a packed level, a recorded ghost run, a file format of its own, a picture it
makes byte by byte) goes in a file with `"bytes"`. Save slots stay JSON; put the bytes in a `user://` file
and keep its name in the save if `init` needs to find it.

```yaml
# Write: a list of integers 0 to 255, or a base64 string.
fx(s fs-write-bytes("keep" "user://ghosts/run.bin" s.ghost-bytes))
# Read: fs-bytes gives the vector back.
fx(s fs-read-bytes("ghost" "user://ghosts/run.bin"))
ghost =: fs-bytes(in "ghost")      # [71 72 1 0 ...], nil until answered
```

Bytes cross between the game and the engine as **base64** (the standard alphabet, `=` padding): a read answers
`{"bytes" "R0gBAA==" "size" 4}`, and a write takes the same string, or a list of integers that the engine
turns into bytes. Base64 keeps answers small in recordings and replays (a third bigger than the bytes, where a
list of numbers in JSON is three to four times bigger), and [gay-server's blobs](../server.md) use it too.
`fs-bytes-base64(bytes)` and `fs-base64-bytes(text)` convert in the game when it wants the numbers (`fs-bytes`
does it for an answer). They are YS, fine for a few hundred kilobytes; for big files that only move around,
`copy` them instead, and their bytes never pass through the game.

The desktop writes the same bytes as the browser: a file in the player's folder on the desktop, the page's
private storage (OPFS) in the browser, and the game's folder through `serve.py` or the editor. A text read of
a binary file answers `{"error" "read ...: not UTF-8 text"}`; `"as" "bytes"` reads any file, text included.
`fs-offer` hands a binary file the game wrote to the player, and `fs-open-file(id accept "bytes")` reads one
they pick.

## The player's own files

A game's files stay in its folder and `user://`, which a player rarely sees (a hidden data folder on the
desktop, the page's private storage in the browser). Three requests reach the player's own files instead, by
asking them:

- `fs-save-as(id name data)` asks where to save `data`, offering the file name `name`. A string is
  saved as it is; other data as JSON for a `.json` name, else as YAML (the effect takes `"text"`,
  `"yaml"` or `"json"` as a write does).
- `fs-offer(id path [name])` hands the player a file the game wrote (`user://exports/board.svg`), to save
  where they choose: an export button.
- `fs-open-file(id [accept] [as])` asks for a file to open, offering those with the `accept`
  extensions (`[".yaml" ".yml"]`; any when empty), and reads it `as` text, yaml, json, bytes, image or
  picture, as `fs-read` does (up to 64 MiB). `as` `"file"` reads nothing: the answer is `{"name" n
  "file" handle "size" bytes}`, and the handle (`fs-file(in id)`) is what `http-upload` and
  `http-multipart` send, so a picture or a sound the player picks can go to a backend without its
  bytes passing through the game ([Uploading files](http.md#uploading-files)).

The answer comes in a later input, once the player chose, so the game keeps running (and drawing)
while the dialog is open, and a turn-based game gets an update for it. Saved: `{"ok" true "name"
"board.yaml"}` (the file's name only; where the player put it stays theirs). Opened: `{"name"
"level.yaml" "data" ...}`. Closed without choosing: `{"cancelled" true}` (`fs-cancelled?(in id)`). A
bad request (no name, a name with a folder in it, a missing file to offer) is answered at once with
`{"error" ...}`.

- **Desktop:** the system's own save and open dialogs (rfd; on Linux through the xdg desktop portal, so the
  desktop's own file chooser and no GTK in the engine). Without a portal the dialog can't open, and the answer
  is `{"cancelled" true}`. An engine built without the `dialogs` feature answers `{"error" ...}`.
- **Browser:** `save-as` and `offer` use the browser's save picker where it has one (Chrome, Edge),
  else a download of the file. `open-file` shows a file picker. Browsers show a picker only right
  after a click or key press, so send these from the update that handles one; without it `open-file`
  answers with an error. A hosted game can't ask.
- Only a live `run` asks. `replay` brings the recorded answer instead, and `shot` and `test` leave the request
  unanswered (with a note).
- Scripts and agents can answer for the player: with `GAY_ENGINE_DIALOG=/path/to/file` every desktop dialog
  chooses that file at once (a save writes it, an open reads it), and with `GAY_ENGINE_DIALOG=cancel` every
  dialog is cancelled.

## A picture from the player

`fs-open-picture(id side=512)` asks the player for a PNG or JPEG and answers with a clean copy of it, for a
sticker, an avatar or a flag in a game. `image-make` then draws it by a name
([Pictures from bytes](../drawing.md#pictures-from-bytes)).

```yaml
defn update(s in):
  got =: fs-answer(in "pick")
  cond:
    in.pressed.o: fx(s fs-open-picture("pick" 256))
    get(got "bytes"): fx(assoc(s "sticker" got.bytes) image-make("sticker" got.bytes))
    fs-error(in "pick"): fx(s {"log" fs-error(in "pick")})
    else: s
```

- The engine decodes the file and writes a new PNG of its pixels alone. The place and time that a phone
  notes in a photo are gone before the game, a recording or a bug report sees it. What the picture shows can
  still tell where it was taken.
- A photo is turned the right way up, and made smaller until its longest side is at most `side` (up to
  2048). A picture that is small enough keeps its pixels, so pixel art stays sharp.
- What is under fully clear pixels is cleared too.
- `"size"` is the picture's width and height. The answer's `"bytes"` can go to a file with `fs-write-bytes`, or
  into a [creation](../creation.md).
- A file over 16 MiB or 33,554,432 pixels, and one that is no PNG or JPEG, answers `{"error" ...}`.
- `fs-read-picture(id path side=512)` reads a file of the game's own the same way, such as a canvas that
  the player drew on and `fs-write-canvas` saved. It works during the update, so keep those small.

## YAML out

`"yaml"` writes go through one writer (`crates/gay-formats/src/yaml_out.rs`), so scene files look
the same whoever wrote them, and the desktop and the browser write the same bytes:

```yaml
entities:
- id: crate1
  body:
    density: 0.002
    shape: box
    size: [26, 26]
  look: {color: '#b07a45', rect: [26, 26]}
  pos: [600, 327.5]
```

- Block style, two-space indent; a list under a key is not indented.
- Keys sorted, except that `id` and then `name` come first. Writing over a
  YAML file that is already there keeps that file's key order instead (list
  items matched by `id`, else by place); keys it didn't have go after, sorted.
- Writing over a YAML file rewrites only the values that changed: the rest keeps its comments,
  blank lines and quotes, and an item written on one line (`- {id: a, pos: [1, 2]}`) stays on one
  line. A removed item takes the comments right above it along.
- A list or map of at most 8 plain values goes on one line (`[1, 2]`, `{a: 1}`).
- Strings are quoted only when they would read back as something else
  (`'yes'`, `'12'`, `'#fff'`, `''`).
- Numbers print as JavaScript prints them, and a whole float as an integer
  (`2.0` is written `2`): the browser can't tell the two apart.
- The whole file is written again, without its comments, when the write has a `header` or the
  file uses anchors, `---` or Windows line ends.

`"json"` writes are indented JSON with the same numbers and the sorted key
order (a JSON file's own order is not kept).

## Functions

The effects:

| Function | What it does |
| --- | --- |
| `fs-list(id [path])` | Lists a folder. |
| `fs-read(id path [as])`, `fs-read-ordered(id path [as])` | Reads a file: `.yaml`/`.yml` as yaml, `.json` as json, `.png` as image (its size) and anything else as text unless `as` says otherwise. |
| `fs-read-bytes(id path)` | Reads any file as bytes. |
| `fs-read-picture(id path side=512)` | Reads a PNG or JPEG as a clean PNG: see [A picture from the player](#a-picture-from-the-player). |
| `fs-write(id path data)` | Writes a string as it is, and other data as JSON for a `.json` path, else as YAML. |
| `fs-write-yaml(id path data [header])`, `fs-write-json(id path data)`, `fs-write-text(id path text)` | Writes as YAML (with `header` lines as comments), JSON or text whatever the path. |
| `fs-write-bytes(id path bytes)`, `fs-write-canvas(id path canvas)` | Writes bytes as they are, and a canvas as a PNG. |
| `fs-write-screen(id path)` | Writes the whole picture as a PNG: see [Saving the screen](#saving-the-screen). |
| `fs-write-sound(id path secs bus="master")` | Records what a bus plays as a WAV file: see [Recording a bus](#recording-a-bus). |
| `fs-stop-sound(id)` | Ends that recording now. |
| `fs-handle(id path)` | Asks for a handle to a file under `user://`, for an http upload; `fs-file(in id)` reads it from the answer. |
| `fs-rename(id path to)`, `fs-copy(id path to)`, `fs-delete(id path)`, `fs-mkdir(id path)` | Renames, copies, deletes and makes files and folders. |
| `fs-copy-picked(id file to)` | Copies a file the player picked into the game's folder (or `user://`): see below. |
| `fs-watch(id paths)` | Watches files for changes. |
| `fs-save-as(id name data)`, `fs-save-canvas(id name canvas)`, `fs-offer(id path [name])`, `fs-open-file(id [accept] [as])`, `fs-open-picture(id side=512)` | Ask the player: see [The player's own files](#the-players-own-files). |

Reading the answers:

| Function | What it does |
| --- | --- |
| `fs-answer(in id)` | The whole answer, or `nil` when this input answers no request with that id. |
| `fs-ok?(in id)` | True, false, or `nil` (unanswered, or still recording). |
| `fs-recording?(in id)` | Did that `fs-write-sound` start to record in this input? |
| `fs-error(in id)`, `fs-data(in id)`, `fs-text(in id)`, `fs-entries(in id)` | One part of the answer, or `nil` when it isn't there. |
| `fs-bytes(in id)` | A bytes read's bytes, decoded to a vector. |
| `fs-changed(in id)` | A watch's changed paths. |
| `fs-cancelled?(in id)` | Did the player close a dialog without choosing? |
| `fs-file(in id)` | The handle of a file picked with `fs-open-file(id accept "file")`, or `nil`. |
| `fs-bytes-base64(bytes)`, `fs-base64-bytes(text)` | Bytes as base64, and back. |

`fs-copy-picked(id handle "assets/hero.png")` puts a picked file in the game's folder (or
`user://`): how a player brings their own image or sound.

## Replays, tests and online games

- `input.fs` is part of the input, so `--record` writes the answers and `replay`
  and `shot` play them back instead of touching the files again. When they meet a
  request the recording doesn't answer, reads come from disk and writes fail
  (they never write).
- Requests from `init` are answered in the first update's input. Turn-based games
  (`tick-rate: 0`) get an extra update for the answer.
- Online games get no files: each machine's files differ, so the requests are
  dropped with a note in the log.
- `gay test` and `shot` read but never write.
