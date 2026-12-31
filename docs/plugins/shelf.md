# shelf: game packages and cartridges for launchers

A gay-server plugin: a shelf of game packages and [cartridges](../cartridges.md), served as a
[gay-shelf/1](../shelf-format.md) shelf for launchers and shell games. An account uploads game
packages (`gay bundle --out FILE.gay`) and cartridges (`.gay` files the editor's cartridge tool
packs) with an API token from the [auth](auth.md) plugin; launchers and games read the shelf and
download with no account. `examples/server/cart-shelf` is an app on it, and
`examples/games/cartshell` plays what it serves. The code is in
[`plugins/shelf/`](../../plugins/shelf/).

```yaml
# app.yaml
requires: [shelf]          # loads auth, session and rate-limit too
limits:
  upload-mb: 32
```

```yaml
# main.ys
routes =: vec(concat(shelf/ROUTES my-routes))
middleware =:: [cors]      # games in a browser read the shelf from another origin
```

`cors` allows the `Range` and `If-Range` request headers and exposes `Content-Range`,
`Content-Length`, `Accept-Ranges` and `ETag` to the page. A browser that updates a game package by
downloading only the files that changed needs them to read part of `carts/<n>.gay`. It sends
`If-Range` only to its own origin, so a shelf served another way (a static host, a CDN, a proxy in
front) needs only `Access-Control-Allow-Headers: range` on the preflight and
`Access-Control-Expose-Headers: content-range` on the answers; without them a page on another
origin downloads each update whole. A desktop launcher is not bound by CORS.

The app gives accounts their tokens itself (`auth/sign-up`,
`auth/token-new`; cart-shelf has `POST /api/accounts` and `/api/tokens`, as
the registry app does).

## Routes

| Route | What it does |
|---|---|
| `GET /shelf.json` | the public shelf in gay-shelf/1: `{"format" "gay-shelf/1" "title" "updated" "games" [..]}`, newest first, 200 at most. Each entry has `kind` (`game` or `assets`), `name`, `url` (relative to the shelf, `carts/<n>.gay`), `hash` (pin it with `http` `"hash"`), `size`, `updated`, and what it knows of `id`, `category`, `title`, `about`, `author`, `signer`, `version`, `engine`, `requires`. `title` is the app's `SHELF_TITLE` env (list it under `env:` in app.yaml), or `Shelf` |
| `GET /carts/<n>.gay` | a file on the public shelf, cached for good (it never changes; a new upload is a new number, and the number of a deleted one is not given again). It answers `Range` requests (206, 416 past the end), which a game update uses: with `"from"` the engine fetches the zip's end and the files that changed, not the whole package ([Game packages](../prelude/http.md#game-packages)) |
| `GET /s/<code>/shelf.json`, `GET /s/<code>/carts/<id>.gay` | the same for a private shelf: only who knows the code sees it |
| `POST /api/carts` | upload a game package or a cartridge (the `.gay` as the body; token). `?shelf=new` puts it on a new private shelf, `?shelf=<code>` on one of yours, nothing on the public shelf. A game also takes `?category=game\|app\|tool` (default `game`) and `?author=<name>`. 201 `{"ok" true "id" "name" "kind" "title" "hash" "code" "url"}`: `id` is its number `<n>`, `url` from the server's top |
| `GET /api/carts` | your uploads (token): `{"games" [..]}`, shelf entries with their number `n` and private ones with their `code` |
| `PUT /api/releases` | keep a game's [release statement](../release-statements.md) (the `<name>.release.json` that `gay bundle --sign` writes, as the JSON body; token): its `id` must be a game this account uploaded, with the same signer, and its `seq` newer than the one kept (409 otherwise). 200 `{"ok" true "id" "seq" "url"}`. The shelf checks no signature (launchers do), so it keeps a statement per account: only that account's entries of the game then have `release`, and nobody else can replace it |
| `GET /carts/<n>.release.json`, `GET /s/<code>/carts/<n>.release.json` | the release statement of upload `<n>`'s game, as its owner signed it (`no-cache`), or 404 |
| `DELETE /api/carts/<n>` | delete one of yours (token): 204, or 404. Its file goes when no other upload has the same bytes |

