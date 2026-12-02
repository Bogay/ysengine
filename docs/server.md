# gay-server: HTTP APIs in YS (experimental)

`gay-server` runs a folder of YS that answers HTTP, the way `gay-engine` runs a folder
that is a game. It is its own small binary: ysc (the engine's YS runtime) behind hyper,
with no window, GPU, sound or JavaScript. The design and the plan for what comes next
(storage, crypto, a Cloudflare Workers target) are in the project's
`ys-server/design.md`.

```bash
cargo build --release -p gay-server
target/release/gay-server dev backend/hello      # http://127.0.0.1:8787, reloads on save
target/release/gay-server test backend/hello     # the app's tests, no network (--db: storage for real)
target/release/gay-server routes backend/hello   # the route table
target/release/gay-server run backend/hello      # production: no reload on save, SIGHUP reloads
```

`just server` and `just server-test` do the first two.

## An app

```
my-api/
  main.ys        routes, middleware, handlers
  app.yaml       settings (optional)
  test/*.yaml    tests (optional)
```

```yaml
!ys-0

routes =::
- [GET,  /,           home]
- [GET,  /users/:id,  get-user]
- [POST, /users,      create-user, [need-key]]   # middleware for this route only

middleware =:: [cors]                           # for every route, outermost first

defn home(req): text("hello\n")

defn get-user(req):
  json: hash-map("id" req.params.id "page" get(req.query "page" "1"))
```

`backend/hello` is a complete example with an ask, middleware and tests.

### Routes

`routes` is a list of rows: `[method path handler]` or `[method path handler [middleware ..]]`.

- **method**: `GET`, `POST`, `PUT`, `PATCH`, `DELETE`, ... or `ANY`. A `GET` route answers `HEAD`.
- **path**: parts between slashes. `:name` matches one part and puts it in `req.params`;
  `*` at the end matches the rest (`req.params["*"]`). Parts are percent-decoded, so a
  param can hold `/` (from `%2F`) or be `..`: check it before using it as a file name or key.
- **handler**, **middleware**: names of functions in main.ys.

Rows are tried in order and the first match wins, so put `/users/me` before `/users/:id`.
A path that matches only with other methods gets a 405 with an `Allow` header; no match is
a 404. Define `not-found(req)` or `not-allowed(req)` in main.ys to answer those yourself.

### The request

A handler gets one map:

| Key | |
|---|---|
| `method` | `"GET"`, ... |
| `path` | as sent, e.g. `"/users/a%20b"` |
| `params` | from the route: `{"id" "a b"}` |
| `query` | decoded; a key given twice is a list: `{"tag" ["a" "b"]}` |
| `headers` | names lowercased; a header sent twice is joined with `", "` |
| `body` | the JSON for `application/json`, the fields for a form, else nil |
| `text` | the body as text, when it isn't JSON or a form |
| `body-error` | why a JSON body didn't parse (then `body` is nil) |
| `ip` | the client's address; with `trust-proxy: true`, the last `X-Forwarded-For` address (the one your proxy added) |
| `id` | the request's id, also in the log and in error replies |
| `now` | milliseconds since 1970, the same for the whole request |
| `env` | the environment variables `app.yaml` lists under `env:` |

### Answers

```yaml
json(data)       json(status data)       json(status data headers)
text(t)          text(status t)          text(status t headers)
html(h)          ...
reply(204)       reply(status headers)   redirect(url)   redirect(301 url)
```

A plain value works too: a string is text, nil is a 204, any other value is JSON.

### Asks: I/O without async

A handler that needs something from outside returns an **ask**: what to do, and the
function that gets the answer and gives the next answer.

```yaml
defn weather(req):
  ask fetch("https://api.example.com/weather/$(req.params.city)"):
    fn(res):
      if res.ok:
        json(res.body)
        json(502 hash-map("error" "no weather"))
```

- `fetch(url)`, `fetch(url {"method" "post" "body" data "headers" {..} "timeout" secs})`:
  answers `{"ok" "status" "body"}` (the body parsed as JSON, or nil with `"text"`), or
  `{"ok" false "status" 0 "error" ..}`. Only hosts listed in `app.yaml` `fetch:` can be
  reached, redirects are not followed, and GET and POST with JSON bodies are what it sends
  for now (it is the engine's `http` effect client).
- `sleep(ms)`: answers nil after a while.
- `ask-all([a b] k)`: does them all at once; `k` gets a list of answers.
- Storage and crypto: see below.

An ask's function can return another ask, as many as `limits.asks` per request. While a
request waits for an answer, its isolate goes on with other requests.

### Storage: SQL and key-values

Every app has one SQLite file (`app.yaml` `db:`, `.data/app.sqlite` by default, or
`--db FILE`), shared by all isolates, opened on first use. `migrations/*.sql` run in
name order when the server starts or reloads, each once.

```yaml
defn get-user(req):
  ask sql('SELECT id, name FROM users WHERE id = ?' req.params.id):
    fn(r):
      if empty?(r.rows):
        json(404 hash-map("error" "no such user"))
        json(first(r.rows))
```

- `sql(query arg ..)`: `{"ok" true "rows" [{column value}] "changes" n "last-id" id}`
  (at most 10,000 rows), or `{"ok" false "error" ..}`. One statement per call, with `?`
  for every value: a query with a second statement in it is refused. `changes` counts
  what this statement changed (0 for a read) and `last-id` is the row it inserted (nil
  when it inserted none).
- `sql-batch([[query arg ..] ..])`: the statements in one transaction:
  `{"ok" true "results" [..]}`, or none of them and `{"ok" false "error" .. "at" i}`.
  Logic that must not interleave with other requests goes in one batch (SQL can do a
  lot: `INSERT .. SELECT .. WHERE NOT EXISTS`, `ON CONFLICT`).
- `kv-get(key)` (`{"ok" true "value" v}`, nil when missing), `kv-put(key value)`,
  `kv-put(key value ttl-seconds)`, `kv-delete(key)`, `kv-list(prefix)` /
  `kv-list(prefix limit)` (`{"ok" true "keys" [..]}`). Values are any data, kept as JSON
  in the table `_kv`.

`backend/server-leaderboard` keeps its scores this way.

### Crypto

Done by the server, so secrets are compared and checked the safe way:

- `sha256(text)`, `hmac-sha256(key text)`: hex digests.
- `same-secret(a b)`: true when equal, compared in time that doesn't depend on where they
  differ (use it for keys, not `==`).
- `random-hex(n)`: n random bytes as hex.
- `verify-jwt(keys token)`, `verify-jwt(keys token {"issuer" i "audience" a})`: a login
  token checked as the relay checks them (signature, expiry, issuer, audience, account;
  keys as `gay-engine token keygen` makes them): `{"ok" true "account" {"id" "name"}}` or
  `{"ok" false "error" ..}`.
- `sign-jwt(key claims)`: `{"ok" true "token" t}` with an `hs256:` or `ed25519-secret:` key.

### Middleware

Middleware is a function from a handler to a handler:

```yaml
defn need-key(next):
  fn(req):
    if req.env.API_KEY && (bearer(req) == req.env.API_KEY):
      next(req)
      json(401 hash-map("error" "send the API key as a Bearer token"))
```

To change the reply, wrap with `after`, which also waits through any asks the handler
makes: `after(next(req) \(add-headers(_ hash-map("x-served-by" "ys"))))`.

`cors` answers preflights and lets any origin call; `cors-with(headers)` sets your own.
Helpers: `header(req name)`, `bearer(req)`, `add-headers(reply headers)`.

The prelude also has the engine's helpers that need no engine: `coll`, `math`, `det`, `rng`,
`events` and `fsm` (docs/prelude/).

## app.yaml

Every key is optional:

```yaml
port: 8787            # --port overrides
host: 127.0.0.1       # 0.0.0.0 to listen on every interface (--host)
isolates: 0           # threads, each with its own runtime; 0: one per core (--isolates)
main: main.ys
fetch: [api.example.com, "*.example.org", localhost:9000]
env: [API_KEY]        # what req.env holds
trust-proxy: false    # read the client address from X-Forwarded-For (only behind a proxy that sets it)
db: .data/app.sqlite  # the sql and kv asks' database (--db overrides)
limits:
  cpu-ms: 100         # CPU time of one call into YS (a handler or an ask's function)
  body-kb: 1024       # larger bodies get a 413
  deadline-ms: 30000  # a whole request, reading the body and asks included; then a 408 or 504
  asks: 64            # per request
```

A key it doesn't know is an error that lists the ones it does.

A client gets 10 seconds to send a request's headers. The server sets `content-length`,
`transfer-encoding` and `connection` itself, so a reply's own values for them are dropped.
There is no limit on open connections yet: in production, put it behind a proxy that has one.

## Isolates

Each isolate is a thread with its own runtime and its own copy of the app: nothing is
shared between them, and the order requests reach them is not fixed. A global in main.ys
is fine for a constant or a cache, but not for data every request must see: that goes in
storage.

A handler that runs past `cpu-ms` (an endless loop) stops with a 500, and the isolate goes
on. A crash inside the runtime fails the requests that isolate holds and loads it again.

## Errors and reloads

An error in a handler is a 500 with the request's `id`, and the log has the whole error
with the YS file and line. With `dev`, the reply has it too.

`dev` watches the folder (not `test/`). On a change it loads the app into a new set of
isolates, sends new requests there, and lets the old ones finish. If the new code doesn't
load, the old version keeps serving and the log says why. `run` reloads the same way on
`SIGHUP`.

## Tests

`gay-server test <app> [NAME]` runs `test/*.yaml`. Each test is a request, the answers
its asks get (in order), and what the reply must have. Nothing goes to the network.

```yaml
- name: the weather, passed on
  request: {path: /weather/taipei}
  answers:
  - ask: {fetch: {url: https://api.example.com/weather/taipei}}   # optional: check the ask
    answer: {ok: true, status: 200, body: {sky: rain}}
  reply: {status: 200, json: {weather: {sky: rain}}}

- name: post JSON
  request: {method: POST, path: /echo, body: {a: 1}, headers: {authorization: Bearer k}, now: 1000}
  env: {API_KEY: k}
  reply: {status: 201}
```

- `request`: `method` (GET), `path` (with the query), `headers`, `body` (a map or list is
  sent as JSON, a string as text), `now`.
- `reply`: `status`, `headers` (the ones listed), and `json`, `text` or `html`. A `json`
  map must match exactly.
- Each test runs in a fresh isolate. `scripts/check.sh` runs the tests of every
  `backend/*/` app.

With `--db`, storage and crypto asks run for real instead of taking scripted answers:
each test file gets a fresh database (with the migrations), and its tests share it in
order, so one test can post what the next reads. `answers` then lists only the other
asks (fetch, sleep).

## Speed

`backend/hello` on a 4-core cloud container, `wrk -t2 -c32` on the same machine, 4
isolates (2026-12-02): about **43,000 requests a second** for `/` and `/hello/:name`
(CORS middleware included), 0.8 ms average latency. `/slow` (a 20 ms `sleep` ask) with 64
connections: about 2,900 a second, which is all 64 waiting at once: asks don't hold an
isolate. Loading the app into an isolate takes about 20 ms.

## Not yet

TLS (run it behind a proxy such as Caddy or nginx), streaming bodies, WebSockets,
one-file builds and a Cloudflare Workers target are later phases of the plan.
