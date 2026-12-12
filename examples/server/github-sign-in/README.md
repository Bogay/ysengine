# Sign in with GitHub on gay-server

The smallest site on the [auth package](../../../docs/plugins/auth.md): one page,
"Sign in with GitHub", and once signed in, the account the server made and what it
keeps (your GitHub login and numeric user id). There are no passwords or settings, so
it costs little to run in public and shows only the OAuth flow (state, PKCE, the
code-for-token trade, `/user`). [examples/server/level-hub](../level-hub/README.md) is the
whole site: passwords, linking, API tokens and link codes for games.

The project website deploys it as the Worker `gay-github-sign-in` and lists it on
`/servers/`. There it forgets accounts a day old (`KEEP_DAYS=1`, nightly at 04:00 UTC),
and "Forget me" forgets yours, with every session of it, at once.

```bash
cargo build --release -p gay-server
target/release/gay-server test examples/server/github-sign-in --db
NODE_PATH=$(npm root -g) node tests/server/github-sign-in.e2e.mjs   # a browser, the fake GitHub, both targets
```

## With the fake GitHub

```bash
FAKE_CLIENT_ID=cid FAKE_CLIENT_SECRET=sec \
  target/release/gay-server run plugins/auth/fake-github --port 9771 &
GITHUB_BASE=http://127.0.0.1:9771 GITHUB_API=http://127.0.0.1:9771 \
GITHUB_CLIENT_ID=cid GITHUB_CLIENT_SECRET=sec PUBLIC_URL=http://127.0.0.1:8787 \
  target/release/gay-server dev examples/server/github-sign-in --fetch-also 127.0.0.1:9771
```

Open http://127.0.0.1:8787/ (`127.0.0.1`, not `localhost`: the state cookie goes back
only to the host that set it).

## With the real GitHub

A GitHub OAuth App has one callback URL, so make one per address the site runs at.

1. On GitHub: Settings > Developer settings > OAuth Apps > New OAuth App.
   - Application name: anything, e.g. `GAY Engine sign-in demo`. GitHub shows it on
     the consent page.
   - Homepage URL: the site's address, e.g. `http://127.0.0.1:8787`.
   - Authorization callback URL: that address + `/auth/github/callback`.
   - Leave "Enable Device Flow" off.
2. On the app's page, copy the Client ID and press "Generate a new client secret".
   The secret is shown once.
3. Run it with the real values and no `GITHUB_BASE`/`GITHUB_API` (they default to
   github.com and api.github.com, which `app.yaml` `fetch:` allows):

   ```bash
   GITHUB_CLIENT_ID=Ov23li... GITHUB_CLIENT_SECRET=... PUBLIC_URL=http://127.0.0.1:8787 \
     target/release/gay-server dev examples/server/github-sign-in
   ```

### On the project website

The Website workflow (`.github/workflows/website.yml`, with `servers` on) deploys
it every run. The Worker's `GITHUB_CLIENT_ID` and `GITHUB_CLIENT_SECRET` come either
from two Actions secrets, which the run puts into the Worker, or from the Worker
itself (Cloudflare dashboard > the Worker > Settings > Variables and Secrets, type
**Secret**: a plain variable is dropped by the next deploy):

| Repository secret | Value |
|---|---|
| `GH_OAUTH_CLIENT_ID` | the OAuth App's Client ID |
| `GH_OAUTH_CLIENT_SECRET` | its client secret |

(GitHub refuses Actions secret names that start with `GITHUB_`.) The OAuth App's
Homepage URL is `https://gay-github-sign-in.<subdomain>.workers.dev` (the
subdomain is the Cloudflare account's, the same as the website's), and its callback
URL is that + `/auth/github/callback`. `scripts/website-servers.sh` puts the two
values into the Worker as the secrets `GITHUB_CLIENT_ID` and `GITHUB_CLIENT_SECRET`,
and its workers.dev address as `PUBLIC_URL`, right after the deploy. A Cloudflare API
token scoped to named Workers needs `gay-github-sign-in` added.
