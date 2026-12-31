# auth: accounts for gay-server

A gay-server plugin (not for games): accounts with a name and password, sign-in with GitHub or any
OpenID Connect provider, linking and unlinking, API tokens, link codes that let a game sign in, and
[accounts for players](#players-of-a-game) who type nothing at all.
It is plain YS in [`plugins/auth/`](../../plugins/auth/) on top of [session](session.md) and
[rate-limit](rate-limit.md) (which `requires: [auth]` loads too), and it ships its own tables
([`migrations/001-accounts.sql`](../../plugins/auth/migrations/001-accounts.sql), run before the
app's as `auth/001-accounts.sql`). It works the same on gay-server and on Cloudflare Workers.

```yaml
# app.yaml
requires: [auth]
env: [PUBLIC_URL, GITHUB_CLIENT_ID]
fetch: [github.com, api.github.com]
secrets:
  GITHUB_CLIENT_SECRET: {hosts: [github.com], in: [body, header]}

# main.ys
middleware =:: [session/load, session/csrf]

routes =::
- [POST, /sign-in,                 sign-in]
- [GET,  /auth/:provider,          oauth-start]
- [GET,  /auth/:provider/callback, oauth-callback]

defn sign-in(req):
  auth/sign-in req get(req.body 'name') get(req.body 'password'):
    fn(r):
      if get(r 'ok'):
        session/start(req get(r 'account') redirect(303 session/safe-next(get(req.query 'next'))))
        sign-in-page(req get(r 'error'))

defn oauth-start(req): auth/oauth-start(req req.params.provider get(req.query 'next'))

defn oauth-callback(req):
  auth/oauth-callback req req.params.provider:
    fn(r):
      cond:
        not(get(r 'ok')): sign-in-page(req get(r 'error'))
        get(r 'linked'): redirect(303 '/settings')
        else: session/start(req get(r 'account') redirect(303 get(r 'next')))
```

[examples/server/level-hub](../../examples/server/level-hub/README.md) is a whole site built on it
(pages, settings, an API for games, a browser test on both targets),
[examples/server/github-sign-in](../../examples/server/github-sign-in/README.md) is the smallest (GitHub
only, one page; the project website runs it), and
[plugins/auth/test-app](../../plugins/auth/test-app/main.ys) uses every function
below, answering JSON.

## How the functions answer

Each step takes the request and a function `k`, and `k` gets the result, a map:
`{"ok" true "account" {"id" n "name" text} ..}` or `{"ok" false "error" text}`. `k`
gives the answer, so the handler decides what a failure looks like (a page, JSON). An
account is that `{"id" "name"}` map; it is what `session/start` keeps and what
`req.account` is after `session/load`.

## Names and passwords

| Name | |
|---|---|
| `auth/sign-up(req name password k)` | a new account; `k` gets it, or `that name is taken`. 5 an hour per address. |
| `auth/sign-in(req name password k)` | `wrong name or password` for both an unknown name and a wrong password |
| `auth/set-password(req account current password k)` | set or change the password. An account that has one gives it as `current` (`the current password is wrong` otherwise, 5 tries a minute). The account's API tokens and link codes go; end its other sessions with [`session/end-others`](session.md). |
| `auth/known` | middleware, after `session/load`: a request is signed out when its session's account is gone. An app that deletes accounts needs it, as a session can outlive its account. |
| `auth/name-ok?(name)` | 2 to 32 letters, digits, `_` or `-`, starting with a letter or digit |

Names are unique whatever their case (`Ann` and `ann` are one name), and sign-in takes
any case. Passwords are 8 characters at least, hashed by `password-hash` (argon2id on
gay-server, PBKDF2-SHA256 on Workers: [server.md](../server.md#passwords)). An unknown
name still runs a password check against nothing, so the time taken doesn't tell which
names exist. A sign-in whose stored hash is older or made by the other target stores a
new one, with `later`, so the reply doesn't wait.

Wrong passwords are limited twice over: 10 tries a minute from one address, and 5 a
minute for one name, whoever tries (`auth/LIMITS`). An IPv6 address counts by its
network (`rate/by-ip`). Over either, `k` gets `too many
tries; wait N seconds`.

## Sign in with GitHub

`auth/oauth-start(req provider next)` answers `GET /auth/github`: a 303 to GitHub's
authorize page, with

- a one-use `state` (16 random bytes) kept on kv for 10 minutes under its SHA-256 and
  in an `oauth_state` cookie (HttpOnly, SameSite=Lax, `__Host-oauth_state` on https), so the callback must come back
  to the browser that started it;
- PKCE: a random verifier kept with the state, and its SHA-256 (base64url) sent as the
  `code_challenge` (S256);
- `next` (passed through `session/safe-next`) and, when the request is signed in, the account
  to link to.

`auth/oauth-callback(req provider k)` answers the callback. It checks the state against
the cookie (`same-secret`) and takes it off kv (once: a second callback with the same
state fails), trades the code for a token with the client secret and the verifier
(`fetch` with a `form` body), reads `/user`, and drops the token: nothing calls
GitHub's API again. Then:

| | `k` gets |
|---|---|
| the GitHub user is linked to an account | that account, `"created" false` |
| it isn't, and the request was signed in | the identity linked to that account, `"linked" true` (keep the session) |
| it isn't, and nobody was signed in | a new account named after the login (`mona`, or `mona-1f3a` when `mona` is taken; `github-<id>` for a login that isn't a good name), `"created" true` |
| the GitHub user is linked to another account and the request is signed in | `that github account is linked to another account` |

`"next"` is where to go after. A visitor who signed in or out between the start and the callback has to
start again. The `oauth_state` cookie is cleared either way. A
GitHub user is known by its numeric id, never its login, which can be renamed or
reused. There is no linking by e-mail address.

`auth/ways(account k)` gives `{"password" bool "identities" [{"provider" "login"}]}`
for a settings page, and `auth/unlink(account provider k)` unlinks one, unless it is
the account's only way in (no password and no other provider).

Providers are data (`auth/PROVIDERS`; OpenID Connect ones are below): the authorize, token and user
paths, the scope, the env variables with the client id and secret, and the base URLs, which come
from `GITHUB_BASE` (default `https://github.com`) and `GITHUB_API` (default
`https://api.github.com`), so tests can point them at a fake.

### Setting up GitHub

On GitHub, Settings > Developer settings > OAuth Apps > New OAuth App: the homepage
is `PUBLIC_URL`, and the callback URL is `PUBLIC_URL` + `/auth/github/callback`. Put
its client id and a client secret in `GITHUB_CLIENT_ID` and `GITHUB_CLIENT_SECRET`
(environment variables for gay-server, `wrangler secret put` for a Worker). The scope
asked for is `read:user`.

The client secret is one of the app's [secrets](../server.md#sending-a-secret-with-fetch): the
plugin holds a handle for it, and the server puts the value into the token request alone, in its
form (`in: body`) or its `Authorization` header (`in: header`), for the hosts the rule lists.

### Testing without GitHub

[plugins/auth/fake-github](../../plugins/auth/fake-github/main.ys) is a gay-server
app that plays GitHub: an authorize page with a link per user (octocat, mona, and `x`)
and a cancel link, the token endpoint (it checks the client id and secret, the code
once, the `redirect_uri` and the PKCE verifier, and answers a bad trade with a 200 and
`{"error" "bad_verification_code"}`, as GitHub does), and `/user`. Never deploy it.

```bash
FAKE_CLIENT_ID=cid FAKE_CLIENT_SECRET=sec gay-server run plugins/auth/fake-github --port 9771
GITHUB_BASE=http://127.0.0.1:9771 GITHUB_API=http://127.0.0.1:9771 \
GITHUB_CLIENT_ID=cid GITHUB_CLIENT_SECRET=sec PUBLIC_URL=http://localhost:8080 \
  gay-server run my-app --port 8080 --fetch-also 127.0.0.1:9771
```

On a Worker under `wrangler dev`, pass the same as `--var NAME:value`, with
`GAY_FETCH_ALSO:127.0.0.1:9771` in place of `--fetch-also`.
[`tests/server/auth.e2e.ys`](../../tests/server/auth.e2e.ys) runs the whole flow this way on
both targets: sign-in, a replayed callback, linking and unlinking, a name already
taken, API tokens, link codes and the cancel link.

## Sign in with OpenID Connect

Any OpenID Connect provider (Google, Microsoft, GitLab, Keycloak, Auth0, Authentik, ..)
works by its issuer URL. The built-in provider `oidc` reads it from env:

```yaml
# app.yaml
env: [PUBLIC_URL, OIDC_ISSUER, OIDC_CLIENT_ID]
fetch: [accounts.google.com, oauth2.googleapis.com, www.googleapis.com]   # the issuer, token endpoint and keys hosts
secrets:
  OIDC_CLIENT_SECRET: {hosts: [oauth2.googleapis.com], in: [body, header]}   # the token endpoint's host
```

The secret's `hosts` name the token endpoint's host, which isn't always the issuer's. When it is,
`hosts: ['env:OIDC_ISSUER']` follows the setting.

`/auth/oidc` and `/auth/oidc/callback` then work like GitHub's (same routes, same `k`).
For more than one, add providers in main.ys with `auth/oidc(issuer prefix)`, which reads
`<PREFIX>_CLIENT_ID` and `<PREFIX>_CLIENT_SECRET` (and `<PREFIX>_ISSUER` when issuer is
nil):

```yaml
auth/PROVIDERS =: assoc(auth/PROVIDERS 'google' auth/oidc('https://accounts.google.com' 'GOOGLE'))   # lint: allow(duplicate-def)
```

What it does on top of the GitHub flow:

- **Discovery**: the endpoints come from `<issuer>/.well-known/openid-configuration`,
  kept on kv for an hour. The document must name the same issuer.
- **Scope and nonce**: it asks for `openid profile email` (a provider's `scope` can
  say otherwise) and sends a random `nonce` with the state and PKCE challenge.
- **Client authentication**: the secret goes in the token request's form
  (`client_secret_post`) when the provider lists that method, otherwise in an
  `Authorization: Basic` header (`client_secret_basic`, the spec's default).
- **The ID token**: the `id-token` ask ([server.md](../server.md#crypto)) checks `iss`, `aud`
  and `azp`, `exp`, `iat` and the nonce. The identity is the token's `sub`, kept per
  provider name; the account's name comes from the first of `preferred_username`,
  `nickname`, `name` and `email` (its local part) that makes a good name, else
  `<provider>-<sub>`, with a suffix when taken. The access token is dropped.

- **The signature**: checked against the provider's keys (the discovery document's
  `jwks_uri`, kept on kv for an hour): RS256, ES256 or EdDSA, with the key the token's
  `kid` names. When no key fits, the keys are read again once, which follows a provider's
  key rotation; then the sign-in fails. A provider without a `jwks_uri` gets no signature
  check, which OpenID Connect allows for a token taken straight from the token endpoint
  over TLS (Core 1.0, 3.1.3.7). Use `https` issuers outside tests.

The fake GitHub doubles as an OpenID Connect provider for tests: with `FAKE_ISSUER` set
to its own address it serves a discovery document, the same authorize page (the nonce
kept), a token endpoint that wants `client_secret_basic` and answers an EdDSA-signed ID
token, and its key at `/oidc/jwks` (user `mallory`'s tokens are signed with another key,
to see that refused). `tests/server/auth.e2e.ys` signs in through it on both
targets with the built-in `oidc` provider and with one the test app adds.

## Sign in with a link by e-mail

The [email-link](email-link.md) plugin mails one-use links that sign in to these accounts; an
address is one more identity, with provider `email`.

## API tokens

Games and scripts send `Authorization: Bearer <token>`. A token is `gh_` and 48 hex
digits, shown once; the table keeps only its SHA-256.

| Name | |
|---|---|
| `auth/token-new(req account label k)` | `{"ok" true "token" t "account" a}` |
| `auth/need-token` | middleware: `req.account` from the token (and its use time, `later`), or a 401 |
| `auth/tokens(account k)` | `{"tokens" [{"id" "label" "created" "used"}]}`; `id` is a hash prefix |
| `auth/token-revoke(account id k)` | `{"ok" bool}` |

## Link codes

A game can't show GitHub's sign-in page, so a signed-in player asks the site for a
code and types it into the game, which trades it for a token.

| Name | |
|---|---|
| `auth/link-code(account k)` | `{"ok" true "code" "K7QX2M9A"}`: 8 letters and digits (no 0, O, 1 or I), for 10 minutes, once |
| `auth/link-claim(req code label k)` | the game's side: a new API token for the code's account; case, spaces and dashes don't matter. 10 tries a minute per address, 100 from everyone. |

## Players of a game

A player of a game makes an account without a name or a password. The game's engine makes a random key for the
server ([`secret-make`](../prelude/http.md#a-key-the-game-never-sees)), and joining puts that key's SHA-256 under
a new account. Another device joins with a code, by a key of its own. The [creation-links](creation-links.md)
plugin's client sends the same key, so what a player shared belongs to the account too.

```yaml
routes =: vec(concat(auth/PLAYER-ROUTES creation-link/ROUTES))
middleware =:: [cors, accounts, links]

defn forget-player(id): creation-links/forget(id)
defn account-options(req): hash-map('joined' creation-links/adopt 'forget' forget-player)
defn accounts(next): auth/players-with(next account-options)

defn scheduled(event): auth/players-clean([creation-links/HOLDERS])
```

The app says there what its other plugins do with an account, because `auth` knows none of them.

| Option | Default | Meaning |
|---|---|---|
| `'joined'` | none | `fn(account-id key-hash)`, after a key joined an account: what the key had before is the account's now. It may run twice. |
| `'forget'` | none | `fn(account-id)`, before an account is deleted: its files, and rows that don't go by a foreign key. It gives nil, or `{'error' text}` when the account is to stay for now, with `'more' true` when doing it again gets further. It runs once more after the account is gone, for what came in meanwhile. |
| `'off'` | false | True makes no new accounts. The ones there are go on, and so do codes. |

`auth/PLAYER-ROUTES` are these. The key goes in `Authorization`, alone or after `Bearer`.

| Route | What it does |
|---|---|
| `POST /accounts` | `{}` makes an account: 201 `{"ok" true "account" "guest-1f0c…"}`. A key that has one gets the same answer with 200, so a game that lost the first one asks again. `{"code" c}` joins the account that made the code. |
| `GET /account` | `{"ok" true "account" name "devices" n "disabled" bool}` |
| `POST /account/link-code` | 201 `{"code" "7F3A2-9C01B" "expires" ms}`: for ten minutes, once. Whoever has it has the account. |
| `POST /account/sign-out` | Takes this device's key away. The account's last device gets a 409 `"last-device"` first and sends `{"last" true}`, as nobody gets at the account after it. |
| `POST /account/delete` | Deletes the account and everything in it. |

A refusal is `{"ok" false "code" word "error" text}`:

| Code | Status | Meaning |
|---|---|---|
| `"signed-out"` | 401 | This key has no account. |
| `"key"` | 401 | The key is missing, or shorter than 32 letters. |
| `"no-code"` | 404 | The code is wrong, used or older than ten minutes. |
| `"has-account"` | 409 | This device has another account and signs out first. The code still works. |
| `"disabled"` | 403 | The operator stopped the account: it uploads nothing and links no device, but reads and deletes what it has. |
| `"more"` | 503 | Deleting got through a part, as a request does only so much: send it again, until it is done. |
| `"limit"`, `"off"`, `"server"` | 429, 503 | Try again later. |

| Name | What it does |
|---|---|
| `auth/players-with(next options)` | Middleware: `req.account` is `{'id' 'name' 'player' 'disabled'}` for a key or token that is an account's, and `req.key-hash` the key's SHA-256. It refuses nobody. |
| `auth/need-player` | Middleware of a route: a player's account, or the 401. |
| `auth/account-there?(id)` | Asks whether an account is still there, for a plugin that keeps files under accounts: an upload that crosses the account's delete looks when it is done. |
| `auth/players-clean(holders)` | Deletes the players' accounts with no device left and nothing in them, for a nightly run. `holders` are queries for the ids of accounts that hold something. |
| `auth/player-screens(forget)` | The operator's screen for the [admin](admin.md) plugin: every player, their devices, and buttons to stop an account, to allow it again, to make a code for a player who lost their devices, and to delete it. |

Stopping an account stops its devices, not the person: a key costs nothing, so they can sign out and make another
account. What holds against a bad work is hiding its content
([Taking a work down](creation-links.md#taking-a-work-down)).

Someone who asks for a code for an account they say is theirs may be lying, and the code gives them everything in
it. The operator asks first for something only the player knows, such as the account's name, which the game shows.

An address makes at most 20 accounts an hour and everyone together 5000 a day. Trying codes stops after 10 a
minute from an address and 100 from everyone.

## Tables

`accounts (id, name, created, player, disabled)`, `passwords (account, hash, changed)`, `identities
(provider, subject, account, login, created)` and `api_tokens (hash, account, label,
created, used)`. An app can join its own tables to `accounts.id`. Times are
milliseconds since 1970, as `req.now`.
