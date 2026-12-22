# fsm: state machines kept as plain data

State machines kept as plain data. The code is in
[`crates/gay-core/prelude/42-fsm.ys`](../../crates/gay-core/prelude/42-fsm.ys). A machine is a small
map:

```yaml
{"state" "air" "prev" "idle" "t" 0.25 "entered" false}
```

`"state"` is the state it is in, `"prev"` the one before, `"t"` the time spent in this
state, and `"entered"` says it changed since the last tick. Keep one wherever it
belongs: the game's mode, the player (idle, run, jump, hurt), each enemy's AI, a menu.
It saves, replays and rolls back with the rest of the state.

`scene-*` routes whole screens (title, play, game over); a machine is for the states
*inside* something.

## Switching by hand

```yaml
defn init(env)::
  player:: {"x" 40 "y" 200 "fsm" fsm-new("idle")}

defn player-step(p in):
  p =: assoc(p "fsm" fsm-tick(p.fsm in.dt))
  cond:
    fsm-in?(p.fsm "idle" "run"):
      if in.pressed.space: assoc(p "fsm" fsm-go(p.fsm "air")) p
    fsm-in?(p.fsm "air"):
      if grounded?(p): assoc(p "fsm" fsm-go(p.fsm "idle")) fall(p in.dt)
    else: p
```

## With a transition table

A table names, for each state, which event leads to which state. A `"*"` row applies in
every state (a state's own row wins), and `"after"` leaves a state on its own after some
time.

```yaml
moves =::
  idle: {jump: air, walk: run}
  run:  {stop: idle, jump: air}
  air:  {land: idle}
  hurt: {after: [0.4, idle]}
  '*':  {hit: hurt}

defn player-step(p in):
  m =: fsm-step(p.fsm moves in.dt)               # tick, and follow "after"
  m =: if(in.pressed.space fsm-send(m moves "jump") m)
  m =: if(spiked?(p) fsm-send(m moves "hit") m)
  p =: assoc(p "fsm" m)
  =>: if(fsm-entered?(m "air") jump(p) p)       # runs once, on the tick it jumps
```

An event with no transition from the current state does nothing, so `"jump"` while in
the air is ignored. `examples/games/snake` keeps its play / over mode this way.

| Function | What it does |
|---|---|
| `fsm-new(start)` | A machine in state `start` (it counts as just entered). |
| `fsm-state(m)`, `fsm-prev(m)` | The current state, and the one before the last change (or nil). |
| `fsm-time(m)` | Time in the current state: the sum of the `dt`s since it changed. |
| `fsm-in?(m state...)` | Is it in one of these states? |
| `fsm-entered?(m)`, `fsm-entered?(m state)` | Did it change state since the last `fsm-tick` (into `state`)? Use it to run something once when a state starts. |
| `fsm-left?(m state)` | Did it just leave `state`? |
| `fsm-after?(m secs)` | Has it been in this state for at least `secs`? |
| `fsm-go(m state)` | Switch to `state`; the time starts at 0. Going to the state it is in does nothing. |
| `fsm-restart(m)` | Start the current state over (time 0, entered again). |
| `fsm-tick(m dt)` | Add `dt` to the time and clear the entered flag. Call it once per update, before anything that changes the machine. |
| `fsm-send(m table ev)` | Follow the table's transition for event `ev`, if there is one. |
| `fsm-step(m table dt)` | `fsm-tick`, then the row's `"after" [secs state]` once that much time has passed. An `"after"` back to the same state starts it over (a repeating timer). `"after"` works only in a state's own row, not in `"*"`. |
| `fsm-target(m table ev)`, `fsm-can?(m table ev)` | Where `ev` would lead from here (or nil), and whether it leads anywhere. |
| `fsm-check(table)`, `fsm-check(table ends)` | Problems in a table, as a list of messages (empty when it's fine): rows that aren't maps, `"after"` values that aren't `[secs state]`, an `"after"` in the `"*"` row, targets with no row. States without a row of their own go in `ends`. |

Tips:

- `fsm-entered?` stays true from the change until the next `fsm-tick`, so call
  `fsm-tick` (or `fsm-step`) first in the update and check `fsm-entered?` after the
  changes.
- In turn-based games, pass 1 as `dt` to count turns in a state.
- To tell other parts of the game about a change, emit an event when it happens:
  `if(fsm-entered?(m "dead") emit(s "player-died") s)` (see [events](events.md)).
