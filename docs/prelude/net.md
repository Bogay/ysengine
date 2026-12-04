# net (`src/prelude/85-net.ys`)

Helpers for online games (see [multiplayer](../multiplayer.md)). Online, `update`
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

## Helpers

- `net-online?(x)` is true for an online game's env, input, or a state that kept
  `env.net` under `"net"`. A state with its own
  `"players"` key is not taken for online input: that needs `"tick"` and a vector of
  inputs (maps with `"keys"`).
- `net-me(env)` is the player this machine controls, from 0 (0 offline). It also
  reads a state that kept `env.net` under `"net"`.
- `net-name(env p)` is player `p`'s name: their account's name on a relay with
  [accounts](../multiplayer.md#player-accounts) (`env.net.accounts`), else the
  `"name"` in their [meta](../multiplayer.md#player-meta) (trimmed, at most 32
  characters), else "Player 1", "Player 2", ... It reads a state that kept
  `env.net` too. Every machine sees the same names; use them in `view`.
- `net-meta(env p)` is the flat map player `p` sent about themselves
  (`env.net.meta`), `{}` when they sent none. Anyone can send anything of the
  right shape, so check what you read from it (a colour that is a colour, a
  name you would show).
- `net-id(env p)` is player `p`'s account id (nil without accounts).
- `net-count(x)` is the number of players, from an input's `players` or
  `env.net.players` (1 offline).
- `net-input(in p)` is player `p`'s input with the shared `dt` and `tick`, shaped
  like a normal input, so `input-actions`, `action-pressed?`, `input-stick` and the
  rest work on it. Offline, player 0 is the input itself and every other player
  is idle (nothing held or pressed). A player number past the end is idle too.
- `net-inputs(in)` is every player's input, in player order (offline, just the
  local one). `some(\(get-in(_1 ["pressed" "space"])) net-inputs(in))` asks
  whether anyone pressed space.

## Staying in sync

Every machine must compute the same state from the same inputs:

- Let `update` depend only on the state and the input, as always. `net-me` is
  the one thing that differs between machines, so use it in `view` (to say which
  side is "you", or to aim a camera) and never to change what `update` does.
- Randomness comes from the seed in the state (`roll`), and the relay picks one
  seed for the whole room.
- Online games start with no save slots, so every `init` sees the same `env`.
