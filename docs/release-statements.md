# Release statements

A release statement is a game owner's signed list of the game's versions: which there are, where
to download each, what each wants from its sandbox, and which are taken back. A launcher or a hub
that runs other people's worlds reads it to learn that a newer version exists, and the signature
tells it that the owner, not a shelf or a mirror in between, said so. `gay bundle --sign` writes
one beside every signed [game package](sharing.md#game-packages).

```bash
gay bundle examples/games/farm --out dist/farm-1.3.0.gay --sign
# packed the game farm into dist/farm-1.3.0.gay (41 files, signed, hash sha256-...)
# wrote its release statement to dist/farm.release.json
#   (publish it as https://bogay.dev/.well-known/gay/farm.json)
```

```yaml
# The launcher asks for it, and gets it checked.
fx(s {"http" "get" "id" "farm-news" "url" "https://bogay.dev/.well-known/gay/farm.json"
      "as" "release" "game" "bogay.dev/farm"})
```

## Writing one

`gay bundle --sign` writes `<name>.release.json` in the folder of `--out` (`<name>` is the last
part of the game's `id`). When the file is already there and is the same game's, the new version
joins the versions it lists, so the file grows as you bundle each release into the same folder.
Bundling a version again replaces its entry; when the package is the same one, the entry keeps
what it said (`migrates-from`, `yanked`, `published`). Each time, the statement is signed again
with the key of the `id`'s domain (the key `--sign` uses), with a `seq` later than the one before.

Two flags of `gay bundle` go into it, and need `--sign`:

| Option | Meaning |
|---|---|
| `--migrates-from V` | This version takes over the state of a running `V` or later: a hub may swap it in while the world plays, instead of at the next entry. |
| `--yank V` | Marks version `V` as taken back. A launcher doesn't offer a yanked version, and moves a player off it. `V` must be one the statement lists. |

A statement may be used for 30 days after it is signed (`expires`), so a mirror can't hand out an
old one for long. Bundle the newest version again (with the same `--out`) to sign it anew before
then.

## Publishing one

1. Put `<name>.release.json` where launchers look: at
   `https://<domain>/.well-known/gay/<name>.json` on the owner's own domain, the one its `id`
   names.
2. Put the packages where its `urls` say. Each `urls` entry is the package's file name, relative
   to the statement's own address, so the packages go beside it.
3. On a shelf of the gay-server [shelf plugin](plugins/shelf.md), upload the package
   (`POST /api/carts`) and then the statement (`PUT /api/releases` with the file as the JSON
   body, and your API token). The shelf's entry for the game then names it as `release`
   ([gay-shelf/1](shelf-format.md#an-entry)), and serves it beside the package
   (`carts/<n>.release.json`).
   A launcher that found the statement on a shelf downloads a version from the shelf's entry with
   the same `hash`, since the statement's relative `urls` point beside the owner's copy.

A shelf passes the statement on as it is: it can't change a byte of it without breaking the
signature, and it can't hide a newer one behind an older one from a player who has seen the newer
one (see [Checking one](#checking-one)).

## Checking one

`http` with `"as" "release"` (a GET) downloads a statement and checks it before the game sees it.
`"game"` names the game it must be about; without it, any game's statement is taken.

1. The file must be `gay-release/1`, the statement must name a game `id` and its owner
   `did:web:<domain>` of that `id`'s domain, and the key must be one of that owner's.
2. The statement must not have expired, nor be signed more than a day in the future (`seq`): a wrong
   clock or a stolen key could otherwise make every later statement look old.
3. The signature must match the key the game was first signed with on this machine (kept in the
   game's storage, as for its saves: [Sandboxed runs](sharing.md#sandboxed-runs)). Before any
   version of the game ran here, it must match a key the owner's DID document
   (`https://<domain>/.well-known/did.json`) lists, fetched then.
4. Its `seq` must not be older than the last one seen here for that game, and a statement with the
   same `seq` as the last one must be the same statement. The last one is kept in the game's
   storage (`release.json`).

The answer is `{"ok" true "status" 200 "release" statement "signer" {"did" "key" "pinned"} "now"
t}`: `release` is the statement below as data, `pinned` true when it was checked with the key kept
on this machine, and `now` the time it was checked (Unix seconds), which a game has no other way to
read: the [world-update](plugins/world-update.md) plugin counts its wait with it. A replay gets the
same answer from its input. Otherwise it is `{"ok" false "status" s "error" "http: the release statement: ..."}`
saying which check failed. A response that isn't 2xx is answered as for any `http` request.

## The statement

The file is JSON with the statement as text, so that the signature is over exact bytes:

```json
{
  "format": "gay-release/1",
  "statement": "{\"id\":\"bogay.dev/farm\",\"did\":\"did:web:bogay.dev\",\"seq\":1798000000, ...}",
  "key": "did:web:bogay.dev#gay-1",
  "sig": "base64url Ed25519 signature"
}
```

The signature is over `gay-release 1\n` followed by the bytes of `statement`. The statement:

```json
{
  "id": "bogay.dev/farm",
  "did": "did:web:bogay.dev",
  "seq": 1798000000,
  "expires": 1800592000,
  "releases": [{
    "version": "1.3.0",
    "hash": "sha256-...",
    "urls": ["farm-1.3.0.gay"],
    "published": 1798000000,
    "wants": {"http": ["api.example.com"], "net": true, "relay": ["wss://relay.example.org"]},
    "migrates-from": "1.2.0"
  }, {
    "version": "1.2.1",
    "hash": "sha256-...",
    "urls": ["farm-1.2.1.gay"],
    "published": 1797000000,
    "yanked": true
  }]
}
```

## Keys

| Key | Default | Meaning |
|---|---|---|
| `id` | required | The game's id, `<domain>/<name>`. |
| `did` | required | Its owner, `did:web:<domain>` of the id's domain. |
| `seq` | required | When it was signed, in Unix seconds: a later statement has a larger one. |
| `expires` | required | Until when it may be used, in Unix seconds. `gay bundle` makes it `seq` plus 30 days. |
| `releases` | required | The versions, newest first. |
| `releases[].version` | required | The version, as the game's `config()` says it. |
| `releases[].hash` | required unless yanked | The package's hash (`sha256-...`): download it with `"hash"` so that nothing else is taken. |
| `releases[].urls` | | Where the package is: absolute, or relative to the statement's address. |
| `releases[].published` | | When it was bundled, in Unix seconds. |
| `releases[].wants` | | What the version asks its sandbox for: `http` hosts, `net`, the `relay` it plays through, and the `shared` state keys it asks its hub to write (its `config()`'s `package: shared`). Signed, unlike the package index's preview, so a launcher can ask the player before more is wanted than before. |
| `releases[].migrates-from` | | The oldest version whose running state this one takes over. |
| `releases[].previous` | | The hash of the version it replaces, for an update that fetches only the changed files ([Game packages](prelude/http.md#game-packages)). |
| `releases[].yanked` | `false` | The owner took it back. |

A reader ignores keys it doesn't know. Times are Unix seconds, not dates, so that a reader compares
them without a date parser.

## In the browser

`"as" "release"` answers `{"ok" false ... "error"}` in the browser for now: the statement isn't
checked there, so it isn't given to the game. Read it with a plain `http` GET to show it, and don't
act on it.

## Limits

- A statement is at most 256 KiB.
- did:web has no key history: a domain that changes its key can't sign for a game whose first key
  is kept on players' machines (the same rule as for its packages).
- The engine checks statements; it doesn't act on them. Polling shelves, asking the player and
  swapping versions are the hub's, in YS.

## Tests

- `cargo test -p gay-formats --features archive release` reads and checks statements.
- `cargo test -p gay-packages release` checks them against a kept key and keeps `seq`;
  `bundle::tests::game_packages` writes them.
- `scripts/world-trial-test.sh` (in `cargo xtask check --full`) reads one with `http` in a hub
  and refuses an older one.
- `tests/server/cart-shelf.e2e.ys` uploads statements to a shelf.