Every upload is checked by the server (`package-check`): a `.gay` whose
files match its index, and either `kind: game` or `kind: assets` with a
`cart.yaml` of a format it reads (1) that names a scene in the cartridge
(`scenes/<scene>.yaml`). A game's title, about, version and engine come
from its index's `game:` preview, its `id` and `signer` from its signature
(the shelf lists the signer as a hint; the engine checks the signature
itself when it downloads the package). A cartridge's title, author and
description come from `cart.yaml` (the title is the scene's name without
one). 50 uploads a day per account.

## Options

A middleware around `shelf/with` gives the shelf options, by a function of the request. Without one it has the
defaults.

```yaml
routes =: vec(concat(routes-at('/games' shelf/ROUTES) my-routes))
middleware =:: [cors, games]

defn games(next): shelf/with(next shelf-options)
defn shelf-options(req):: {at: /games, authors: true, account-mb: 200, total-mb: 1000}
```

| Option | Default | Meaning |
|---|---|---|
| `'at'` | `''` | Where [`routes-at`](../server.md#routes) put the routes, so the `url` in an answer to an upload is right. A launcher then has the shelf at `https://host/games`. |
| `'authors'` | false | True lets only the accounts that the operator made authors upload. Everyone still reads and downloads. |
| `'account-mb'` | 500 | The size of all uploads of an account together. Past it an upload is a 507. With nil there is no limit. |
| `'total-mb'` | 10000 | The size of all files on the shelf together; the same bytes uploaded twice count once. With nil there is no limit. |

## Authors

A server that also has players' accounts wants its games from people the operator knows. With `'authors'` on,
`shelf/SCREENS` gives the operator's page ([admin](admin.md)) two screens:

- **Games** has every upload with its author, size and signature, and takes one down.
- **Authors** adds an author by a name. That makes an account of its own with one API token, which the page shows
  once: send it to them. It replaces a lost token, stops an author's uploads and allows them again, and deletes an
  author with all their games.

An author uploads with the token, from the editor's cartridge tool or a command line:

```bash
gay bundle my-game --out my-game.gay --sign
curl -H "authorization: Bearer $TOKEN" --data-binary @my-game.gay -H "content-type: application/octet-stream" https://host/games/api/carts
curl -X PUT -H "authorization: Bearer $TOKEN" -H "content-type: application/json" --data-binary @my-game.release.json https://host/games/api/releases
```

A stopped author's games stay, and the author can still take them down. Whoever finds a token can take down that
author's games and put up others under that name, but can't make an update of a signed game that players accept,
because that takes the key of the author's domain.

## Deleting an account

`shelf/forget(account)` deletes what an account has on the shelf, and its files when no other account has the
same ones. Call it before you delete the account: the rows go with the account by themselves, the files don't.
It asks, and gives nil, or `{"error" text}` when it is to be called again.

## Private shelves

A private shelf is its address, `<server>/s/<code>` (a code of 16 hex
digits), so a shell plays it like any shelf: `gay run examples/games/cartshell
--server carts=https://host/s/<code>`. For a cartridge made for one player
(a letter, say), upload it with `?shelf=new` and give them that address. The
shelf lasts while it has cartridges on it.

## Tables

`shelf_carts` (`plugins/shelf/migrations`): each upload with its account,
kind, name, title, author, description, scene (`''` for a game), size,
hash, private code, the blob it is kept in (`carts/<sha256>.gay`), and for
a game its category, id, version, engine, requires and signer.
`shelf_releases`: the newest release statement per account and game id, with its `seq`.
`shelf_authors`: the accounts that may upload where `'authors'` is on, and when one was stopped.

## Limits

- A file is read whole before the server looks at the token, so `limits.upload-mb` is what anybody can send.
- The shelf has no page for people to browse; its list is for launchers.
- The shelf doesn't check signatures. Launchers do.

## Tests

`gay-server test plugins/shelf/test-app --db` tries the options, and `tests/server/cart-shelf.e2e.ys` and
`tests/server/shelf-authors.e2e.ys` upload, list and delete on gay-server and as a Worker.
