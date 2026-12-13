# examples/server/cart-shelf

A shelf of [cartridges](../../../docs/cartridges.md) for shell games
([docs/plugins/shelf.md](../../../docs/plugins/shelf.md)): the shelf package's
routes, plus a way to get an API token. `games/cartshell` plays what it serves.

```bash
target/release/gay-server dev examples/server/cart-shelf          # http://127.0.0.1:8787
curl -X POST localhost:8787/api/accounts -H 'content-type: application/json' \
  -d '{"name": "bo", "password": "correct horse"}'        # {"ok": true, "token": "gh_..."}
curl -X POST localhost:8787/api/carts -H 'authorization: Bearer gh_...' \
  --data-binary @games/maze/carts/level.gay               # gay edit games/maze --cmd '[{cmd: cart-pack, scene: level}]'
gay run games/cartshell --server carts=http://127.0.0.1:8787
```

`POST /api/carts?shelf=new` puts a cartridge on a new private shelf and answers its
`code`; `--server carts=http://127.0.0.1:8787/s/<code>` plays that shelf.

On Cloudflare Workers: `gay-server build examples/server/cart-shelf --target workers`,
make the D1 database and the R2 bucket the generated `wrangler.toml` names
(`npx wrangler d1 create cart-shelf`, `npx wrangler r2 bucket create cart-shelf-blobs`), then
`npx wrangler deploy` ([docs/server.md](../../../docs/server.md#on-cloudflare-workers)).
Point the shell at it with `--server carts=https://cart-shelf.<you>.workers.dev`; the
shell's `config()` must let that host through (`servers:` or `http:`).

Tests: `gay-server test examples/server/cart-shelf --db` (no token needed), and
`node tests/server/cart-shelf.e2e.mjs`, which uploads, lists, downloads and deletes on
gay-server and (with wrangler) wrangler dev.
