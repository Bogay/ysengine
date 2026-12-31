# creation: players' works as files to share

`creation` is a [native plugin](plugins.md#native-plugins) that packs what a player made in a game (a
blueprint, a level, a pattern) into one `.gay` file, and opens such a file again. A game wants it when
players should swap their works: the file says which game and what kind of work it is, who made it and
whether others may change it, and the plugin refuses what is damaged or not written by the rules
before the game sees any of it. The code is in [`crates/gay-creation/`](../crates/gay-creation/) and
[`crates/gay-formats/src/creation.rs`](../crates/gay-formats/src/creation.rs).

```yaml
defn config()::
  title: Dots
  requires: [creation]
  package: {id: a.example/dots}

GAME =: "a.example/dots"
TAKES =:: {games: ["a.example/dots"], kinds: {board: 1}}

defn init(env):: {dots: [[1 2] [3 4]]}

defn share(s):
  made =: creation/pack({"game" GAME "kind" "board" "version" 1 "title" "Two dots" "type" "json" "data" json/dump(s.dots)})
  =>: fx(s fs-write-bytes("share" "user://share.gay" made.bytes))

defn update(s in):
  got =: fs-answer(in "open")
  work =: when(get(got "bytes") creation/open(got.bytes TAKES))
  cond:
    fs-ok?(in "share"): fx(s fs-offer("offer" "user://share.gay" "Two dots.gay"))
    get(work "ok"): assoc(s "asked" work)      # show a card first, then check work.data's values
    in.pressed.s: share(s)
    in.pressed.o: fx(s fs-open-file("open" [".gay"] "bytes"))
    else: s

defn view(s): [{"text" str(count(s.dots) " dots") "at" [20 20]}]
```

## Using it

Add `requires: [creation]` to the game's `config()`. It works on the desktop and in the browser. Give the
game an id too, `package: {id: <domain>/<name>}`: a work carries it, so that a game knows its own works.

## Sharing a work

