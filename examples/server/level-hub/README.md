# Level hub on gay-server

A site where players share levels for a game, and the game fetches them: the
example for the [auth package](../../../docs/plugins/auth.md) (accounts with a
password or GitHub, linking, API tokens, link codes), with
[session](../../../docs/plugins/session.md) and
[rate-limit](../../../docs/plugins/rate-limit.md) under it. Pages are
server-rendered with the [html package](../../../docs/plugins/html.md); htmx
posts the upload form when it loads, and every form works without it.

```bash
cargo build --release -p gay-server
target/release/gay-server test examples/server/level-hub --db   # test/level-hub.yaml
NODE_PATH=$(npm root -g) node tests/server/level-hub.e2e.mjs  # a browser, the fake GitHub, both targets
```

## Running it with the fake GitHub

```bash
FAKE_CLIENT_ID=cid FAKE_CLIENT_SECRET=sec \
  target/release/gay-server run plugins/auth/fake-github --port 9771 &
GITHUB_BASE=http://127.0.0.1:9771 GITHUB_API=http://127.0.0.1:9771 \
GITHUB_CLIENT_ID=cid GITHUB_CLIENT_SECRET=sec PUBLIC_URL=http://127.0.0.1:8787 \
  target/release/gay-server dev examples/server/level-hub --fetch-also 127.0.0.1:9771
```

Then open http://127.0.0.1:8787/. "Sign in with GitHub" shows the fake's page,
where you pick a user. Use `127.0.0.1` in the browser too: `PUBLIC_URL` is the
callback's address, and the state cookie is only sent back to the host that set it.

## Pages and API

| | |
|---|---|
| `/`, `/levels/:id`, `/players/:name` | the newest levels, one level, a player's levels |
| `/new` | upload a level (signed in; 30 a day per account) |
| `/levels/:id/picture` | a level's screenshot; its owner uploads one on the level's page |
| `/sign-up`, `/sign-in`, `POST /sign-out` | a name and password (or "Sign in with GitHub") |
| `/settings` | ways in (password, GitHub: link, unlink), API tokens, a link code for a game |
| `GET /api/levels`, `GET /api/levels/:id` | levels as JSON, for anyone |
| `POST /api/levels`, `DELETE /api/levels/:id` | with `Authorization: Bearer <token>` |
| `PUT /api/levels/:id/picture` | the file as the body, with the owner's token: `{"picture" path}` |
| `POST /api/link` `{"code" "K7QX2M"}` | a game's link code for a token: `{"ok" true "token" t "account" a}` |
| `GET /api/me` | the token's account |

A level is `{"name" "width" "height" "tiles"}`: `height` rows of `width` numbers
0 to 9, 64 KB at most. `GET` adds `"id"`, `"owner"` and `"picture"`, the screenshot's path (nil
when there is none).

A screenshot is a PNG, JPEG or WebP file of 2 MB at most (`limits.upload-mb` in app.yaml), told
by its first bytes. A game sends the PNG it saved:

```bash
curl -T shot.png -H "authorization: Bearer $TOKEN" http://127.0.0.1:8787/api/levels/1/picture
```

Files are blobs ([docs/server.md](../../../docs/server.md#files-blobs)): a folder beside the
database on gay-server, an R2 bucket on Workers.

## Signing in with the real GitHub

1. On GitHub: Settings > Developer settings > OAuth Apps > New OAuth App.
   - Homepage URL: the site's address, e.g. `https://levels.example.com`
     (`http://127.0.0.1:8787` for a local try).
   - Authorization callback URL: that address + `/auth/github/callback`.
2. Make a client secret on the app's page. Keep it secret: it goes only into the
   server's environment.
3. Run level-hub with the real values, and no `GITHUB_BASE`/`GITHUB_API` (they
   default to github.com and api.github.com, which `app.yaml` `fetch:` allows):

   ```bash
   GITHUB_CLIENT_ID=Ov23li... GITHUB_CLIENT_SECRET=... PUBLIC_URL=http://127.0.0.1:8787 \
     target/release/gay-server dev examples/server/level-hub
   ```

   On Cloudflare Workers:

   ```bash
   target/release/gay-server build examples/server/level-hub --target workers
   cd examples/server/level-hub/dist
   npx wrangler d1 create level-hub          # put its id in wrangler.toml
   npx wrangler r2 bucket create level-hub-blobs
   npx wrangler secret put GITHUB_CLIENT_ID
   npx wrangler secret put GITHUB_CLIENT_SECRET
   npx wrangler secret put PUBLIC_URL        # https://<your worker>.workers.dev
   npx wrangler deploy
   ```

   One OAuth App has one callback URL, so make one for local tries and one for the
   deployed site.
4. Sign in with GitHub, link it from Settings to a password account, and sign in
   with either.

With `PUBLIC_URL` on https, the session cookie is `__Host-sid` and `Secure`.
