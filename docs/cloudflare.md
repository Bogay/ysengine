# Hosting online games on Cloudflare

Two pieces go on Cloudflare, and both fit the free plan (a third, a
[leaderboard](leaderboard.md) for any game, is in its own guide):

| | what | where |
|---|---|---|
| relay | the multiplayer relay, as a Worker with one Durable Object per room | `gay-server build examples/server/relay --target workers` |
| game | the `gay bundle --web` export, a static site | Cloudflare Pages |

The relay is a [gay-server](server.md) app, `examples/server/relay`, and the same app runs
natively (`gay-server run`, see [multiplayer](multiplayer.md#hosting-a-relay)) and as a
Worker, so desktop and browser players can share its rooms either way. On Workers each of
its actors (the lobby, and each room) is a Durable Object; see
[On Cloudflare Workers](server.md#on-cloudflare-workers) for how gay-server builds one.

## What you need

- A Cloudflare account. The [Workers free plan](https://developers.cloudflare.com/workers/platform/pricing/)
  includes SQLite-backed Durable Objects, which is what the relay uses.
- `gay-server`, and Rust with the wasm32 target (`rustup target add
  wasm32-unknown-unknown`) for its Workers module (see [server.md](server.md#on-cloudflare-workers)).
- Node.js 18+, for wrangler (Cloudflare's CLI). `npx wrangler` fetches it.

## 1. Deploy the relay

```bash
gay-server build examples/server/relay --target workers --out dist/relay
cd dist/relay
npx wrangler login          # once: opens the browser to sign in
npx wrangler deploy
```

`build` writes the Worker (its wasm module, `worker.js` and the app) and a `wrangler.toml`
that binds the actors' Durable Object class (`ACTORS`, class `Actor`) with its migration.
`wrangler deploy` uploads it and prints its address, such as
`https://relay.<you>.workers.dev`. Players then connect to:

```text
wss://relay.<you>.workers.dev/<room>
```

The new `wrangler.toml` names the Worker after the app folder; change `name` there (or set
`workers: {name: ...}` in the app.yaml) to rename it. Keep the class name and migration tag
once deployed: renaming a Durable Object class needs a
[migration](https://developers.cloudflare.com/durable-objects/reference/durable-objects-migrations/).

The Worker reads the room from the URL path and sends the socket to the Durable Object of
that room, so every player of a room reaches the same object, wherever they are. The
object runs the room's `actor` in main.ys: the first player sets `players` and `delay`, a
seat left before the start goes to the next player, a full or started room turns people
away, a player who drops out of a started game has their seat held for them (and gets it
back with its secret, replaying the room's input log), and a player who leaves is
announced to the others.

### A token (optional)

The relay can require a shared token:

```bash
npx wrangler secret put RELAY_TOKEN     # type the token when asked
```

Players add it to the relay URL: `wss://relay.<you>.workers.dev/pong?token=T`.
Without the secret, anyone with the address can play. To remove it again:
`npx wrangler secret delete RELAY_TOKEN`.

The token is a shared password for a private relay, not user accounts. The relay
checks the copy in the first message. The URL's query string travels inside the
TLS connection too, but Cloudflare may record request URLs in the Worker's logs,
so treat anyone who can read those logs as knowing the token.

### Accounts (optional)

The relay can seat only players with a login token signed by a key it trusts (see
[Player accounts](multiplayer.md#player-accounts)):

```bash
gay token keygen                  # prints ed25519-secret:... and ed25519:...
npx wrangler secret put JWT_KEY          # paste the ed25519:... (public) line
```

Keep the `ed25519-secret:` line wherever login tokens are issued
(`gay token new --key ...`, or a login service); the Worker never needs it.
To also require an issuer or audience, set `JWT_ISSUER` and `JWT_AUDIENCE` as
variables (`--var` at build, `[vars]` in wrangler.toml) or secrets. Players add
`?login=<token>` to the relay URL.

For `wrangler dev`, put the variables in `.dev.vars` next to the `wrangler.toml`
(`JWT_KEY=hs256:...`), which wrangler reads instead of secrets.

### Rejoin timeout (optional)

A started room holds a dropped player's seat for 30 seconds. To change that, set the
`REJOIN_TIMEOUT` variable (seconds; 0 turns rejoining off): `--var REJOIN_TIMEOUT=10` at
build, under `[vars]` in `wrangler.toml`, or `npx wrangler dev --var REJOIN_TIMEOUT:10`
locally.

### A custom domain (optional)

In the Cloudflare dashboard, open the Worker, then **Settings > Domains & Routes >
Add > Custom domain**, and pick a hostname on a zone you have on Cloudflare (for
example `relay.example.com`). Players then use `wss://relay.example.com/<room>`.
The Worker expects the room to be the whole path, so give it its own hostname
rather than a route under a path prefix.

## 2. Host the game on Pages

Export the game as a static site and upload the folder:

```bash
gay bundle examples/games/pong --web --out dist/pong
npx wrangler pages deploy dist/pong --project-name pong
```

The first `pages deploy` asks to create the project. It prints the site's address,
such as `https://pong.pages.dev`. You can also drag the folder into the dashboard
(**Workers & Pages > Create > Pages > Upload assets**).

The export already has what Pages needs:

- `_headers` turns on cross-origin isolation (`Cross-Origin-Opener-Policy` and
  `Cross-Origin-Embedder-Policy`), which browsers without WebAssembly JSPI need.
  Pages applies it as is.
- The engine's wasm module (`engine/pkg/gay_engine_web_bg.wasm`, about 21 MiB) is under
  the limit of 25 MiB per file; `cargo xtask wasm-sizes` keeps it there.

## 3. Play

Players can pick a room in the relay's lobby: open the game page with
`?relay=wss://relay.<you>.workers.dev` (or set `online: {relay: ..}` in the game's
`config()` before bundling it, and then nothing is needed in the URL), and on the
desktop run `gay run examples/games/pong --relay wss://relay.<you>.workers.dev`.
See [the lobby](multiplayer.md#the-lobby).

Or go straight to a room: open the game page with the relay in `?net=`. Encode the relay URL when it
has a query string of its own (the token), so it stays one parameter:

```text
https://pong.pages.dev/?net=wss://relay.<you>.workers.dev/pong-1#pong
https://pong.pages.dev/?net=wss%3A%2F%2Frelay.<you>.workers.dev%2Fpong-1%3Ftoken%3DT
```

`&players=N&delay=N` set the room's size and input delay for the first player in.
Desktop players join the same room with:

```bash
gay run examples/games/pong --net "wss://relay.<you>.workers.dev/pong-1?token=T"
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
gay-server build examples/server/relay --target workers --out dist/relay
cd dist/relay
echo 'RELAY_TOKEN="sesame"' > .dev.vars      # optional: local secrets (gitignored)
npx wrangler dev                              # ws://localhost:8787/<room>
```

```bash
gay run examples/games/pong --net "ws://localhost:8787/pong?token=sesame"
# and in a browser, with python3 web/serve.py running:
# http://localhost:8000/web/play.html?net=ws%3A%2F%2Flocalhost%3A8787%2Fpong%3Ftoken%3Dsesame#pong
```

The engine's relay checks in `crates/gay/src/network/net.rs` run against it as against the
native relay, and `tests/server/relay.e2e.ys` runs its own checks on both:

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
- **WebSocket Hibernation.** The object holds its sockets with the hibernation API,
  so Cloudflare can evict it from memory between messages while the sockets stay
  open, and an idle room costs no duration charge. The room's state, its input log
  and its sockets' ids are in the object's storage, so they survive that.
- **Cost.** Every input is one message, so a 2-player game at 60 ticks a second
  sends about 120 messages a second to the object. On the Workers free plan that
  is a few hours of play a day within the
  [Durable Object request limits](https://developers.cloudflare.com/durable-objects/platform/pricing/);
  with WebSocket Hibernation, incoming messages are billed at 20:1. Check the
  current numbers before relying on them. Turn-based games (`tick-rate: 0`)
  exchange input 20 times a second instead.
- **Rooms end** when the last player leaves: the room's state is cleared, and the
  next player to use the name opens a new room with their own settings.
- **The lobby** is one more object (the `lobby` actor, reached at `/_rooms`). Each
  room tells it how it looks whenever that changes (a player sits down or leaves, it
  starts, it ends), and the lobby answers `list` messages from what it was told, so
  listing never wakes the rooms.

## Limits

- **The relay's own limits** are its app.yaml `limits`, the same as on gay-server (see
  [Hosting a relay](multiplayer.md#hosting-a-relay)): messages over 1 MiB, or faster than
  about 1200 a second (or 4 MiB a second) from one socket, are hung up on. A room takes at
  most 64 sockets; the lobby 1024, and 32 from one address.
- **Limits across rooms.** Every room is its own Durable Object, so the Worker
  can't count one address's rooms or connections across them. To stop one
  client opening room after room, add a
  [rate limiting rule](https://developers.cloudflare.com/waf/rate-limiting-rules/)
  for the Worker's route in the Cloudflare dashboard (Security, WAF, Rate
  limiting rules), for example 20 requests per 10 seconds per IP; each
  connection is one request.
- **WebSocket only.** Workers can't accept WebTransport, so this relay offers
  none, and its players stall on lost packets as WebSockets do. For
  WebTransport (inputs as datagrams), host it with `gay-server run`; see
  [WebTransport](multiplayer.md#webtransport).
- **No test lag.** `--lag` is a `gay-server run` option; a Worker has none.
- **No authoritative server.** The relay only forwards inputs. A server that runs
  the game itself (to hide information or stop cheating) would need the engine's
  game loop inside the Worker, which this does not do.
- **Silent players.** A native relay pings its sockets and drops one it has not heard
  from. The Worker relies on Cloudflare noticing the closed connection instead, which
  can take longer when a network drops without closing the socket.
- **Mixed desktop and browser games with float math may desync.** The desktop
  engine (native YS) and the browser (YS compiled to WebAssembly) can disagree in
  the last bit of some floating-point results, such as `sin` or `pow`. Every
  machine gets the same inputs, but if the game state depends on such results,
  the two kinds of player can drift apart over time. Pong's integer-ish movement
  is fine; physics-heavy games are safest with players on the same platform.
  This is not specific to Cloudflare.
