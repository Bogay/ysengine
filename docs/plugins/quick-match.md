# quick-match: a matchmaking queue

A "quick match" button: the player presses it, waits, and plays someone of about the same
rating, with no room to name or pick from a list. It has two halves in one plain YS plugin,
[`plugins/quick-match/`](../../plugins/quick-match/): a queue on a [gay-server](../server.md) app,
and the game's side, which asks that queue and then sits in the
[relay](../multiplayer.md) room it names. The match itself is played on the relay as from
[the lobby](../multiplayer.md#the-lobby).

```yaml
defn config()::
  title: Duel
  engine: '0.6'
  requires: [quick-match]
  online: {relay: ws://localhost:7878}
  http: {servers: {match: "http://localhost:7879"}}

defn init(env)::
  net:: env.net
  match:: get-in(env ["servers" "match"])
  qm: null

defn update(s in):
  qm =:
    cond:
      net-online?(s): nil
      in.pressed.q: quick-match-new(s.match {"mode" "duel" "rating" 1200})
      in.pressed.escape && s.qm: quick-match-stop(s.qm)
      s.qm: quick-match-update(s.qm in)
      else: nil
  =>: apply(fx assoc(s "qm" qm) quick-match-fx(qm))

defn view(s):
  line =:
    cond:
      net-online?(s): str("Playing as player " (net-me(s) + 1))
      s.qm: quick-match-text(s.qm)
      else: "Press Q for a quick match"
  =>: vector(hash-map("text" line "x" 40 "y" 40 "size" 3))
```

```bash
gay-server run examples/server/relay          # port 7878: the matches
gay-server run examples/server/quick-match    # port 7879: the queue
gay run my-duel                               # twice, and press Q in both
```

## Using it

A game writes `requires: [quick-match]` in `config()`, and a server app writes the same in
`app.yaml`; each gets its own half. The app gives every step a route, and says which modes there
are. `examples/server/quick-match` is a whole app:

```yaml
# app.yaml
requires: [quick-match]
```

```yaml
# main.ys
routes =::
- [POST, /quick-match,               enter]
- [GET,  /quick-match/:ticket,       check]
- [POST, /quick-match/:ticket/leave, quick-match-leave]

middleware =:: [cors]        # a browser game asks from another origin

MODES =::
  duel: {players: 2, range: 100, widen: 10}
  brawl: {players: 4}

defn enter(req): quick-match-join(req MODES req.body)
defn check(req): quick-match-poll(req MODES)
```

| Mode key | Default | Meaning |
|---|---|---|
| `players` | 2 | Players in a match. |
| `range` | any | How far apart two ratings may be when both have only started waiting. |
| `widen` | 0 | How much further the range reaches with each second of waiting. |
| `rule` | `quick-match-closest` | The function that picks the players (see [Your own rule](#your-own-rule)). |

Two players fit when each is in the other's range, so someone who has waited long is not given to
a newcomer of a very different rating at once.

## Ratings the server keeps

In the app above the game says its own rating, which a player can fake. An app with
[accounts](auth.md) puts its own in instead of the request's body:

```yaml
defn enter(req):
  ask sql('SELECT rating FROM players WHERE account = ?' get(req.account 'id')):
    fn(r):
      rating =: get(first(r.rows) 'rating' 1000)
      =>: quick-match-join(req MODES hash-map('mode' req.body.mode 'rating' rating))
```

The plugin only makes matches. It does not hear who won, so changing the ratings is the app's.

## Your own rule

A mode's `rule` is a function `rule(me others now mode)`. `me` is the ticket being looked at and
`others` the tickets waiting for the same mode, the closest rating first (100 at most), each
`{"id" "mode" "rating" "data" "created"}`. `now` and `created` are in milliseconds, `data` is what
the game sent, and `mode` is the mode's own map. It returns the tickets to put in a room with `me`,
or nil to wait. The room gets as many players as were picked, so a rule can start a match short:

```yaml
# Four players, or whoever is there once someone has waited 20 seconds.
defn brawl-rule(me others now mode):
  group =: quick-match-closest(me others now mode)
  late =: (now - get(me 'created')) > 20000
  =>: if((late && empty?(group)) take(3 others) group)

MODES =::
  brawl:
    players: 4
    rule:: brawl-rule
```

A rule that matches only players of one region filters first:
`quick-match-closest(me filter(same-region? others) now mode)`, with the region in `data`.

## When someone doesn't come

A player who closes the game stops polling, and is out of the queue 12 seconds later. One who
closes it right after being matched leaves the others in a room that never fills: after 20 seconds
they stand up and queue again by themselves.

## Functions

The game's half:

| Function | What it does |
|---|---|
| `quick-match-new(url opts={})` | A search, to keep in the state. `url` is the server's address. `opts`: `"mode"`, `"rating"` (0), `"data"` (up to 1,000 characters as JSON, for the app's rule) and `"room"` (more options for [`lobby-join`](../prelude/lobby.md), such as `"delay"` or `"meta"`). |
| `quick-match-update(qm in)` | The search after one update. |
| `quick-match-fx(qm)` | The effects the last update or stop asks for, to return with `fx`. |
| `quick-match-stop(qm)` | The search, stopped: out of the queue, or out of a room that hasn't started. |
| `quick-match-status(qm)` | `"joining"`, `"waiting"`, `"matched"` (in the room until it fills), `"stopped"` or `"failed"`. |
| `quick-match-text(qm)` | One line for the screen: how long it has looked, or what is wrong. |

The search is a map, so a game can draw its own screen from `"waited"` (seconds), `"others"`
(waiting for the same mode), `"players"` and `"error"`.

The server's half:

| Function | What it does |
|---|---|
| `quick-match-join(req modes want)` | Puts a player in the queue; `want` is `{"mode" "rating" "data"}`. Answers with the ticket, matched at once when the others are there. |
| `quick-match-poll(req modes)` | Answers `{"ticket" "mode" "poll" "status" "waiting" "others" n}`, or with `"status" "matched"`, `"room"` and `"players"`. The ticket is `req.params.ticket`. |
| `quick-match-leave(req)` | Takes a waiting ticket out: `{"left" true}`. A matched one stays. |
| `quick-match-closest(me others now mode)` | The built-in rule: the closest ratings that are all in each other's range. |
| `quick-match-fit?(a b now mode)` | True when each ticket is in the other's range. |

## Cost

Players wait in the table `quick_match_tickets`. A poll every 2 seconds is two reads, and a write
every 4 seconds or so, for each player waiting; nothing runs while nobody waits. A match is one
more write, which takes all of its players or none, so two requests at the same moment never put a
player in two rooms. On Cloudflare Workers those are D1 reads and writes.

## Limits

- There are no parties: friends who want to play together use a room in the lobby.
- A player's place is kept for as long as they poll. The search needs updates to do that, so a
  turn-based game (`tick-rate: 0`) sends `{"tick-rate" 10}` while it looks.
- A search stopped before the server's first answer leaves its ticket in the queue for up to 12
  seconds. Someone may be matched with it, even the same player searching again, and then queues
  again after 20 seconds.
- The queue doesn't pick a relay: every player of a game uses the one in its `relay:`.
- Room names are random and unlisted, but the relay doesn't check who sits down. A game that needs
  that uses a relay with [accounts](../multiplayer.md#player-accounts).

## Tests

`plugins/quick-match/tests/` checks what the game's half asks for, step by step.
`tests/server/quick-match.e2e.ys` runs the queue with up to twenty players at once, on gay-server
and as a Worker under `wrangler dev`.
