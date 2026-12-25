# examples/server/registry

A package registry for `gay pkg` ([docs/plugins/registry.md](../../../docs/plugins/registry.md)):
the registry package's routes, plus a way to get an API token.

```bash
target/release/gay-server dev examples/server/registry            # http://127.0.0.1:8787
curl -X POST localhost:8787/api/accounts -H 'content-type: application/json' \
  -d '{"name": "ann", "password": "correct horse"}'        # {"ok": true, "token": "gh_..."}
echo gh_... | gay pkg login http://127.0.0.1:8787
gay pkg publish plugins/trail --registry http://127.0.0.1:8787    # plugin.yaml id: you.dev/trail, signed with your key
gay pkg add examples/games/mygame reg:you.dev/trail@^1 --registry http://127.0.0.1:8787
```

`POST /api/tokens` with the same name and password (and a `label`) gives another token.
`gay pkg` takes `http://` only for 127.0.0.1 and localhost: put the registry behind
https anywhere else. Each publish is checked against the owner's
`https://<domain>/.well-known/did.json` (`gay pkg key show <domain>` prints it), so
the app's `fetch:` has `did:web`; `DID_WEB` in its env names another server to ask
(tests/server/registry.e2e.ys runs one).

On Cloudflare Workers: `gay-server build examples/server/registry --target workers`, make the D1
database and the R2 bucket the generated `wrangler.toml` names, then `wrangler deploy`
([docs/cloudflare.md](../../../docs/cloudflare.md)).

Tests: `gay-server test examples/server/registry --db` (no token needed), and
`target/release/gay script tests/server/registry.e2e.ys`, which publishes, searches, adds,
yanks and updates with `gay pkg` against gay-server and wrangler dev.
