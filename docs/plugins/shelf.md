# shelf: game packages and cartridges for launchers

A gay-server package: a shelf of game packages and [cartridges](../cartridges.md), served as a
[gay-shelf/1](../shelf-format.md) shelf for launchers and shell games. An account uploads game
packages (`gay bundle --out FILE.gay`) and cartridges (`.gay` files the editor's cartridge tool
packs) with an API token from the [auth](auth.md) package; launchers and games read the shelf and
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
routes =: vec(concat(SHELF-ROUTES my-routes))
middleware =:: [cors]      # games in a browser read the shelf from another origin
```

`cors` allows the `Range` and `If-Range` request headers and exposes `Content-Range`,
`Content-Length`, `Accept-Ranges` and `ETag` to the page. A browser that updates a game package by
downloading only the files that changed needs them to read part of `carts/<n>.gay`. It sends
`If-Range` only to its own origin, so a shelf served another way (a static host, a CDN, a proxy in
front) needs only `Access-Control-Allow-Headers: range` on the preflight and
`Access-Control-Expose-Headers: content-range` on the answers; without them a page on another
origin downloads each update whole. A desktop launcher is not bound by CORS.

The app gives accounts their tokens itself (`auth-sign-up`,
`auth-token-new`; cart-shelf has `POST /api/accounts` and `/api/tokens`, as
the registry app does).

## Routes

| Route | What it does |
|---|---|
| `GET /shelf.json` | the public shelf in gay-shelf/1: `{"format" "gay-shelf/1" "title" "updated" "games" [..]}`, newest first, 200 at most. Each entry has `kind` (`game` or `assets`), `name`, `url` (relative to the shelf, `carts/<n>.gay`), `hash` (pin it with `http` `"hash"`), `size`, `updated`, and what it knows of `id`, `category`, `title`, `about`, `author`, `signer`, `version`, `engine`, `requires`. `title` is the app's `SHELF_TITLE` env (list it under `env:` in app.yaml), or `Shelf` |
| `GET /carts/<n>.gay` | a file on the public shelf, cached for good (it never changes; a new upload is a new number). It answers `Range` requests (206, 416 past the end), which a game update uses: with `"from"` the engine fetches the zip's end and the files that changed, not the whole package ([Game packages](../prelude/http.md#game-packages)) |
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
