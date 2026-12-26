# examples/server/cart-shelf

A shelf of game packages and [cartridges](../../../docs/cartridges.md) for launchers and shell games
([docs/plugins/shelf.md](../../../docs/plugins/shelf.md)): the shelf plugin's
routes, plus a way to get an API token. `examples/games/cartshell` plays what it serves.

```bash
target/release/gay-server dev examples/server/cart-shelf          # http://127.0.0.1:8787
curl -X POST localhost:8787/api/accounts -H 'content-type: application/json' \
  -d '{"name": "bo", "password": "correct horse"}'        # {"ok": true, "token": "gh_..."}
curl -X POST localhost:8787/api/carts -H 'authorization: Bearer gh_...' \
  --data-binary @examples/games/maze/carts/level.gay               # gay edit examples/games/maze --cmd '[{cmd: cart-pack, scene: level}]'
gay run examples/games/cartshell --server carts=http://127.0.0.1:8787
```

Whole games go on the same shelf: `gay bundle examples/games/pong --out pong.gay [--sign]`, then
`curl -X POST 'localhost:8787/api/carts?category=game&author=Bo' ... --data-binary @pong.gay`.
`/shelf.json` lists both in [gay-shelf/1](../../../docs/shelf-format.md): a launcher
shows the games, the shell plays the cartridges. Set `SHELF_TITLE` in the app's env to
name the shelf.

`POST /api/carts?shelf=new` puts a cartridge on a new private shelf and answers its
`code`; `--server carts=http://127.0.0.1:8787/s/<code>` plays that shelf.

On Cloudflare Workers: `gay-server build examples/server/cart-shelf --target workers`,
make the D1 database and the R2 bucket the generated `wrangler.toml` names
(`npx wrangler d1 create cart-shelf`, `npx wrangler r2 bucket create cart-shelf-blobs`), then
`npx wrangler deploy` ([docs/server.md](../../../docs/server.md#on-cloudflare-workers)).
Point the shell at it with `--server carts=https://cart-shelf.<you>.workers.dev`; the
shell's `config()` must let that host through (`servers:` or `hosts:` in `http`).

Tests: `gay-server test examples/server/cart-shelf --db` (no token needed), and
`target/release/gay script tests/server/cart-shelf.e2e.ys`, which uploads, lists, downloads
and deletes on gay-server and (with wrangler) wrangler dev.
