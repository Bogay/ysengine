# shelf (`plugins/shelf/`)

A gay-server package: a shelf of [cartridges](../cartridges.md) that shell
games list and play. An account uploads cartridges (`.gay` files the
editor's cartridge tool packs) with an API token from the
[auth](auth.md) package; games read the shelf and download cartridges with
no account. `examples/server/cart-shelf` is an app on it, and
`games/cartshell` plays what it serves.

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

The app gives accounts their tokens itself (`auth-sign-up`,
`auth-token-new`; cart-shelf has `POST /api/accounts` and `/api/tokens`, as
the registry app does).

## Routes

| Route | What it does |
|---|---|
| `GET /shelf.json` | the public shelf: `{"carts" [{"id" "name" "title" "author" "description" "scene" "size" "hash" "url" "created"}]}`, newest first, 200 at most. `url` is relative to the shelf (`carts/<id>.gay`), `name` the pack name to load it by, `hash` its files' hash (pin it with `http` `"hash"`) |
| `GET /carts/<id>.gay` | a cartridge on the public shelf, cached for good (a cartridge never changes; a new upload is a new id) |
| `GET /s/<code>/shelf.json`, `GET /s/<code>/carts/<id>.gay` | the same for a private shelf: only who knows the code sees it |
| `POST /api/carts` | upload a cartridge (the `.gay` as the body; token). `?shelf=new` puts it on a new private shelf, `?shelf=<code>` on one of yours, nothing on the public shelf. 201 `{"ok" true "id" "name" "title" "hash" "code" "url"}`, `url` from the server's top |
| `GET /api/carts` | your cartridges, private ones with their `code` (token) |
| `DELETE /api/carts/<id>` | delete one of yours (token): 204, or 404. Its file goes when no other cartridge has the same bytes |

Every upload is checked by the server (`package-check`): a `.gay` whose
files match its index, `kind: assets`, and a `cart.yaml` of a format it
reads (1) that names a scene in the cartridge (`scenes/<scene>.yaml`). The
title, author and description come from `cart.yaml` (the title is the
scene's name without one). 50 uploads a day per account.

## Private shelves

A private shelf is its address, `<server>/s/<code>` (a code of 16 hex
digits), so a shell plays it like any shelf: `gay run games/cartshell
--server carts=https://host/s/<code>`. For a cartridge made for one player
(a letter, say), upload it with `?shelf=new` and give them that address. The
shelf lasts while it has cartridges on it.

## Tables

`shelf_carts` (`plugins/shelf/migrations`): each cartridge with its
account, name, title, author, description, scene, size, hash, private code
and the blob it is kept in (`carts/<sha256>.gay`).
