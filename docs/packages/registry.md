# registry (gay-server package)

A package registry for `gay-engine pkg`: what `pkg search`, `pkg add reg:`,
`pkg update` and `pkg publish` talk to ([docs/plugins.md](../plugins.md#registries)).
It runs on gay-server and on Cloudflare Workers. `backend/registry` is a whole app
built on it.

```yaml
# app.yaml
requires: [registry]          # loads auth, session and rate-limit too
db: .data/registry.sqlite
blobs: .data/blobs            # the .gay files (an R2 bucket bound as BLOBS on Workers)
```

```yaml
# main.ys
routes =: vec(concat(REGISTRY-ROUTES MY-ROUTES))
```

`REGISTRY-ROUTES` are:

| Route | What |
|---|---|
| `GET /index/<name>.json` | `{"name" "description" "versions" [{"version" "file" "hash" "requires" "engine" "yanked"}]}`, oldest first |
| `GET /search?q=words` | `{"packages" [{"name" "version" "description"}]}`: names or descriptions that hold the words, with the newest version that isn't yanked; 50 at most |
| `GET /files/<name>/<version>.gay` | the file, `cache-control: public, max-age=31536000, immutable` (a version never changes) |
| `PUT /packages/<name>` | publish: the `.gay` as the body, an API token (`need-token`). 201 `{"ok" true "name" "version" "hash"}` |
| `POST /packages/<name>/<version>/yank` | an owner yanks a version; `{"yanked": false}` puts it back |
| `GET /packages/<name>/owners` | `{"owners" [account names]}` |
| `POST /packages/<name>/owners` | an owner adds one: `{"name": "bob"}` |

The accounts and API tokens are the [auth](auth.md) package's: the app decides how
people get a token (`backend/registry` has `POST /api/accounts` and `POST /api/tokens`;
a site could show one on a settings page, as `backend/level-hub` does).

## Publishing

The server checks the file itself before it keeps it, with `package-check(handle)`
([docs/server.md](../server.md), "Files: blobs"), the same checks `gay-engine pkg`
makes: a `.gay` with its index, every file's hash, a `plugin.yaml` with a valid name and
a whole version (`1.2.0`), and a valid manifest. Then:

- the package's name must be the one in the path, and `x-gay-version` and `x-gay-hash`,
  when sent, must match it (400);
- the first account to publish a name owns it; others get a 403 until an owner adds them;
- names are one whatever their case: with `trail` published, `Trail` is a 409;
- each version is published once (409). Publish a new version instead; yank a bad one.

The file is kept under its sha256 (`packages/<sha256>.gay`), so a refused publish never
replaces a file that is already there. A yanked version stays in the index, marked, so a
game's lock still installs it; `pkg add` and `pkg update` skip it.

## Tables

`registry_packages` (name, description, created), `registry_owners` (name, account) and
`registry_versions` (name, version, hash, size, requires, engine, yanked, account,
published, blob), from `packages/registry/migrations`.
