# Online multiplayer

```bash
gay-engine serve                                            # a relay, on port 7878
gay-engine run games/pong --net ws://localhost:7878/pong    # player 1
gay-engine run games/pong --net ws://localhost:7878/pong    # player 2, on any machine
```

In a browser, the player page takes the same URL:
`web/play.html?net=ws://localhost:7878/pong#pong` (or the `index.html` of a
`gay-engine bundle --web` export). Desktop and browser players can share a room.

## How it works: lockstep

Games are deterministic, so instead of sending the state around, every machine
runs the whole game and the players only exchange inputs:

1. Each tick, a machine samples its player's input and sends it for the tick
   `delay` ticks ahead (4 by default, about 67 ms at 60 ticks/s).
2. It runs a tick only once it holds every player's input for it. Then `update`
   gets them all at once as `input.players`, in player order, the same on every
   machine, so every machine computes the same state.
3. If someone's input is late, the game waits for it, and after half a second
   says who it is waiting for.

The delay hides the network: as long as an input arrives within `delay` ticks,
nobody waits. Raise it (`--delay 6`) for players far apart; lower it on a LAN.
Nothing is ever rolled back, so each tick runs exactly once. (Rollback netcode
would rerun several ticks every frame, and a tick costs a few milliseconds in YS.)
Everyone plays at the pace of the slowest machine.

The relay (`gay-engine serve`) pairs players into rooms and forwards inputs. It
never runs the game, so one small relay serves any number of games and rooms.

| | |
|---|---|
| room | the URL's path: `ws://host:7878/pong-1` is room `pong-1` |
| players, delay | set by the first player to join (`--players N`, `--delay N`; `&players=N&delay=N` in the browser); default 2 and 4 |
| seed | picked by the relay when the room fills, so every machine starts the same |
| who is who | players are numbered in the order they joined (a seat left before the start goes to the next to join); `env.net.me` |
| leaving | when a player disconnects, the others stop and show "player N left the game" |
| full rooms | a room that is full or already playing turns new players away; use another name |
| same game | every player in a room must run a game with the same `config().title` |

### What a game sees

- `init(env)`: `env.net` is `{"me" n "players" n}`. Online games start with no save
  slots, so every machine's `env` is the same apart from `me`.
- `update(state input)`: `{"dt" "tick" "players" [input ...]}`, where each player's
  input is the usual input map (`keys`, `pressed`, `mouse`, `pads`, ...) without
  `dt` and `tick`.
- Turn-based games (`tick-rate: 0`) exchange input 20 times a second and update
  only when some player pressed something.

The [net prelude module](prelude/net.md) reads all of this (`net-input`,
`net-inputs`, `net-me`, `net-online?`) and also works offline, so a game can be
written once for both. `games/pong` is the example: alone, you play the computer;
online, the right paddle is player 2.

The one thing that differs between the machines is `env.net.me`. Use it in `view`
(pong writes "YOU" over your paddle), never to change what `update` does, or the
games drift apart.

### Same numbers on every machine

Desktop and browser players can share a room only if every machine computes
the same numbers. Arithmetic (`+ - * /`, `sqrt`) is exact everywhere, but
`clojure::math/sin`, `exp`, `pow` and friends can differ in the last bit
between the desktop engine and the browser, and on a Mac even more often.
In `update`, use the [det](prelude/det.md) versions (`det-sin`, `det-cos`,
`det-atan2`, `det-exp`, `det-log`, `det-pow`), which give the same bits
everywhere. The prelude's own helpers already do.

### Recording, replays and tests

`run --net --record FILE` records the merged inputs, with `net` in the header, so
`replay` and `shot --input` play an online match back exactly, from either
player's recording. In game tests, `test-init-net`, `test-net-step` and
`test-net-run` build online inputs (see [testing](testing.md)).

While online, F2 (pause and time travel) is off, since rewinding one machine would
put it out of step. F1 still shows the overlay. Hot reload still works, but only
on the machine whose file changed, so the games can drift apart.

## Messages

Each WebSocket text frame holds one YAML document. YAML is a superset of JSON, so
a client that sends JSON works too. The desktop engine uses `serde_yaml_ng`, and
the browser uses js-yaml (`web/vendor/`).

```yaml
# client -> relay
type: hello            # join a room
room: pong-1
players: 2             # used by the first player in the room
delay: 4
game: YS Pong          # config().title; all players in a room must match
version: 1             # protocol version
token: secret          # only for relays started with --token
---
type: input            # my input for a tick
tick: 120
input: {keys: {up: true}, pressed: {}, ...}

# relay -> client
---
type: welcome          # you are player 1 (from 0) of 2; waiting for the others
player: 1
players: 2
---
type: start            # the room is full: the shared settings
seed: 12345
players: 2
delay: 4
---
type: input            # another player's input
player: 0
tick: 120
input: {...}
---
type: leave            # a player disconnected
player: 0
---
type: error            # refused: the room is full, wrong game, bad token, ...
message: room pong-1 is full or already playing; pick another room name
```

Numbers on the wire are canonical: a whole number is an integer (`12`, not
`12.0`), as in JavaScript. Each machine also runs its own input through the wire
format before using it, so every machine hands the game exactly the same values,
whether the players are on the desktop or in a browser.

## Hosting a relay

`gay-engine serve --port 7878 --host 0.0.0.0` listens on every interface. Players
on other machines connect with `ws://<relay's address>:7878/<room>`.

- **Tokens.** `serve --token T` (or the `GAY_RELAY_TOKEN` environment variable)
  only seats players who send that token: `ws://host:7878/room?token=T`. This is
  a shared password for a private relay, not user accounts. The relay checks the
  `hello` message, so real accounts (for example a signed login token) could be
  checked in the same place later.
- **Pages served over HTTPS** can only open `wss://` sockets. Put the relay behind a
  TLS proxy (Caddy, nginx, a Cloudflare tunnel) and use `wss://host/room`. The
  desktop engine speaks `wss://` too; it checks the relay's certificate against
  the system's store and Mozilla's roots (`SSL_CERT_FILE` adds a CA for testing).
- **Cloudflare.** `relay/cloudflare` is the same relay as a Cloudflare Worker,
  one Durable Object per room, and Cloudflare Pages can host the `bundle --web`
  export. See [Hosting online games on Cloudflare](cloudflare.md).
- **Both relays share their rules** (`src/relay.rs`: seating, refusals, what is
  forwarded). `cargo test` checks `serve` against them, and the same checks run
  against any other relay with
  `GAY_RELAY_URL=ws://host:port cargo test -- --ignored external_relay`.

## Limits and next steps

- **Cheating and hidden information.** Every client runs the whole game, so a
  modified client can see everything (fog of war, the other player's cards). It
  cannot move another player's paddle. Games with secrets would need the relay to
  run the game itself.
- **Packet loss.** WebSockets run over TCP, so one lost packet holds up everything
  behind it until it is resent. WebTransport datagrams, with each packet repeating
  the last few inputs, would avoid that stall. That is the planned next transport.
- **Desync detection.** There is no check yet that the machines still agree. A
  per-second hash of the state would catch a game that breaks the rules above.
- **Desktop and browser floats.** Native YS and YS in WebAssembly can differ in
  the last bit of some float results (`sin`, `pow`, ...), so a mixed desktop and
  browser game whose state depends on them can drift apart.
- **Rejoining** a game after a disconnect, and **spectators**, are not supported.
