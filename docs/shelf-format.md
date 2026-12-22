# Shelf format: gay-shelf/1

A shelf is a list of game packages and cartridges a launcher (or a shell game such as
`examples/games/cartshell`) can browse, download and run: one JSON file, served from anywhere (the
[shelf](plugins/shelf.md) gay-server package, a static file host, a server of your own). Any
launcher can read any shelf in this format, so there is no central store: a player adds the shelf
addresses they trust.

```json
{
  "format": "gay-shelf/1",
  "title": "Bogay's games",
  "updated": "2026-12-15T09:00:00Z",
  "includes": ["https://friend.example/shelf.json"],
  "games": [{
    "id": "bogay.dev/fernreach",
    "name": "fernreach",
    "kind": "game",
    "category": "game",
    "title": "Fernreach",
    "about": "A sentence or two.",
    "author": "Bogay",
    "signer": "did:web:bogay.dev",
    "version": "1.2.0",
    "runtime": "gay",
    "engine": "0.5",
    "forked-from": "bogay.dev/x",
    "requires": ["http", "net"],
    "url": "examples/games/fernreach-1.2.0.gay",
    "hash": "sha256-...",
    "size": 4812345,
    "cover": "covers/fernreach.png",
    "updated": "2026-12-15"
  }]
}
```

## The shelf

| Key | | Meaning |
|---|---|---|
| `format` | required | `gay-shelf/1`. A reader refuses a major version it doesn't know (`gay-shelf/2`), and reads any `gay-shelf/1.x`. |
| `title` | | The shelf's name, to show. |
| `updated` | | When it last changed: an RFC 3339 time (or a date, `2026-12-15`). |
| `includes` | | Other shelves' addresses (absolute, or relative to this one) whose entries belong on this one too: a curated shelf, a mirror. See [Including shelves](#including-shelves). |
| `games` | required | The entries, below. |

## An entry

| Key | | Meaning |
|---|---|---|
| `url` | required | Where the `.gay` is: absolute, or relative to the shelf's own address. |
| `kind` | required | `game`: a whole game package (`gay bundle --out FILE.gay`), which a launcher downloads with `http` `"as" "pack" "game" true` and runs with `launch`. `assets`: a [cartridge](cartridges.md) or other asset pack (`"as" "pack"`). A reader skips kinds it doesn't know. |
| `name` | required | The package's name (its index's `name`): the `pack://<name>/` it is used by. |
| `id` | | The game's full name, `<domain>/<name>`: what its signature signs, and how a launcher tells a new version of a game from another game. Cartridges may have none. |
| `hash` | | The package's files' hash (`sha256-...`, what `gay bundle` and `gay pkg show` print). A launcher pins the download to it (`"hash"`), so a changed file is refused. |
| `size` | | The `.gay`'s size in bytes, for a progress bar before the download says. |
| `category` | | `game`, `app` or `tool`: only for a launcher to sort and filter by. |
| `title`, `about`, `author` | | Text to show. |
| `signer` | | The DID the shelf says signed it (`did:web:bogay.dev`). Only a hint: the engine checks the signature itself when it downloads the package, and that verdict is the one to go by. |
| `version` | | The game's version, `1.2.0`. |
| `runtime` | | The engine it runs on: `gay` (GAY Engine, the default when left out). A fork of the engine that runs games GAY Engine can't names its own; a reader skips runtimes it doesn't know. |
| `engine` | | The oldest engine version it runs on, compared only within the same `runtime`. |
| `requires` | | What its `config()` `requires:`, as a preview. |
| `forked-from` | | The `id` of the game it was forked from: only to show. |
| `cover` | | A picture to show (PNG or JPEG), absolute or relative to the shelf. |
| `updated` | | When this entry last changed: an RFC 3339 time or a date. |
| `release` | | Where the game's [release statement](release-statements.md) is: absolute, or relative to the shelf. Its owner signed it, so a launcher learns of newer versions (and yanked ones) from it without trusting the shelf. |
| `previous` | | The `hash` of the version this one replaces. A launcher that has that version kept can pass it as `"from"` in `http` `"as" "pack" "game" true`, and the engine then downloads only the files that changed ([Game packages](prelude/http.md#game-packages)). A hint: nothing checks it, and a launcher may pass any kept hash of the same game. |

Everything in a shelf is a preview, written by whoever serves it. What a launcher can rely on is
the package's hash (the files are the ones listed), the signature the engine verified when it
downloaded it, and the [sandbox](sharing.md#sandboxed-runs) it runs in, which enforces limits
whatever the game or the shelf says.

## Including shelves

A shelf's `includes` lists other shelves whose entries a reader shows with its own. Since the hash
and the engine's signature check travel with each entry, an entry copied from another shelf is as
safe as the original. A reader:

- shows one entry per game, by its `id` and verified signer (or its hash, without an id): the same
  game on two shelves shows once;
- follows `includes` at most a few levels deep (3 is a good limit) and never visits a shelf twice,
  so a loop ends.

## Changing the format

- A reader ignores keys it doesn't know, so new optional keys keep `gay-shelf/1`.
- A shelf's own keys start with `x-` (`x-price`) or a domain and a slash (`bogay.dev/rating`), so
  they never clash with a later standard key.
- A change that an old reader would misread (a key's meaning changes, a key becomes required) is a
  new major version, `gay-shelf/2`.
- A fork of the engine whose shelves GAY Engine launchers shouldn't read uses a format of its own
  (`myfork-shelf/1`). A fork that runs the same packages keeps `gay-shelf/1` and sets `runtime` on
  the entries only it runs. A forked game is published under the forker's `id`, so its signature
  and its players' saves stay apart from the original's.
