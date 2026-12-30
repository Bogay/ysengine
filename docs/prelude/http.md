# http: GET and POST JSON to a game's own backend

GET and POST JSON to a backend the game's author runs: a leaderboard, a daily
seed, news, playtest stats. This is a plain client. The engine hosts nothing;
the game calls whatever server its author already uses (a Cloudflare Worker,
Supabase, a small server of your own). For a leaderboard, the repository has a
[template to deploy yourself](../leaderboard.md). `examples/games/leaderboard` is a full example.
The code is in [`crates/gay-core/prelude/89-http.ys`](../../crates/gay-core/prelude/89-http.ys).

```yaml
defn config()::
  title: Mash
  http: {hosts: [scores.example.com]}

defn init(env):
  fx: {"top" nil} http-get("top" "https://scores.example.com/boards/mash?limit=10")

defn update(s in):
  cond:
    http-ok?(in "top"): assoc(s "top" http-body(in "top"))
    http-error(in "top"): assoc(s "status" http-error(in "top"))
    in.pressed.enter: fx(s http-post("sent" "https://scores.example.com/boards/mash/scores" {"name" s.name "score" s.score}))
    else: s
```

To send a request and wait for its answer as one step of a longer sequence
(post the score, then fetch the board), use a [task](task.md):
`task-fx(http-post(...))` then `task-await("http" "sent")`.

## Allowed hosts

Requests are **off** until `config()` lists the hosts the game may reach.
A request to any other host fails without leaving the machine.

| Entry | Lets through |
|---|---|
| `api.example.com` | that host, any port, http or https |
| `localhost:8787` | that host on that port only (443 and 80 count for https and http without a port) |
| `*.example.com` | any subdomain of `example.com`, not `example.com` itself |
| `[::1]:9000` | an IPv6 address |
| `*` | any host: for an app that goes where its player says, such as a launcher that loads a URL typed in. A sandboxed game gets it only with `--allow http=*` (or `all`) |

Redirects are not followed (a 3xx comes back as the answer), so a request
never ends up on a host the list doesn't name. A URL can't carry a user or
password; send a token in a header instead.

## Files beside the page

In the browser a `url` that is a path, with no `https://`, names a file beside the game's own
page: `"booths/forest.gay"` is `booths/forest.gay` in the folder the page is in. It needs no entry
in `http:`, so a game can ship big files beside its page and load each when it wants it, wherever
the page is put.

```yaml
defn update(s in):
  if (s.near && not(s.asked)):
    fx(assoc(s "asked" true)
       {"http" "get" "id" "forest" "url" "booths/forest.gay" "as" "pack" "name" "forest" "game" true})
    s
```

- Only `get`, and only below the page's folder: a path that starts with `/` or has a `..` part is
  refused, and a redirect is not followed.
- It is asked for as the page's own files are, with the cookies of the page's own origin, so it
  also works where a host serves the page to its visitor alone. Every other request carries none.
- The game can read all that the host answers the visitor there. On a site where visitors sign in,
  run games that others made in a [sandboxed frame](../frame.md), which has no page.
