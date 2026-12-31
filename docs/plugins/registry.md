# registry: a package registry for gay pkg

A package registry for `gay pkg`: what `pkg search`, `pkg add reg:`,
`pkg update` and `pkg publish` talk to ([docs/plugins.md](../plugins.md#registries)).
It runs on gay-server and on Cloudflare Workers. `examples/server/registry` is a whole app
built on it. The code is in [`plugins/registry/`](../../plugins/registry/).

```yaml
# app.yaml
requires: [registry]          # loads auth, session and rate-limit too
db: .data/registry.sqlite
blobs: .data/blobs            # the .gay files (an R2 bucket bound as BLOBS on Workers)
fetch: [did:web]              # owners' DID documents, to check signatures
env: [DID_WEB]                # optional: another server to ask, as <it>/<domain>/did.json (tests)
```

```yaml
# main.ys
routes =: vec(concat(registry/ROUTES MY-ROUTES))
```

`registry/ROUTES` are:

| Route | What |
|---|---|
| `GET /index/<owner>/<name>.json` | `{"name" "description" "versions" [{"version" "file" "hash" "requires" "engine" "yanked"}]}`, oldest first; `name` is the full id |
| `GET /search?q=words` | `{"packages" [{"name" "version" "description"}]}`: ids or descriptions that hold the words, with the newest version that isn't yanked; 50 at most |
| `GET /files/<owner>/<name>/<version>.gay` | the file, `cache-control: public, max-age=31536000, immutable` (a version never changes) |
| `PUT /packages/<owner>/<name>` | publish: the signed `.gay` as the body, an API token (`auth/need-token`). 201 `{"ok" true "name" "version" "hash"}` |
| `POST /packages/<owner>/<name>/<version>/yank` | the owner yanks a version (`gay pkg yank`): the body is `{"yanked" "time" "did" "key" "sig"}`, the owner's Ed25519 signature (base64url) over `gay-package-yank 1\n<id>\n<version>\n<true or false>\n<time>\n`, with `time` (Unix ms) within 10 minutes of the server's; each signature works once (a replay is a 409); `"yanked" false` puts it back |
| `GET /owners/<owner>` | `{"owner" "did:web:<owner>" "accounts" [names]}`: the accounts that published what the owner signed |

The accounts and API tokens are the [auth](auth.md) plugin's: the app decides how
people get a token (`examples/server/registry` has `POST /api/accounts` and `POST /api/tokens`;
a site could show one on a settings page, as `examples/server/level-hub` does).

## Publishing

Packages go by their full id, `<owner>/<name>` (`bogay.dev/trail`), where the
owner is a domain and its DID is `did:web:<domain>` (docs/plugins.md, "Owners
and signatures"). The server checks the file itself before it keeps it, with
`package-check(handle)` ([docs/server.md](../server.md), "Files: blobs"), the
same checks `gay pkg` makes: a `.gay` with its index, every file's hash,
a `plugin.yaml` with a valid name, `id:` and a whole version (`1.2.0`), and a
valid manifest. Then:

- it must be a plugin or an asset pack, not a game package, with a description of at most 500
  characters (400);
- the package's id must be the one in the path, and `x-gay-version` and `x-gay-hash`,
  when sent, must match it (400);
- it must be signed (`.gay/signature.json`, which `gay pkg publish` writes) by
  `did:web:<owner>`, and the signature must fit the owner's key: the server fetches
  `https://<owner>/.well-known/did.json` and checks it with `package-check(handle doc)`
  (400). The signature is the owner's say-so, so any account may send it; the account
  is kept as one of the owner's publishers (`GET /owners/<owner>`); yanking takes the
  owner's signature too, never only an account;
- an id that matches another once case, `-`, `_` and `.` are left out is a 409 (a
  look-alike: `bogay.dev/tra-il` beside `bogay.dev/trail`);
- each version is published once (409). Publish a new version instead; yank a bad one.

Names without an owner are never published: they are the built-in plugins'.
The file is kept under its sha256 (`packages/<sha256>.gay`), so a refused publish never
replaces a file that is already there. A yanked version stays in the index, marked, so a
game's lock still installs it; `pkg add` and `pkg update` skip it.

## Tables

`registry_packages` (id, owner, name, fold, description, created), `registry_owners`
(owner, account) and `registry_versions` (id, version, hash, size, requires, engine,
yanked, account, published, blob, key), from `plugins/registry/migrations`
(`002-owners.sql` replaced the flat-name tables of the first version).
