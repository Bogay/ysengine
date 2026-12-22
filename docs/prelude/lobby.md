# lobby: the relay's room browser

The relay's room browser. A game started with a relay but no room
(`gay run --relay ws://host:7878`, `play.html?relay=...`, or `relay:` in
`config()`) starts offline in the relay's lobby, where it lists the open rooms
and joins or opens one. When the room fills, the engine restarts the game online
(see [the lobby](../multiplayer.md#the-lobby) for what the engine does and the
messages it sends).
The code is in [`crates/gay-core/prelude/86-lobby.ys`](../../crates/gay-core/prelude/86-lobby.ys).

The game sees the lobby as `env.lobby` in `init` and `input.lobby` in `update`:

```yaml
relay: ws://localhost:7878
status: idle                # idle | joining | waiting
rooms:                      # the last list, this game's rooms only (nil before one)
- {room: ys-pong-4821, game: YS Pong, players: 2, seated: 1, delay: 4, locked: false}
room: ys-pong-4821          # while joining or waiting
players: 2
me: 0                       # our seat, once we have one
error: ...                  # why the last join failed
notice: ...                 # why the last online game ended
```

Online, `env.lobby` is still there, with the `room`, so a game can tell it came
from the lobby.

## Functions

| Function | What it does |
| --- | --- |
| `lobby?(x)` | True for an env, an input or a state with a `"lobby"` map. |
| `lobby-rooms(in)` | The last list of rooms (`[]` before the first). |
| `lobby-status(in)` | `"idle"`, `"joining"` or `"waiting"`. |
| `lobby-list([opts])` | The effect that asks for the open rooms; they arrive in a later update. `lobby-list({"watch" true})` also asks for the rooms you can only watch: full ones and ones already playing, with `"full"` true. |
| `lobby-watch(room [opts])` | The effect that watches a room's game as a [spectator](../multiplayer.md#spectators): no seat, and the game starts online on your machine too (`net-watching?(env)` is true). `opts` may hold `"password"` and `"meta"`. Escape stops watching and goes back to the lobby. |
| `lobby-join(room [opts])` | The effect that sits in a room. A room that does not exist yet is opened, and then the other options are its settings (as `lobby-create`'s). `opts` may hold `"password"`. |
| `lobby-create([opts])` | The effect that opens a new room, with [the options below](#room-options). |
| `lobby-leave([p])` | The effect that stands up again: see [Leaving](#leaving). |
| `lobby-clean-name(s)` | A room name the relay takes: letters, digits, `-`, `_`. |

### Room options

| Key | Default | Meaning |
| --- | --- | --- |
| `"room"` | a made-up name | The room's name. |
| `"players"` | 2 | Seats in the room. |
| `"delay"` | 4 (2 for [rollback](../multiplayer.md#rollback)) | Input delay in ticks. |
| `"private"` | false | Left out of the list; others join by name. |
| `"password"` | | Everyone after you must send it. |
| `"meta"` | | A flat map the other players get in `env.net.meta`, such as `{"name" "Ann"}` for `net-name` (see [player meta](../multiplayer.md#player-meta)). `lobby-join` takes it too, and `lobby-new` takes a `"meta"` option that goes with every join it makes. |

With [open seats](../multiplayer.md#open-seats), the list also has started rooms that have a free
seat (`"open"` true, `"max"`, `"started"`), and `lobby-create` opens rooms that start with one
player (`"players"` 1); pass `{"players" 1}` to `lobby-new` too.

### Leaving

`lobby-leave()` stands up again. Online, it ends the game for everyone and goes back to the lobby:
every machine runs the same update, so they all leave on the same tick. Send it from `update` when
any player asks (`net-inputs`), never from one machine's own view of things.

`lobby-leave(p)` sends player `p` alone back to the lobby (every machine runs it; only `p`'s goes).
In a game with open seats the others play on; in a room with fixed seats the game then ends for
them as when anyone leaves.

## The lobby screen

A ready-made screen, built with the [ui](ui.md) widgets: the list of rooms (choose
one to join; a locked room gets the password field's text), a room name with
**Join**, a **Private** toggle and a password for **Open a new room**, **Refresh**
and **Back**. It lists again every 2 seconds. While you sit in a room it shows the
room and your seat, with **Cancel**. Full rooms and rooms already playing are
listed too, marked `watch`: choosing one watches it (`lobby-new` option
`"watch"`, true by default; false lists only rooms to join). With `"watch" "only"`
it is a lobby to watch games in: choosing any room watches it, open seats or not,
the name field's button says **Watch**, and there is no **Private** or **Open a new
room** (a game's own "Watch" button opens this one). Errors (a full room, a wrong password) and
the reason the last game ended are shown under it.

```yaml
defn init(env)::
  lobby:: when(lobby?(env) lobby-new({"players" 2 "rect" [100 70 600 440]}))
  mode:: if((lobby?(env) && not(net-online?(env))) 'lobby' 'play')

defn update(s in):
  if (s.mode == 'lobby'):
    lobby-step(s in)
    play(s in)

defn lobby-step(s in):
  lb =: lobby-update(s.lobby in)
  s =: assoc(s "lobby" lb)
  if lobby-back?(lb):
    assoc: s "mode" "play"          # Back: play alone
    apply: fx s lobby-fx(lb)        # list / join / leave

defn view(s):
  if (s.mode == 'lobby'): lobby-view(s.lobby) play-view(s)
```

| Function | What it does |
| --- | --- |
| `lobby-new(opts)` | The screen's state. `opts`: `"rect"` `[x y w h]` (the area it fills, at least about 480 x 400; `[40 40 720 520]`), `"players"` and `"delay"` for rooms it opens, `"title"`, and `"ui"` (options for `ui-new`, such as a `"theme"`). |
| `lobby-update(lb in)` | The screen after one frame. Read what it asked for with `lobby-fx(lb)` (effects to return with `fx`) and `lobby-back?(lb)`. |
| `lobby-view(lb)` | Its draw commands. |

`examples/games/pong` uses it: Escape opens the lobby, Back plays the computer, and online,
Escape from either player takes both back to the lobby.