`creation/pack` gives the file's bytes as base64. The game writes them to a `user://` file with
`fs-write-bytes`, then hands that file to the player with `fs-offer`, or sends it with `http-upload`
([The player's own files](prelude/fs.md#the-players-own-files)).
The [creation-links](plugins/creation-links.md) plugin does that and gives the player a link.

- **The data is text.** The game writes its content as JSON, YAML or a text of its own, and gets the same
  text back. `version` is the version of that content: raise it when an older game can no longer read it.
- **Ask for the licence once.** `license` is an [SPDX id](https://spdx.org/licenses/). `CC0-1.0` lets anyone change and
  share the work, `CC-BY-4.0` asks them to name the author, and none leaves the question open. A
  licence can't be taken back, so let the player choose instead of filling one in.
- **Keep the original file.** A work that somebody else made and that the player didn't change goes on as the
  file it came in, not as a new one with another title and author.

## Opening a work

`creation/open` takes a file's bytes as `fs-open-file(id [".gay"] "bytes")`, `fs-read-bytes` or an `http`
answer gives them, and a map of what the game takes: its ids, and each kind with the newest version that
this game reads. When the file is not one of those, the answer is `{"ok" false "code" c "why" text}`; `why`
is English and for the log, and the game writes its own message for each code:

| Code | Meaning |
| --- | --- |
| `"too-big"` | The file, a part of it or its pictures are over one of the sizes [below](#the-file). |
| `"damaged"` | It is no `.gay` file, or it was changed or cut short. |
| `"not-creation"` | It is a `.gay` file that breaks the rules of a creation. |
| `"newer"` | A newer version of the game or the engine made it: the player updates the game. |
| `"game"` | It is another game's work. `"game"` in the answer is that game's id. |
| `"kind"` | It is a kind that the game doesn't list. `"kind"` in the answer says which. |
| `"files"` | It brings more or larger [pictures](#pictures) than the game takes of that kind, or sounds or models, which no game takes yet. |

A file that opens is still a stranger's:

- **Show a card before anything changes.** `title`, `about`, `author` and the texts in `from` come without the
  characters that turn the writing's direction. `author` is only what the file says, so write "says it is
  by Ann".
- **The data may not parse.** `data.yaml` is known to be YAML, but nothing has read `data.json` or `data.txt`,
  so load JSON as `try(json/load(work.data) catch(Exception e nil))`: a bad file then gives nil, not an error.
- **Check every value of the data** as you would a save from another player. [`schema`](schema.md) helps with
  the shape. When the version is an older one, the game brings it up to date first.
- **A blueprint gives no resources.** What it places costs the player what it always costs.

## Pictures

A work can carry pictures that the player chose: a sticker, a crest, a painted sign. A game takes none
unless it says so for a kind, with how many and how large:

```yaml
TAKES =:: {games: ["a.example/dots"], kinds: {board: 1, flag: {version: 1, pictures: 1, side: 256}}}

defn update(s in):
  got =: fs-answer(in "pick")
  work =: when(get(fs-answer(in "open") "bytes") creation/open(get(fs-answer(in "open") "bytes") TAKES))
  crest =: get-in(work ["pictures" "crest"])
  cond:
    in.pressed.p: fx(s fs-open-picture("pick" 256))
    get(got "bytes"): share(s {"crest" got})              # "pictures" in creation/pack's work
    crest: fx(assoc(s "asked" work) image-make("asked-crest" crest.bytes))   # for the card
    else: s
```

- [`fs-open-picture`](prelude/fs.md#a-picture-from-the-player) asks the player for a PNG or JPEG and gives a clean
  copy, and `fs-read-picture` gives one of a file of the game's own. `creation/pack` takes only such a copy:
  pixels alone, so nobody shares the place that a photo notes. Another file is the game's mistake and stops it.
- An opened work has `"pictures"`, each with its `"bytes"` and `"size"`, ready for
  [`image-make`](drawing.md#pictures-from-bytes). `creation/pack` takes them back as they are.
- **Draw them under names of the game's own**, as above, not the ones in the file.
- **Show them on the card before anything changes.** They are a stranger's, and nobody has looked at them.
- **Tell the player that the picture goes with the work** to everybody who gets the file, and that what it
  shows can say where it was taken.
- **Keep the file, not the pictures.** They are large for a save slot: keep the `.gay` under `user://` and open it
  again when the game starts.
- Pictures hardly get smaller in the file, so all of them share its 8,000,000 bytes. A photo of 512 by 512
  pixels takes about 400,000.

## Knowing a work again

An opened or packed work has two hashes. `content` covers the data and the pictures: the same work with another title,
author or licence has the same one, so a game uses it to say "you have this one already". `file` covers the
title and the rest too, and is the hash that `gay pkg show` prints. Two works are the same when `game`, `kind`
and `content` are.

When a player changes somebody's work and shares the result, `creation/from` makes its `from`, the list of
works it is made from:

```yaml
defn remix(original data):
  creation/pack(merge(original {"data" data "title" "My version" "author" "Bo" "from" creation/from([original])}))
```

The main work comes first in the list, then the others, then the works they were made from. `from` is the
word of whoever shares the file; nothing proves it.

## Functions

| Function | What it does |
| --- | --- |
| `creation/pack(work)` | Gives a work as a file: `{"ok" true "bytes" base64 "size" 1305 "content" hash "file" hash}`. It gives `{"ok" false "code" "text" "why" text}` when a text is over its length or has control characters, and `"code" "too-big"` when the data or the pictures are. The same work gives the same bytes. |
| `creation/open(bytes accepts)` | Reads a file's bytes (base64) and gives `{"ok" true}` with the keys of a work, `content`, `file` and `size`, or `{"ok" false "code" c "why" text}`. `accepts` is `{"games" [ids] "kinds" {kind newest-version}}`; a kind that takes pictures has `{"version" v "pictures" most "side" longest}` in place of the version (`side` is 512 when it isn't there). What it gives can be packed again. |
| `creation/from(opened)` | Gives the `from` of a work made out of others, from a vector of what `creation/open` gave. It lists a work once, and of more than 16 the first 15 and the last. |

A work has these keys. A wrong or missing one is the game's mistake and stops it with an error.

| Key | Default | Meaning |
| --- | --- | --- |
| `game` | required | The id of the game that the work is for, `<domain>/<name>`. |
| `kind` | required | What it is, named by the game: at most 32 of `a`-`z`, `0`-`9` and `-`, a letter first. |
| `version` | required | The version of the content, from 1 to 1,000,000. |
| `type` | required | What the data is written in: `"json"`, `"yaml"` or `"txt"`. |
| `data` | required | The content, as text. |
| `title` | none | At most 200 bytes of UTF-8. |
| `about` | none | At most 3,000 bytes. It may have line breaks. |
| `author` | none | How the player wants to be named, at most 100 bytes. |
| `license` | none | One SPDX id. Treat one that the game doesn't know as none. |
| `pictures` | none | At most 16, `{name {"bytes" base64}}`. A name is at most 32 of `a`-`z`, `0`-`9`, `-` and `_`, a letter or digit first. |
| `from` | none | At most 16 works, each `{"hash" h}` with a `title`, `author` and `license` if it has them. |

## The file

A creation is an [asset pack](plugins.md#asset-packs-kind-assets), so `gay pkg show` reads one too:

```text
creation-1.0.0/
  .gay/index.yaml     the list of files and their hashes
  plugin.yaml         the same three lines in every creation
  creation.yaml       what the work is
  data.json           the content: data.json, data.yaml or data.txt
  assets/             pictures (png), sounds (ogg) and models (glb), if any
```

`creation.yaml` has the keys of the table above except `type`, `data` and `pictures`, after `format: 1`:

```yaml
format: 1
game: "a.example/dots"
kind: "board"
version: 1
title: "Two dots"
license: "CC-BY-4.0"
from:
  - {hash: "sha256-kP5TFLow4fzfFLJZc8yfL9epLt5VzZBqqP+wG7EVRso=", title: "One dot", author: "Ann"}
```

- The file is at most 8,000,000 bytes, unpacks to at most 32,000,000, and holds at most 200 files. The data is
  at most 4,000,000 bytes, `creation.yaml` 32,000 and `.gay/index.yaml` 128,000.
- `data.yaml` may use aliases, but not so many that its data becomes much larger than its text.
- A picture is `assets/<name>.png`: 8 bits a channel, RGB or RGBA, not interlaced, with the chunks `IHDR`,
  `IDAT` and `IEND` alone and rows that fill it exactly. So there is no text, place or colour profile in one,
  also in a file that another tool wrote. It is at most 2048 pixels a side, there are at most 16, and
  together they have at most 8,388,608 pixels (32 MiB once decoded). The sizes are read before anything is
  unpacked.
- A file that isn't in the tree above is refused. `.gay/author.json` (at most 4,000 bytes) is kept for an
  author's signature: nothing reads it yet, and `creation/pack` never writes it.
- `creation.yaml` is read strictly: a key written twice, an anchor, an alias, a tag, a null, a number not in plain
  decimal digits and a value of the wrong type are refused. A key that the reader doesn't know is passed over.
- A file with a larger `format` answers `"newer"`.

## Limits

- It packs no sounds or models, and a game can't open a creation that brings them.
- It doesn't look at what a picture shows, and pixels can still hide a message.
- It keeps nothing: the game keeps the `.gay` files that a player imports.
- It doesn't prove who made a work.

## Tests

`crates/gay-formats/src/creation_tests.rs` checks the file's rules, `crates/gay-ys-host/tests/creation.rs` the
functions as a game calls them, and the `creation` fuzz target gives the reader broken files.
