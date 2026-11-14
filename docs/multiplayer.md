# Online multiplayer

```bash
gay-engine serve                                            # a relay, on port 7878
gay-engine run games/pong --net ws://localhost:7878/pong    # player 1
gay-engine run games/pong --net ws://localhost:7878/pong    # player 2, on any machine
```

In a browser, the player page takes the same URL:
`web/play.html?net=ws://localhost:7878/pong#pong` (or the `index.html` of a
`gay-engine bundle --web` export). Desktop and browser players can share a room.

## The lobby

Instead of agreeing on a room name, players can start in the relay's lobby:

```bash
gay-engine run games/pong --relay ws://localhost:7878
# in a browser: web/play.html?relay=ws://localhost:7878#pong
```

or set `relay: wss://...` in the game's `config()`, so a bundled game finds its
relay by itself (`--relay` and `?relay=` win over it). The game then starts
offline, with `env.lobby` in `init` and `input.lobby` in every update:

```yaml
relay: ws://localhost:7878        # the relay, without its token
status: idle                      # idle | joining | waiting (in a room)
rooms:                            # the last list (nil before the first)
- {room: ys-pong-4821, game: YS Pong, players: 2, seated: 1, delay: 4, locked: false}
room: ys-pong-4821                # while joining or waiting: the room,
players: 2                        #   its size,
me: 0                             #   and our seat (once we have one)
error: room x needs a password    # why the last join failed, if it did
notice: player 2 left the game    # why the last online game ended
```

The game asks for things with effects: `{"lobby" "list"}` (the open rooms of this
game), `{"lobby" "join" "room" name}` (sit in a room, or open it when it is new:
then `players`, `delay`, `private` and `password` are its settings; without `room`
the engine makes up a name), and `{"lobby" "leave"}`. When the room fills, the
engine restarts the game online, with the room's seed, `env.net`, and
`env.lobby.room`. When the game ends (a player leaves, or the game sends
`{"lobby" "leave"}`, which every machine runs on the same tick), it restarts
offline in the lobby, with the reason in `env.lobby.notice`.

The [lobby prelude module](prelude/lobby.md) has these as functions, and a
ready-made lobby screen built with the [ui widgets](prelude/ui.md): the room list,
a name and password, a private toggle, and a waiting screen. `games/pong` uses it.

- **Listed rooms** are the ones waiting for players: not started, not empty, and
  not private. A room is listed with its game, size, seated players, input delay,
  and whether it has a password (`locked`). The list holds this game's rooms only.
- **Private rooms** (`private: true` when opened) are left out of the list; others
  join them by name, as before.
- **Passwords**: the player who opens a room may set one, and everyone after must
  send the same `password`. It keeps strangers out of a listed room; it is not
  an account.
- `--net URL` still joins one room directly, without the lobby.
- **Recording**: `run --relay --record FILE` starts the file again each time the
  game goes online or back, so it holds the last session (an online match
  replays like one recorded with `--net`).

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
private: true          # optional, for the first player: leave the room out of the lobby
password: hunter2      # optional: the first player sets it, the others must send it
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

The lobby is a socket at the relay's `/_rooms` path (no room can have that
name). It answers each `list` with `rooms`, and stays open for the next one:

```yaml
# client -> relay
type: list
game: YS Pong          # only this game's rooms ("" or none: every game's)
version: 1
token: secret          # only for relays started with --token
# relay -> client
---
type: rooms
rooms:                 # by name, at most 100
- {room: pong-1, game: YS Pong, players: 2, seated: 1, delay: 4, locked: false}
```

The relay pings players waiting in a room every 15 seconds, so a long wait in the
lobby does not look like a player who went away. All of this is new and optional:
clients that never send `list`, `private` or `password` see no change.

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
