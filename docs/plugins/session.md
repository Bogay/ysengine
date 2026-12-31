# session: signed-in sessions and CSRF for gay-server

A gay-server plugin (not for games): sessions kept on the server, cookie helpers, and
protection against cross-site requests. It is plain YS in
[`plugins/session/`](../../plugins/session/) over the server's asks (kv, sha256,
random-hex, same-secret, `later`), so it works the same on gay-server and on Cloudflare
Workers. The `auth` plugin (accounts, passwords, GitHub sign-in) builds on it.

```yaml
# app.yaml
requires: [session]
env: [PUBLIC_URL]           # https://example.com in production; http://localhost:8787 in dev

# main.ys
middleware =:: [session/load, session/csrf]

routes =::
- [GET,  /settings, settings, [session/need-account]]
- [POST, /sign-out, sign-out]

defn sign-out(req): session/end(req redirect(303 '/'))
```

## Sessions

The cookie holds only a random id (32 bytes, hex). The session lives in kv under
`session:` + the id's SHA-256, so a copy of the database gives no cookie that works.
A session is `{"account" a "csrf" token "at" ms "seen" ms}` and lasts `session/DAYS`
(30); a request more than a day after `seen` moves it on before its handler runs,
so a session that ends meanwhile stays ended.

The cookie is `HttpOnly; SameSite=Lax; Path=/` with a `Max-Age`. When `PUBLIC_URL`
starts with `https://` it is also `Secure` and named `__Host-sid` (which browsers only
take from a secure page, for the whole site); on plain http it is `sid`.

| Name | |
|---|---|
| `session/load` | middleware: `req.session` and `req.account` (nil when not signed in). Put it first in `middleware`. |
| `session/need-account` | middleware for a route: signed in, or a 303 to `/sign-in?next=<this page>` |
| `session/start(req account answer)` | `answer`, after starting a session for `account` (any data; a map's `"id"` names it). Always a new id, so an id planted before sign-in is worthless after it; the request's old session ends. |
| `session/end(req answer)` | sign out: the session ends, the cookie expires |
| `session/end-all(req account answer)` | every session of `account` ends (sign out everywhere) |
| `session/end-others(req account answer)` | every session of `account` ends but this request's (a new password) |
| `session/safe-next(next)` | `next` when it is a path on this site (`/levels/3?x=1`), else `/`: use it for the redirect after sign-in |
| `session/cookie(req name)` | a request's cookie, or nil |
| `session/set-cookie(answer name value opts)` | `answer` setting a cookie; opts `"max-age"`, `"path"` (`/`), `"http-only"` (true), `"same-site"` (`Lax`), `"secure"` |

## CSRF

`session/csrf` is middleware (after `session/load`) for requests that change something: a
POST, PUT, PATCH or DELETE that carries the session cookie must

1. come from this site: `Sec-Fetch-Site` is `same-origin` or `none`, or, from a browser
   that doesn't send it, `Origin` is `PUBLIC_URL`'s origin; and
2. bring the session's token, as form field `csrf` or header `X-CSRF-Token` (compared
   with `same-secret`).

Otherwise it is a 403. A request without the session cookie (a game with a Bearer
token) has no credential the browser added by itself, so it passes. A form post without an
`Authorization` header is the exception: it must come from this site too, or another site's page
could sign a visitor in to an account of its own. GET handlers must
not change anything.

| Name | |
|---|---|
| `session/csrf-field(req)` | `<input type="hidden" name="csrf" value="..">` for a form |
| `session/csrf-token(req)` | the token |
| `session/csrf-headers(req)` | `{"x-csrf-token": ".."}`: put it in `hx-headers` on `<body>` and every htmx request sends it |

`plugins/session/test-app` uses all of it (`gay-server test plugins/session/test-app
--db`, and `cargo test -p gay-server --test packages` for the flows that need a cookie jar).
