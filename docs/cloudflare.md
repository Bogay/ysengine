# Hosting online games on Cloudflare

Two pieces go on Cloudflare, and both fit the free plan (a third, a
[leaderboard](leaderboard.md) for any game, is in its own guide):

| | what | where |
|---|---|---|
| relay | the multiplayer relay, as a Worker with one Durable Object per room | `relay/cloudflare` |
| game | the `gay-engine bundle --web` export, a static site | Cloudflare Pages |

The Worker relay speaks exactly the protocol of `gay-engine serve` (see
[multiplayer](multiplayer.md)): it compiles the same rules, `src/relay.rs`, to
WebAssembly with [workers-rs](https://github.com/cloudflare/workers-rs). Desktop
and browser players can share its rooms, as with `serve`.

## What you need

- A Cloudflare account. The [Workers free plan](https://developers.cloudflare.com/workers/platform/pricing/)
  includes SQLite-backed Durable Objects, which is what the relay uses.
- Rust with the wasm32 target: `rustup target add wasm32-unknown-unknown`.
- Node.js 18+, for wrangler (Cloudflare's CLI). `npx wrangler` fetches it.
- `worker-build`: `cargo install worker-build`. (The build in `wrangler.toml`
  installs it if it is missing, which takes a few minutes the first time.)

## 1. Deploy the relay

```bash
cd relay/cloudflare
npx wrangler login          # once: opens the browser to sign in
npx wrangler deploy
```

`wrangler deploy` builds the Rust crate with `worker-build`, uploads the Worker,
and creates the Durable Object class from the `[[migrations]]` in `wrangler.toml`.
It prints the Worker's address, such as `https://gay-relay.<you>.workers.dev`.
Players then connect to:

```
wss://gay-relay.<you>.workers.dev/<room>
```

Opening that address in a browser (plain HTTPS, no WebSocket) answers with one
line of text, which is a quick check that the Worker is up.

### What `wrangler.toml` sets up

```toml
name = "gay-relay"                  # the Worker's name, and its workers.dev subdomain
main = "build/worker/shim.mjs"      # what worker-build writes

[[durable_objects.bindings]]
name = "ROOMS"                      # the Worker finds rooms through env.ROOMS
class_name = "Room"                 # the #[durable_object] struct in src/lib.rs

[[durable_objects.bindings]]
name = "LOBBY"                      # the lobby: one object every room reports to
class_name = "Lobby"

[[migrations]]
tag = "v1"
new_sqlite_classes = ["Room"]       # SQLite storage: needed on the free plan

[[migrations]]
tag = "v2"
new_sqlite_classes = ["Lobby"]      # added with the lobby
```

The Worker reads the room from the URL path and sends the socket to the Durable
Object named after it (`id_from_name(room)`), so every player of a room reaches
the same object, wherever they are. The object seats the players and forwards
their inputs, using the same rules as `serve`: the first player sets `players`
and `delay`, a seat left before the start goes to the next player, a full or
started room turns people away, a player who drops out of a started game has
their seat held for them (and gets it back with its secret, replaying the
room's input log), and a player who leaves is announced to the others.

Rename the Worker by changing `name`. Keep `class_name` and the migration tag as
they are once deployed: renaming a Durable Object class needs a
[migration](https://developers.cloudflare.com/durable-objects/reference/durable-objects-migrations/).

### A token (optional)

Like `gay-engine serve --token`, the relay can require a shared token:

```bash
npx wrangler secret put RELAY_TOKEN     # type the token when asked
```

Players add it to the relay URL: `wss://gay-relay.<you>.workers.dev/pong?token=T`.
Without the secret, anyone with the address can play. To remove it again:
`npx wrangler secret delete RELAY_TOKEN`.

The token is a shared password for a private relay, not user accounts. The relay
checks the copy in the first message. The URL's query string travels inside the
TLS connection too, but Cloudflare may record request URLs in the Worker's logs,
so treat anyone who can read those logs as knowing the token.

### Accounts (optional)

Like `gay-engine serve --jwt-key`, the relay can seat only players with a login
token signed by a key it trusts (see [Player accounts](multiplayer.md#player-accounts)):

```bash
gay-engine token keygen                  # prints ed25519-secret:... and ed25519:...
npx wrangler secret put JWT_KEY          # paste the ed25519:... (public) line
```

Keep the `ed25519-secret:` line wherever login tokens are issued
(`gay-engine token new --key ...`, or a login service); the Worker never needs it.
To also require an issuer or audience, set `JWT_ISSUER` and `JWT_AUDIENCE` as
variables (`[vars]` in wrangler.toml) or secrets. Players add `?login=<token>` to
the relay URL. A `JWT_KEY` that does not parse refuses everyone (and the Worker's
log says why) rather than letting everyone in.

For `wrangler dev`, put the variables in `relay/cloudflare/.dev.vars`
(`JWT_KEY=hs256:...`), which wrangler reads instead of secrets.

### A custom domain (optional)

In the Cloudflare dashboard, open the Worker, then **Settings > Domains & Routes >
Add > Custom domain**, and pick a hostname on a zone you have on Cloudflare (for
example `relay.example.com`). Players then use `wss://relay.example.com/<room>`.
The Worker expects the room to be the whole path, so give it its own hostname
rather than a route under a path prefix.

## 2. Host the game on Pages

Export the game as a static site and upload the folder:

```bash
gay-engine bundle games/pong --web --out dist/pong
npx wrangler pages deploy dist/pong --project-name pong
```

The first `pages deploy` asks to create the project. It prints the site's address,
such as `https://pong.pages.dev`. You can also drag the folder into the dashboard
(**Workers & Pages > Create > Pages > Upload assets**).

The export already has what Pages needs:

- `_headers` turns on cross-origin isolation (`Cross-Origin-Opener-Policy` and
  `Cross-Origin-Embedder-Policy`), which browsers without WebAssembly JSPI need.
  Pages applies it as is.
- `ys-gz.wasm` (the YAMLScript runtime, about 9 MB) is under the Pages limit of
  25 MiB per file.

## 3. Play

Players can pick a room in the relay's lobby: open the game page with
`?relay=wss://gay-relay.<you>.workers.dev` (or set `relay:` in the game's
`config()` before bundling it, and then nothing is needed in the URL), and on the
desktop run `gay-engine run games/pong --relay wss://gay-relay.<you>.workers.dev`.
See [the lobby](multiplayer.md#the-lobby).

Or go straight to a room: open the game page with the relay in `?net=`. Encode the relay URL when it
has a query string of its own (the token), so it stays one parameter:

```
https://pong.pages.dev/?net=wss://gay-relay.<you>.workers.dev/pong-1#pong
https://pong.pages.dev/?net=wss%3A%2F%2Fgay-relay.<you>.workers.dev%2Fpong-1%3Ftoken%3DT
```

`&players=N&delay=N` set the room's size and input delay for the first player in.
Desktop players join the same room with:

```bash
gay-engine run games/pong --net "wss://gay-relay.<you>.workers.dev/pong-1?token=T"
```

Pages are served over HTTPS, and an HTTPS page may only open `wss://` sockets,
which is what workers.dev and custom domains give you.

The desktop engine checks the relay's certificate against the system's
certificate store and Mozilla's root list. A relay with a self-signed certificate
(for testing) needs its CA in the system store, or in the file named by the
`SSL_CERT_FILE` environment variable.

## Trying it locally

`wrangler dev` runs the Worker and its Durable Objects on your machine:

```bash
cd relay/cloudflare
echo 'RELAY_TOKEN="sesame"' > .dev.vars      # optional: local secrets (gitignored)
npx wrangler dev                              # ws://localhost:8787/<room>
```

```bash
gay-engine run games/pong --net "ws://localhost:8787/pong?token=sesame"
# and in a browser, with python3 web/serve.py running:
# http://localhost:8000/web/play.html?net=ws%3A%2F%2Flocalhost%3A8787%2Fpong%3Ftoken%3Dsesame#pong
```

The relay tests in `src/net.rs` can run against it. They are the same checks
`cargo test` runs against `gay-engine serve`:

```bash
GAY_RELAY_URL=ws://localhost:8787 GAY_RELAY_TOKEN=sesame cargo test -- --ignored external_relay
```

To test `wss://` locally, give `wrangler dev` a certificate
(`--local-protocol https --https-key-path K --https-cert-path C`) and point
`SSL_CERT_FILE` at the CA that signed it.

## How the relay uses Durable Objects

- **One object per room.** All of a room's sockets end in one object, so seating
  and forwarding need no locks or coordination. Different rooms run in different
  objects, possibly in different places.
- **WebSocket Hibernation.** The object accepts sockets with
  `state.accept_web_socket`, so Cloudflare can evict it from memory between
  messages while the sockets stay open, and an idle room costs no duration
  charge. Everything the room must remember survives that: its settings and seats
  are in the object's storage, and each socket carries its player number as an
  attachment. A room that is playing gets a message every tick, so in practice
  it stays awake while a game runs and sleeps while players wait in the lobby.
- **Cost.** Every input is one message, so a 2-player game at 60 ticks a second
  sends about 120 messages a second to the object. On the Workers free plan that
  is a few hours of play a day within the
  [Durable Object request limits](https://developers.cloudflare.com/durable-objects/platform/pricing/);
  with WebSocket Hibernation, incoming messages are billed at 20:1. Check the
  current numbers before relying on them. Turn-based games (`tick-rate: 0`)
  exchange input 20 times a second instead.
- **Rooms end** when the last player leaves: the object deletes its storage, and
  the next player to use the name opens a new room with their own settings.
- **Restarts.** A deploy (or Cloudflare moving the object) drops its sockets
  without a close event, but its storage stays. When the object next wakes, it
  treats every stored seat that no longer has a socket as a player who dropped
  out: a started game holds it (`away`) and the players' engines reconnect by
  themselves; a room that has not started frees it (`leave`). Either way a room
  is never stuck waiting for players who are gone.
- **The input log** (for players who rejoin) is kept in memory and stored in
  parts: a part a couple of seconds after the last (one alarm), and at once
  while a player is away. That is about one storage write every two seconds
  per started room. A restart can lose the last moment of it, which the
  reconnecting engines send again (each keeps its last ten seconds of inputs).
- **The lobby** is one more object (`Lobby`, reached at `/_rooms`). Each room
  posts how it looks to it whenever a player sits down or leaves (and when it
  starts, which takes it off the list), and the lobby keeps the listed rooms in its
  storage and answers `list` messages from there, so listing never wakes the rooms.
  A listed room also checks in once a minute (a Durable Object alarm, which
  also frees its ghost seats after a restart), and the lobby drops a room it
  has not heard from in three minutes, so a room that went away without saying
  so leaves the list quickly. One lobby serves every room: it handles one small write
  per seat change, which is far below what a single Durable Object can take for a
  hobby relay. A very busy relay could shard it by game.

For a slow network, `npx wrangler dev --var LAG_MS:100 --var JITTER_MS:30`
holds what the Worker passes on to each player, like `gay-engine serve --lag 100
--jitter 30` (`LAG_SEED` repeats the delays; see [Testing on a slow
network](multiplayer.md#testing-on-a-slow-network)). Use it locally only: a
held message keeps the room's Durable Object awake. `node web/net-physics.e2e.mjs
--game pong --peers dd --relay ws://localhost:8787` plays a match through it.

### Rejoin timeout (optional)

A started room holds a dropped player's seat for 30 seconds. To change that,
set the `REJOIN_TIMEOUT` variable (seconds; 0 turns rejoining off) under
`[vars]` in `wrangler.toml`, or with `npx wrangler dev --var REJOIN_TIMEOUT:10`
locally.

## Limits

- **The relay's own limits.** The Worker shares `gay-engine serve`'s message
  limits (`src/relay.rs`): messages over 1 MiB, or faster than about 1200 a
  second (or 4 MiB a second) from one socket, get an `error` and are hung up
  on. Room names and game titles are at most 200 bytes. A room takes at most
  64 sockets; the lobby takes 32 sockets from one address (1024 in all) and
  lists at most 400 rooms (its list is one stored value, at most 128 KiB). A
  room it doesn't list still works by name.
- **Limits across rooms.** Every room is its own Durable Object, so the Worker
  can't count one address's rooms or connections across them. To stop one
  client opening room after room, add a
  [rate limiting rule](https://developers.cloudflare.com/waf/rate-limiting-rules/)
  for the Worker's route in the Cloudflare dashboard (Security, WAF, Rate
  limiting rules), for example 20 requests per 10 seconds per IP; each
  connection is one request.

- **WebSocket only.** Workers can't accept WebTransport, so this relay offers
  none, and its players stall on lost packets as WebSockets do. For
  WebTransport (inputs as datagrams), host `gay-engine serve`; see
  [WebTransport](multiplayer.md#webtransport).
- **No authoritative server.** The relay only forwards inputs. A server that runs
  the game itself (to hide information or stop cheating) would need the YS
  runtime and the engine's game loop inside the Worker, which this does not do.
- **Silent players.** `gay-engine serve` drops a player it has not heard from for
  a minute. The Worker relies on Cloudflare noticing the closed connection
  instead, which can take longer when a network drops without closing the socket.
- **Mixed desktop and browser games with float math may desync.** The desktop
  engine (native YS) and the browser (YS compiled to WebAssembly) can disagree in
  the last bit of some floating-point results, such as `sin` or `pow`. Every
  machine gets the same inputs, but if the game state depends on such results,
  the two kinds of player can drift apart over time. Pong's integer-ish movement
  is fine; physics-heavy games are safest with players on the same platform.
  This is not specific to Cloudflare: `gay-engine serve` has the same limit.
