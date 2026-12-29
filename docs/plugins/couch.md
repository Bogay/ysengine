# couch: several players on one computer

A party game wants everyone in the room to play at once: one on each gamepad, two sharing the
keyboard. This optional plugin seats a player when they press a button, and gives each of them
[input actions](../prelude/input.md) of their own. It is plain YS in
[`plugins/couch/`](../../plugins/couch/).

## Using it

```yaml
# input.yaml
format: 1
actions:
  jump: [pad-a]
  wasd-left: [a]
  wasd-right: [d]
  wasd-jump: [w]
  arrows-left: [left]
  arrows-right: [right]
  arrows-jump: [up]
```

```yaml
defn config()::
  title: Party
  requires: [couch]

defn init(env): hash-map("binds" input-binds(env) "couch" nil)

JOIN =:: {join: 4, keyboards: [wasd, arrows]}

defn update(s in): assoc(s "couch" couch/step(s.couch in s.binds JOIN))

defn view(s): map(draw-player s.couch.seats)

defn draw-player(seat):
  x =: 100 + (60 * seat.player) + (20 * couch/move(seat).0)
  y =: if(get(seat.act.held "jump") 80 100)
  =>: hash-map("text" couch/label(seat) "x" x "y" y)
```

`examples/games/bumpers` is a whole game for two to four players in about 100 lines.

## Giving each player their keys

- An action with a plain name (`jump`) belongs to every gamepad. Its `pad-...` keys are on for the
  player who holds that pad, and for nobody else.
- `"keyboards" [wasd, arrows]` says that the keyboard has two players, and what the game calls their
  sets of keys. The names are the game's own. `wasd-jump` is then `jump` for the first of them, and
  `arrows-jump` for the second.
- Without `"keyboards"`, the keyboard and mouse together are one player's, with the plain actions.
  `"keyboards" []` leaves the keyboard out.

`input-actions` still reads all the actions at once, for what belongs to nobody in particular, such as
a `pause: [escape, pad-start]`.

A seat's `act` is what [`input-actions`](../prelude/input.md#reading-actions) returns: `held`,
`pressed`, `released` and `strength`, with `time`, `recent` and `repeated` from the second update on.
`left`, `right`, `up` and `down` are the names `couch/move` reads, on pads (`pad-lstick-left`) and keys.

## Changing keys while playing

Every player's keys are ordinary actions in one binding map, so
[a rebinding menu](../prelude/input.md#rebinding-menus), `input-save-binds` and the editor's Input tool
work on them. New keys count from the next `couch/step`, and the other players' stay as they are:

```yaml
s =: assoc(s "binds" rebind(s.binds "wasd-jump" "q"))
```

`bind-key` takes the key off every other action first, also another player's.

## Letting players join

While `couch/step` gets `"join" 4`, a press on a gamepad or a set of keys that nobody has yet
seats a new player, until there are four. Leave `"join"` out during a round, and nobody new sits
down. The press that seats a player is not in their `act`, so they don't also jump.

Any action seats a player except `left`, `right`, `up` and `down`, so a worn stick doesn't.
`"with" ["jump"]` names the ones that do, which a game needs when `start` or `back` is a
plain action on the pads.

`c.joined` lists the numbers of the players who sat down in this update:

```yaml
defn update(s in):
  c =: couch/step(s.couch in s.binds {"join" 4 "with" ["jump"]})
  s =: assoc(s "couch" c "heroes" vec(concat(s.heroes map(new-hero c.joined))))
  =>: if(seq(c.joined) fx(s play-sound("hello")) s)
```

A player keeps their number until `couch/leave`. The others keep theirs too, and the next one to join
takes the lowest free number.

## Unplugged gamepads

When a player's gamepad is unplugged, the seat stays, with `"lost"` true and nothing pressed. It goes
on when a pad with the same `id` is back, or when somebody presses a button on a free pad, also while
joining is closed. Pausing the game while a seat is lost is up to the game:

```yaml
paused =: some(\(_.lost) s.couch.seats)
```

## Seats for the computer

`couch/add-cpu(c)` adds a seat with `"device" "cpu"`. Its `act` is always empty: the game decides what
the computer does. `couch/leave(c player)` takes a seat away again.

## Reading more than actions

`couch/input(in seat)` returns the update's input as one player has it, and every `input-...` function
takes it. The right stick of a player's own pad aims:

```yaml
aim =: input-stick(couch/input(in seat) "right")
```

## Seats

`couch/step` returns `{"seats" [...] "joined" [...]}`. Each seat is a map:

| Key | Meaning |
|---|---|
| `player` | The player's number, from 0. Seats are in this order. |
| `device` | `"pad"`, `"keys"` or `"cpu"`. |
| `pad` | The gamepad's `id` in `input.pads`, when the device is a pad. |
| `keys` | The name of the player's set of keys (`"wasd"`), when the keyboard is split. |
| `act` | The player's input actions in this update. |
| `lost` | True while the player's gamepad is unplugged. |

## Functions

| Function | What it does |
|---|---|
| `couch/step(c in binds opts={})` | Reads one update of everyone's input and returns the new `c`; start with nil. `opts` takes `"join"`, the most players that can sit down, `"keyboards"`, the names of the sets of keys, and `"with"`, the actions that seat a player. |
| `couch/seat(c player)` | Returns the seat of a player's number, or nil. |
| `couch/move(seat)` | Returns `[x y]` from the player's `left`, `right`, `up` and `down`, as far as the stick is pushed and never longer than 1. |
| `couch/label(seat)` | Returns the device's name for a join screen: `"Pad 1"`, `"Keys wasd"`, `"Keyboard"` or `"Computer"`. |
| `couch/add-cpu(c)` | Returns `c` with a seat for the computer. |
| `couch/leave(c player)` | Returns `c` without that player. |
| `couch/input(in seat)` | Returns the input as that player has it, for the `input-...` functions. |
| `couch/binds(binds seat)` | Returns a player's bindings under their plain names, for a menu that shows them. |

## In the browser

It works the same. A browser shows a page the gamepads only after a button is pressed on one, and that
press seats its player.

## Limits

- Gamepads share one set of bindings: a player can't change the buttons of their own pad alone.
- Most keyboards miss keys when many are held at once, so two players on one keyboard is a good limit.
- The touch screen isn't split: touch buttons work only for the player with the whole keyboard.
- Players on one computer and players [online](../multiplayer.md) don't mix in one match.
- Two keyboards on one computer read as one.

## Tests

`gay test examples/games/bumpers` runs the sample's; `plugins/couch/tests/couch.ys` tests joining,
separate actions, keys changed while playing, unplugged pads and seats for the computer. A test plays
a gamepad by putting it in the `"pads"` of `test-step`'s input.