- A sandboxed game has no page: its paths are refused.
- On the desktop there is no page either, and the request fails with an answer that says so. Check
  `env.platform` and open the folder there
  ([`host-open`](host.md#opening-a-game), or `fs` for a data file).

## Servers

A game that talks to its own server (a gay-server app, a Worker) names it in
`config()` with the address it has while you develop, and reads the address
from `env.servers` instead of writing it into the code:

```yaml
defn config()::
  http: {servers: {hall: "http://localhost:8787"}}

defn init(env)::
  hall:: get-in(env ["servers" "hall"])
```

Then the same game can be pointed at a deployed copy without a change:
`gay run my-game --server hall=https://hall.example.dev` on the desktop
(repeat `--server` for more), or `?server.hall=https://hall.example.dev` in the
browser page's address. An override names a server the game lists; any other
is left out, with a warning.

- Each `http://` or `https://` server's host and port join the allowed hosts,
  so `http` needn't list them. `ws://` and `wss://` addresses are allowed too,
  for a game to hand on (to `?net=` or the lobby, say); they add no host.
- `http: {servers: {reports: null}}` names a server without an address, which only `--server` gives: for one
  that is a secret, such as a [webhook](../plugins/share.md). `init` sees nil without it.
- `env.servers` is there only when the config lists servers.
- Online, give every machine the same servers if the state keeps an address,
  since each machine's `init` sees its own.

## Effects and answers

| Effect | Meaning |
|---|---|
| `{"http" "get" "id" i "url" u}` | GET `u` |
| `{"http" "post" "id" i "url" u "body" data}` | POST `data` (any JSON-able value) as JSON |
| `{"http" "post" "id" i "url" u "file" f ["type" t]}` | POST a file as the whole body (see [Uploading files](#uploading-files)) |
| `{"http" "post" "id" i "url" u "multipart" {name value}}` | POST multipart/form-data: text fields and picked files |
| `{"http" "put" "id" i "url" u ...}` | PUT, with the same `"body"`, `"form"`, `"file"` or `"multipart"` as a POST |

All take `"headers"` (`{"Authorization" "Bearer ..."}`, strings only; the
engine sets `Content-Type`, `Host`, `Content-Length` and cookies itself) and
`"timeout"` in seconds (10 by default, at most 60). The id is `"http"` when
left out.

The answer comes in `input.http` under the request's id, in the first input
**after** the response came back: a few ticks later, or many. The game keeps
running meanwhile, and a turn-based game is woken for it.

```json
"http": {"top": {"ok": true, "status": 200, "body": [{"name": "ann", "score": 20}]}}
```

- `ok` is true for a 2xx status. `body` is the response parsed as JSON; when it
  isn't JSON, `body` is nil and `text` holds the response as it came.
- A request that got no response (a refused connection, a timeout, a host not
  in the list, a bad request) answers `{"ok" false "status" 0 "error" "http: ..."}`.
  A request the engine refuses at once is answered in the very next input.
- Limits: 8 requests out at once, 64 KB of request body (64 MB for a picked
  file), 1 MB of response.
- A restart (init again) forgets requests still out; a hot reload keeps them.

## Uploading files

A game can send a file the player picks (a picture, a recording, a ZIP) to
its backend, as a media upload does. The player picks it with
`fs-open-file(id accept "file")`; its answer is a **handle**, not the bytes:

```json
"fs": {"pick": {"name": "cat.png", "file": "file-3-9f2c41d0", "size": 48213}}
```

A POST then names the handle, and the engine reads the file as the request
goes out, so the bytes never enter the state, a recording or a save:

```yaml
defn update(s in):
  cond:
    in.pressed.u: fx(s fs-open-file("pick" [".png" ".jpg"] "file"))
    fs-file(in "pick"):
      fx(s http-multipart("up" "https://media.example.com/api/media"
        {"title" s.title "photo" http-file(fs-file(in "pick"))}))
    http-ok?(in "up"): assoc(s "uploaded" http-body(in "up"))
    else: s
```

- `"file" handle` sends the file as the whole body (`http-upload(id url
  file [type])`). Its `Content-Type` is `"type"` when given, else the file
  name's (`.png` is `image/png`; unknown is `application/octet-stream`).
- `"multipart" {name value}` sends `multipart/form-data`, as an HTML form
  with a file input does: a value is text, a number, true/false, or a picked
  file `{"file" handle ["name" n] ["type" t]}` (`http-file(handle [name]
  [type])`), sent with its file name; a list sends the field once per item,
  and nil leaves it out. gay-server apps read it as `req.files`
  ([server docs](../server.md)).
- `http-put-file(id url file [type])` sends the same body with a PUT, as a signed upload address
  (S3, R2, [gay-server's `upload-url`](../server.md#uploads-straight-to-the-bucket)) wants. Give
  the `type` the address was signed for, if it was.
- A file the game wrote under `user://` gets a handle from `fs-handle`
  ([Saving the screen](fs.md#saving-the-screen)).
- One of `body`, `form`, `file` or `multipart` per POST or PUT. Up to 64 MB a file
  (as large as an `open-file` reads), 16 files and 64 KB of text fields a
  request.
- Handles last until the game closes (a restart keeps them), up to the 256
  newest picks. A handle another run gave doesn't name a file here: the
  answer is an error. Replays send nothing, as for any request.
- In the browser the engine sends the picked `File` with `fetch` (FormData
  for multipart); the server must allow the page's origin with CORS. A
  `"file"` POST of a type like `image/png` brings a preflight `OPTIONS`;
  multipart needs none unless the request has custom headers.
- Online games don't get http answers; an upload from player `"from"` goes
  out once, as other POSTs do.

## Images

A GET with `"as" "image"` and a `"name"` answers with a picture instead of a
body: a PNG or JPEG, decoded by the engine off the game thread, that
`sprite:`, `sprites:`, a tilemap `sheet:`, a mesh `texture:` and a
`billboard:` then draw by that name, as they draw `assets/<name>.png`.
Raster map tiles, avatars, pictures in user-made levels.

```yaml
defn update(s in):
  cond:
    in.pressed.space: fx(s http-image("tile" "https://tile.example.org/5/3/12.png" "tile-5-3-12"))
    http-ok?(in "tile"): assoc(s "tile" get(http-answer(in "tile") "size"))
    else: s

defn view(s):
  when s.tile: vector(hash-map("sprite" "tile-5-3-12" "x" 0 "y" 0))
```

- The answer is `{"ok" true "status" 200 "image" "tile-5-3-12" "size" [256 256]}`,
  and the picture is ready to draw in the update that gets it. A status that
  isn't 2xx answers as any response does (`body` or `text`); a picture that
  doesn't decode answers `ok` false with an `error`.
- The same name again replaces the picture. `{"image-drop" name}`
  (`image-drop(name)`) forgets it, so a tile cache stays bounded. A code reload
  keeps them; another game opened in the window doesn't.
- An image's name takes the place of a file of that name in `assets/`.
- Up to 8 MB a response (the 1 MB cap is for JSON and text), and up to
  4096 pixels a side; a larger picture answers `ok` false with an error.
- Replays, `shot` and `movie` fetch nothing: an image the recording names is
  drawn as a grey checkerboard of the size its answer gave, so the layout
  matches.
- In the browser the server must allow the page's origin (CORS), as for any
  request; tile servers usually send `Access-Control-Allow-Origin: *`.
- Online games don't get http answers, so they can't fetch images.

## Asset packs

A GET with `"as" "pack"` and a `"name"` loads an asset pack while the game
runs: a `.gay` file with `kind: assets` (made by `gay pkg pack`, or the
editor's [cartridge](../cartridges.md) tool). Once it is checked, its files
are used by `pack://<name>/...` addresses like an installed package's: sprites,
sheets, sounds, music, meshes and fonts load from it as they always do.
[Cartridges](../cartridges.md) are built on this.

```yaml
defn update(s in):
  cond:
    (s.tick == 1): fx(s {"http" "get" "id" "cart" "url" "https://carts.example.org/letter.gay" "as" "pack" "name" "letter"})
    http-ok?(in "cart"): assoc(s "cart" http-answer(in "cart"))
    else: s

defn view(s):
  when s.cart: vector(hash-map("sprite" "pack://letter/hero" "x" 0 "y" 0))
```

- The answer is `{"ok" true "status" 200 "pack" "letter" "hash" "sha256-..."
  "files" [paths] "data" {path data}}`: the pack's files, and every `.yaml`
  and `.yml` file in it already read as data (a scene, its prefabs, a
  `cart.yaml`), so the game needs no more requests to use them.
- The pack is checked first: a `.gay` whose files match its index, whose
  `plugin.yaml` says `kind: assets`, with no `.ys` file. `"hash"
  "sha256-..."` (what `gay pkg show` prints) pins it: any other pack answers
  `ok` false. A pack that fails answers `ok` false with an `error`.
- On the desktop its files are kept in the player's data folder (`GAY
  Engine packs/`, one folder per hash), so loading the same pack again
  writes nothing. In the browser they stay in the page's memory until it
  closes. The same
  name again uses the new pack. A name the game already has a package of is
  refused.
- Up to 32 MB a response.
- Replays, `shot` and `movie` fetch nothing: they use the kept copy of the
  pack each answer names, so a recording plays back on the machine that made
  it. On another machine the files are missing and the game says so. The
  browser keeps no copies, so there a replay's pack files are missing.
- The browser checks the pack the same way (the engine's wasm); the server
  must allow the page's origin with CORS, as for any request.
- Online games don't get http answers, so they can't load packs.

## Game packages

`"game" true` with `"as" "pack"` loads a whole game package instead (code and
assets, made with `gay bundle <game> --out FILE.gay`, see
[sharing](../sharing.md#game-packages)): what a game library (a launcher)
downloads. Without `"game" true` a game package is refused, so a game never
gets code by asking for assets.

```yaml
fx(s {"http" "get" "id" "farm" "url" "https://games.example.org/farm-1.2.0.gay"
      "as" "pack" "name" "farm" "game" true "hash" "sha256-..."})
```

- The download goes to disk as it comes (up to 512 MB; `timeout` defaults
  to, and may be up to, an hour) and is unpacked from there a file at a time.
  While it comes, each input has `input.http-progress` = `{"farm" {"got"
  bytes "size" bytes}}` (`size` nil when the server didn't say).
- The answer is `{"ok" true "status" 200 "pack" "farm" "hash" "sha256-..."
  "size" bytes "files" n "game" preview "signature" verdict}`, with no YAML
  data. `game` is the package index's preview (id, title, about, version,
  engine, requires, and `wants`: `{"http" [hosts] "net" true}`, what it
  asks its sandbox for): anyone can edit it, so show it, but don't trust it.
- Asked for with its `"hash"`, a game package already kept on this machine is
  not downloaded again: once its files still match that hash, the answer comes
  from the kept copy, with `"kept" true` and no `size`, and the signature
  verdict kept when it was downloaded. So a launcher started again can launch
  what it downloaded before without the network.
- `signature` is the engine's own check of `.gay/signature.json`: `{"verified"
  true "did" "did:web:bogay.dev" "id" "bogay.dev/farm" "version" "1.2.0" "key"
  ...}` when it signs these files and the owner's DID document
  (`https://<domain>/.well-known/did.json`, fetched once now) lists its key;
  otherwise `{"verified" false "why" ...}` (`"unsigned"`, or what failed, with
  the `did`, `id` and `version` it claimed when it got that far). What to do
  with an unsigned or failed package is the launcher's call. The verdict is
  kept beside the package and recorded in the answer, so a replay needs no
  network.
- The package is kept like an asset pack (one folder per hash) and its files
  are `pack://farm/...` for the launcher too (a cover picture, say). Running
  it comes later (`gay run --sandboxed`).
- **Updates fetch only what changed.** With `"hash"` and `"from" "sha256-..."`, the hash of
  the older version of this game that is kept on this machine (or in this page's storage), the engine
  tries to download only the files that changed:

  ```yaml
  fx(s {"http" "get" "id" "farm" "url" "https://games.example.org/farm-1.3.0.gay"
        "as" "pack" "name" "farm" "game" true "hash" "sha256-new..." "from" "sha256-old..."})
  ```

  It asks the server for the package's end (the zip's file list), its `.gay/index.yaml` and then
  by `Range` request the files whose SHA-256 the old copy doesn't have (requests for entries less
  than 64 KiB apart are one). The rest is taken from the old copy. The files are checked against
  the index, and the rebuilt package against everything a whole download is checked against: it
  has the `"hash"` asked for and a signature that verifies. The index is outside the hash and the
  signature, so it only decides what to fetch. The signer must be the old copy's: a package signed
  by another owner is never built from the old copy's files. `"from"` is for `"game" true` only,
  and needs the new package's `"hash"` (without one the request is refused, as the update is
  checked against it). Every part must come from the same package: each `Content-Range` must
  give the size the first answer gave, and when that answer had an `ETag` the later requests send
  it as `If-Range`, so a package replaced on the server meanwhile answers whole (or 412) and the
  update goes to a whole download. In the browser `If-Range` is sent only to the page's own
  origin: a server on another origin needs to allow only `Range`, and a replaced package is still
  caught by its size and the files' hashes. A shelf's entry may name it as `previous`
  ([shelf format](../shelf-format.md)).
- The answer says how it went: `"delta" true` when the files came this way, and `"fetched"`, the
  bytes fetched (for a whole download, `"delta" false` and `"fetched"` is its `size`; for a `"kept"`
  answer, `"fetched" 0`). `"size"` stays the package's whole size. With `"delta" true`,
  `input.http-progress` counts the fetched bytes against that size.
- The engine downloads the package whole, as without `"from"` and with no error to the game, when
  the old copy isn't kept or its signer is unknown (it has no signature, or its signature was not
  verified when it was kept), the server answers 200 for a `Range` request, changes the package
  between two of them, or doesn't say the range back (in the
  browser a server on another origin must allow the `Range` request header and list
  `Content-Range` in `Access-Control-Expose-Headers`; gay-server's `cors` does, and same-origin
  servers need nothing), a
  file doesn't match the index or uses a compression other than stored or deflate, the rebuilt hash
  or signature fails or another owner signed it, more than 70% of the package would be fetched, or
  more than 128 MiB (64 MiB in the browser) would be held at once (the parts fetched and the
  changed files, unpacked). The reason goes to the console. The same limits as a whole download
  apply (size, files, timeout). The `timeout` covers the update's time on the network: its range
  requests and the signer's DID document, which is fetched in the time left. Checking and writing
  the files doesn't count. A whole download after an update that didn't work out gets the
  `timeout` less the network time the update spent. A game package may not have a path
  that a file system that ignores case reads as `.gay/` (`.GAY/signature.json`); one that does is
  refused, whole or by ranges.
- `{"pack-forget" "sha256-..."}` removes a kept pack: this game stops using
  it, and its folder goes unless another game running here still uses it. A
  game package that a game this one launched still runs from is kept: forget
  it once that game ended.
- In the browser the package is kept in the page's private storage (OPFS, under `gay-engine/packs/`,
  one folder per hash, shared by every game on the site), so it lasts across visits, as on the
  desktop. A copy is written whole or not at all, and checked against its hash again when a request
  asks for it, so a damaged one is downloaded again. Where the browser has no such storage or won't
  let the page write to it (Safari before 26, a private window, a full disk), the package stays in
  the page's memory and lasts until the page closes; the console says so once, and the game sees no
  error. A game package download is up to 64 MiB there (the most a package may unpack to; 512 MiB on
  the desktop, which keeps it on disk). Progress is reported in `input.http-progress` as bytes
  arrive; `size` is nil when the response has no usable Content-Length. `"kept" true` answers only a
  package this page or an earlier visit downloaded and kept. The signer's DID document is fetched
  with the page's `fetch`, so its server must allow the page's origin (CORS); when it doesn't, the
  verdict is `"verified" false` and says why. Open it with
  [`host-open-pack`](host.md#games-from-game-packages); there is no `launch` in the browser.

## Release statements

A GET with `"as" "release"` reads a game's [release statement](../release-statements.md), the
owner's signed list of its versions, and checks it before the game sees it: the signature against
the key kept for that game on this machine (or its owner's DID document before any version ran),
its expiry, and that it is not older than one seen before. `"game"` names the game it must be
about.

```yaml
fx(s {"http" "get" "id" "farm-news" "url" "https://bogay.dev/.well-known/gay/farm.json"
      "as" "release" "game" "bogay.dev/farm"})
```

The answer is `{"ok" true "status" 200 "release" statement "signer" {"did" "key" "pinned"} "now" t}`
(`now`: when it was checked, in Unix seconds), or
`{"ok" false ... "error" "http: the release statement: ..."}`. The DID document's fetch counts in
the request's `timeout`. In the browser it answers an error for now.

## Functions

| Helper | Gives |
|---|---|
| `http-get(id url headers=nil)` | the GET effect |
| `http-post(id url body headers=nil)` | the POST effect |
| `http-upload(id url file type=nil headers=nil)` | a POST of a picked file as the body (see [Uploading files](#uploading-files)) |
| `http-put-file(id url file type=nil headers=nil)` | a PUT of a file as the body, to a signed upload address for example |
| `http-multipart(id url fields headers=nil)` | a multipart/form-data POST |
| `http-file(file name=nil type=nil)` | a multipart field for a picked file: `{"file" file ...}` |
| `http-image(id url name headers=nil)` | a GET answered with an image drawn by `name` (see [Images](#images)) |
| `image-make(name bytes)` | the effect that draws a picture from its bytes by `name` (see [Pictures from bytes](../drawing.md#pictures-from-bytes)) |
| `image-drop(name)` | the effect that forgets an image of either |
| `http-secret(name)` | a header value naming a stored secret: `{"secret" name}` |
| `secret-set(name value)` | the effect that keeps a secret (nil or `""` forgets it) |
| `secret-make(name)` | the effect that keeps a random secret the engine makes, unless one is kept by that name |
| `http-answer(in id)` | the whole answer, or nil when this input has none for `id` |
| `http-ok?(in id)` | true for a 2xx answer, false for another answer, nil without one |
| `http-body(in id)` | the JSON body of a 2xx answer, else nil |
| `http-error(in id)` | the error, or `"HTTP 404"` for a status that isn't 2xx; nil when fine or unanswered |

## Secrets: API tokens

A token the player gives the game (a GitHub token, a backend's API key)
shouldn't be in the state, where the F1 pane and state dumps show it, or in a
file the game reads back, whose answer `--record` writes into recordings
players attach to bug reports. Keep it as a **secret** instead, and name it in
a header:

```yaml
defn update(s in):
  cond:
    # The player typed the token into a text field and pressed Enter.
    s.token-entered: fx(dissoc(s "token" "token-entered") secret-set("github" s.token))
    in.pressed.r:
      fx: s http-get("runs" "https://api.github.com/repos/o/r/actions/runs"
                    {"Authorization" http-secret("github")})
    else: s
```

- `{"secret" "set" "name" "github" "value" "Bearer ghp_..."}` keeps it: on the
  desktop in one file in the player's data folder, readable by them only
  (`<data>/GAY Engine/secrets/<game folder>-<hash of its path>.json`, so a game
  in another folder of the same name can't use them; `<data>/<game>/secrets.json`
  for a bundled game), in the browser in the page's storage. Both seal it; see
  [Where secrets are kept](#where-secrets-are-kept). Moving an unbundled
  game's folder leaves its secrets behind: the player gives them again. A nil or empty
  value forgets it. Names are 1 to 64 letters, digits, `-`, `_` and `.`; values are
  one line of at most 8 KB, and a game keeps at most 64.
- A header whose value is `{"secret" "github"}` gets it when the request goes
  out. A secret that isn't kept answers the request at once:
  `{"ok" false "status" 0 "error" "http: no secret named \"github\" ..."}`, which
  is how a game finds out it should ask the player for one.
- A secret can be bound to hosts: see
  [Keeping a secret to its own host](#keeping-a-secret-to-its-own-host).
- Only an interactive run keeps and sends them. Replays, `shot` and `test` run the
  effect without touching the store, and online and hosted games have none.
- The value passes through the game once, from the text field to `secret-set`:
  drop it from the state in the same update, as above. The keys typed while
  `--record` runs are in that recording.

### Keeping a secret to its own host

`http: hosts` lists every host the game talks to, and a header on any of those requests can name any
secret. Give `secret-set` the hosts that the token is for, and the engine sends it nowhere else:

```yaml
defn config(): {"http" {"hosts" ["api.github.com" "scores.example.com"]}}

defn keep-token(token): secret-set("github" token ["api.github.com"])
```

A request that would take it to another host isn't sent. Its answer says which secret and host:
`{"ok" false "status" 0 "error" "http: secret github may not go to scores.example.com: it was kept for
api.github.com only"}`. The desktop and the browser check this the same way, as the request goes out.

- Hosts are written as in `http: hosts` (`"api.example.com"`, `"*.example.com"`, `"localhost:8788"`), 1 to 8
  of them. `"*"` is refused. The list doesn't let a request through that `http: hosts` stops.
- Without a list the secret goes to every host of the game, as before.
- `secret-make(name hosts)` binds a made key the same way. A key kept earlier without hosts is bound to
  these; one that is bound keeps the hosts it has.
- `secret-set` replaces the value and the hosts together.
- `server-hosts(server)` gives the list for a server's address:
  `server-hosts("https://api.example.com/v1")` is `["api.example.com"]`.

### A key the game never sees

A server that has no accounts can still tell one player's copy of the game from another's by a random
key sent with each request. `secret-make(name)` has the engine make that key (64 hex digits) and keep
it as a secret; a key that is kept already stays, so the game sends the effect before each request
that names it:

```yaml
defn update(s in):
  if in.pressed.enter:
    then:
      fx: s secret-make("my-server")
          http-post("add" "https://api.example.com/things" {"name" "a thing"}
                    {"Authorization" http-secret("my-server")})
    else: s
```

The value never enters the game, so a recording a player sends with a bug report doesn't hold it. A
player who loses it (the site's data cleared, another computer) can't get it back. The
[creation-links](../plugins/creation-links.md) plugin uses one to delete what the player uploaded.

`server-key-name(server)` gives the name of the secret that holds the player's key for a server's
address (`player-key.` and its host, in small letters). The plugins that talk to a server use this one name,
so it knows the same player in all of them, and another server gets another key. An address of more
than 53 letters after `https://` is an error.

### Where secrets are kept

**Desktop.** The engine keeps one random key per game in the OS keychain
(macOS Keychain, Windows Credential Manager, the Secret Service on Linux, such
as GNOME Keyring or KWallet), under the service `GAY Engine` and the game's id
(the secrets file's name without `.json`, or a bundled game's name). The
secrets file holds only `{"v" 1 "nonce" .. "data" ..}`: the secrets sealed
with AES-256-GCM under that key, bound to the game's id so files can't be
swapped between games.

- The keychain is opened the first time the game needs a secret, on a thread
  of its own, because it may ask the player to unlock it. Requests that name a
  secret wait for it; nothing else does.
- With no keychain (no session bus, a locked keyring that can't ask, a build
  without the default `keychain` feature) the file stays plain JSON, readable
  by its owner only, and the log says so once:
  `[secret] no OS keychain (...); keeping secrets in <path>`. A plain file found
  once a keychain works is sealed, once.
- A sealed file whose key can't be read (the keyring is locked, another
  machine, `--secrets file`) is never started over: requests answer
  `http: secrets are locked: <why>` and `secret-set` is refused, until the
  keychain is back or the player runs `gay secrets forget`.
- `run --secrets auto|keychain|file` (or `GAY_SECRETS`) picks one: `keychain`
  refuses to go on without one, `file` never asks the keychain.
- `gay secrets` lists the games that keep secrets;
  `gay secrets forget <game-dir|id>` removes a game's file and its key.
- Errors and log lines name the game and the secret, never a value. Replays,
  `shot` and `test` never open the keychain, so a replay can't ask anyone to
  unlock theirs.

**Browser.** The page keeps a non-extractable AES-GCM key per game in IndexedDB
(`gay-engine-keys`), and only the sealed envelope in localStorage
(`gay-engine-secrets:<game>`). Script can use the key but not read it, so a
storage dump or a devtools copy shows ciphertext. The origin is the boundary,
not the game: games served from one origin (one itch.io host, one Pages site)
can use each other's keys, as they can read each other's storage. Without
IndexedDB the secrets stay in plain page storage (said once in the log). If the
site's data is cleared in part and the key is gone, its secrets start over.

**Passkeys (browser, opt-in).** A game that keeps something worth more, such as
a paid API key, can ask for `secrets: passkey` in `config`. Its key is then kept
in IndexedDB only wrapped, under a key that a passkey's WebAuthn PRF extension
gives back after Touch ID, Windows Hello, a phone or a security key's PIN:

- The first time the game needs a secret, the browser asks the player to make a
  passkey; after that, once per page load. A script on the page or a copied
  browser profile gets nothing without the player.
- Secrets the game already kept under the plain IndexedDB key move under the
  passkey the first time they open.
- A cancelled prompt answers that request `http: secrets are locked: ...` and
  refuses that `secret-set`; the next one asks again.
- Where the browser or authenticator has no PRF (Chrome and Edge 116+, Firefox
  135+ and Safari 18+ with iCloud Keychain have it; some password managers and
  older Windows Hello don't) the game gets the IndexedDB key, said once in the
  log.
- A passkey belongs to the site's host name: a game moved to another host can't
  unlock its old secrets, and the player gives them again. Some browsers (Safari)
  show the prompt only right after a click or a key press.
- A player who deletes the passkey from their password manager can't unlock
  the secrets again; every request answers locked until the site's data is
  cleared.
- The desktop ignores it: there the OS keychain already asks when it should.

## Replays, tests and online play

Answers are part of the input, so `run --record` writes them, and `replay`,
`shot`, `movie` and `test` play them back without the network: those never
send a request. A test hands answers in as input:

```yaml
shown =: test-step(s0 {"http" {"top" {"ok" true "status" 200 "body" [{"name" "bot" "score" 12}]}}})
```

Only `run` (and a desktop bundle) sends requests. Hosted games (an editor's
play view) don't send them either.

### Online games

A request from an online game (lockstep or rollback) is a *settled* effect, like
`save`: it goes out only once every player has confirmed the tick, never on a
rollback guess or a re-simulated tick, and only from **one machine**, so a finished
match is posted once. `"from"` names that player (0 is the first; 0 when left out):

```yaml
in.finished: fx(s assoc(http-post("run" "https://scores.example.com/runs" s.result) "from" 0))
```

The **answer is not delivered** online: each machine would get its own at its own
tick, and an input that only one machine had would desync the game. `input.http`
stays empty, so post the result and don't wait for a reply (a request the engine
refuses, such as a host not in `config()`'s `http: hosts`, is only logged on the sending
machine). A player who rejoins and replays the relay's log doesn't send it again.
Offline behaviour is as described above. The browser build still drops online
`http` effects.

## Certificates

On the desktop, https answers are checked against the system's certificates,
as curl and git do: `SSL_CERT_FILE` (a PEM file) and `SSL_CERT_DIR` replace the
system store when set. So a network with a TLS-inspecting proxy, whose CA the
system trusts, works, and `HTTPS_PROXY` is followed. With no system
certificates at all, Mozilla's roots (bundled) are used. In the browser, the
browser checks them.

## Trying it

`examples/server/server-leaderboard` is a leaderboard you host yourself (on gay-server or
Cloudflare Workers). It sends CORS headers, so the browser build can call it too:

```bash
BOARDS='{"mash": {"max": 500}}' gay server run examples/server/server-leaderboard &   # http://localhost:8787
gay run examples/games/leaderboard
```

It answers `GET /boards/<board>?limit=N` with the best scores and
`POST /boards/<board>/scores` (`{"name" n "score" s}`) with `{"rank" r "of" total}`. Each board
has a score range and a rate limit, and can ask for a key or a login token: see
[docs/leaderboard.md](../leaderboard.md).

## In the browser

The page sends requests with `fetch`, so the server must allow the page's
origin with CORS: `Access-Control-Allow-Origin` on its answers, and an
`OPTIONS` answer that allows `content-type` (a JSON POST and any custom
header make the browser ask first). Without that, the request fails with
an error that mentions CORS. Requests carry no cookies. A page served over
https can't reach an `http://` server other than `localhost`.
