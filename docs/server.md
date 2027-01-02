# gay-server: HTTP APIs in YS (experimental)

`gay server` runs a folder of YS that answers HTTP, the way `gay` runs a folder
that is a game. The same commands are in `gay-server`, a small program for the machine that
serves: ysc (the engine's YS runtime) behind hyper,
with no window, GPU, sound or JavaScript. The same app also builds into a
[Cloudflare Worker](#on-cloudflare-workers). The design and the plan for what comes next
are in the project's `ys-server/design.md`.

```bash
cargo build --release -p gay-server
target/release/gay-server dev examples/server/hello      # http://127.0.0.1:8787, reloads on save
target/release/gay-server test examples/server/hello     # the app's tests, no network (--db: storage for real)
target/release/gay-server routes examples/server/hello   # the route table
target/release/gay-server export examples/server/docs-site   # the app as static files (see "Static export")
target/release/gay-server static out/pong-web            # a folder's files, with no app (see "Serving a folder")
target/release/gay-server run examples/server/hello      # production: no reload on save, SIGHUP reloads
```

`just server` and `just server-test` do the first two.

`gay server dev <app>` is `gay-server dev <app>`, and so on for every command: `gay` has them built
in, so writing and testing an app needs no second program. Use `gay-server` where the app is
deployed. `gay server build <app>` puts the app in that program rather than in `gay`, so it finds
one through `GAY_SERVER`, then next to `gay` (where `cargo build -p gay-server` puts it, and where
the Linux release archive ships it), then on PATH. A `gay` built without its `server` feature has
no `gay server`.

## An app

```text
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

`examples/server/hello` is a complete example with an ask, middleware and tests.

### Routes

`routes` is a list of rows: `[method path handler]`, then optionally `[middleware ..]`,
then optionally an options map: `[PUT, /files/:name, save, [session/need-account], {upload: true}]`.

- **method**: `GET`, `POST`, `PUT`, `PATCH`, `DELETE`, ... or `ANY`. A `GET` route answers `HEAD`.
- **path**: parts between slashes. `:name` matches one part and puts it in `req.params`;
  `*` at the end matches the rest (`req.params["*"]`). Parts are percent-decoded, so a
  param can hold `/` (from `%2F`) or be `..`: check it before using it as a file name or key.
- **handler**, **middleware**: names of functions in main.ys.
- **options**: `{upload: true}` makes any body on the route an upload (`req.upload`), even
  JSON or text, up to `limits.upload-mb` (see "Uploads"). `{upload-mb: 1}` sets a smaller limit
  for uploads on this route, where another route needs a large one.
- **`routes-at(prefix routes)`** puts a plugin's routes in another place:
  `vec(concat(site-routes routes-at('/games' shelf/ROUTES)))` has the shelf at `/games/shelf.json`.
  It moves only the rows: a plugin whose answers name its own addresses has to know the prefix too
  (the shelf's option `'at'`), and `admin/ROUTES` and `creation-link/ROUTES`, with links to `/admin`
  and `/c/`, stay where they are. `gay-server routes` lists the outcome, and says which row is never
  reached because an earlier one takes its requests.

The app's `middleware` wraps each route's own: it runs first (outermost first), so a
route's middleware sees what it added (`session/load`'s `req.account` for
`session/need-account`), and its headers (CORS) reach the replies a route's middleware gives.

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
| `cookies` | the `Cookie` header as a map: `{"sid" "4f2a.."}`. Values as sent (no percent decoding, surrounding quotes taken off); a pair with a bad name or value is left out, and a name sent twice keeps its first value |
| `body` | the JSON for `application/json`, the fields for a form (`multipart/form-data` too), else nil |
| `text` | the body as sent, as text; nil for no body, `multipart/form-data` or an upload. A webhook's signature is checked against it (see "Checking a webhook") |
| `upload` | an upload: `{"size" n "type" "image/png" "sha256" hex "handle" "upload-0"}` (see "Uploads") |
| `files` | a `multipart/form-data` body's files, in order: each an upload with `name` (the form field) and `filename` |
| `body-error` | why a JSON body didn't parse (then `body` is nil) |
| `ip` | the client's address; with `trust-proxy: true`, the last `X-Forwarded-For` address (the one your proxy added) |
| `id` | the request's id, also in the log and in error replies |
| `now` | milliseconds since 1970, the same for the whole request |
| `env` | the values of the names `app.yaml` lists under `env:` (see "Where `env` values come from") |
| `secrets` | a handle for each name `app.yaml` lists under `secrets:`, never its value (see "Secrets: keys the app never reads") |

### Checking a webhook

A service that calls your app signs the bytes it sends, so check the signature against
`req.text`: `req.body` written as JSON again can differ in spaces and key order. GitHub signs
with HMAC-SHA256 and a secret you share with it, which app.yaml lists (`secrets: [WEBHOOK_SECRET]`):

```yaml
defasks webhook(req):
  mac =: ask(hmac-sha256(req.secrets.WEBHOOK_SECRET req.text))
  good =: ask(same-secret(str('sha256=' mac) str(get(req.headers 'x-hub-signature-256'))))
  =>: if(good text("got $(req.body.action)") text(401 'bad signature'))
```

Refuse the request when the secret isn't set, as an empty secret is one anybody can sign with.
[`apps/gaytekeeper`](../apps/gaytekeeper/), a merge queue, takes GitHub's
webhooks this way.

### Uploads

A body that isn't text, or any body on a route marked `{upload: true}`, is an upload: the
app gets `req.upload`, never the bytes. Text is JSON, forms, `text/*`, XML, YAML,
JavaScript, GraphQL and a body that names no content type; anything else (`image/png`,
`application/octet-stream`, `application/zip`, ...) is an upload.

```yaml
req.upload   # {"size" 48213 "type" "image/png" "sha256" "9f86d0.." "handle" "upload-0"}
```

A `multipart/form-data` body (an HTML form with a file input, or `FormData` in a page)
gives its text fields as `req.body`, as a plain form does (a name given twice is a list),
and its files as `req.files`, each an upload with the form field's `name` and the
`filename` the client gave (its last path part only). A file input left empty is left
out. A broken multipart body is a 400.

`size` is in bytes, `type` is the content type the client sent
(`application/octet-stream` when it sent none), and `sha256` is the bytes' hash in hex. The
`handle` names the bytes for the rest of the request: `blob-put(key handle)` keeps them
(see "Files: blobs"), and `upload-read(handle start end)` reads a few of them (a header,
a magic number) without keeping them. A handle means nothing to another request or to
`later` work.

Uploads may be up to `limits.upload-mb` (10 MB), or less on a route with its own `upload-mb`; the
request gets a 413 past that, before the app sees it. Other bodies keep `limits.body-kb` (1 MB), and a form's text fields count
against it too.

### Answers

```yaml
json(data)       json(status data)       json(status data headers)
text(t)          text(status t)          text(status t headers)
html(h)          ...
reply(204)       reply(status headers)   redirect(url)   redirect(301 url)
```

A plain value works too: a string is text, nil is a 204, any other value is JSON.

A header whose value is a list is sent once per item, which is how a reply sets two
cookies: `reply(303 hash-map("location" "/" "set-cookie" ["a=1; Path=/" "b=2; Path=/"]))`.
`append-header(reply name value)` adds one more value to a header (middleware adding a
cookie to a reply that may already set one).

### Work after the reply

`later(answer effect)` sends `answer` and then does `effect` (any ask: `kv-put`, `sql`,
`fetch`, `publish`), so the client doesn't wait for work it doesn't need to see, such as
refreshing a session's last-seen time or counting a visit. Nothing gets its answer; a
failed one is logged (and counted in metrics). Several `later`s do their effects all at
once; at most `limits.asks` of them. A graceful stop (SIGTERM) waits for them within
`drain-ms`, as for requests; on Workers they run under `ctx.waitUntil`. `answer` may still
ask (as with `after`).

```yaml
defn page(req):
  later: html(render(req)) kv-put(str('seen:' req.ip) req.now 86400)
```

Work that has to be tried again when it fails, or that must outlast a restart, is a
[background job](server-jobs.md): `job('check-score' args)`.

### Replies in parts

`stream(status headers next)` sends the status and headers at once, then the body in parts
as they are ready: server-sent events, a long export, a slow computation's progress. `next`
gives the first part; each part is `chunk(text then)`, where `then` gives the next one (no
`then`: that chunk is the last), or an ask whose function gives the next part, or `done()`.
`event-stream(next)` is a stream with the server-sent events headers, and `sse(event data)`
formats one event (data as JSON unless it is a string).

```yaml
defn ticks(req):
  event-stream: \(tick(1))

defn tick(n):
  event =: sse('tick' hash-map('n' n))
  if n < 3:
    chunk(event \(wait-then-tick(inc(n))))
    chunk(event)

defn wait-then-tick(n): ask(sleep(1000) \(tick(n)))
```

A part is pulled once the one before it is on its way, so a slow client holds the stream
back without holding the isolate, and a client that goes away stops it. Middleware sees a
streamed reply like any other (`add-headers` works). `deadline-ms` applies to the head and
then to each part; `asks` to each part. `gay-server test` checks the whole body as `text`.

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

- `fetch(url)`, `fetch(url {"method" "post" "body" data "headers" {..} "timeout" secs})`: answers
  `{"ok" "status" "body"}` (the body parsed as JSON, or nil with `"text"`), or `{"ok" false "status"
  0 "error" ..}`. Only hosts listed in `app.yaml` `fetch:` can be reached (`did:web` there lets
  through one URL on any domain, `https://<domain>/.well-known/did.json`, a package owner's DID
  document) (and in `dev`/`run`, hosts given with `--fetch-also HOST`, such as a fake OAuth provider
  on localhost; `GAY_FETCH_ALSO = "host,host"` on a Worker). A loopback or private address is
  reached only when its entry says so (`localhost:9000`, `10.0.0.5`, `db.internal`): `*`, `did:web`
  and a public name that resolves to one don't reach it. Redirects are not followed, and it
  sends GET and DELETE without a body, and POST, PUT and PATCH with a JSON body or, with
  `"form" {name value}` in place of `"body"`, form fields (`application/x-www-form-urlencoded`,
  which OAuth token endpoints want). `"multipart" {name value}` sends `multipart/form-data`: a value is
  text, a number, true/false, or a file the app keeps, `{"blob" key "name" n "type" t}` (`"name"` is the
  key's last part and `"type"` the name's unless given), at most 16 files and 64 MB in all. It is the engine's `http` effect client, so games can send
  forms too; a game's effect sends only GET, POST and PUT. `"query" {name value}` joins the URL's
  query, after whatever query the URL has; the values are texts, numbers and true or false.
- `sleep(ms)`: answers nil after a while.
- `ask-all([a b] k)`: does them all at once; `k` gets a list of answers (Promise.all; in an
  `asks:` block, `xs =: ask-all([a b])`).
- Storage and crypto: see below.

An ask's function can return another ask, as many as `limits.asks` per request. While a
request waits for an answer, its isolate goes on with other requests.

### Asks blocks: steps in order

Several asks in a row nest a function each. An `asks:` block writes them as lines
instead: `ask(effect)` with no function is the answer, and the block waits for it
before the next line.

```yaml
defn issue-token(req account):
  asks:
    hex =: ask(random-hex(24))
    token =: str('cs_' hex)
    h =: ask(sha256(token))
    r =: ask(sql('INSERT INTO tokens (hash, account) VALUES (?, ?)' h account))
    if r.ok:
      json(201 hash-map('token' token))
      json(500 hash-map('error' 'no token'))
```

A function that is one `asks:` block from its first line to its last is written with `defasks`
(`defasks-` for a private one). Its first line then says that it waits:

```yaml
defasks issue-token(req account):
  hex =: ask(random-hex(24))
  token =: str('cs_' hex)
  =>: token
```

It compiles to `defn` with an `asks:` block inside and does the same. A game has no
`asks:`, so there the lint says `unknown name asks`.

As the block runs, each line's value is looked at:

- an ask (`ask(..)`, `ask-all([..])`, or a call of a function that asks, such as one with
  its own `asks:` block) is done, and its answer is the value;
- a reply (`json`, `text`, `reply`, ..) ends the block with that reply, so
  `when bad: json(400 ..)` on a line of its own returns early;
- anything else is a plain value, and the block goes on: `when bad: nil` ends nothing, so a block that
  gives a value picks it on its last line (`=>: when(good row)`).

`when`, `when-not`, `if` and `do` inside a block are blocks too. An ask must be a line's
whole value: `str('cs_' ask(..))` can't wait for the answer, and is an error when the
block compiles. Only what the prelude's functions make counts as a reply or an ask: a map
of your own is a plain value, also with a key named `"reply"` or `"ask"`.

Lists, one item at a time (each item's asks finish before the next starts; for asks at
once use `ask-all`):

- `for-asks [g games]: ..` runs the body, an asks block, for each item; the first reply
  ends it.
- `each-ask(items f)`: the same with a function; nil at the end.
- `map-asks(items f)`: the values f gives, in order.

Items that don't ask don't nest, so a long list is fine.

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
  when it inserted none). A transaction can't stay open from one `sql` to the next: a `BEGIN`
  is rolled back and answers `"ok" false`; use `sql-batch`.
- `sql-batch([[query arg ..] ..])`: the statements in one transaction:
  `{"ok" true "results" [..]}`, or none of them and `{"ok" false "error" .. "at" i}`.
  Logic that must not interleave with other requests goes in one batch (SQL can do a
  lot: `INSERT .. SELECT .. WHERE NOT EXISTS`, `ON CONFLICT`).
- `kv-get(key)` (`{"ok" true "value" v}`, nil when missing), `kv-put(key value)`,
  `kv-put(key value ttl-seconds)`, `kv-delete(key)`, `kv-list(prefix)` /
  `kv-list(prefix limit)` (`{"ok" true "keys" [..]}`). Values are any data, kept as JSON
  in the table `_kv`.
- `kv-add(key n)`, `kv-add(key n ttl-seconds)`: adds the whole number n to a counter and
  answers `{"ok" true "value" total}`, in one statement, so no other request (on any
  isolate, or on another server sharing the file or D1 database) comes between. A
  missing key counts from 0; the ttl is set when the key is new or had expired, so a
  counter with a ttl is a fixed window: `kv-add(str('rl:sign-in:' req.ip) 1 60)` and
  more than 10 means too many tries this minute.

`examples/server/server-leaderboard` keeps its scores this way, and `examples/server/cloud-saves`
(the server of the [cloud-save](plugins/cloud-save.md) plugin) keeps game saves with a version per
slot.

### Files: blobs

Files the app keeps, by key: a path like `pictures/42/cat.png` (1 to 512 bytes, no empty,
`.` or `..` parts, no leading `/`, no backslashes or control characters). An
uploaded file's bytes never enter YS: they come from the upload's handle and go out with
`blob-reply`.

```yaml
routes =::
- [PUT, /pictures/:name, save, {upload: true}]
- [GET, /pictures/:name, show]

defn save(req):
  ask blob-put(str("pictures/" req.params.name) req.upload.handle):
    fn(r): json(201 r)

defn show(req): blob-reply(str("pictures/" req.params.name) hash-map("cache-control" "max-age=3600"))
```

- `blob-put(key handle)`, `blob-put(key handle type)`: keep an upload of this request (its
  type unless given): `{"ok" true "key" k "size" n "sha256" hex}`. A put over a key replaces it.
  `blob-put-text(key text)` / `(key text type)` keeps text (`text/plain; charset=utf-8`
  unless given; at most `limits.body-kb`).
- `blob-put-bytes(key base64)`, `blob-put-bytes(key base64 type)`: keep bytes given as standard
  base64, such as a picture an API answers inside its JSON (`application/octet-stream` unless given;
  at most `limits.body-kb` once decoded). It answers as `blob-put` does. A `fetch` answer is at most
  1 MB, so a picture that comes in one is at most about 768 KB.
- `blob-head(key)`: `{"ok" true "size" n "type" t "sha256" hex "updated" ms}`.
- `blob-hash(key)`: `{"ok" true "sha256" hex "size" n}` of the stored bytes themselves. It reads the
  whole file when the store has no hash it checked (see "Uploads straight to the bucket").
- `blob-list(prefix)`, `blob-list(prefix {"limit" n "after" key})`: keys in order,
  `{"ok" true "keys" [..] "next" key}`; `next` (nil at the end) is the `after` for the next page.
  At most 1,000 a page.
- `blob-delete(key)`: `{"ok" true "deleted" true|false}`.
- `blob-text(key)`: `{"ok" true "text" t}` when the file is UTF-8 and no more than `limits.body-kb`.
- `blob-read(key start end)`: bytes `start..end` (end exclusive, at most `limits.body-kb`
  of them; `blob-read(key)` from the start) as base64: `{"ok" true "bytes" b64 "start" s
  "end" e "size" whole}`. `upload-read(handle start end)` does the same for an upload.
- `package-check(handle)`: what a `.gay` package (`gay pkg pack`) uploaded as `handle`
  holds, read in the host as `gay pkg` reads it: `{"ok" true "name" "version" "hash"
  "kind" "description" "engine" "requires" "files" "size"}`, where `hash` is the files'
  `sha256-...` that `plugins.lock` keeps. It refuses (`{"ok" false "error" ..}`) a file that
  isn't a `.gay`, files that don't match the package's index, and a `plugin.yaml` without a
  name and a whole version (`1.2.0`). It also gives `"id"` (plugin.yaml `id:`), `"owner"`
  (its domain) and `"signed"`: nil, or `{"did" "key"}` from a signed package's
  `.gay/signature.json`. `package-check(handle doc)`, with the owner's DID document (as
  `fetch` gave it), also checks the signature, as `gay pkg add` does: an unsigned
  package or a signature that doesn't fit is `{"ok" false}`, one that fits gives `"signed"`
  `"verified" true` and the key's `"multibase"`. It also gives `"paths"`, the package's files,
  and `"yaml"`, `{path data}` of each YAML file at its top beside `plugin.yaml` (up to 64 KB
  each and 256 KB together), such as a cartridge's `cart.yaml`; such a file that isn't YAML makes
  the package refused. It also refuses an index over 2 MB, a `plugin.yaml`, a signature or a game's
  preview over 64 KB, an `id` over 318 bytes, a `version` or `engine` over 64, a `requires` over
  2 KB, and YAML with more than 250,000 values, deeper than 128, or whose aliases make it much
  larger than its text. The registry and shelf plugins use it (plugins/registry, plugins/shelf).
- `creation-check(handle)`: what a [creation](creation.md) uploaded as `handle` holds, read by the
  rules games read one with: `{"ok" true "game" "kind" "version" "title" "about" "author" "license"
  "from"}` as its `creation.yaml` says them, the `"type"` and `"data-size"` of its data, how many
  `"assets"` (files) it has and how many of them are `"pictures"`, the hashes `"content"` and `"file"`,
  and the creation written again in `"bytes"`
  (base64, of `"size"` bytes) to keep with `blob-put-bytes`: the files and hashes stay, and what the
  hashes don't cover is gone. A file that isn't a creation is `{"ok" false "code" c "error" ..}`,
  `c` one of `too-big`, `damaged`, `not-creation` and `newer`. The [creation-links](plugins/creation-links.md) plugin uses it.
- A missing key answers `{"ok" false "missing" true "error" ..}`.
- `blob-reply(key)`, `blob-reply(key headers)`: a reply that sends the stored file, with its
  `content-type`, an `ETag` (its sha256), `accept-ranges`, and `cache-control: no-cache`
  unless `headers` sets one. The server answers `If-None-Match` (304) and a single
  `Range` (206, or 416 past the end; `If-Range` honoured) itself. A missing key is a 404.
  The file is read in small parts as the client takes them, so a large one takes little memory. At
  most 16 are on their way to one connection at once; over HTTP/2 the next waits for a place, and
  gets a 503 at the request's deadline. A proxy that speaks HTTP/2 to the server shares those places
  among its clients, so let it use HTTP/1 when they download a lot.
  Uploaded files are untrusted, so it also sends `x-content-type-options: nosniff` and
  `content-security-policy: sandbox` (an uploaded HTML or SVG file runs no script on your
  site); set your own `content-security-policy` in `headers` to serve your own pages from blobs.
  A `content-type` or `etag` in `headers` wins over the stored one, and `If-None-Match` and
  `If-Range` are answered by that tag. A 304 doesn't repeat `content-type` and `content-encoding`,
  so give a new tag when one of those changes while the file doesn't. Give each encoding of a file
  its own tag (`"v1"` and `"v1-br"`), or a resumed download can join two of them. A tag is visible
  ASCII with no space or quote in it; the file's sha256 is sent in place of any other. A file with
  no sha256 kept (put in the bucket by something else) has no `ETag` unless you give one.
- **Compressed files:** a file stored compressed goes out as it is with its `content-encoding` in
  `headers`. `accepts-encoding?(req "br")` says whether the client names it (on Workers by what the
  client itself sent); add `vary`, so a cache keeps the two apart:

  ```yaml
  defn script(req):
    vary =: hash-map("vary" "accept-encoding" "content-type" "text/javascript")
    if accepts-encoding?(req "br"):
      blob-reply("game.js.br" assoc(vary "content-encoding" "br"))
      blob-reply("game.js" vary)
  ```

Natively, files live in a folder (`app.yaml` `blobs:`, `.data/blobs/` by default; with
`--db FILE`, beside that file) by their sha256, so two keys with the same bytes share one
file, and their keys, sizes and types are in the app's database (the table `_blobs`): back
the two up together. On Workers they are in an R2 bucket bound as `BLOBS`. `gay-server
test --db` keeps them beside the test's database and removes them after the file;
without `--db`, blob asks take scripted answers as any other ask, and a test's reply can
check `blob: key`.

### Uploads straight to the bucket

A file sent through the app is held in memory and stays under `limits.upload-mb`. For bigger
files, `upload-url(store key opts)` signs a URL the client sends the file to itself, straight
into an R2 bucket (or any S3-compatible one). On Workers that is the bucket bound as `BLOBS`, so
the blob asks see the file.

```yaml
# Both routes sit behind the app's own sign-in (`use:`); app.yaml lists R2_ACCOUNT and R2_KEY_ID
# under env: and R2_SECRET under secrets:.
defn store(req):
  hash-map("account" req.env.R2_ACCOUNT "bucket" "my-api-blobs" "key-id" req.env.R2_KEY_ID "secret" req.secrets.R2_SECRET)

defn start-upload(req):
  opts =: hash-map("size" req.body.size "sha256" req.body.sha256 "once" true)
  if (req.body.size || 0) > 200000000:
    json: 413 {"error" "at most 200 MB"}
    ask: upload-url(store(req) str("blob/" req.body.sha256) opts) json

defn finish-upload(req):
  key =: str("blob/" req.body.sha256)
  asks:
    h =: ask(blob-hash(key))
    good =: h.ok && (h.sha256 == req.body.sha256)
    when h.ok && not(good):
      ask: blob-delete(key)
    =>: json(hash-map("ok" good))
```

The answer is `{"ok" true "url" "headers" {..} "expires" ms}`, or `{"ok" false "error" ..}`. The
client sends a `PUT` with those headers and a body of `size` bytes. The bucket refuses another
key, size or type. A 412 (with `"once"`) says the key is there already, so the client goes on to
`finish-upload`.

| Option | Default | Meaning |
|---|---|---|
| `"size"` | needed | The file's size in bytes, 5 GiB at most (the most one `PUT` sends). |
| `"type"` | `application/octet-stream` | The content type the file is kept with. |
| `"sha256"` | none | The file's hash in hex, kept beside it for `blob-head` and `blob-reply`'s `ETag`. |
| `"once"` | `false` | `true` refuses a key the bucket already has (a 412), so nobody changes the file later with the same URL. |
| `"expires"` | `900` | Seconds the URL lasts, a week (604800) at most. |

- The store is `"account"` (R2's account id) or `"endpoint"` (`"https://host"`), `"bucket"`,
  `"key-id"` and `"secret"` (an R2 API token's S3 credentials), and `"region"` (`"auto"`).
- The bucket doesn't check `"sha256"`: until `blob-hash` agrees, the hash `blob-head` and the
  `ETag` give is only what the client promised. Without `"once"`, the URL can also replace the
  file after that check, until it expires.
- `blob-hash` reads the whole file within the request's `limits.deadline-ms`, and on Workers within
  the plan's CPU time, so try it with the largest file the app takes.
- Anyone with the URL can use it until it expires, so give it only to the client that asked.
- A page on another origin needs the bucket's CORS rules to allow `PUT` and those headers.
- `gay-server run` and `wrangler dev` keep their files locally, where no signed URL reaches. There
  an app takes the file with an upload route of its own.

### Crypto

Done by the server, so secrets are compared and checked the safe way:

| Function | What it does |
| --- | --- |
| `sha256(text)`, `hmac-sha256(key text)` | Hex digests; `sha256(text {"out" "base64url"})` (and `hmac-sha256(key text opts)`) gives unpadded base64url, as an OAuth PKCE code challenge is. |
| `same-secret(a b)` | True when equal, compared in time that doesn't depend on where they differ (use it for keys, not `==`). |
| `random-hex(n)` | `n` random bytes as hex. |
| `verify-jwt(keys token)`, `verify-jwt(keys token {"issuer" i "audience" a})` | A login token checked as the relay checks them (signature, expiry, issuer, audience, account; keys as `gay token keygen` makes them): `{"ok" true "account" {"id" "name"}}` or `{"ok" false "error" ..}`. |
| `sign-jwt(key claims)` | `{"ok" true "token" t}` with an `hs256:` or `ed25519-secret:` key, or RS256 with an RSA private key as PEM text of 2048 bits or more (`BEGIN RSA PRIVATE KEY` or `BEGIN PRIVATE KEY`), as a GitHub App signs in to the API. A PEM key in one line may write its line breaks as `\n`. |
| `did-signed(doc did key-id message sig)` | Does `sig` (Ed25519, base64url) sign `message` with the key `key-id` that `did`'s DID document `doc` (as `fetch` gave it) lists for signing? `{"ok" true "multibase" key}` or `{"ok" false "error" ..}`. The registry package checks signed yanks with it. |
| `id-token(token {"issuer" i "audience" client-id "nonce" n "jwks" keys})` | An OpenID Connect ID token's claims, `{"ok" true "claims" {..} "signed" bool}`, after checking `iss`, `aud` (and `azp`), `exp`, `iat`, `nonce` and that `sub` is there. With `"jwks"` (the provider's JWK Set, as its `jwks_uri` answers) it checks the signature too: RS256 (2048 to 4096-bit keys), ES256 or EdDSA; a failure there also says `"keys" false`. Without keys the signature isn't checked, which OpenID Connect allows only for a token the server got straight from the provider's token endpoint over TLS: never give such a call one a browser or a game sent. The auth plugin uses it ([docs/plugins/auth.md](plugins/auth.md#sign-in-with-openid-connect)). |
| `passkey-made(made {"challenge" c "url" u})` | A [passkey](#passkeys) just made in a browser, checked: `{"ok" true "id" i "key" k "alg" a "can-sync" bool "synced" bool}` with the id and the key to keep, or `{"ok" false "error" ..}`. |
| `passkey-check(given key {"challenge" c "url" u})` | Someone who signs in with a [passkey](#passkeys), checked against the kept key: `{"ok" true "can-sync" bool "synced" bool}` or `{"ok" false "error" ..}`. |
| `mail-send(msg)` | One e-mail, on a Cloudflare Worker alone ([Sending mail from a Worker](#sending-mail-from-a-worker)): `{"ok" true}` once Cloudflare has taken it, or `{"ok" false "error" text "code" c}`. |

### Passwords

| Function | What it does |
| --- | --- |
| `password-hash(password)` | `{"ok" true "hash" text}` to store, or `{"ok" false "error" ..}` when the password is under 8 characters or over 256 bytes. Natively an argon2id hash with OWASP's minimum cost (19 MiB, 2 passes), on Workers PBKDF2-SHA256 with 100,000 iterations (WebCrypto's limit there): `$argon2id$v=19$m=19456,t=2,p=1$..` or `$pbkdf2-sha256$i=100000$..`. |
| `password-check(password hash)` | `{"ok" true "match" bool "rehash" bool}`. Both formats are checked on both targets, so a database moves between them. `rehash` is true on a match when the stored hash is the other format or cheaper than this target's: store `password-hash(password)` again then. A nil hash (no such account) takes as long as a real check and never matches, so sign-in timing doesn't tell which names exist. |

Passwords are compared in Unicode NFC, so the same text typed two ways matches. The hashing
runs off the isolate's thread, at most `limits.hashes` at once (each holds 19 MiB; default
one per core); requests past that wait for a turn. In `gay-server test --db` the hashes are
made with a tiny cost, for speed. Neither the password nor the hash is ever logged.

### Passkeys

A passkey signs someone in by a fingerprint, a face or a PIN, and a page that only looks like the
site can't get it. The browser keeps the private key, or a password manager or a phone does; the app keeps the public one.
Each step takes a new challenge, 32 random bytes that work once, for a few minutes:

```yaml
# POST /passkeys: what the page below made, for someone signed in.
defasks add(req):
  kept =: ask(kv-get(str('new-passkey:' req.account.id)))
  gone =: ask(kv-delete(str('new-passkey:' req.account.id)))
  when-not (kept.value && gone.deleted): text(400 'try again')
  opts =: hash-map('challenge' kept.value 'url' req.env.PUBLIC_URL)
  r =: ask(passkey-made(req.body opts))
  when-not r.ok: text(400 r.error)
  _ =: ask(sql('INSERT INTO passkeys (id, account, key) VALUES (?, ?, ?)' r.id req.account.id r.key))
  =>: text('added')
```

```js
const b64 = (b) => btoa(String.fromCharCode(...new Uint8Array(b))).replaceAll('+', '-').replaceAll('/', '_').replace(/=+$/, '');
const bytes = (hex) => Uint8Array.from(hex.match(/../g), (x) => parseInt(x, 16));

// In a click. `challenge` is the hex that random-hex gave; `user` a random id kept with the account.
async function make(challenge, user, name) {
  const c = await navigator.credentials.create({ publicKey: {
    rp: { name: 'My games' },
    user: { id: bytes(user), name, displayName: name },
    challenge: bytes(challenge),
    pubKeyCredParams: [-7, -257, -8].map((alg) => ({ type: 'public-key', alg })),
    authenticatorSelection: { residentKey: 'required', userVerification: 'required' },
  } });
  const r = c.response;
  return { client: b64(r.clientDataJSON), auth: b64(r.getAuthenticatorData()), key: b64(r.getPublicKey()) };
}

async function use(challenge) {
  const c = await navigator.credentials.get({ publicKey: { challenge: bytes(challenge), userVerification: 'required' } });
  const r = c.response;
  return { id: b64(c.rawId), client: b64(r.clientDataJSON), auth: b64(r.authenticatorData), signature: b64(r.signature) };
}
```

To sign in, the app finds the key by the `id` that `use` gives, and asks `passkey-check` with it.

- Both asks check that the page was of `url`'s origin and in no other site's frame, that the
  challenge is this one, that the passkey is for `url`'s host name, and that its owner showed who
  they are. `url` is `https`, or `http` on `localhost`.
- Take `url` from the app's settings (`PUBLIC_URL`), never from the request: a client makes its `Host` up.
- `passkey-made` can't tell who sends it. Let only someone signed in add a passkey.
- `can-sync` says that the passkey may be copied to its owner's other devices, and `synced` that it is.
  One that can't be copied is lost with its device, so ask for a second.
- A passkey is for one host name. After the site moves to another, nobody's old one works, so keep
  another way in.
- ES256, RS256 and EdDSA keys work. Which make of device holds the key isn't asked for
  or checked, and nor is the signature counter, which copied passkeys leave at 0.

### Secrets: keys the app never reads

A name under app.yaml `env:` is a setting: its value is in `req.env`, and the app may show or
store it. A signing key or a webhook secret goes under `secrets:` instead. The app then gets a
handle for it in `req.secrets`, and the server puts the value in where an ask takes a key. A bug
in the app, or a line it logs, can give away the handle and nothing else.

```yaml
# app.yaml
secrets: [WEBHOOK_SECRET]
```

```yaml
defasks hook(req):
  when-not req.secrets.WEBHOOK_SECRET: text(503 'WEBHOOK_SECRET is not set')
  mac =: ask(hmac-sha256(req.secrets.WEBHOOK_SECRET req.text))
  good =: ask(same-secret(str('sha256=' mac) str(get(req.headers 'x-hub-signature-256'))))
  when-not good: text(401 'bad signature')
  =>: text('ok')
```

A handle is text like `gaysecret_WEBHOOK_SECRET_5f0c..._`. It stands for the secret only in the
request that got it (or the scheduled run, or the actor event), so read `req.secrets` each time
and never keep a handle: one from another request fails the ask that names it. So a handle that
got out, in a log or a reply, is of no use to whoever sends it back. A secret with no value has
nil for a handle; refuse the request then, as nil signs and compares like an empty secret.
Scheduled runs and actors get `secrets` in their event, as they get `env`.

The server fills a handle in these places, where the answer is a signature made with the key or
one yes or no about it:

| Ask | Where the handle goes |
| --- | --- |
| `hmac-sha256(key text)` | `key` |
| `sign-jwt(key claims)` | `key` |
| `verify-jwt(keys token)` | `keys` |
| `same-secret(a b)` | one side, either one |
| `upload-url(store ..)` | the store's `"secret"` |

The handle is the whole key: text before or after it fails the ask. `same-secret` answers false
instead, and also when both sides are handles, so a caller who sends a handle they saw isn't let
in: take `Bearer ` off a header before comparing, rather than put it before the handle. Anywhere else (a `text`, a
row, a reply) a handle stays the text it is. No ask's answer holds a secret's value: where
another server or an error message quotes one, as it is or as JSON, a URL, a form or base64 writes
it, the app gets `[secret NAME]` in its place (a value under 8 bytes is not looked for, so make
secrets longer). Compare a secret with
`same-secret`, as `==` compares the handle.

`gay-server lint` knows both mistakes ([lint](lint.md)): `secret-compare` is an error where
`req.secrets.NAME` is compared with `==` or read with `includes?`, `count` and the like, and
`secret-in-env` warns of a name under `env:` that reads like a key, a token or a password.

A secret's value comes from the same places as an `env:` value
([Where `env` values come from](#where-env-values-come-from)); the request after a file is
rotated uses the new value. A name can't be in both lists. On Workers the
value is the Worker's secret of that name ([On Cloudflare Workers](#on-cloudflare-workers)).

#### Sending a secret with fetch

A secret that a request sends says where it may go: which hosts, and which part of the request.

```yaml
# app.yaml
fetch: [api.github.com, discord.com, github.com]
secrets:
  GH_TOKEN: {hosts: [api.github.com]}                 # in the authorization header
  DISCORD_HOOK: {hosts: [discord.com], in: url}       # the whole address is the secret
  CLIENT_SECRET: {hosts: [github.com], in: [body, "header:x-client-secret"]}
  WEBHOOK_SECRET:                                     # a key only: never sent
```

```yaml
defn user(req):
  ask:
    fetch('https://api.github.com/user' {'headers' {'authorization' {'bearer' req.secrets.GH_TOKEN}}})
    \(json(_.body))
```

| Key | Default | Meaning |
| --- | --- | --- |
| `hosts` | none | The hosts a fetch may send the secret to, each written as in `fetch:` and let through by it (`api.example.org` when `fetch:` has `*.example.org`), or `env:NAME` for the host a setting names. With none, no fetch sends it. |
| `in` | `header` | Where in the request it may be, one or a list: `header` (the `authorization` header), `header:<name>` (another header), `url` (and a fetch's `"query"`), `body` (JSON, and a form's or a multipart's fields). |

A header's value takes the handle in its text (`str('Bearer ' handle)`), or one of these:

| Header value | What is sent |
| --- | --- |
| `{"bearer" handle}` | `Bearer <the secret>` |
| `{"basic" [id handle]}` | HTTP Basic: `Basic` and the base64 of `id:<the secret>`. The app can't make this itself, as `base64-encode` of a handle encodes the handle. |
| `{"oauth-basic" [id handle]}` | An OAuth client's HTTP Basic (RFC 6749, 2.3.1): as `basic`, with the id and the secret each written as a form writes them first. |

A host written `env:NAME` is the host of that setting's value, a URL or a host (with its port, when
it gives one): `hosts: [github.com, 'env:GITHUB_BASE']` lets whoever runs the app point it at a
stand-in for GitHub (`GITHUB_BASE=http://127.0.0.1:9771`) without a change to app.yaml. `NAME` is
one of the app's `env:`. While the setting isn't set, the entry names no host, and a value with a
`*` in it names none either.

In the URL and the body, the handle goes where the value belongs (`str(handle '/messages')`,
`{'client_secret' handle}`) and the server puts the value in before it encodes the body. The value
goes into a URL as it is, so keep it there the way a URL writes it. An app can't see whether a
URL that is a secret has a query of its own, so it adds to one with the fetch's `"query"`
(`fetch(handle {'query' {'wait' 'true'}})`), which the server joins after the value is in.
A handle may be a value there too (`{'query' {'key' handle}}`), and is written the way a query writes it.

A handle in a place its `in` doesn't name, or a request to a host its `hosts` don't list, fails
the ask with a message that names the secret. The host is the one the request really goes to. An
`http://` URL sends the secret unencrypted, so write `https://` for a host outside your network. A
handle from another request fails the ask in the URL or a header; in a body it is text like any
other, since a user may have written it. `gay-server test` sends nothing, but checks these rules
on each scripted fetch and fails the test that breaks one.

`hosts` and `in` stop a secret from going where the app never meant it to. They don't stop an app
that sends it, in the allowed place, to somewhere on an allowed host that other people read.

#### Opaque secrets: a value that is no text

A handle is text, so an app can join it to other text, and a place that takes text takes a handle.
`opaque: true` on a secret gives the app a value that is no text instead. The app passes it to an
ask, and nothing else it does with it gives anything to send: `str` of it holds no handle, a reply
or a stored row shows nil, and no text the app builds or a caller sends stands for the secret.

```yaml
# app.yaml
fetch: [discord.com]
secrets:
  DISCORD_HOOK: {hosts: [discord.com], in: url, opaque: true}
  WEBHOOK_SECRET: {opaque: true}
```

```yaml
defn notify(req):
  ask:
    fetch(['https://discord.com/api/webhooks/' req.secrets.DISCORD_HOOK '?wait=true']
          {'method' 'post' 'body' {'content' 'a new report'}})
    \(json(_.ok))
```

An opaque secret goes where a handle goes: the key of the asks in the table above, a header
(alone, or in `{"bearer" s}` and `{"basic" [id s]}`), a leaf of the body, and the URL. A fetch's
URL may be a list of parts for this, texts and secrets, which the server joins. `hosts` and `in`
hold as for any secret.

| What the app does with an opaque secret | What happens |
| --- | --- |
| Passes it to an ask where a key goes, or to a fetch where its `in` allows | The server uses the value. |
| Puts it in any other ask (`kv-put`, `sql`, `publish`, a fetch's method) | The ask fails and names the secret. |
| Puts it in a reply, or turns it to text or JSON | It is nil; `str` gives `#atom[nil]`. |
| Writes the handle's text out, with the nonce another secret's handle shows | The ask fails in a key, a URL or a header; in a body it is text. |
| Keeps it for a later request | The ask that names it fails, as with a kept handle. |

It is nil when the secret has no value, as a handle is. In a test file an opaque secret's handle
is written `gaysecret_NAME_11111111111111111111111111111111_` where the expected ask names it.

#### Secrets in a native plugin

The asks above are the server's own. A native plugin, a Rust crate compiled into a server of your
own (`gay_server::server::start` from your `main`), adds kinds of ask and signers of its own
through [`crates/gay-server-core/src/extend.rs`](../crates/gay-server-core/src/extend.rs), and says
where each takes a secret. The server fills the handle in there and scrubs the answer, as for its
own asks. A plugin in YS, or a WebAssembly one, never gets a value: only compiled-in Rust does.

```rust
use gay_server::extend::{register, AskKind, Extension};
use gay_server::secrets::Sending;
use serde_json::Value;

// {"aws-sign" {"secret" handle "text" t}}: `secret` is the value by now.
fn sign(body: &Value, _now_ms: u64) -> Value { /* a signature of body["text"] */ }

// {"authorization" {"aws-sigv4" [key-id handle]}}
fn sigv4(arg: &Value, to: &Sending, value: &mut dyn FnMut(&str) -> Result<String, String>) -> Result<String, String> {
    let secret = value(arg[1].as_str().ok_or("wants [key-id secret]")?)?;
    Ok(/* the header for to.method and to.url, signed with secret */)
}

static AWS: Extension = Extension {
    name: "aws",
    asks: &[AskKind { kind: "aws-sign", keys: &[&["secret"]], run: sign }],
    signers: &[("aws-sigv4", sigv4)],
};

fn main() -> Result<(), String> {
    register(&AWS)?;   // before the server starts
    // ... gay_server::server::start(..)
}
```

| Part | What it is |
| --- | --- |
| `AskKind.kind` | The ask's name: the app writes `{"aws-sign" {..}}`. A name the server or another plugin has is refused. |
| `AskKind.keys` | Where the body takes a secret, each a path of keys (`&["store", "secret"]`). A handle anywhere else stays the text it is. |
| `AskKind.run` | Answers from the body, at once: `fn(body, now_ms) -> Value`. It does no network and doesn't wait. |
| `signers` | Header values by name, as `bearer` and `basic` are: `fn(arg, to, value)`. `value(text)` gives the secret a handle stands for, checked against its `in` and `hosts` as any header is, or the text itself. `to` has the request's method and URL, the fetch's `"query"` in it, for a signature over them. It doesn't have the body or the other headers: an app that signs those too passes them in `arg`. |

Name a key place only where the answer is made from the secret, a signature or a MAC, and doesn't
hold it. The scrubber takes an echoed value out of an answer, in the forms it knows, but an ask
that hands a secret back in another form gives it to the app.

### Channels: pub/sub between requests

A request can subscribe to named **channels**, and any handler (or a scheduled run) can
publish to one. A channel is only a name: it needs no setup, has no seats and no start, and is
gone when nobody subscribes, like a Socket.IO room or a Nakama stream. Apps use them for live
fan-out where people come and go: a shared whiteboard, chat, "your save changed on another
device". (The relay's rooms are different: they are lockstep sessions with fixed seats.)

The quickest way is `channel-events`: a stream of server-sent events from channels.

```yaml
routes =::
- [GET,  /rooms/:room/events, events]
- [POST, /rooms/:room/say,    say]

defn events(req):
  channel-events: "room:$(req.params.room)" hash-map("as" hash-map("name" req.query.name))

defn say(req):
  ask publish("room:$(req.params.room)" req.body):
    fn(r): json(hash-map("heard-by" r.subscribers))
```

In the browser, `new EventSource('/rooms/a/events?name=ann')` gets a `subscribed` event first
(`{"ok" true "id" n "members" {channel [members]}}`), then each published message as an
unnamed event (`onmessage`; its data is `{"channel" c "data" d}`), and `joined` and `left`
events as others with an `as` come and go. A comment every 15 s keeps proxies from closing
the connection. `opts`: `"as"` (presence data), `"keepalive"` (seconds), `"event"` (a
function from a message to `sse(..)` text, or nil to skip it).

Underneath are asks, for streams of your own or a long poll:

- `subscribe(channels)`, `subscribe(channels member)`: a name or a list; `member` is any
  data the others see. Answers `{"ok" true "id" n "members" {channel [the others' members]}}`.
  The request stays subscribed until it ends: its stream is done, the client goes away, or
  its reply is sent.
- `unsubscribe(channels)`.
- `publish(channel data)`, `publish(channel data except)`: to every subscriber but the one
  whose `id` is `except` (the sender's own stream, say). Answers `{"ok" true "subscribers" n}`.
- `receive(ms)`: the messages that came since the last receive, waiting up to `ms` (and the
  request's deadline) for one. Answers `{"ok" true "messages" [..] "missed" n}`; a message
  is `{"channel" c "data" d}`, `{"channel" c "joined" member}` or `{"channel" c "left"
  member}`. `"gone" true`: the client left; `"closing" true`: the server is stopping, or a reload
  replaced the app (end the stream: the drain doesn't wait for it, and an EventSource
  reconnects to the new version).
- `channel-members(channel)`: `{"ok" true "count" n "members" [..]}` (`count` includes
  subscribers with no member).
- `channel-list(prefix)`: `{"ok" true "channels" [{"name" "count"}]}`, by name.

Limits: names up to 200 bytes, 64 channels per request, messages and members up to 64 KiB as JSON,
and 256 messages or 1 MiB waiting per subscriber, whichever comes first (past that the oldest go,
counted in `missed`, so a slow client can't grow the server's memory). Channels live in the server
process: every isolate and every reload shares them, but several machines behind a load balancer
don't (that needs a broker; not built). As a Cloudflare Worker, each channel is a Durable Object,
which every isolate everywhere reaches (see "On Cloudflare Workers"). In `gay-server test`, channel
asks get answers from the test like fetch; `examples/server/live-board` is a whiteboard built on
them, and `tests/server/live-board.e2e.ys` runs two listeners against a real server and, with
wrangler, against the Worker.

Anything room-shaped (a maximum, an owner, a lobby listing) belongs in a plugin on top:
`channel-list` and `channel-members` give what it needs to know.

### Actors: WebSockets with state

An **actor** holds state for one key (a room, a match, a document) and gets its events one at a
time: a WebSocket joining, a message, a socket leaving, its alarm, a note from another actor.
Its rules are one pure function in main.ys, `actor(state event now)`, which gives back the new
state and what to do. gay-server owns the sockets, the order of events, the timer and a log;
YS only decides. `examples/server/chat-actors` is a chat room per key, and
`examples/server/relay` is the multiplayer relay (lobby, rooms, rejoin, open seats, spectators).

```yaml
# app.yaml
actors:
  room:                     # the kind's name
    path: /room/:name       # a WebSocket to /room/tea joins the actor keyed "tea"
    index: lobby            # /room/ itself joins "lobby" (none: refused)
    handler: actor          # main.ys's function (the default)
    limits: {sockets: 32, message-bytes: 2048, messages-per-sec: 10, burst: 20}
    messages:               # each message type a socket may send, and its schema
      say: {type: map, extra: false, keys: {type: string, text: {type: string, max: 500}}}
```

When the paths of two kinds both fit a WebSocket's path (`/:name` and `/_rooms/:name` both fit
`/_rooms`), the kind with the longer fixed part before the key wins.

```yaml
# main.ys
defn actor(state event now):
  cond:
    event.type == "open":
      =>: hash-map("state" assoc(or(state hash-map()) str(event.socket) "guest")
                   "send" vector(hash-map("to" event.socket "text" "welcome")))
    event.type == "message":
      =>: hash-map("send" vector(hash-map("to" "others" "text" event.text)))
    event.type == "close":
      left =: dissoc(state str(event.socket))
      =>: hash-map("state" when(seq(left) left))
    else: nil
```

The event is `{"type" "actor" "key" "sockets" [ids open now] "log" {"entries" "bytes" "full"} "env" "secrets"}`
(`env` is the app's `env:` values and `secrets` the handles of its `secrets:`, as handlers see them)
and, by type:

| type | also |
| --- | --- |
| `open` | `socket` (a number, from 1, never reused in the actor), `ip`, `query` (the URL's query as a map), `transport` (`"websocket"` or `"webtransport"`) |
| `message` | `socket`, `text` (the frame as sent), and `data` (the message read and checked) when the kind has `messages:`; `datagram` true when it came as a WebTransport datagram |
| `close` | `socket`, `code`: a name (`"normal"`, `"going-away"`, `"unsupported"`, `"no-status"`, `"abnormal"` when the connection just broke, `"policy"`, `"too-big"`, `"error"`) or the number for any other code |
| `alarm` | the alarm set by an earlier reply went off |
| `tell` | `from` `{"actor" "key"}`, `data` |

`now` is the time in ms. The reply is a map (nil: do nothing), every key optional:

| key | does |
| --- | --- |
| `state` | the actor's new state (left out: unchanged) |
| `send` | `[{"to" 3 "text" ..}]` in order; `to` is a socket, a list of them, `"all"` or `"others"` (all but the event's socket); `json` in place of `text` sends a value as JSON; `"datagram" true` sends it to a WebTransport socket as a datagram (see below); `"replay" n` sends the log's entries whose `at` is n or more, and those with no `at` |
| `close` | sockets to close, `[3]` or `[{"socket" 3 "code" 4000 "reason" ".."}]`, after the sends; `code` is `"normal"` (the default), `"going-away"`, `"policy"`, `"error"` or an app's own number from 3000 to 4999 |
| `alarm` | an `alarm` event in this many ms (replaces the one set before); nil: none |
| `log` | entries to keep, `["text" {"at" 12 "text" ".."}]`, for replays (a game's inputs, a chat's lines) |
| `log-reset` | true: empty the log first |
| `tell` | `[{"key" "lobby" "data" ..}]`: a `tell` event for another actor (`"actor" kind` for another kind) |

An actor starts with nil state on its first socket (or tell), and ends once its state is nil, it has
no sockets and no alarm. Between events its state is kept as JSON, so a reload (a save in dev,
SIGHUP) runs the next event on the new code with the same state. Events of one actor never run at
once; different actors run on all the isolates. A reducer can ask only for what needs no I/O:
`crypto` (hashes, HMAC, JWT checks, ..) and `random` (with `all`), up to 64 asks an event; sql, kv,
fetch and the rest are refused, as they would hold the actor's queue. An error in it is logged and
changes nothing (a failed `open` closes that socket with `"error"`, 1011).

Before the reducer sees a frame, gay-server checks it against the kind's `limits` and `messages:`. A
frame over `message-bytes`, or faster than `messages-per-sec` (with `burst`) or `bytes-per-sec`,
closes the socket (`"too-big"` 1009, `"policy"` 1008). With `messages:`, a frame is read as a map
(KYAML, the multiplayer wire's strict flow-style YAML, so JSON too:
[multiplayer.md](multiplayer.md#messages)) whose `type` names its schema ([schema.md](schema.md));
one that doesn't fit is answered with `{"type": "error", "message": ".."}` and goes no further. Only
text frames are taken; the server pings each socket every 30 s. A socket that sends faster than its
actor runs is read again once the actor has caught up (a WebTransport datagram is dropped
meanwhile), and one told to close has 30 s to take what was sent to it before. `limits`, with their defaults (the
relay's):

```yaml
limits:
  message-bytes: 1048576
  messages-per-sec: 1200
  burst: 2400
  bytes-per-sec: 4194304
  sockets: 64       # per actor; more get a 503 before the WebSocket opens
  per-ip: 32        # sockets from one address across the kind (0: no limit); then 429
  actors: 1000      # of this kind alive at once; then 503
  log-mb: 64        # past this the log is dropped and the event's log.full is true
  logs-mb: 512      # all the kind's logs together: past it, a log that would grow is dropped
```

`/metrics` counts `gay_server_actors`, `gay_server_actor_sockets` and
`gay_server_actor_log_bytes`. On Cloudflare Workers each actor is a Durable Object (see "On
Cloudflare Workers"), which keeps its log in its own storage, so `logs-mb` is native only.

To try a client on a slow network from one machine, `gay-server run` (or `dev`) takes
`--lag MS --jitter MS [--lag-seed N]`: everything an actor's sockets are sent waits `MS`
milliseconds, give or take up to the jitter (at most 10,000 each). Text and closes keep their
order, as on a real connection; WebTransport datagrams each wait on their own, so jitter can
reorder them. Off by default; a test option only.

#### WebTransport

A kind with `webtransport: true` also takes WebTransport sessions (HTTP/3 over UDP) to its path,
for messages that may be lost but must not wait, such as a game's inputs:

```yaml
webtransport: {port: 7878}  # UDP; the default is the HTTP port's number
actors:
  room: {path: /:name, webtransport: true}
```

A session joins the actor as one more socket, under the same `limits` and `messages:`, with
`transport: "webtransport"` in its `open`. Each datagram is a `message` with `datagram` true,
and each bidirectional stream the client opens and finishes is one `message`. A `send` to the
session goes on the stream of its last message (and finishes it), or on a new stream the server
opens; with `"datagram" true` it goes as a datagram, dropped if it doesn't fit in one (about
1,200 bytes). A frame refused by `messages:` is answered on its stream; a refused datagram is
dropped. The events of such a kind carry `webtransport`: `{"port" 7878 "hashes" [..]}`, for the
app to hand its clients. Without `--tls` (or app.yaml `tls`) the certificate is self-signed and
renewed every 12 days; browsers take it by the SHA-256 in `hashes`
(`serverCertificateHashes`). With a certificate, `hashes` is left out and clients check it by
name. A connection has 10 seconds to ask for a session, and there are at most 512 that haven't yet,
32 from one address. A client has at most 32 streams open at once, and one that doesn't take a
message in 10 seconds is closed (`"policy"`). WebTransport is native only (the `webtransport` cargo feature, on by default): on Workers
these kinds take WebSockets alone. `examples/server/relay` offers it to fixed rooms, as the
engine's relay did; `crates/gay-server/tests/webtransport.rs` shows a client.

### Middleware

Middleware is a function from a handler to a handler:

```yaml
defn need-key(next):
  fn(req):
    refused =: json(401 hash-map("error" "send the API key as a Bearer token"))
    if req.secrets.API_KEY:
      ask(same-secret(req.secrets.API_KEY str(bearer(req))) \(if(_ next(req) refused)))
      refused
```

The key is one of the app's [secrets](#secrets-keys-the-app-never-reads), so the server
compares it: `==` on `req.secrets.API_KEY` compares the handle, and `gay-server lint` says so
(`secret-compare`).

To change the reply, wrap with `after`, which also waits through any asks the handler
makes: `after(next(req) \(add-headers(_ hash-map("x-served-by" "ys"))))`.

`cors` answers preflights and lets any origin call (it allows the `range` and `if-range` request
headers and exposes `content-range`, `content-length`, `accept-ranges` and `etag`, so a page can
read part of a `blob-reply`); `cors-with(headers)` sets your own. Helpers: `header(req name)`,
`bearer(req)`, `accepts-encoding?(req coding)`, `add-headers(reply headers)`, `append-header(reply name value)`, `url-encode(text)`
(for a query or form value: `a b&c` is `a+b%26c`), `base64-encode(text)` (standard base64, for
`Authorization: Basic`), `time-text(ms)` (a time such as `req.now` as `2026-12-28T14:00:00Z`).

The prelude also has the engine's helpers that need no engine: `coll`, `math`, `det`, `rng`,
`events` and `fsm` (docs/prelude/).

### Built-in plugins

app.yaml `requires:` loads built-in plugins before main.ys, as a game's `requires:`
does. gay-server has the ones that need no engine:

| Plugin | What it does |
|---|---|
| [template](plugins/template.md) | text and HTML pages from `{{ }}` templates: layouts, partials with locals, one block alone for htmx-style updates. [`examples/server/pages`](../examples/server/pages/) uses it |
| [session](plugins/session.md) | sessions on kv with an HttpOnly cookie, `session/need-account`, sign out everywhere, cookie helpers, CSRF middleware (Sec-Fetch-Site/Origin and a per-session token) |
| [rate-limit](plugins/rate-limit.md) | fixed-window limits by address or any key, as middleware or a step, one `kv-add` per request |
| [auth](plugins/auth.md) | accounts: names and passwords, sign in with GitHub or any OpenID Connect provider (state, PKCE, nonce; a fake provider app for tests), linking, API tokens, link codes for games, accounts for players who type nothing (`auth/PLAYER-ROUTES`); its own tables |
| [admin](plugins/admin.md) | the operator's page at `/admin`, behind one key: tables, rows and buttons that the app and its plugins name, and a log of what was done |
| [email](plugins/email.md) | sending e-mail through Resend, Postmark or Cloudflare Email Service (providers as data), or to the log |
| [email-link](plugins/email-link.md) | sign-in links by e-mail, on auth and email: one-use links that make an account, sign in to one or add an address to it |
| [webdriver](plugins/webdriver.md) | for [`gay script`](scripts.md), not for apps: a real browser driven over WebDriver, to test a page or a game's browser build |
| [quick-match](plugins/quick-match.md) | a matchmaking queue for games: players by mode and rating, a wider range the longer they wait, your own rule, a relay room for each match; its own table. `examples/server/quick-match` is an app on it |
| [share](plugins/share.md#a-relay) | a relay for the clips and bug reports of games: checks, files with links that can't be guessed or signed bucket uploads, Discord messages, your own notifiers, a page for the operator; its own tables and blobs. `examples/server/share-relay` is an app on it |
| [cloud-save](plugins/cloud-save.md#a-server-for-your-game) | the save slots of the `auth` plugin's accounts: versions, a guard for saves from a newer version of the game, limits for each game, the operator's screen. Its other half is in the game |
| [creation-links](plugins/creation-links.md#a-server-for-your-game) | players' [creations](creation.md) shared by a link, without accounts: uploads checked by the server, a page for each work, deleting with the key that uploaded it, reports, taking a work down; its own tables and blobs. `apps/gaymeroom` is an app on it |
| [registry](plugins/registry.md) | a package registry for `gay pkg`: index, search, files, publish (the `.gay` checked by the server), yanks and owners; its own tables and blobs. `examples/server/registry` is an app on it |
| [shelf](plugins/shelf.md) | a shelf of [cartridges](cartridges.md) for shell games: uploads with an API token (each `.gay` checked by the server), `shelf.json` lists, private shelves by code, the files; its own tables and blobs. `examples/server/cart-shelf` is an app on it |
| [html](plugins/html.md) | HTML as YAML data, Pug-style (`div.card#id(attr=value)`), escaped by default, rendered on its own or as a template; `requires: [html]` loads template too. `/shelf` in `examples/server/pages` uses it |

A native plugin's name works there too. Every isolate has the native plugins
(docs/plugins.md), so `requires: [markdown]` loads nothing more; it says the app
uses [Markdown](markdown.md): `md/page(text opts?)` gives a web page's HTML, with an
id on every heading, the front matter's text and the outline, and shows HTML in the
text as text unless `{"raw-html" true}`. `yaml/load(text)` reads the front matter (or
any YAML) as data, with the engine's own loader. `/about` in `examples/server/pages` uses both.

A name gay-server doesn't have is an error when the app loads. So are two plugins that define the
same public name, the app's own [WebAssembly ones](#webassembly-plugins) included. A plugin's `defn-`
functions are its own, so `main.ys` can use their names ([Names](plugins.md#names)).

A plugin may keep tables of its own: its `migrations/*.sql` run before the app's, once
each, named `<plugin>/<file>` in `_migrations`, on gay-server and on Workers alike.

### WebAssembly plugins

For work that is too slow in YS, an app brings a function of its own, written in Rust or anything that
builds a WebAssembly module. It is the plugin games use, in the same files
([WebAssembly plugins](plugins.md#webassembly-plugins) says how to write one), so one module can serve a
game and its server:

```text
my-api/app.yaml                  requires: [terra]
my-api/plugins/terra/plugin.yaml
my-api/plugins/terra/terra.wasm
```

```yaml
defn height(req):
  json: terra/fbm(parse-double(req.query.x) parse-double(req.query.y) 5)
```

- **It is compiled.** gay-server turns the module into machine code when the app loads
  ([wasmtime](https://wasmtime.dev)), once for all isolates. Heavy work inside a module runs about
  ten times as fast as in a game, which interprets it. A call itself costs as much as a call to a YS
  function, so many small calls gain less.
- **The same limits hold.** A call counts in `limits.cpu-ms` and stops there, an endless loop too.
  A module imports nothing, so it can't reach files, the network, the clock or a secret. It has at
  most 64 MB of memory in each isolate, which `limits.memory-mb` doesn't count. Each instance also
  reserves 4 GB of addresses, not memory, so the app doesn't load under a tight `ulimit -v`.
- **A function keeps nothing between calls**, as each isolate has an instance of its own.
  `gay-server test` calls every plugin function twice and fails when the answers differ.
- **A call that fails is an error `main.ys` can catch**, and the next call gets a fresh module.
- **Reloads, `lint`, one-file builds and [Workers](#on-cloudflare-workers)** take the `plugins/` folder
  along with the rest of the app.

Numbers come out as in a game, bit for bit, with two exceptions: the inner bits of a NaN inside the
module, and how deep a function may call itself. A server that computes a game's result again, to check
a score, can't have even those. It names the plugin under `same-as-game`, and the plugin runs on the
games' own interpreter:

```yaml
requires: [rules]
same-as-game: [rules]
```

#### Working on stored files

A picture to shrink or a level to check is too large to pass through YS. `plugin-file` gives a
function the bytes of [stored files](#files-blobs) and keeps the bytes it gives back as another file:

```yaml
defn shrink(req):
  from =: str('pictures/' req.params.name)
  ask plugin-file('thumb-shrink' from str('small/' req.params.name) [320] {'type' 'image/png'}):
    fn(r): json(r)
```

| Call | What it does |
|---|---|
| `plugin-file(function from to args=[] opts={})` | Calls the plugin function named `function` with the bytes of the file under the key `from` (or of each key in a list, up to 16), then `args`. |

- **Bytes it gives** are kept under `to`, over a file that is there, with the content type
  `opts` `"type"` (`application/octet-stream` unless given). The answer is `blob-put`'s:
  `{"ok" true "key" k "size" n "sha256" hex}`.
- **Anything else it gives** is the answer's value, `{"ok" true "value" v}`, and no file is kept. `to`
  is nil for a function that only looks at a file.
- **What goes wrong is an answer**, `{"ok" false "error" why}`, with `"missing" true` for a key that isn't there.
- **The function takes data, not only numbers.** In Rust its first arguments are
  `gay_guest_abi::Val::Bytes`, and it gives a `Val::Bytes` back
  ([Writing one in Rust](plugins.md#writing-one-in-rust)).
- **Each call has a module of its own**, which ends with it. It runs beside the isolates, so other
  requests are answered meanwhile, and it stops at the request's deadline (`limits.deadline-ms`);
  `limits.cpu-ms` doesn't count it. As many run at once as the machine has cores, and the rest wait.
  On Workers it runs in the isolate, under Cloudflare's own CPU limit.
- **Files are at most 16 MB together**, and so is the one it gives. The module's 64 MB of
  memory holds the files, their copy as `Val::Bytes`, and the function's own work.
- **A `same-as-game` plugin takes no files**: its interpreter is too slow for them.

An app's own plugin is `kind: wasm`; gay-server doesn't load other kinds from an app's folder.

### Content and static files

An app can't read files while it runs, but it can name folders to read when it loads:

```yaml
# app.yaml
content: [content, views]   # text the app reads as data
static: public              # files sent as they are, before the routes
static-cache: "public, max-age=3600"   # optional; the default asks each time
static-headers:                          # optional; more headers on every static file
  access-control-allow-origin: "*"       # pages on other origins may load them
```

- **`content:`** folders hold text: Markdown pages, templates, YAML. `content-file(path)`
  gives a file's text by its path from the app folder (`"content/guide.md"`), or nil;
  `content-paths(prefix)` gives the paths that start with `prefix`, sorted
  (`content-paths("content/docs/")`). Each isolate has its own copy, so they are limited to
  32 MB in all, and must be UTF-8. Pictures (except SVG), sounds, videos and fonts in them are
  left out, so a docs folder can be content with its pictures beside the pages.
- **`static:`** is one folder whose files are served for GET and HEAD before any route
  is tried: `public/css/site.css` at `/css/site.css`, `public/docs/index.html` at `/docs/`
  (and `/docs` redirects there), `public/about.html` at `/about` too. Each reply has its
  `content-type` (by extension), an `etag`, and `cache-control` (`static-cache`, by default
  `public, max-age=0, must-revalidate`: browsers keep the file but check it is the same,
  and get a 304 when it is). A path the folder doesn't have goes to the routes as usual.
- **`static-headers:`** adds headers to every static reply. Static files are sent before the
  routes, so middleware such as `cors` never sees them: a game's browser build on another
  origin that draws `http-image`s from the folder needs
  `access-control-allow-origin: "*"` here. It can't set `content-type`, `etag` or
  `cache-control` (that is `static-cache`).

Hidden files (`.git`, `.DS_Store`) are left out of both, except a `.well-known/` folder. Links
are followed, so `content/docs` may link to a folder elsewhere; `gay-server build --target workers`
won't write its `public/` over one of the app's own folders. `gay-server dev` reloads when any of
them changes; `gay-server test` serves the static files too, so a test can check one
(`reply: {text: ...}`). As a Worker, the content goes into `app.js` and the static folder
into Cloudflare's [static assets](https://developers.cloudflare.com/workers/static-assets/)
(see "On Cloudflare Workers"). `examples/server/pages` reads `/about` from `content/about.md` and
serves `public/site.css`.

### Serving a folder

`gay-server static <folder>` serves files with no app, to look at a web export or a generated site
on your own machine:

```bash
gay bundle examples/games/pong --web --out out/pong-web
gay-server static out/pong-web      # http://127.0.0.1:8787
```

Paths name files as they do in `static:` above, and hidden files are left out. A symbolic link is
followed, also to a file outside the folder, so look for such links before you pass `--host`.

Each file is read from disk when it is asked for, so the folder has no size limit and a changed file
shows at the next load. Replies have an `etag` from the file's size and time, and answer `range`
requests. The command doesn't read `_headers` and doesn't list a folder that has no `index.html`.

| Option | Default | Meaning |
|---|---|---|
| `--port N` | `8787` | The port; `0` takes a free one. |
| `--host ADDR` | `127.0.0.1` | The address to listen on. `0.0.0.0` lets other machines on the network in, such as a phone. |
| `--quiet` | off | No line for each request. |

### htmx

[htmx](https://htmx.org) lets a page send requests from its own elements
(`button(hx-post=/like hx-target=#count)`) and swap the HTML that comes back into the page.
The server only answers with HTML, often a small part of a page, and the prelude has the
headers htmx sends and reads:

| Call | What it does |
|---|---|
| `htmx?(req)` | true for a request from htmx (`HX-Request`), but not for a history restore, which wants the whole page |
| `htmx-target(req)` | the id of the element htmx will swap (`HX-Target`), or nil |
| `htmx-view(req page part)` | `html(part())` for htmx and `html(page())` otherwise, with `Vary: HX-Request` |
| `htmx-trigger(result events)` | fire events in the browser after the swap (`HX-Trigger`): a name, a list of names, or a map of name to detail |
| `htmx-retarget(result selector)`, `htmx-reswap(result how)` | swap somewhere else, or another way (`innerHTML`, `beforeend`, ...) |
| `htmx-push-url(result url)` | put url in the address bar and history |
| `htmx-redirect(url)`, `htmx-refresh()` | a full page load of url, or a reload |

The `result` helpers wrap any answer, asks included, as `after` does. With the
[html](plugins/html.md) plugin, a page is a tree with `block`s, and the part is one of
them: `htmx-view(req \(html/render(page data)) \(html/render-block(page "items" data)))`.

[`examples/server/htmx-todo`](../examples/server/htmx-todo/) is a todo list in about 150 lines: adding,
checking and deleting answer with one `<li>`, an `HX-Trigger` event makes the counter load
itself, search swaps the list block as you type, and the form still works without
JavaScript. It loads htmx 2.0.4 from unpkg with Subresource Integrity, so the app serves no
script of its own.

### Headers on the server's own errors

The server answers some errors itself, with JSON: a body that is too large (413) or can't be read
(400, 408), a request past its deadline (504), an error in the app's code (500), a `blob-reply`
whose file isn't there (404), a connection or a WebSocket past its limit (503, 429), and the route
table's 404 and 405 unless main.ys defines `not-found` and `not-allowed`. `error-headers` in
app.yaml gives them headers:

```yaml
error-headers:
  content-security-policy: "default-src 'none'; sandbox"
  cache-control: no-store
```

- A site that serves other people's pages wants a `content-security-policy` here. A page can open
  an error on its own origin in a frame, and work from there without the page's own policy.
- It can't set `content-type`, `content-length` or `retry-after`, which the server sets. A header
  that middleware gave a 404 or 405 stays as it is.
- The app's own replies don't get these, whatever their status. Static files have
  `static-headers`.
- A few errors come from below gay-server and have no such headers: a URL or headers too long to
  read (414, 431), a malformed request (400), and on Workers what Cloudflare answers itself (its
  `/cdn-cgi/` pages, a Worker over its limits). A page can bring some of those about, so
  `error-headers` alone doesn't hold an untrusted page in. Give each one its own origin, and a
  policy with `frame-src 'none'` and `object-src 'none'`, so that it can't embed them.

## app.yaml

Every key is optional:

```yaml
port: 8787            # --port overrides
host: 127.0.0.1       # 0.0.0.0 to listen on every interface (--host)
isolates: 0           # threads, each with its own runtime; 0: one per core (--isolates)
main: main.ys
fetch: [api.example.com, "*.example.org", localhost:9000]
env: [API_KEY]        # what req.env holds
secrets: [SIGNING_KEY]  # keys the app holds only a handle for, in req.secrets; or a map with where a fetch may send each, and `opaque: true` (see "Secrets")
trust-proxy: false    # read the client address from X-Forwarded-For (only behind a proxy that sets it)
db: .data/app.sqlite  # the sql and kv asks' database (--db overrides)
blobs: .data/blobs    # the blob asks' files (with --db, beside that file)
tls: {cert: cert.pem, key: key.pem}   # HTTPS (--tls CERT KEY); none by default
metrics: 127.0.0.1:9090               # Prometheus metrics (--metrics); none by default
cron: ['*/15 * * * *', '0 3 * * mon'] # when to call scheduled(event); see "Scheduled runs"
jobs: {check-score: {tries: 5}}      # functions that run in the background (docs/server-jobs.md)
requires: [template]  # built-in plugins to load (see "Built-in plugins"), and the app's own (see "WebAssembly plugins")
same-as-game: []      # own plugins that run exactly as in a game, about ten times slower
content: [content]    # folders of text read at load (see "Content and static files")
static: public        # a folder served as it is, before the routes
static-cache: "public, max-age=0, must-revalidate"   # the static files' cache-control
static-headers: {access-control-allow-origin: "*"}  # more headers on the static files
error-headers: {cache-control: no-store}   # headers on the server's own errors (see "Headers on the server's own errors")
workers: {name: my-api, d1: <database id>, r2: my-files, vars: {MODE: demo}, logs: true}  # build --target workers only (see "On Cloudflare Workers")
actors: {room: {path: /room/:name, limits: {sockets: 32}, messages: {..}, webtransport: true}}  # WebSockets with state (see "Actors")
webtransport: {port: 7878}   # UDP port for kinds with webtransport: true (default: port's number)
limits:
  cpu-ms: 100         # CPU time of one call into YS (a handler or an ask's function)
  memory-mb: 128      # memory one call into YS may allocate and keep
  body-kb: 1024       # larger bodies (JSON, forms, text) get a 413
  upload-mb: 10       # larger uploads (see "Uploads") get a 413
  deadline-ms: 30000  # a whole request, reading the body and asks included; then a 408 or 504
  asks: 64            # per request
  jobs-at-once: 0     # background jobs running at once; 0: as many as isolates
  job-asks: 1000      # asks in one run of a job
  drain-ms: 10000     # on SIGTERM, how long requests in flight (and jobs) get to finish
  hashes: 0           # password hashes at once (19 MiB each); 0: one per core
  connections: 10000  # client connections open at once; one more gets a 503. 0: no limit
```

A key it doesn't know is an error that lists the ones it does.

A client gets 10 seconds to send a request's headers, so an HTTP/1 connection that sends nothing
for that long is closed. A connection whose client takes none of a reply's bytes for two minutes is
closed too; a slow one that keeps reading isn't. The server sets `content-length`, `transfer-encoding` and `connection`
itself, so a reply's own values for them are dropped.

Past `limits.connections`, a new connection gets a 503 with `retry-after: 1` and is closed; the
ones already open go on. A WebSocket counts until it closes, and so does a browser's connection
kept open between requests. WebTransport sessions don't count: `actors` has its own limits for
them. Each connection takes a file descriptor, so keep the limit below the process's own
(`ulimit -n`, `LimitNOFILE` in systemd), which is often 1024. A reload picks up a new limit.
Requests wait for a free isolate until their `deadline-ms`; one whose client has left by then
doesn't run, and past 1,000 waiting for each isolate the next gets a 503.
The limit counts every client together, so in production put a proxy that limits each address in
front: without one, a single client can take all the places.

## Scheduled runs (cron)

app.yaml `cron` lists schedules, and when one comes due the server calls main.ys's
`scheduled(event)`:

```yaml
cron: ['*/15 * * * *', '0 3 * * *']
```

```yaml
defn scheduled(event):
  if event.cron == '0 3 * * *':
    ask sql('DELETE FROM scores WHERE at < ?' (event.time - (30 * 86400000))): \(nil)
    ask fetch('https://api.example.com/health'): \(_.ok)
```

- A schedule is five fields, `minute hour day-of-month month day-of-week`, in **UTC**,
  as Cloudflare's Cron Triggers read them: `*`, a number, a range `1-5`, a step (`*/15`,
  `0-30/10`, `5/10`), lists (`1,15`), and month names (`jan`). Day of week takes names
  only (`mon`, `mon-fri`, `*/2`): Cloudflare counts 1 as Sunday where most crons count it
  as Monday, so a number is refused rather than run on different days here and on
  Workers. With both day fields set (not `*`), a day that matches either runs. `L`, `W`,
  `#` and `@daily` aren't read.
- `event` has `cron` (the schedule as app.yaml has it, spaces evened out), `time` (when it
  was due, ms), `now`, `env`, `secrets` and `id`. It asks as a handler does (storage, fetch, sleep),
  with the same limits and deadline. What it ends with goes only in the log: `cron
  "*/15 * * * *" 204 0.4 ms`. An error is logged with the run's id and counted in metrics
  (`gay_server_scheduled_failures_total`).
- Each schedule runs once per isolate set, not once per isolate, on whichever isolate is
  least busy. A run that is still going when the next one comes due doesn't stop it, so
  two can overlap.
- With `cron` set, main.ys must define `scheduled`, or the app doesn't load. A reload
  (save in dev, SIGHUP) picks up a changed `cron`.
- To run one now: `GET /__scheduled?cron=*/15+*+*+*+*` (without `cron`, app.yaml's first).
  It answers when the run ends, with `{"cron" .. "ran" {status, json, ..}}`. It is on in
  `dev`, and in `run` only with `--test-scheduled`, as `wrangler dev --test-scheduled`
  has it.

## Isolates

Each isolate is a thread with its own runtime and its own copy of the app: nothing is
shared between them, and the order requests reach them is not fixed. A global in main.ys
is fine for a constant or a cache, but not for data every request must see: that goes in
storage.

A handler that runs past `cpu-ms` (an endless loop) stops with a 500, and the isolate goes
on. So does one that allocates more than `memory-mb` in one call (a runaway list): what it
built is freed, and other isolates never notice. The budget is per call into YS (the
handler, or one ask's function), counted on the isolate's thread. A crash inside the
runtime fails the requests that isolate holds and loads it again.

## Static export

`gay-server export <app>` writes the app as a static site: every page is requested from
the app, in the same process, and written as a file, so a static host (GitHub Pages,
Cloudflare Pages, a bucket) can serve it with no server. The pages are made exactly as
`gay-server run` makes them, asks included.

```bash
target/release/gay-server export examples/server/docs-site                # into examples/server/docs-site/dist/site
target/release/gay-server export examples/server/docs-site --out out/site
```

- **Which pages:** main.ys's `export-paths()` gives a list of paths, or `/` when it has
  none. Then export follows every link and asset (`href`, `src`) in the HTML it gets back
  that stays in the site, unless `--no-crawl`. Links with a scheme (`https:`, `mailto:`) or
  `//host` are left alone, and so are links with a query (`/search?q=`), which a static
  file can't answer; export lists them.
- **Broken links:** a link that doesn't answer 200 is reported with the page it is on, and
  export exits with 1 once it has written the rest.
- **Missing anchors:** a link's `#name` to a page the app made is checked against that
  page's `id`s (and `name`s), so a link to a heading that was renamed shows up. It is a
  warning, unless `--strict-anchors` makes export exit with 1 for it too. A `#` part with
  `=`, `/`, `?` or `&` in it (`#room=a&seat=2`, `#/route`) is data for the page's script
  and isn't checked, nor is a link to a file from `static:` (`play.html#pong`).
- **Files:** `/` is `index.html`, `/docs/` is `docs/index.html`, an HTML page at `/about` is
  `about.html` (static hosts serve that at `/about`, and so does `static:`), and any other path is
  written as it is (`/feed.xml`). `/404.html` may answer 404: it is the page static hosts send for a
  path they don't have, so list it in `export-paths` and let `not-found` make it. A redirect becomes
  a small page that sends the browser on; export follows it only when it stays on the site and has
  no query.
- **Static files:** the `static:` folder is copied as it is.
- **The folder:** export writes a `.gay-export` file into it, and only writes into a
  folder that has one, or that is empty or missing. It clears that folder first, so pages
  from an earlier export never linger, and it never deletes a folder it didn't write.
  `--db FILE` uses that database for the asks, as `run --db` does.

Links that work in both places are root-relative (`/docs/care`) or relative to a page's
own folder (`care` from `/docs/lighting`), as md/page's `"md-links" ""` makes them.

[`examples/server/docs-site`](../examples/server/docs-site/) is a small documentation site: Markdown pages
with front matter in `content/pages/`, templates in `content/views/`, a nav of every page,
a table of contents per page, a 404 page and `public/style.css`. Its `export-paths` lists
the pages from `content-paths`:

```yaml
defn export-paths():
  concat: vector('/' '/404.html') map(\(str('/docs/' _.name)) pages)
```

[`website`](../website/) is the project's own website: a home page, and this
repo's `docs/` and README as pages. `content/docs` and `public/docs` link to `docs/`, so the
pages and their pictures are the docs as they are on the branch; links between docs become
links between pages, and links to other files of the repo go to GitHub. `cargo xtask check`
exports it, so a doc that links to a missing page fails the check. Its `wrangler.toml` puts the
exported folder on Cloudflare as static assets only, with no Worker script:
`gay-server export website`, then `npx wrangler deploy` in `website`.
Its search box (`/` focuses it) searches every `##` and `###` section of the docs, fzf-style
(`mdpg` finds md/page), in YS: `public/search.ys` runs in the browser on a wasm module
with only the YS runtime (`scripts/build-web.sh search`, about 0.7 MB gzipped, loaded when
the page is idle), over `/docs/search.json`, which `main.ys` makes from the docs. The module
is not in the export: the workflow puts it at `/search/` (locally, copy `web/search/pkg/` to
`dist/site/search/`).
The **Website** workflow (Actions > Website > Run workflow) does both from a branch, given
the `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID` repository secrets.

## Errors and reloads

An error in a handler is a 500 with the request's `id`, and the log has the whole error
with the YS file and line. With `dev`, the reply has it too.

`dev` watches the folder (not `test/`). On a change it loads the app into a new set of
isolates, sends new requests there, and lets the old ones finish. If the new code doesn't
load, the old version keeps serving and the log says why. `run` reloads the same way on
`SIGHUP`.

## In production

`gay-server run` is the production mode: no reload on save, short 500s (the error goes to
the log with the request's id), and:

- **Stopping:** SIGTERM or Ctrl-C stops taking connections and lets the requests in flight
  finish, for up to `limits.drain-ms` (10 s), then exits. That is what `docker stop` and
  systemd send.
- **Reloading:** SIGHUP loads the app again (main.ys, app.yaml, migrations) into new
  isolates; the old ones finish their requests. A version that doesn't load leaves the old
  one serving.
- **HTTPS:** a proxy in front (Caddy, nginx, a tunnel) is the usual way, with `trust-proxy:
  true` so `req.ip` is the client's. For a small setup, `--tls cert.pem key.pem` (or
  app.yaml `tls:`) serves HTTPS itself with rustls, HTTP/2 included. The files are PEM: a
  certificate chain, and a PKCS#8, RSA or EC key that isn't encrypted. A SIGHUP doesn't
  read them again; restart for a new certificate.
- **Metrics:** `--metrics 127.0.0.1:9090` (or app.yaml `metrics:`) serves Prometheus text
  at `/metrics` on an address of its own, away from the app's: requests by status class,
  in flight, connections open and turned away, a latency histogram, asks by kind, reloads,
  isolate restarts, background jobs, channels and their subscribers, and the memory the process holds.
- **Logs:** plain text on stderr by default, a line per request (`GET /hi 200 0.4 ms`,
  with `?...` in place of a query, which may hold a token) and the app's own lines (`say`) as
  they come. `--log json` writes one JSON object per line
  instead, for a log pipeline (Loki, Datadog, CloudWatch, `jq`):

  ```json
  {"time":"2026-12-07T13:40:55.759Z","id":"6b16b765-0","method":"GET","path":"/hi","status":200,"ms":0.4,"asks":1,"bytes":3,"log":["hello ann"]}
  ```

  `log` has the lines the app logged while answering, and an `error: ..` line when it
  failed, so a request's whole story is one line. `path` leaves out the query (it may hold
  a token). A streamed reply has no `bytes`, and lines its later parts log come as
  `{"time" "id" "log"}`, as do `later` effects that failed. A scheduled run is `{"time" "id"
  "cron" "status" "ms" "asks" "log"}`, a run of a background job is `{"time" "id" "job" "attempt"
  "finishing" "state" "error" "ms" "asks" "log"}`, and the server's own messages (start, reload, stop)
  are `{"time" "msg"}`. With `--quiet`, only lines that have a log or a 5xx are written.
- **Backups:** `gay-server db backup <app> backup.sqlite` copies the app's database (app.yaml
  `db`, or `--db FILE`) in one read transaction, so the copy is consistent and taking it is
  safe while the server runs and writes. `gay-server db restore <app> backup.sqlite` checks
  the copy, then puts it in place, keeping the database it replaces as `<db>.old`; it
  refuses while a server has the database open (a server holds a lock on `<db>.lock`), so
  stop the server first. Blobs are files named by their hash, never changed in place:
  copy the `blobs:` folder after the database backup (rsync without `--delete` keeps a
  file deleted in between).
- **Data outside the app's folder:** `GAY_SERVER_DATA=/var/lib/my-api` in the environment makes app.yaml's
  relative `db:` and `blobs:` start from that folder and not the app's, for `run` and for the commands that
  open the database (`db`, `jobs`, `export`). Use it when a deploy replaces the app's folder or
  it is read-only, with a folder for each app. A full path in `db:` and `--db FILE` stay as they are.

### Where `env` values come from

Each name under app.yaml `env:` or `secrets:` gets its value from one of three places:

| Source | How |
|---|---|
| a file you name | the environment variable `NAME_FILE` holds the file's path |
| a file in the secrets folder | the file `NAME` in `--secrets-dir DIR`; without the option, in systemd's `$CREDENTIALS_DIRECTORY` when that is set |
| the environment | the variable `NAME` |

A file's value is its text without the line break at its end, and an empty file is an unset
name (nil). A file holds at most 64 KiB. A name found in two places stops the server with a
message that lists them, as picking one would be a guess; an empty variable doesn't count. A name
found nowhere is nil, also when its file is added later: the places are looked for once, at the start.

Files keep secrets out of the environment, which every child process inherits and which
tools such as `docker inspect` print. They are also how the common platforms hand secrets over:

| Platform | What to do |
|---|---|
| Docker and Compose secrets | `--secrets-dir /run/secrets` |
| systemd `LoadCredential=` and `LoadCredentialEncrypted=` | nothing: the server reads `$CREDENTIALS_DIRECTORY` |
| Kubernetes | mount the Secret as a volume and point `--secrets-dir` at it (not `envFrom`, and not a `subPath` mount, which never updates) |
| Vault | let Vault Agent (or its Kubernetes injector) render each secret to a file in a folder, and point `--secrets-dir` at it |

```bash
gay-server run my-api --secrets-dir /run/secrets
API_KEY_FILE=/etc/my-api/api-key gay-server run my-api
```

The server reads a file's value again when it is more than five seconds old, so a rotated
secret reaches `req.env` without a restart. A file that can't be read then keeps its last
value, and the log says so. A value from the environment changes only when the server
restarts. On Workers the values are the Worker's variables and secrets
([On Cloudflare Workers](#on-cloudflare-workers)).

#### While you develop: `.dev.vars`

`gay-server dev` also reads the app's `.dev.vars`, the file `wrangler dev` reads for a Worker, so
one file serves both. A name the environment doesn't set takes its value from there.
`gay-server run` never reads it. Keep it out of git; `gay-server build` leaves it out of what it
builds.

```text
# my-api/.dev.vars
MODE=demo                       # to the end of the line, trimmed
API_KEY='as it is, # and all'
SIGNING_KEY="-----BEGIN PRIVATE KEY-----\nMIG...\n-----END PRIVATE KEY-----\n"
```

A value is plain text to the end of its line (a `#` after a space starts a comment), or quoted
with `'`, `` ` `` or `"`, and a quoted one may run over lines. Inside `"`, `\n`, `\r`, `\t`,
`\"` and `\\` are read as the characters they name; wrangler reads only `\n` and `\r` there, so put a
value with a quote or a backslash in `'` when both read the file. A value with a `#` inside wants
quotes, as wrangler would cut it there. A line may start with `export`. A line that is none of
these, or a name set twice, stops the server with the line's number.

#### Behind a proxy that adds the credential

Some sandboxes keep the real credential outside: the process gets a placeholder, and a proxy on
the way out puts the real value into each request to the host it belongs to. gay-server needs
nothing special for this. List the name under `secrets:` with that host, give the server the
placeholder as the value, and let it send requests through the proxy with the usual variables:

```bash
HTTPS_PROXY=http://127.0.0.1:8080 SSL_CERT_FILE=/path/to/the-proxy-ca.pem \
  GH_TOKEN=placeholder gay-server run my-api
```

The app sends the handle, the server fills in the placeholder, and the proxy swaps it for the
credential. A proxy that reads HTTPS this way signs with its own certificate, which
`SSL_CERT_FILE` names. This was tried in a Claude Code cloud session, whose proxy adds the GitHub
token to requests for `api.github.com`.

With [nono](https://github.com/nolabs-ai/nono) (tried with 0.84.0), a profile names the upstream, the
file or keyring entry that holds the credential, and the variable the sandbox sees. nono sets that
variable to a placeholder, and `HTTPS_PROXY` and `SSL_CERT_FILE` too:

```text
"network": {
  "listen_port": [8787],
  "allow_domain": ["api.github.com"],
  "credentials": ["github"],
  "custom_credentials": {"github": {
    "upstream": "https://api.github.com",
    "credential_key": "file:///home/ann/keys/gh-token",
    "env_var": "GH_TOKEN",
    "inject_header": "Authorization",
    "credential_format": "Bearer {}"
  }}
}
```

```bash
nono run --profile my-api.json -- gay-server run my-api
```

`listen_port` lets the server listen, and the profile gives it the app's folder to read and the
database's folder to write. Without `allow_domain`, nono lets requests to any host through. On
this path nono adds the credential to every request for the upstream, whatever the request
carries, so the secret's `hosts` in app.yaml are what keeps the app's other requests apart, and
any other program in the same sandbox can use the credential too. A name can't be both in
`--secrets-dir` and in nono's `env_var`: the server stops on a name set in two places.

- A secret the server uses itself never passes the proxy: an `hmac-sha256`, `sign-jwt` or `jwt`
  key, `same-secret`, and a bucket's secret for `upload-url` need the real value inside.
- The server scrubs the placeholder from answers and logs, as that is the value it knows. An
  upstream that echoes the credential shows the app the real one: no proxy tried here removes it.

### Scaling out

One `gay-server` runs on one machine and uses all its cores (`isolates`). Its database is a SQLite
file, its blobs are a folder, and its channels and actors live in the process, so two copies of an
app behind a load balancer don't see each other's data, messages or rooms. When one machine isn't
enough, give it a bigger one, or build the same app for Cloudflare Workers, which adds and
removes instances by itself: requests run in as many isolates as Cloudflare starts, and each
channel and each actor is a Durable Object of its own. What doesn't spread there is a single busy
channel or actor (one object, on one thread) and writes to the app's one D1 database, so those
are the first limits to meet.

### The gay-server image

Each release from 0.9.0 on publishes `ghcr.io/bogay/gay-server`, an image with gay-server and no app
in it, so an app runs in a container with no Rust build. Mount the app's folder at `/app`:

```bash
docker run --rm -p 8787:8787 -v ./my-api:/app:ro -v my-api-data:/data ghcr.io/bogay/gay-server:0.9
```

or make an image of the app, with a `Dockerfile` in its folder:

```text
FROM ghcr.io/bogay/gay-server:0.9
COPY . /app
```

A `.dockerignore` beside it keeps `.data`, `.dev.vars` and `dist` out of the image.

- **Tags:** the version (`0.9.0`), its latest fix (`0.9`) and `latest`, the newest release. Each is for
  x86_64.
- **Port:** the app listens on app.yaml's `port:`, 8787 without one, and that is the number on the right
  of `-p`: `-p 80:7878` for an app with `port: 7878`. `--port N` after the image's name changes it.
- **Data:** the volume `/data` holds the database and the blobs. app.yaml's `db:` and `blobs:` are paths
  in it: `db: scores.sqlite` is `/data/scores.sqlite`, and without `db:` it is `/data/.data/app.sqlite`.
  `/app` can be read-only.
- **Options:** the image runs `gay-server run /app --host 0.0.0.0`. Flags after
  its name are added, and one given twice counts the last time: `ghcr.io/bogay/gay-server:0.9 --metrics 0.0.0.0:9090 --secrets-dir /run/secrets`.
- **Other commands:** `docker run --rm -v ./my-api:/app:ro --entrypoint gay-server
  ghcr.io/bogay/gay-server:0.9 test /app`, or in a container that runs, `docker exec NAME gay-server
  db backup /app /data/backup.sqlite`.
- **User:** it runs as user 65532 and not as root, so that user must be able to read a mounted `/app`
  and write a folder mounted at `/data`.
- **Checking it:** `gh attestation verify oci://ghcr.io/bogay/gay-server:0.9.0 --repo Bogay/ysengine`
  checks that this repository's release made it.

`scripts/server-image.sh DIR IMAGE` builds the same image from a gay-server download unpacked in
`DIR`, or from a build of your own put there, and tries it.

### One file, and Docker

```bash
target/release/gay-server build my-api                 # my-api/dist/my-api: gay-server with the app inside
./my-api --port 8080                                   # what gay-server run my-api --port 8080 does
```

`build` copies the gay-server binary and appends the app's files (what `dev` watches: not
`test/`, `dist/`, hidden files or databases), so deploying is copying one file; `--out FILE`
names it. The binary unpacks the app once into a folder in the temp directory and runs it
with `run`'s options. Its database (app.yaml `db:`) is relative to the directory it is
started in, not the app's. `./my-api --licenses` prints the [third-party notices](notices.md) of the
program, for whoever is given a copy.

`crates/gay-server/Dockerfile` builds any app into an image from the repository's root, gay-server
from source included:

```bash
docker build -f crates/gay-server/Dockerfile --build-arg APP=examples/server/hello -t hello .
docker run --rm -p 8787:8787 -v hello-data:/data hello
```

It holds only that one file on distroless (about 58 MB), runs as a user that isn't root, keeps
the database in the `/data` volume, and drains on `docker stop`.

`scripts/soak-server.py` keeps load on `examples/server/server-leaderboard` (wrk with reads and
scores mixed, or Python threads without wrk) for an hour and fails if its memory grows or
any request gets a 5xx.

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

`secrets: {SIGNING_KEY: made-up-key}` beside `env:` gives the app's secrets values for the test.
Their handles end in 32 zeros there (`gaysecret_SIGNING_KEY_00000000000000000000000000000000_`),
so an `ask:` or a reply can name one. An `ask:` sees a fetch as the app wrote it, with the handle.

A test of `scheduled(event)` has `scheduled: {cron, time}` instead of `request`; its
`reply` is optional and checks what the run ended with (nil: status 204):

```yaml
- name: scheduled health check
  scheduled: {cron: '*/15 * * * *', time: 1796202000000}
  answers:
  - answer: {ok: false, status: 503}
  reply: {json: false}
```

A test of a background job has `job: {name, args}` instead ([Testing a job](server-jobs.md#testing-a-job)).

- `request`: `method` (GET), `path` (with the query), `headers`, `body` (a map or list is
  sent as JSON, a string as text), `now`, and for uploads `upload` or `files`:

  ```yaml
  - name: a picture
    request:
      method: PUT
      path: /pictures/cat
      headers: {content-type: image/png}        # application/octet-stream if left out
      upload: {file: fixtures/cat.png}         # a file of the app folder; or base64: .. or text: ..
    reply: {status: 201}

  - name: a form with a file
    request:
      method: POST
      path: /posts
      body: {title: A cat}                     # the form's text fields
      files:
      - {name: picture, filename: cat.png, type: image/png, file: fixtures/cat.png}
    reply: {status: 201}
  ```
- `reply`: `status`, `headers` (the ones listed; one of a header's values is enough), and
  `json`, `text` or `html`. A `json` map must match exactly. `later` checks the effects the
  reply left for after it (a list; each matches with the keys it lists, as `answers`' `ask` does).
- Each test runs in a fresh isolate. `cargo xtask check` runs the tests of every
  `examples/server/*/` app and of `website/`.

With `--db`, storage and crypto asks run for real instead of taking scripted answers:
each test file gets a fresh database (with the migrations), and its tests share it in
order, so one test can post what the next reads. `answers` then lists only the other
asks (fetch, sleep). A reply's `later` effects are done too (storage and crypto ones),
before the next test.

## Lint

`gay-server lint <app>...` checks an app's program without running it, with the rules of
[`gay lint`](lint.md) (its `-D`/`-W`/`-A`, `--strict` and `--json`, `lint.yaml`, `# lint: allow`). It knows
what an isolate has loaded before the app: the server prelude and the built-in plugins
`app.yaml` requires, so `html`, `redirect` or `content-file` are not unknown names, while a
typo, a name only games have (`draw-rect`) or a YAML slip such as `page: "post" req` still
is. Defining `not-found` or `not-allowed` is not reported as shadowing the prelude.

```bash
gay-server lint examples/server/docs-site            # one line per problem; exit 1 on an error
gay-server lint examples/server/docs-site --strict   # warnings fail too
```

`gay lint`, `gay lsp` and the editor's Code tool (`gay edit examples/server/hello`)
check a folder with an `app.yaml` the same way: problems, completion, hover and go to definition
see the server prelude, not the game's. The editor shows only the Code tool for an app; run it
with `gay-server dev`.

## Cost

`examples/server/hello` on a 4-core cloud container, `wrk -t2 -c32` on the same machine, 4
isolates (2026-12-02): about **43,000 requests a second** for `/` and `/hello/:name`
(CORS middleware included), 0.8 ms average latency. `/slow` (a 20 ms `sleep` ask) with 64
connections: about 2,900 a second, which is all 64 waiting at once: asks don't hold an
isolate. Loading the app into an isolate takes about 20 ms.

## On Cloudflare Workers

```bash
target/release/gay-server build my-api --target workers     # into my-api/dist
cd my-api/dist
npx wrangler dev                                             # http://localhost:8787
npx wrangler d1 create my-api                                # once, for sql and kv: put its id in app.yaml workers.d1 (or wrangler.toml)
npx wrangler deploy
```

`build` writes `worker.js` with its `channels.js`, `plugin-calls.js` and `util.js` (the same for every app), `gay-server.wasm` (the server's
core: routes, YS, crypto, the `fetch:` allow-list, about 2.4 MB gzipped), `app.js` (app.yaml, main.ys, the
`content:` files and the migrations), `plugins.js` (which imports the app's own WebAssembly plugins, each
copied to a `plugin-NAME.wasm`), and `wrangler.toml`, which it writes only when there is none,
so your edits stay; with `static:`, it also copies that folder to `public/`. `--out DIR` puts them
elsewhere. A [release](https://github.com/Bogay/ysengine/releases)'s Linux downloads have
`gay-server.wasm` next to `gay-server`, and `build` takes it from there, so it needs no source
checkout and no Rust. Without one there, `build` compiles the module from
crates/gay-server/workers/wasm, which needs a source checkout and
`rustup target add wasm32-unknown-unknown`. `--wasm FILE` takes the module from anywhere, such as
the release's `gay-server-<version>.wasm`: use the one of gay-server's own version, since
`worker.js` comes from the program and the two belong together. `--var KEY=VALUE` (repeatable) sets a variable in the new `wrangler.toml`'s `[vars]`, over
app.yaml `workers.vars`.

A new `wrangler.toml` names the Worker after the app folder, binds a D1 database of that name
(by name, with no id), and (for blobs) the bucket `<name>-blobs`; it lists app.yaml `env` in
`[vars]` (commented out unless set) and turns on Workers Logs, which show each request with its
CPU time. app.yaml `workers` sets them
instead, and the environment variables `GAY_WORKERS_NAME`, `GAY_WORKERS_D1` and `GAY_WORKERS_R2`
override app.yaml's (for a deploy script that builds apps it doesn't own):

```yaml
workers:
  name: my-api                                 # the Worker's name, and its database's
  d1: 06691309-b533-42ac-b7a9-13f45bbf9c1e     # the D1 database id (wrangler d1 list)
  r2: my-api-files                             # the R2 bucket bound as BLOBS
  mail: env:ADMIN_EMAIL                        # whom mail-send may write to: an address, env:NAME or any
  vars: {KEEP_DAYS: 1}                         # [vars]: plain settings; each must be in env
  logs: false                                  # no Workers Logs (on by default)
```

`vars` and `--var` are for settings anyone may read; secrets go in with `wrangler secret put`
(or `wrangler secret bulk`), which a deploy keeps. A name that isn't in app.yaml `env` is an
error, since the app couldn't read it.

A name under app.yaml `secrets:` is never a variable: `vars` and `--var` refuse it, and the new
`wrangler.toml` lists the names to set with `wrangler secret put NAME` (`.dev.vars` for
`wrangler dev`). The Worker hands the values to the engine's module and to nothing else, so
main.ys holds handles there as on gay-server. A handle is good in the isolate that made it, for
the request that got it. What a failed `later` job logs is scrubbed like an answer.

With the database id given, `wrangler deploy` binds that database as it is. Without one,
wrangler 4.45 and later find or make the database by its name, which needs an
API token with D1 permission; a token scoped to named Workers can't. An app has one database
(`DB`) and one bucket (`BLOBS`).

The app runs unchanged, with these differences:

| | gay-server | Worker |
|---|---|---|
| `sql`, `sql-batch`, `kv` | a SQLite file | the D1 database bound as `DB`; migrations run on first use |
| `blob` asks, `blob-reply` | a folder and the table `_blobs` | the R2 bucket bound as `BLOBS` (key = the blob's key; its sha256 in custom metadata); `build` binds it in a new `wrangler.toml` when app.yaml has `workers.r2`, or when main.ys or a package it requires calls a `blob-` function or `plugin-file`, or sends a kept file in a `"multipart"` (`npx wrangler r2 bucket create <name>-blobs` once) |
| a failed `sql-batch` | `"at"`: the statement that failed | `"at"`: nil (D1 doesn't say) |
| `env` | environment variables and files (`NAME_FILE`, `--secrets-dir`) | the Worker's variables and secrets (`wrangler secret put`) |
| `secrets` | handles the asks fill, values from environment variables and files | the same handles, values from the Worker's secrets (`wrangler secret put`) |
| `ip` | the peer, or `x-forwarded-for` with `trust-proxy` | `CF-Connecting-IP` |
| `cpu-ms` | ysc's limit | Workers' own CPU limit (a Worker's clock stands still while code runs) |
| connections | `limits.connections`, then a 503 | Cloudflare takes them, with no limit from app.yaml |
| isolates | `isolates` threads | as many as Cloudflare starts; same rule: share through storage |
| the error in a 500 | with `dev` | with the variable `GAY_DEV = "1"` |
| channels | in the server process | a Durable Object per channel (`CHANNELS`, class `Channel` in channels.js); a subscribed request holds a WebSocket to each of its channels' objects, which hibernate between messages. Subscriber ids are random (below 2^53), not counted from 1. `channel-list` reads an index object, updated as counts change, so it can lag a moment (after a deploy, which drops sockets without a close, up to 5 minutes, when each channel recounts). A client that goes away is seen through `request.signal` (the `enable_request_signal` flag `build` writes; `wrangler dev` doesn't pass disconnects on, so there a closed client's stream stays subscribed). A `wrangler.toml` written before channels needs their binding and migration (`build` notes it); copy them from a fresh build |
| actors | in the server process | a Durable Object per actor (`ACTORS`, class `Actor` in worker.js), named by kind and key; it holds the sockets (hibernation API, so an idle actor costs no duration), and keeps the state, the log and the next socket id in its storage, so they last through hibernation and restarts. The same rules run in the module: `limits` and `messages:` per frame (each socket's rate kept in its attachment), the reply's checks, close codes. Not there: `actors` (Cloudflare runs as many as come), `per-ip` across actors (each actor counts its own; use a WAF rate limiting rule), the 30 s pings and the slow-client cap (Cloudflare's own). A `wrangler.toml` written before actors needs their binding and migration (`build` notes it) |
| `static:` | served by gay-server, with `static-cache` | Cloudflare's static assets (`[assets] directory = "./public"`, which a new `wrangler.toml` has), served before the Worker runs, with their own ETags; `static-cache` and `static-headers` go into `public/_headers` for every file (before the folder's own `_headers`, if it has one; Cloudflare joins a header that both set with a comma, so set each in one place), and `/docs` redirects with a 307 |
| passwords | argon2id | PBKDF2-SHA256, 100,000 iterations, in WebCrypto (about 20 ms under `wrangler dev`; it counts toward the Worker's CPU time, so the Free plan's 10 ms may need the Paid plan for sign-ups and sign-ins). Checking an argon2id hash runs in wasm |
| `mail-send` | refused: `{"ok" false}` | the `EMAIL` binding, which app.yaml `workers.mail` adds to a new `wrangler.toml` (`build` notes a missing one) |
| uploads | `limits.upload-mb`, checked before the body is read | the same limit, checked once the body is read (Cloudflare itself takes bodies up to 100 MB on the Free and Pro plans); the module hashes the bytes, which counts toward the Worker's CPU time |
| `cron` | a timer in the server | Cron Triggers: `build` copies app.yaml `cron` into a new `wrangler.toml`'s `[triggers] crons`; with your own file, keep the two the same (`build` warns when one is missing) |
| `jobs` | in the server process ([server-jobs.md](server-jobs.md)) | in the Worker, up to 14 minutes each: kept in D1, started by a Cloudflare queue ([what differs](server-jobs.md#on-cloudflare-workers)) |
| the app's own `plugins/` | compiled with wasmtime, stopped by `cpu-ms` | compiled by Cloudflare as the Worker is deployed; an endless loop runs until Workers' own CPU limit ends the request. Heavy work took about 3 times as long as on gay-server under `wrangler dev`. A `same-as-game` plugin is interpreted by a module that is itself WebAssembly: about 30 times as slow as a compiled one there |

Loading the app takes about 80 ms when a Worker isolate starts (the module compiles the YS then),
and a request costs about 50 µs of wasm before its first ask. `GAY_LOG = "1"` logs a line per
request; `GAY_LOG = "json"` logs one object per request with the same fields as `run --log json`
(`ms` in whole ms, `id` the `cf-ray`), which Workers Logs indexes field by field, and the app's
lines go in its `log`. For backups D1 has Time Travel (restore to any minute of the last 30 days)
and `wrangler d1 export`; R2 keeps the blobs. `node crates/gay-server/workers/e2e.mjs` runs every
kind of ask on gay-server and, with wrangler, on the Worker
(`crates/gay-server/tests/actors.e2e.ys` does the same for actors), and
`examples/server/server-leaderboard` passes the leaderboard's 42 checks as a Worker too
(`docs/leaderboard.md`).

### Sending mail from a Worker

A Worker can send mail through Cloudflare with no API key and no domain of its own, to addresses
whose owners have confirmed them (Email Routing > Destination Addresses in the dashboard). That fits
mail to the site's owner: a sign-in link, a report. Mail to players needs a domain set up for
Cloudflare's Email Service, or another provider through the [email plugin](plugins/email.md), which also sends this way.

```yaml
# app.yaml: env: [ADMIN_EMAIL], workers: {mail: env:ADMIN_EMAIL}
defn tell(req):
  msg =::
    to:: req.env.ADMIN_EMAIL
    from: My game <game@me.workers.dev>
    subject: A new report
    text: Someone reported a level.
  ask mail-send(msg): \(if(_.ok text('sent') text(502 'not sent')))
```

- `workers.mail` is the one address the Worker may write to: an address, `env:NAME` for the setting
  that has it when the Worker is built (`workers.vars` or `--var`), or `any` for every address that Cloudflare allows.
- With `env:NAME` and no address there, `build` says so and binds nothing.
- `me` in the sender is the account's workers.dev subdomain. Such mail may land in the spam
  folder, so the page that sends it should say to look there.
- A message has one recipient, a subject of one line and at most 1 MB of text and HTML, and no attachments.
- `wrangler dev` writes the message to a file and sends nothing.

## Limits

Request bodies arrive whole (up to `body-kb`, or `upload-mb` for uploads); only replies stream.
WebSockets are only for actors (see "Actors").
