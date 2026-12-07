# backend/registry

A package registry for `gay-engine pkg` ([docs/packages/registry.md](../../docs/packages/registry.md)):
the registry package's routes, plus a way to get an API token.

```bash
target/release/gay-server dev backend/registry            # http://127.0.0.1:8787
curl -X POST localhost:8787/api/accounts -H 'content-type: application/json' \
  -d '{"name": "ann", "password": "correct horse"}'        # {"ok": true, "token": "gh_..."}
echo gh_... | gay-engine pkg login http://127.0.0.1:8787
gay-engine pkg publish packages/trail --registry http://127.0.0.1:8787
gay-engine pkg add games/mygame reg:trail@^1 --registry http://127.0.0.1:8787
```

`POST /api/tokens` with the same name and password (and a `label`) gives another token.
`gay-engine pkg` takes `http://` only for 127.0.0.1 and localhost: put the registry behind
https anywhere else.

On Cloudflare Workers: `gay-server build backend/registry --target workers`, make the D1
database and the R2 bucket the generated `wrangler.toml` names, then `wrangler deploy`
([docs/cloudflare.md](../../docs/cloudflare.md)).

Tests: `gay-server test backend/registry --db` (no token needed), and
`node backend/registry/e2e.mjs`, which publishes, searches, adds, yanks and updates with
`gay-engine pkg` against gay-server and wrangler dev.
