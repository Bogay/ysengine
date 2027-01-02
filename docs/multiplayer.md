# Online multiplayer

```bash
gay-server run examples/server/relay                 # a relay, on port 7878
gay run examples/games/pong --net ws://localhost:7878/pong    # player 1
gay run examples/games/pong --net ws://localhost:7878/pong    # player 2, on any machine
```

In a browser, the player page takes the same URL:
`web/play.html?net=ws://localhost:7878/pong#pong` (or the `index.html` of a
`gay bundle --web` export). Desktop and browser players can share a room.

## The lobby

Instead of agreeing on a room name, players can start in the relay's lobby:

```bash
gay run examples/games/pong --relay ws://localhost:7878
# in a browser: web/play.html?relay=ws://localhost:7878#pong
```

or set `online: {relay: wss://...}` in the game's `config()`, so a bundled game finds its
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
game; with `"watch" true`, full and playing rooms too, to watch),
`{"lobby" "watch" "room" name}` (watch a room as a [spectator](#spectators); Escape
goes back to the lobby), `{"lobby" "join" "room" name}` (sit in a room, or open it when it is new:
then `players`, `delay`, `private` and `password` are its settings; without `room`
the engine makes up a name), and `{"lobby" "leave"}`. When the room fills, the
engine restarts the game online, with the room's seed, `env.net`, and
`env.lobby.room`. When the game ends (a player leaves, or the game sends
`{"lobby" "leave"}`, which every machine runs on the same tick), it restarts
offline in the lobby, with the reason in `env.lobby.notice`.

The [lobby prelude module](prelude/lobby.md) has these as functions, and a
ready-made lobby screen built with the [ui widgets](prelude/ui.md): the room list,
a name and password, a private toggle, and a waiting screen. `examples/games/pong` uses it.

For a "quick match" button, which finds an opponent of about the same rating instead of listing
rooms, use the [quick-match](plugins/quick-match.md) plugin.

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
In lockstep nothing is ever rolled back, so each tick runs exactly once, and
everyone plays at the pace of the slowest machine. A real-time game on ysc can
opt into [rollback](#rollback) instead.

The relay (`examples/server/relay`, a [gay-server](server.md) app) pairs players into rooms and
forwards inputs. It never runs the game, so one small relay serves any number of games and rooms.

| | |
|---|---|
| room | the URL's path: `ws://host:7878/pong-1` is room `pong-1` |
| players, delay | set by the first player to join (`--players N`, `--delay N`; `&players=N&delay=N` in the browser); default 2 players, and a delay of 4 (2 for [rollback](#rollback)) |
| seed | picked by the relay when the room fills, so every machine starts the same |
| who is who | players are numbered in the order they joined (a seat left before the start goes to the next to join); `env.net.me` |
| dropping out | the relay holds a started game's seat for 30 s and the others wait ("waiting for player N to come back"); see [Rejoining](#rejoining) |
| leaving | when a player does not come back in time (or leaves before the start), the others stop and show "player N left the game" |
| full rooms | a room that is full or already playing turns new players away; use another name |
| same game | every player in a room must run a game with the same `config().title` |
| netcode | lockstep, or rollback when the game says `netcode: rollback`; set by the first player, and the relay turns away a player whose game differs |

## Rollback

A game opts in from `config()`:

```yaml
defn config()::
  title: My Game
  online:
    netcode: rollback   # online: rollback instead of lockstep
    rollback-window: 8  # optional: ticks it may run on guesses (8)
```

Then a machine does not wait for the others' inputs. It runs the next tick at
once, guessing what a missing player does: their last input with every edge
cleared (keys stay held; `pressed`, `released`, clicks, the wheel, typed text and
touches that begin or end are gone). It keeps a snapshot of every tick (the YS
state, the tick, the physics world, a `tick-rate` change, the locale and the videos), and
when a real input turns out different from the guess, it loads the snapshot from
before that tick and runs every tick since again, without sound and without
`view`, before it draws the frame. The input delay is 2 ticks (33 ms) instead of
4, and past `rollback-window` ticks ahead of the inputs it has, the game waits
as lockstep does. `--delay` and the lobby's `delay` still choose another delay.

- **Only real-time games.** A game with `tick-rate: 0` plays
  lockstep and says so. `run --netcode rollback|lockstep` overrides `config()`,
  to try a game both ways (`&netcode=` in the browser).
- **Keep `update` cheap.** Up to `rollback-window` ticks run again in one frame
  when a guess was wrong, so a rollback costs about `window` times an update
  without `view`, plus a snapshot per tick. `gay bench --rollback` times it
  for each sample game ([performance](performance.md#what-rollback-costs-bench---rollback)):
  8 ticks take 0.6 ms for pong, 2.8 ms for tumble (2D physics) and at most 8.4 ms
  for any game in `examples/games/` on the desktop, and the browser's ysc is 1.0 to 1.3
  times that. A game whose 8-tick rollback nears a frame (16 ms) should lower
  `rollback-window` or stay on lockstep. `view` runs once a frame either way.
- **Keep everything `update` needs in the state.** A re-run must compute exactly
  what the first run did, so `update` may depend only on the state and its input,
  as lockstep already requires. Engine-side state is in the snapshot (the
  physics world, `tick-rate`, the locale, the videos' play state); anything else, such as an answer that
  came back for an `fs` request, is off online anyway (an `http` request is sent but
  its answer is not delivered; see below).
- **Design for guesses.** A guess keeps held keys and drops edges, so a player
  holding a direction is predicted right, and a press (a jump, a serve, a shot)
  shows up a few ticks late and pulls the others' screens back. Games where
  presses matter more than holds roll back more often; that is fine, it costs
  only the re-run.
- **Effects of ticks that run twice.** One-shot sounds and rumbles play the
  first time a tick runs, and never again on a re-run (a sound from a wrong
  guess is not taken back). Voices (a sound with an `id` or a loop, music,
  volume) follow every run, so the last one wins. Effects that must not happen
  on a guess (`save`, `http`, `lobby`, `copy`, the window and cursor, `quit`) wait
  until every machine has every input for the tick, and come from its last run.
  An `http` effect is sent by one player only (`"from"`, default 0) and its answer
  is not delivered to the game ([http](prelude/http.md#online-games)).
  `physics`, `tick-rate` and `locale` are part of the snapshot.
- **The desync check, `--record` and rejoining** see only ticks that ran on real
  inputs (settled ticks). A player who rejoins replays the log without guessing.
- **Time sync.** A machine that runs ahead of the others guesses all the time,
  so one that is more than a tick ahead on average lets a tick go by. The round
  trip comes from `ack` in the `hash` messages (see [Messages](#messages)).
- **F1** shows a line like `[net] rollback: 3/s, re-run 12 ticks/s, misses 40,
  advantage 0.4` (the browser's overlay too). `3/s` is rollbacks in the last
  second and `re-run 12 ticks/s` the ticks they ran again: 12 a second at 60
  ticks a second is a fifth of the work again on top. `misses` counts rollbacks
  since the start. `advantage` is how many ticks this machine runs ahead of the
  furthest-behind player; it hovers within a tick or two of 0, and a machine
  that stays more than a tick ahead lets ticks go by. A game that waits instead
  ("waiting for player 2") ran out of window: the others' inputs are more than
  `rollback-window` ticks late.
- **Which games use it.** `pong` and `tumble` opt in. `dominoes` (3D) stays on
  lockstep as an example of the default; `--netcode rollback` plays it by
  rollback too.

Under a relay lag of 80 ± 30 ms (`--lag 80 --jitter 30`), pong between two desktops runs at about 58
ticks a second by rollback (lockstep: about 44) and tumble stays in sync with its
physics world past tick 3,000, rolling back a few times a second while both
players press keys. In game tests, `test-net-guess(opts)` builds the guess
from a player's input, to check what `update` does with it
([testing](testing.md)).

### What a game sees

- `init(env)`: `env.net` is `{"me" n "players" n}`. Online games start with no save
  slots, so every machine's `env` is the same apart from `me`. Keep `env.net` in the
  state as `"net"` (`net:: env.net`) and read the player number with `net-me(s)`:
  the desync check skips only `state.net.me` and `state.net.watching`, so anything
  else that differs between machines (`me` copied to a key of its own, say) desyncs
  the game from tick 1. Their `save` effects
  still reach each player's own slots once the tick is settled (the game folder's
  `saves/` under `run --net`, the player's data folder in a bundle, `localStorage` in
  the browser), so the next offline start sees them in `env.saves`, and so does the
  lobby when the online game ends. On a relay with
  [accounts](#player-accounts), `env.net.accounts` lists every player's
  `{"id" "name"}` by player number, the same on every machine. When a player sent
  [meta](#player-meta), `env.net.meta` lists every player's by number (`{}` for
  those who sent none), the same on every machine.

### Player meta

Without accounts, a player can still tell the others who they are: a `meta` map
in their hello, from `run --name Ann` (its `"name"`), `run --meta '{"hue":210}'`,
`&name=Ann` and `&meta={...}` on the play page, or `lobby-join`/`lobby-create`'s
`"meta"` option. The relay checks only its shape (a flat map of strings, numbers,
true/false and null, at most 16 keys and 256 bytes as JSON; anything else is
turned away with an error) and passes every seat's to everyone in `start`, so
`env.net.meta` is the same on every machine. A seat taken back keeps the meta it
started with. It is untrusted: anyone can send anything of that shape, so the game
checks what it means. `net-name` shows the `"name"` (trimmed, at most 32
characters) when the relay has no accounts; an account's name always wins.
- `update(state input)`: `{"dt" "tick" "players" [input ...]}`, where each player's
  input is the usual input map (`keys`, `pressed`, `mouse`, `pads`, ...) without
  `dt` and `tick`.
- Turn-based games (`tick-rate: 0`) exchange input 20 times a second and update
  only when some player pressed something.

The [net prelude module](prelude/net.md) reads all of this (`net-input`,
`net-inputs`, `net-me`, `net-online?`) and also works offline, so a game can be
written once for both. `examples/games/pong` is the example: alone, you play the computer;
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

### Desync check

Each machine hashes its state and sends the hash to the others after every
network tick, sent ten at a time in one message (so the relay carries one hash
message for every ten inputs, and a desync is found within a sixth of a second,
pinned to the tick it happened on). If the hashes ever differ, the game has broken
one of the rules above, and every machine says so over the game: "out of sync
with player 2 since tick 600 or earlier". The game keeps running, but the
machines are no longer playing the same game.

To find out why, each machine then sends the others its state as it was at
that tick:

- **Desktop**: both states are saved in the current directory as
  `desync-tick600-player1.json` and `desync-tick600-player2.json`, and the
  terminal lists the first places they differ, such as
  `ball.x: 0.30000000000000004 vs 0.3 (here vs player 2)`.
- **Browser**: the console says the same, and `game.desync` holds `mine`
  and `theirs`.

The hash leaves out `net.me` (env.net, kept in the state as the net prelude
module does), since that is meant to differ. Keep anything else that differs
per machine out of the state. The hash is the runtime's `hash` of the state, which
tells `2` from `2.0` and every last bit of a float: ysc's own, the same on the
desktop and in the browser (`web/ysc.test.mjs` and a Rust test pin the same number).
0.1 and 0.2 clients on libys hashed differently, so players on
different runtimes can't share a room: the relay turns away a player whose runtime
differs from the room's (see `runtime` in `hello` below), and the lobby lists only
rooms on your runtime. Hashing every tick on ysc is cheap because each map
remembers its hash: a tick pays only for the maps it changed or built, plus a walk
over the vectors in the state (about 0.03 ms for a vector of 5,000 entities that
did not change). Building every entity anew each tick (a map literal rather than
`assoc`) makes all of them hash again, about 1 ms for 5,000. The engine's physics world is not hashed
itself, only what the game keeps from it in the state. The relay forwards `hash` and `state`
messages like inputs; with a relay from before this check, it is simply off.

### Rejoining

A dropped Wi-Fi connection, a crashed engine or a closed browser tab no longer
ends the match:

1. **The relay holds the seat.** When a player of a started game disconnects,
   the relay keeps their seat for 30 seconds (`REJOIN_TIMEOUT` seconds in its
   environment; 0 turns rejoining off) and tells the others
   `away`. Their games wait, as for a late input, and say "waiting for player 2
   to come back". If the player is not back in time, the others hear `leave`
   and the game ends as before.
2. **The secret (or the account) takes it back.** Every `welcome` carries a
   `rejoin` secret for that seat. A `hello` holding it, or on a relay with
   accounts the seat's account, takes the seat back in the same room; anyone
   else is turned away from a started room as before.
   - The engine reconnects by itself when its connection drops (it keeps trying
     for a minute), so a short outage costs a pause, nothing more.
   - The desktop engine also keeps the secret in a small file in the temporary
     directory, and the browser in `localStorage`, both by room URL and game. So
     `gay run --net URL` with the same URL again, or reloading
     `play.html?net=URL`, puts the player back in their seat. (A game joined from
     the lobby reconnects by itself, but a restarted engine starts in the lobby.)
3. **Catch-up from the input log.** The relay keeps every input it forwards in a started
   room. A player who comes back gets `welcome` (with `rejoined: true` and `resume`, the
   first tick it needs their input for), then `start`, then the logged inputs and an
   `away` for each other seat that is held just then, and replays the match from `init` with the
   room's seed, as fast as it runs and without sounds ("catching up: tick 900 of 1500").
   Games are deterministic, so the inputs are all it takes, the engine's physics world
   included. The others wait meanwhile, since the next input they need is the returning
   player's. The next desync check (within a second) confirms the machines match again:
   the terminal or console says "caught up: the state hash matches the others' at tick T".

The log costs the relay memory (an input is about 280 bytes in a game like Pong, so
roughly 2 MB a minute for two players at 60 ticks a second), and replaying costs the
returning player time (a YS tick is a few milliseconds, so ten minutes of play takes a
minute or two to replay). Past 32 MiB, about a quarter of an hour of such a game, the relay
drops a room's log. From then on a disconnect ends the game: the others hear `leave`,
and a player who comes back gets an error. A room with [open seats](#open-seats)
plays on, but takes nobody new and is listed as full. A native relay also caps the
logs of all its rooms together at 1 GiB: past that, a room that would grow its
log drops it instead. One address has at most 16 connections to rooms. (A Cloudflare
room keeps its log in its own storage.) The numbers are app.yaml `limits` (`log-mb`, `logs-mb`, `per-ip`).

A player reconnecting mid-game to a relay that no longer has the game (it
restarted, losing its rooms) is told "has no game to go back to" rather than
being seated in a new game of the same name.

On a relay with [player accounts](#player-accounts), the account a seat was
played with also takes it back, without the secret: logging in with the same
account (`?login=` or `GAY_LOGIN`) on another machine or browser works too. The
secret stays as the way back on relays without accounts. Both checks are in
`claims?` (`examples/server/relay/main.ys`).

### Recording, replays and tests

`run --net --record FILE` records the merged inputs, with `net` in the header, so
`replay` and `shot --input` play an online match back exactly, from either
player's recording. In game tests, `test-init-net`, `test-net-step` and
`test-net-run` build online inputs (see [testing](testing.md)).

### Tested combinations

The physics games are checked online with `scripts/net-physics.sh`
(web/net-physics.e2e.ys): two machines in one room on a local relay, random
clicks, keys and resets on both, until the desync check has matched the
state hashes past tick 5,000.

| game | desktop + desktop | browser + browser | desktop + browser |
|---|---|---|---|
| `tumble` (2D: a character, joints, rays, areas, crates from both players) | in sync | in sync | in sync |
| `dominoes` (3D: balls thrown along the camera ray) | in sync | in sync | in sync |

By rollback, through a relay lag of 80 ± 30 ms (`scripts/net-physics.sh --netcode
rollback --lag 80 --jitter 30`), every match stayed in sync past tick 5,000 (pong past
3,000), with rollbacks on both sides:

| by rollback, lag 80 ± 30 ms | desktop + desktop | browser + browser | desktop + browser |
|---|---|---|---|
| `tumble` | in sync, about 300 rollbacks each | in sync, about 315 each | in sync, 346 desktop / 92 browser |
| `dominoes` (`--netcode rollback`) | in sync | not run | in sync |
| `pong` | in sync | not run | in sync |

In a desktop + browser room in the cloud container, the headless browser (drawing
with SwiftShader) is the slower machine. So the desktop runs a little ahead and does
most of the guessing, and the browser mostly has the real inputs by the time it
needs them. The rollback counts follow from that and are not a netcode difference.

That is Linux x86-64 desktops and headless Chromium. Macs (ARM) and other
browsers are not run by the script; the prelude and these games use the
[det](prelude/det.md) functions wherever a transcendental feeds the state,
which is what makes those differ. Run it yourself with
`scripts/net-physics.sh` (two to twelve minutes a match, as the crates pile up; `GAMES`, `PEERS` and
`--ticks` pick fewer).

### Testing on a slow network

`gay-server run examples/server/relay --lag MS --jitter MS` makes a local relay act like a slow one:
everything it sends a player waits `MS` milliseconds, give or take up to the jitter (`--lag-seed N`
repeats the same delays). WebSocket messages keep their order, as on a real connection, so a message
with a short delay waits for the one before it; WebTransport datagrams each wait on their own, so
jitter can reorder them. The lag is added once per hop, from the relay to each player, so the round
trip between two players grows by about twice it. It is off by default and is a test option only.

```bash
gay-server run examples/server/relay --lag 100 --jitter 30
gay run examples/games/pong --net ws://127.0.0.1:7878/pong   # twice
# or the same, scripted, with the desync check on both machines:
gay script web/net-physics.e2e.ys --game pong --peers dd --lag 100 --jitter 30 --ticks 1200
```

Lockstep stays in sync under lag; it just plays slower, since every tick waits
for the others' input (pong through 100 ± 30 ms runs at about 35 ticks a
second instead of 60). The lag is a native option only; a Worker has none.

While online, F2 (pause and time travel) is off, since rewinding one machine would
put it out of step. F1 still shows the overlay. Hot reload still works, but only
on the machine whose file changed, so the games can drift apart.

## Open seats

A room is a fixed set of seats by default: it starts when it is full, turns
newcomers away once it plays, and ends for everyone when a player leaves for
good. A game that says `online: {seats: open}` in its `config()` plays in rooms that take
players in and let them go while it runs (drop-in co-op, a shared sandbox, a
whiteboard):

```yaml
defn config()::
  title: Campfire
  online:
    seats: open        # online: players come and go while it runs
    max-players: 8     # the most a room takes (8 when not set; at most 16)
```

```bash
gay-server run examples/server/relay
gay run examples/games/campfire --net ws://localhost:7878/fire --name Ann
gay run examples/games/campfire --net ws://localhost:7878/fire --name Bob   # any time later
# or in a browser: web/play.html?net=ws://localhost:7878/fire&name=Cy#campfire
```

- **Starting.** An open room starts with its first player (`--players N`, the
  lobby's `players` and `&players=` still make it wait for N).
- **Joining.** A newcomer gets the lowest free seat, up to `max-players`, and
  catches up the way a [rejoining](#rejoining) player does: from the room's
  `start` and its input log, as fast as the game runs, without sound. The others
  don't wait for that; their game goes on.
- **Leaving.** Closing the window or the tab, or `lobby-leave(p)` for player p, is
  leaving: the seat is free at once and the others play on. A dropped connection
  (a crash, lost Wi-Fi) holds the seat for 30 s, as in any room, and then the
  player leaves the same way. A game with fixed seats keeps its seat held after a
  closed window, so the player can come back to the match.
- **Same machine.** Two windows on one machine are two players: a new window
  never takes over a seat that another window still plays.
- **The lobby** lists an open room while it has a free seat, started or not
  (`open: true`, `max`, `started`), and `lobby-create` makes rooms that start with
  one player.

### What an open-seat game sees

- `init(env)`: `env.net.players` is how many seats the room may have
  (`max-players`), `env.net.seats` is `"open"`, and `env.net.seated` lists the
  seats taken when it started. Every machine gets the same `env.net` apart from
  `me`, including a player who joins an hour later (they start from the room's
  start and replay everything since).
- `update(state input)`: `input.players` has a place for every seat, `nil` for
  an empty one. On the tick a player sits down, `input.joined` lists them
  (`{"player" 2 "meta" {...} "account" {...}}`, meta and account when they have
  them); on the tick one leaves, `input.left` does (`{"player" 0}`). Every machine
  runs that tick the same way, so the game can spawn or remove the player's
  things there. A turn-based game updates on those ticks too.
- The [net prelude module](prelude/net.md#open-seats) reads all of it:
  `net-seated(in)`, `net-here?(in p)`, `net-joined(in)`, `net-left(in)`, and
  `net-roster(state in)`, which keeps `state.net` up to date so `net-name` and
  `net-meta` know the newcomers. `net-input` gives an empty seat the idle input.
  `examples/games/campfire` is the example.

### How the seats stay the same on every machine

A join or leave takes effect on a tick that the relay picks and sends to everyone
(`joined` and `left`, below): for a leave, the first tick the player sent no input
for; for a join, the first tick some other player's input has not reached the relay
for yet. No machine can have run that tick, because each tick needs every seated
player's input from the relay, so each machine hears of the change before it could
run it:

- **Your own input comes back too.** In an open room the relay sends each input
  back to its sender as well, and a machine counts its own input for a tick only
  once it is back (otherwise a machine could run ahead on its own input of a tick
  the relay picks next). Inputs still go out `delay` ticks ahead, so this costs
  nothing while the round trip to the relay is shorter than the delay.
- **No datagrams.** Open rooms play over the WebSocket alone: a WebTransport
  datagram could overtake a `joined` on the WebSocket.
- **Rollback** works as usual: a machine that ran a tick on a guess runs it again
  with the new seats, and nothing settles before the relay has every input.

`web/open-seats.e2e.ys` checks it with a desktop and browsers: Ann plays alone,
Bob drops in from a page and matches her state hash, leaves, and Cy takes his seat
on a later tick and matches again. It runs against the relay on gay-server
(`start-relay` in web/browser.ys starts it).

## Spectators

A spectator watches a room's game without playing in it:

```bash
gay run examples/games/pong --net ws://localhost:7878/pong-1 --watch
# or in a browser: web/play.html?net=ws://localhost:7878/pong-1&watch=1#pong
```

- **Any room, any time.** A spectator can come before the room starts (they wait
  for it with the players) or in the middle of a game, in a room with fixed or
  [open](#open-seats) seats, lockstep or [rollback](#rollback). The room must
  exist (someone opened it), and the spectator needs what a player needs: the
  same game, engine, netcode, packages and seats, the room's password, and on a
  relay with a token or [accounts](#player-accounts), those.
- **Catching up.** A spectator who comes in the middle replays the room's input
  log from the start, as a [rejoining](#rejoining) player does (fast, without
  sound), then plays along. A room whose log grew too big to keep takes no new
  spectators.
- **Nobody waits for them.** A spectator takes no seat and sends nothing. They
  run a tick once every seated player's input for it is in, so they are a round
  trip or so behind the players, and a rollback game never guesses on a
  spectator's machine (it runs lockstep there). The players never hear of
  spectators, and a spectator leaving changes nothing.
- **What the game sees.** The same `init` and `update` as the players, with
  `env.net.watching: true` and no `env.net.me`, so `net-me` reads 0 and a view
  shows player 0's side. `net-watching?(env)` ([net prelude
  module](prelude/net.md)) lets a view say "watching" or follow another player.
- **Dropping out.** A spectator whose connection drops reconnects by itself and
  gets the log from where they were.
- **Limits.** A room takes 32 spectators at once, on both relays. The desktop's
  `--watch` needs `--net`. The lobby lists rooms to watch when asked (`list` with
  `watch: true`), and its ready-made screen watches a full room you choose.

## Messages

Each WebSocket text frame holds one message: a KYAML map, the strict flow-style
subset of YAML (protocol version 2; version 1 took any YAML). On the wire a message
is one line such as `{type: "input", tick: 120, input: {keys: {up: true}}}`:

- maps `{..}` and lists `[..]` only, never block style; a trailing comma, line
  breaks between items and `#` comments are fine
- strings in double quotes with JSON's escapes; no unquoted or single-quoted ones
- a key is a string in double quotes or a bare name (`[A-Za-z_][A-Za-z0-9_-]*`,
  but not true, false or null), followed by `: `
- numbers as JSON writes them, `true`, `false`, `null`
- no anchors, aliases, tags, document markers (`---`), or more than one document

Every JSON text is KYAML, so a client that sends JSON works too, and any YAML
library reads what the relay sends. The desktop engine, the browser and the relays
all read and write it with the same code (`crates/gay-formats/src/wire.rs` and
`kyaml.rs`; the browser compiles them into its wasm module), and a message that
isn't KYAML is refused. Below, each message's fields are shown as YAML for reading,
one message per `---`:

```yaml
# client -> relay
type: hello            # join a room
room: pong-1
players: 2             # used by the first player in the room
delay: 4
game: YS Pong          # config().title; all players in a room must match
version: 2             # protocol version
runtime: ysc 0.1.0     # the YS runtime: "ysc <version>" ("libys" from 0.1 and 0.2
                       # clients; left out means libys). Everyone in a room must match.
token: secret          # only for relays started with --token
login: eyJhbGciOi...   # a login token, only for relays with accounts
private: true          # optional, for the first player: leave the room out of the lobby
password: hunter2      # optional: the first player sets it, the others must send it
rejoin: 9f2c...        # optional: a seat's secret (or a list of them), to take it back
from: 1200             # optional, with rejoin: replay only inputs from this tick on
netcode: rollback      # only from a game with netcode: rollback; left out means
                       # lockstep. The first player's is the room's; others must match.
packs: 3e684cd5f77a5727 # only from a game with packages: the id of its plugins.lock
                       # (plugins.md, "Packages online and in replays"). A player whose
                       # id differs from the room's is turned away; none matches any.
seats: open            # only from a game with open seats (see Open seats), with
max: 8                 #   the most players; fixed seats say nothing. Everyone must match.
watch: true            # only from a spectator (see Spectators): no seat, and the
                       #   relay passes on nothing they send but `leave`. With
                       #   `from`, the log from that tick on (after a drop).
---
type: input            # my input for a tick
tick: 120
input: {keys: {up: true}, pressed: {}, ...}
---
type: hash             # the hash of my state after network tick 120,
tick: 120              #   for the desync check
hash: 2113240371
every: 1               # on ysc: every tick is hashed, ten go together, and
earlier: [...]         #   these are ticks 111 to 119 (oldest first)
ack: 118               # rollback only: the newest tick I have every player's input
                       #   for; its sender takes the round trip from it
---
type: state            # my state at tick 120, sent once if the hashes differ
tick: 120
state: {...}
---
type: leave            # I am leaving for good: free my seat now (an open room's
                       #   players play on; a fixed room's game ends)

# relay -> client
---
type: welcome          # you are player 1 (from 0) of 2; waiting for the others
player: 1
players: 2
room: pong-1
webtransport:          # only from a relay with WebTransport (see below)
  port: 7878           # its UDP port
  hashes: [9f3a...]    # SHA-256 of its self-signed certificate (none with --tls)
  key: 5c1d...         # proves a WebTransport session belongs to this seat
rejoin: 9f2c...        # the secret that takes this seat back after a disconnect
account: {id: test:ann, name: Ann}   # with accounts: who the relay says you are
# rejoined: true       # when a hello's secret took the seat back; then
# resume: 1504         #   `start` and the logged inputs follow, and the
#                      #   relay needs our input from tick `resume` on
# watching: true       # a spectator's welcome has this and no `player` (nor
#                      #   `rejoin`); in a room that plays, `resume` is where
#                      #   the log ends, and `start` and the log follow
---
type: start            # the room is full: the shared settings
seed: 12345
players: 2
delay: 4
netcode: rollback      # only in a rollback room
seats: open            # only in an open room: then `players` is every seat it may
seated: [0]            #   have, and `seated` the ones taken when it started
accounts:              # with accounts: every player's, by player number
- {id: test:bob, name: Bob}
- {id: test:ann, name: Ann}
---
type: input            # another player's input
player: 0
tick: 120
input: {...}
---
type: hash             # another player's hash (or state), with their number
player: 0
tick: 120
hash: 2113240371
---
type: away             # a player dropped out of a started game; the relay
player: 0              #   holds their seat this long for them to come back
seconds: 30
---
type: back             # they came back (their machine replays the game to now)
player: 0
---
type: leave            # a player left for good (or before the start)
player: 0
---
type: joined           # an open room: a player sat down; their input counts
player: 2              #   from `tick` on (a newcomer's welcome says `joined: true`
tick: 1504             #   and `resume`, then `start` and the log follow, as for a rejoin)
n: 0                   # the change's number: one heard again after a rejoin is skipped
meta: {name: Cy}       # their meta and account, when they have them
---
type: left             # an open room: a player left; from `tick` on nobody waits
player: 0              #   for their input, and the others play on
tick: 1610
n: 1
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
version: 2
token: secret          # only for relays started with --token
login: eyJhbGciOi...   # only for relays with accounts
packs: 3e684cd5f77a5727 # only from a game with packages, as in hello: rooms that
                       # play with other packages are left out (they'd turn you away)
watch: true            # also list rooms that are full or playing (to watch); they
                       # have full: true. Left out: only rooms with a free seat
# relay -> client
---
type: rooms
rooms:                 # by name, at most 100
- {room: pong-1, game: YS Pong, players: 2, seated: 1, delay: 4, locked: false}
  # a room of a game with packages also has packs: <id>
- {room: pong-2, game: YS Pong, players: 2, seated: 2, delay: 4, locked: false, started: true, full: true}
  # only for a list with watch: true
account: {id: test:ann, name: Ann}   # with accounts: who asked
```

On a relay with accounts, a listed room also has `names`: the names of the
players waiting in it. A relay without accounts sends none of `account`,
`accounts` or `names`; accounts didn't change the protocol version.

The relay pings players waiting in a room every 15 seconds, so a long wait in the
lobby does not look like a player who went away. All of this is new and optional:
clients that never send `list`, `private` or `password` see no change.

### WebTransport datagrams

A client that takes the `webtransport` offer in `welcome` opens a WebTransport
session to `https://<relay host>:<port>/<room>` and sends one message on a
bidirectional stream; the relay answers on the same stream:

```yaml
type: attach           # client -> relay
room: pong-1
player: 1
key: 5c1d...
---
type: attached         # relay -> client (or an error, and the session closes)
```

From then on each input also goes out as one datagram (one KYAML map)
that repeats the last inputs, newest first, as many as fit (at most 8, in
about 1,150 bytes). Only the newest is whole; each older one holds just the
top-level fields that differ from the one after it (`changed`), or nothing
when it is the same:

```yaml
type: inputs
player: 1              # stamped by the relay, as with input
inputs:
- tick: 120
  input: {keys: {up: true}, mouse: {x: 40, y: 12, ...}, ...}
- tick: 119            # the same as tick 120
- tick: 118
  changed: {keys: {}}  # as tick 119, but nothing held
```

The relay forwards each one to the other players that attached a session, as
a datagram. The WebSocket still carries everything else, and a copy of
every input.

Numbers on the wire are canonical: a whole number is an integer (`12`, not
`12.0`), as in JavaScript. Each machine also runs its own input through the wire
format before using it, so every machine hands the game exactly the same values,
whether the players are on the desktop or in a browser.

## Hosting a relay

The relay is a [gay-server](server.md) app, `examples/server/relay`: the lobby is one
actor, each room another, and its rules (seating, rejoining, open seats, spectators,
tokens, accounts) are YS in its `main.ys`. Rust reads and checks the messages
(app.yaml `messages:` and `limits`) before the YS sees them.

```bash
gay-server run examples/server/relay                  # ws://127.0.0.1:7878, this machine only
gay-server run examples/server/relay --host 0.0.0.0   # every interface: players on other machines
gay-server build examples/server/relay                # one file to copy to a server
gay-server build examples/server/relay --target workers   # a Cloudflare Worker (cloudflare.md)
```

It listens on 127.0.0.1 unless `--host` (or app.yaml `host`) says otherwise. With
`--host 0.0.0.0`, players on other machines connect with
`ws://<relay's address>:7878/<room>`, and anyone who can reach that port can join any
room, unless it takes a token or accounts. That is fine on a LAN you trust; on a network
you don't, add a token.

- **Settings** are environment variables: `RELAY_TOKEN` and `JWT_KEY` (app.yaml `secrets:`,
  so the relay's code holds a handle and never the value; see
  [Secrets](server.md#secrets-keys-the-app-never-reads)), `JWT_ISSUER` and `JWT_AUDIENCE`
  (see [Player accounts](#player-accounts)) and `REJOIN_TIMEOUT` (seconds, 30 by default).
- **Tokens.** With `RELAY_TOKEN=T`, it only seats players who send that token:
  `ws://host:7878/room?token=T`. This is a shared password for a private relay, not user
  accounts; for those, see [Player accounts](#player-accounts). A relay can use both.
- **WebTransport** is on for fixed rooms, on the same port number over UDP (see below).
- **Limits.** So one bad client can't use up the relay's memory, it caps what it takes
  on. No normal game comes near any of them. They are app.yaml `limits` (see
  [server.md](server.md)), checked in Rust before the YS sees a message:

  | | |
  |---|---|
  | rooms at once | 1000; a new room past it is refused, joining an existing one still works |
  | sockets | 64 a room (16 seats, 32 spectators and some still saying hello), 1024 on the lobby; 16 from one IP address on the rooms and 32 on the lobby |
  | message size | 1 MiB (a desync check's `state`, the biggest message, is at most 512 KiB); 64 KiB on the lobby |
  | messages from one connection | about 1200 a second and 4 MiB a second on average, with bursts of 2400 messages or 2 MiB; on the lobby 2 a second, with bursts of 20 |
  | room names, game titles | 200 bytes |
  | input logs | 32 MiB a room, 1 GiB together |

  A client over the size or message limit is disconnected (in a started game, as a
  player who dropped out); a message the schema refuses gets an `error` in the schema's
  words.
- **Pages served over HTTPS** can only open `wss://` sockets. Give the relay a certificate
  (`--tls CERT KEY`) or put it behind a TLS proxy (Caddy, nginx, a Cloudflare tunnel) and
  use `wss://host/room`. The desktop engine speaks `wss://` too; it checks the relay's
  certificate against the system's store and Mozilla's roots (`SSL_CERT_FILE` adds a CA
  for testing).
- **Cloudflare.** `gay-server build --target workers` makes the same relay a Cloudflare
  Worker, one Durable Object per room, and Cloudflare Pages can host the `bundle --web`
  export. See [Hosting online games on Cloudflare](cloudflare.md).
- **Testing a relay.** `GAY_RELAY_URL=ws://host:port cargo test -- --ignored external_relay`
  runs the engine's protocol checks against any relay (`external_relay_webtransport` and,
  given `GAY_JWT_KEY`, `external_relay_accounts` too); the relay-conformance step of
  `cargo xtask check` runs them against `gay-server run examples/server/relay`.
  `tests/server/relay.e2e.ys` checks it on gay-server and as a Worker,
  `crates/gay-server-core/tests/relay_orders/` walks every order of lost connections,
  restarts and messages in a game of a few ticks, and the browser e2e tests
  (`web/open-seats.e2e.ys`, `web/watch.e2e.ys`, `web/lobby.e2e.ys`,
  `web/net-physics.e2e.ys`) and `scripts/soak.py` start it.

## WebTransport

WebSockets run on TCP, so when one packet is lost, everything behind it waits
until it is resent. In lockstep that is every player freezing for a moment,
which shows on Wi-Fi and phone networks. So the relay also speaks
WebTransport (HTTP/3 over QUIC, on UDP), and sends inputs as datagrams that
nobody waits for: each one repeats the last few inputs, so a lost datagram
is covered by the next.

```bash
gay-server run examples/server/relay   # WebSocket on TCP 7878, WebTransport on UDP 7878
gay-server run examples/server/relay --tls cert.pem key.pem   # with a real certificate
```

Players change nothing: they still connect with `ws://host:7878/room` (or
`--relay`, `?relay=`). The relay offers WebTransport in its `welcome`, and the
desktop engine and browsers with WebTransport open it alongside the
WebSocket, at the same host. The
terminal or the browser console says `[net] inputs also go as WebTransport
datagrams`.

- **The WebSocket stays.** It still carries joining, the start, leaving, the
  desync check, and a copy of every input, so it is the backstop: if a run of
  datagrams is lost, the inputs still arrive over TCP.
  The relay passes each input on over the WebSockets once, from whichever
  copy reaches it first, and logs it for players who rejoin. So an input
  whose WebSocket copy died with its sender's connection still reaches
  everyone, and every player runs the same ticks.
- **Fallback.** A client that can't open WebTransport in 5 seconds (UDP
  blocked by a firewall, a browser without it) just goes on over the
  WebSocket, and so does every client of a relay that offers none (the
  relay as a Cloudflare Worker, an open-seat room). One room can mix
  both kinds of player. `GAY_NO_WEBTRANSPORT=1` (desktop) or `&wt=0` (browser
  page) turns it off on one client, to compare.
- **Certificates.** WebTransport always uses TLS. By default the relay makes a
  self-signed certificate and sends its SHA-256 hash in `welcome`; clients
  trust exactly that certificate (browsers do this with
  `serverCertificateHashes`), so local and LAN games need no setup. Browsers
  take such a certificate for at most 14 days, so the relay makes a new one
  every 12 days; games already running keep theirs. With `--tls CERT KEY`
  (PEM files, such as Let's Encrypt's `fullchain.pem` and `privkey.pem`),
  clients check the certificate against the relay's host name instead, so
  players must connect by that name.
- **Ports.** Open the UDP port (7878, or app.yaml `webtransport: {port: N}`) as well as the TCP one.
  Clients reach WebTransport at the host of the relay URL they were given, so
  a relay behind a TLS proxy for `wss://` needs that UDP port forwarded to the
  relay on the proxy's host. With `--host 0.0.0.0` the relay listens on IPv6 too,
  where the machine has it.
- **Recordings and `replay`** are the same whichever way the inputs came:
  they hold the merged inputs, which are identical either way.

On a link that drops 5% of packets both ways (`iptables` on the relay's
port), a 60-second two-player match at 60 ticks/s with the default delay of
4 ticks stalled 65 times (27 stalls over 100 ms, the longest 1.5 s; 7.2 s in
all) over WebSockets alone, and never with WebTransport. The test
`stalls_under_loss` in crates/gay/src/network/net.rs measures this; its comment says how.

Rollback games (`netcode: rollback`) gain the same way. With the same 5%
loss and the relay's test lag at 30 ms ± 10 ms, a 60-second two-player
rollback match over WebSockets alone stalled 17 to 37 times per player at the
edge of the 8-tick window (1 to 5 s in all; the longest stall went from 160 ms
to 3 s from run to run, as TCP waited to resend), and its rollbacks went up
to 8 ticks deep. With WebTransport it stalled at most once (116 ms) in four
runs, and rollbacks were rarely deeper than 2 ticks, as without loss. The test
`rollback_under_loss` in crates/gay/src/network/net.rs measures this; numbers vary between runs.

## Player accounts

A relay can seat only players who sign in, and tell every player who the others
are. A player signs in with a **login token**: a JWT that says who they are
(`sub`, their account id, and `name`, what the others see) and until when
(`exp`), signed by someone the relay trusts. The relay keeps no accounts of its
own: it only holds the key that checks the signature (`crates/gay-formats/src/auth.rs`).

```bash
# Once: a key pair. The secret half signs login tokens; the relay gets the public half.
gay token keygen > keys.txt        # ed25519-secret:...  and  ed25519:...
grep '^ed25519:' keys.txt > relay.key
grep '^ed25519-secret:' keys.txt > signing.key

# The relay: only players with a login token signed by that key get a seat.
JWT_KEY="$(cat relay.key)" gay-server run examples/server/relay

# A login token for each player (24 hours unless --hours says otherwise).
gay token new --key signing.key --id test:ann --name Ann
gay run examples/games/pong --net "ws://localhost:7878/pong?login=<Ann's token>"
GAY_LOGIN=<Bob's token> gay run examples/games/pong --relay ws://localhost:7878
# in a browser: web/play.html?login=<token>&net=ws://localhost:7878/pong#pong
```

- **Keys.** The relay's `JWT_KEY` takes `ed25519:<public key>` (from `keygen`), or
  `hs256:<secret>`, a shared secret of at least 32 characters that both signs and
  checks (`keygen --hs256`). Several keys, separated by commas or new lines, let a relay
  trust several issuers or roll a key over. `JWT_ISSUER` and `JWT_AUDIENCE` also require
  tokens to name that `iss` and `aud`. (`gay token`'s `--key` takes a key or a file
  holding one, or `GAY_JWT_KEY`.)
- **What is checked.** The signature (`alg` HS256 or EdDSA, matching the key;
  `none` never works), `exp` (required, with a minute's leeway for clocks), `nbf`
  if present, and `iss` and `aud` when the relay sets them. A refused player gets
  an `error` that says why: `login refused: the login token has expired; sign in
  again`. The lobby's `list` needs a login too.
- **Who is who.** The account id is the token's `sub`, unique for its issuer; use a
  prefix per provider, such as `github:16890663`. The name is `name` (or
  `preferred_username`), cut to 32 characters, and the id when there is neither.
  One account can hold one seat in a room at a time.
- **What the game sees.** `env.net.accounts` (see [What a game sees](#what-a-game-sees)),
  `input.lobby.account` once the lobby has listed rooms, and `names` in each listed
  room. The [net prelude](prelude/net.md) has `net-name(env p)` ("Player 2" without
  accounts) and `net-id(env p)`. Names are the same on every machine, but like
  `net-me`, use them in `view` only.
- **Clients.** The desktop sends the relay URL's `login=` query parameter, or else
  `GAY_LOGIN`. The browser player page takes `?login=`, keeps it in the tab's
  session storage and drops it from the address bar; a relay URL's own `login=`
  works too. Clients send the login token (and `token`) in `hello`, never in the
  WebSocket URL, so it stays out of hosts' and proxies' request logs. A client hands
  its login token to whichever relay it joins, so when one issuer serves several
  relays, give each relay its own `JWT_AUDIENCE` and the token that relay's `aud`.
- **Cloudflare.** The Worker reads the same keys from its `JWT_KEY` secret (and the
  `JWT_ISSUER`, `JWT_AUDIENCE` variables); see [cloudflare.md](cloudflare.md#accounts-optional).
- **Testing a relay.** `GAY_RELAY_URL=ws://host:port GAY_JWT_KEY=<its signing key>
  cargo test -- --ignored external_relay_accounts` runs the account checks against
  any relay, such as the Worker under `wrangler dev`.

### Signing players in

`gay token new` is for testing and for running a relay among friends: whoever
holds the signing key hands out tokens. A public relay needs a **login service**
that signs a player in (with GitHub, say) and then issues them a login token the
same way: `auth::claims` and `auth::issue` in `crates/gay-formats/src/auth.rs`, or any JWT library
with the same claims. The relay does not change: give it the service's public key
(an Ed25519 key keeps the secret half on the service alone). Keep provider secrets
(OAuth client secrets) in the service, never in the engine or a game. Login
tokens should be short-lived (hours): the relay cannot revoke one before `exp`.

No login service ships yet; GitHub sign-in is the plan (#43).

## Limits and next steps

- **Cheating and hidden information.** Every client runs the whole game, so a
  modified client can see everything (fog of war, the other player's cards). It
  cannot move another player's paddle. Games with secrets would need the relay to
  run the game itself.
- **Packet loss on WebSocket-only clients.** A player that can't use
  WebTransport (see above) still stalls on lost packets, and so does everyone
  waiting for their input.
- **Desktop and browser floats.** Native YS and YS in WebAssembly can differ in
  the last bit of some float results (`sin`, `pow`, ...), so a mixed desktop and
  browser game whose state depends on them can drift apart.
- **Spectators** who come late replay the whole log, as a joining player does.
- **Joining a long open-seat game** replays its whole log, as a rejoin does: about a
  minute for every ten minutes played. A snapshot from another player would be faster.
- **Rejoining from the lobby** after restarting the engine: a lobby game
  reconnects by itself while the engine runs, but a restarted engine starts in
  the lobby rather than back in the match.
