# timer (`src/prelude/40-timer.ys`)

Countdowns and cooldowns kept in the game state, so they replay and save like
everything else. Timers live under the `"timers"` key, by name.

Call `timers-tick` once at the top of `update`. Its `dt` is whatever unit you
start timers in: `input.dt` for seconds in real-time games, or `1` per turn
in turn-based games (where `input.dt` is 0).

```yaml
defn update(s input):
  s =: timers-tick(s input.dt)
  s =: if(timer-fired?(s "spawn") spawn-enemy(s) s)
  =>: if(input.keys.space try-shoot(s) s)

defn try-shoot(s):
  ok s =: cooldown-try(s "shoot" 0.25)
  =>: if(ok shoot(s) s)
```

| Function | What it does |
|---|---|
| `timer-start(s name secs)` | Start, or restart, a one-shot timer. |
| `timer-every(s name secs)` | Start a repeating timer. A big `dt` that passes several periods fires it once and keeps the remainder. |
| `timer-stop(s name)` | Remove a timer. |
| `timers-tick(s dt)` | Count every timer down. A timer goes off when its time left reaches 0 (a tiny float remainder counts as 0, so ten ticks of 0.1 fire a 1 second timer on the tenth). Names that went off are in `s["timers-fired"]` (sorted) until the next tick. One-shot timers are removed when they go off. |
| `timer-fired?(s name)` | Did this timer go off in the latest tick? |
| `timer-on?(s name)` | Is the timer running? |
| `timer-left(s name)` | Time left, or 0 when it isn't running. |
| `timer-progress(s name)` | 0 when just started, rising to 1; 1 when it isn't running. Handy for fades and bars. |
| `cooldown-try(s name secs)` | Returns `[ready? s']`. When the `name` timer isn't running it starts it and returns `true`; otherwise `false` and the state unchanged. |

To wait and then go on with more steps ("wait a second, then show the
title, then wait for a key"), a [task](task.md) keeps the whole sequence in
one list.
