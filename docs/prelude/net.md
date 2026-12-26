# net: helpers for online games

Helpers for online games (see [multiplayer](../multiplayer.md)). The code is in
[`crates/gay-core/prelude/85-net.ys`](../../crates/gay-core/prelude/85-net.ys). Online, `update`
gets every player's input in one map, and `init` gets `env.net`:

```yaml
# init's env, online
net: {me: 1, players: 2}       # this machine is player 1 (counting from 0) of 2
# update's input, online
dt: 0.0167
tick: 120
players:                       # one input per player, in player order
- {keys: {up: true}, pressed: {}, mouse: {...}, ...}
- {keys: {}, pressed: {space: true}, ...}
```

These helpers read that, and also work offline, where the input is the local
player's and every other player is idle. So one game plays online and alone
(against a computer opponent) without two code paths:

```yaml
defn init(env)::
  seed:: env.seed
  net:: get(env "net")             # keep it: net-me and net-online? read the state too
  p1: 300
  p2: 300

defn update(s in):
  p1 =: move(s.p1 net-input(in 0))
  p2 =: if(net-online?(s) move(s.p2 net-input(in 1)) computer(s))
  merge: s {"p1" p1 "p2" p2}
```

## Functions

| Function | What it does |
| --- | --- |
| `net-online?(x)` | True for an online game's env, input, or a state that kept `env.net` under `"net"`. A state with its own `"players"` key is not taken for online input: that needs `"tick"` and a vector of inputs (maps with `"keys"`). |
| `net-me(env)` | The player this machine controls, from 0 (0 offline). It also reads a state that kept `env.net` under `"net"`: see [Keeping env.net](#keeping-envnet). |
| `net-watching?(env)` | True on a [spectator's](../multiplayer.md#spectators) machine, which runs the game but controls nobody (`net-me` reads 0 there, so a view shows player 0's side). Use it in `view`, say to show "watching" or to let the spectator follow another player, never in `update`. |
| `net-name(env p)` | Player `p`'s name: their account's name on a relay with [accounts](../multiplayer.md#player-accounts) (`env.net.accounts`), else the `"name"` in their [meta](../multiplayer.md#player-meta) (trimmed, at most 32 characters), else "Player 1", "Player 2", ... It reads a state that kept `env.net` too. Every machine sees the same names; use them in `view`. |
| `net-meta(env p)` | The flat map player `p` sent about themselves (`env.net.meta`), `{}` when they sent none. Anyone can send anything of the right shape, so check what you read from it (a colour that is a colour, a name you would show). |
| `net-id(env p)` | Player `p`'s account id (nil without accounts). |
| `net-count(x)` | The number of players, from an input's `players` or `env.net.players` (1 offline). |
| `net-input(in p)` | Player `p`'s input with the shared `dt` and `tick`, shaped like a normal input, so `input-actions`, `action-pressed?`, `input-stick` and the rest work on it. Offline, player 0 is the input itself and every other player is idle (nothing held or pressed), as is a player number past the end. |
| `net-inputs(in)` | Every player's input, in player order (offline, only the local one). `some(\(get-in(_1 ["pressed" "space"])) net-inputs(in))` asks whether anyone pressed space. |

### Keeping env.net

Store the whole `env.net` as `"net"` in the state and call `net-me(s)`, never `net-me(env)` copied
to a key of its own. The desync check leaves out only `state.net.me` (and `state.net.watching`), so
a `"me"` anywhere else differs between machines and every machine reports "out of sync" from tick
1. A spectator controls nobody but reads 0 too: check `net-watching?` before treating player 0 as
"me" (say, to pick "my" seat's colour or cursor).

## Open seats

A game with `online: {seats: open}` in its `config()` plays in rooms that players join
and leave while it runs ([open seats](../multiplayer.md#open-seats)).
`input.players` then has a place for every seat (`env.net.players` of them), nil
for an empty one, and the tick someone sits down or leaves has `input.joined` or
`input.left`. These read it, and also work offline (where player 0 is the only one):

| Function | What it does |
| --- | --- |
| `net-open?(x)` | True for an env, or a state that kept `env.net`, in an open room. |
| `net-seated(in)` | The seats taken on this tick, in order (`[0]` offline). |
| `net-here?(in p)` | Whether seat `p` is taken on this tick. |
| `net-joined(in)`, `net-left(in)` | The seats someone sat down in or stood up from on this tick (`[]` on most ticks). |
| `net-roster(state in)` | The state with its `"net"` brought up to date: `"seated"`, and each newcomer's `"meta"` and `"accounts"` entry (cleared when they leave), so `net-name`, `net-meta` and `net-id` know them. Call it first in `update`; read a leaving player's name from the state before it. |

```yaml
defn update(before in):
  s =: net-roster(before in)
  # a spark for every seated player, new ones where they start
  sparks =: into({} map(\(vector(_1 move(or(get(s.sparks _1) spark-at(_1)) net-input(in _1)))) net-seated(in)))
  assoc: s "sparks" sparks
```

`examples/games/campfire` is the whole example. `net-count` is every seat the room may
have, and `net-inputs` gives an empty seat the idle input; count
`net-seated(in)` for the players there now.

## Staying in sync

Every machine must compute the same state from the same inputs:

- Let `update` depend only on the state and the input, as always. `net-me` is
  the one thing that differs between machines, so use it in `view` (to say which
  side is "you", or to aim a camera) and never to change what `update` does.
- Randomness comes from the seed in the state (`roll`), and the relay picks one
  seed for the whole room.
- Online games start with no save slots, so every `init` sees the same `env`.
