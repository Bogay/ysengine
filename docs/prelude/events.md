# events: a queue of named events, run by handlers

A queue of named events in the game state, and one call that hands each event to its
handler. Use it when one part of the game needs to tell another that something
happened ("the player was hit", "the door opened", "the tween landed") without the two
knowing about each other.
The code is in [`crates/gay-core/prelude/41-events.ys`](../../crates/gay-core/prelude/41-events.ys).

The queue is plain data under `"events"` (a vector of maps, each with a `"name"`), so it
saves, replays and rolls back with the rest of the state. Handlers are functions in your
code, passed to `events-run`; the state never holds a function.

```yaml
defn on-hit(s ev): update-in(s ["hp"] \(_ - ev.damage))
defn on-dead(s ev): fx(scene-go(s "over") play-sound("lose"))

handlers =: hash-map("hit" on-hit "dead" on-dead "tween.done" on-tween-done)

defn update(s in):
  s =: if(spiked?(s) emit(s "hit" {"damage" 2}) s)
  s =: if((s.hp <= 0) emit(s "dead") s)
  tw =: tweens-step(s in.dt)
  s =: events-add(tw.0 tw.1 "tween")
  r =: events-run(s handlers)
  =>: apply(fx r.0 r.1)
```

| Function | What it does |
|---|---|
| `emit(s name)`, `emit(s name data)` | Queue `{"name" name ...data}`. `data` is a map (optional). |
| `events-add(s evs)`, `events-add(s evs prefix)` | Queue a list of events, such as what `tweens-step`, `vfx-step`, `scene-animate`, `tasks-step` or `ui-events` return. An event's name is its `"name"` (a ui event's `"type"`); a plain string is an event with that name, so `events-add(s s.timers-fired "timer")` works too. With `prefix`, names become `prefix.name` (`"tween.done"`, `"ui.click"`), so events from different helpers don't mix. |
| `events-run(s handlers)` | Hand every queued event, oldest first, to `handlers`, a map of name to `fn(s ev)`. Returns `[s effects]`. |
| `events(s)` | The queued events, oldest first. |
| `events-named(s name)` | The queued events with this name. |
| `event?(s name)` | Is an event with this name queued? |
| `events-clear(s)` | Empty the queue. |

How `events-run` works:

- A handler gets the state and the event and returns the new state, or `fx(state
  effect...)` to send effects too. A handler that returns `nil` (a `when` that didn't
  match) leaves the state as it was. The effects of every handler come back as the second
  item of the result, in order.
- `"*"` in `handlers` catches every name that has no handler of its own. An event with
  no handler at all is dropped.
- Events a handler emits run in the same call, after the events that were already
  queued, so a chain such as `hit` → `dead` → `game-over` finishes in one update. One
  call handles at most 1000 events; anything left (a handler that keeps emitting) waits
  in the queue for the next call.
- Afterwards the queue is empty. Events emitted after `events-run` in the same update
  wait for the next update's call.

The step helpers don't all return their events in the same place: `tweens-step` and
`scene-animate` return `[s events]`, `vfx-step` returns `[s events effects]` and
`tasks-step` returns `[s effects events]`. So for tasks it is
`r =: tasks-step(s in)`, then `s =: events-add(r.0 r.2 "task")`, and `r.1` goes out
with the effects.

Call `events-run` once per update, usually near the end, after the step helpers
(`tweens-step`, `vfx-step`, `scene-animate`, `timers-tick`) have added their events.
Because everything runs inside `update` in a fixed order, the same inputs always run the
same handlers in the same order: replays, rollback and online games stay in step.

`examples/games/juice` sends its tween and effect events through `events-run`.
