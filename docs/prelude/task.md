# task: step lists that wait across ticks

Step lists that wait across ticks: wait a second, send a request and wait
for its answer, wait for a key, then go on. YAMLScript has no async/await;
a task is the engine's way to write "do this, then wait, then that" as one
list instead of a hand-made state machine.
The code is in [`crates/gay-core/prelude/81-task.ys`](../../crates/gay-core/prelude/81-task.ys).

It works much like a promise chain, but the task is plain data in the state
(`s["tasks"]`: the steps and where each task is). So a task saves, hot
reloads, rolls back and replays like everything else, even halfway through
a wait. The code that runs between steps lives in `update`, as events.

```yaml
defn start-intro(s):
  task-run s "intro":
    vector:
      task-call("fade-in")
      task-wait(1)
      task-fx(http-get("motd" "https://news.example.com/motd"))
      task-await("http" "motd" {"timeout" 5 "into" ["motd"]})
      task-until("pressed" "enter")
      task-call("start")

defn update(s in):
  s =: if(in.pressed.space start-intro(s) s)
  r =: tasks-step(s in)              # [s effects events]
  s =: reduce(on-task r.0 r.2)       # each event: {"task" "intro" "name" "start"}
  =>: apply(fx s r.1)

defn on-task(s e):
  cond:
    e.name == "fade-in": tween-to(s ["hud"] "alpha" 1 0.5)
    e.name == "start": assoc(s "mode" "play")
    else: s
```

Keep `#` comments out of the lines of a `vector:` block of steps: the lines
are read as one YAML value, and a comment between them breaks it.

`examples/games/leaderboard` sends its score with a task.

## Compared with promises

| | Promise / async-await | Task |
|---|---|---|
| Waiting | a paused function, held by the runtime | a place in a list of steps, held in the state |
| Results | returned to the next `.then`, or by `await` | an event to `update` (`"answer"`), or written into the state (`"into"`) |
| When it moves on | whenever the answer arrives | only in `tasks-step`, on a tick, so a replay does the same |
| Code between steps | any closure | named events handled in `update` (a function isn't data, so a step can't hold one) |
| Save or reload mid-wait | no | yes |
| Cancel | an `AbortController` | `task-stop(s name)` |
| Errors | `catch` | a `"failed"` event, or `"or"` steps |
| Side by side | `Promise.all`, `Promise.race` | `task-all`, `task-any` |

## Steps

A step list is a vector of steps. Wherever a step goes, a vector of steps
works too and runs them in order. Steps that don't wait run at once, one
after another; a waiting step ends the task's tick.

| Step | Waits | Does |
|---|---|---|
| `task-call(name [data])` | no | Fires the event `{"task" t "name" name "data" data}` (no `data` key when left out). |
| `task-fx(effect ...)` | no | Sends effects: `tasks-step` returns them. |
| `task-set(path value)` | no | Writes `value` into the state at `path` (a key or a list of keys). |
| `task-wait(secs)` | yes | Waits `secs` of `dt`. Time left over in the tick goes on to the next steps, so a big `dt` runs several waits at once. |
| `task-await(kind id [opts])` | yes | Waits for the answer to a request: `input[kind][id]`, `kind` being `"http"` or `"fs"`. See below. |
| `task-until(key ...)` | yes | Waits until the input has a truthy value at that path: `task-until("pressed" "enter")`, `task-until("mouse" "pressed")`. |
| `task-wait-signal(name)` | yes | Waits for `task-signal(s name)` from `update`. |
| `task-tween(name step [opts])` | yes | Starts a [tween](tween.md) (`tween-run(s name step opts)`) and waits for it to end. Call `tweens-step` in `update` as usual. |
| `task-seq(step ...)` | | Steps in order (the same as a vector). |
| `task-all(step ...)` | yes | Steps side by side; done when all of them are. One that fails fails it. |
| `task-any(step ...)` | yes | Steps side by side; done when the first one is, and the others stop. `task-any(task-await("http" "a") task-wait(3))` is a timeout of your own. |
| `task-if(path then [else])` | | Runs `then` when the state has a truthy value at `path`, else `else` (nothing when left out). Looked at when the task gets there. |
| `task-loop(n step ...)` | | Runs the steps `n` times, `-1` for ever. A loop that runs 10000 passes in one tick (it never waits) is an error. |

### Waiting for answers

`task-await` fires `{"task" t "name" <as> "answer" answer}` when the answer
comes. Its options:

- **`timeout`**: seconds to wait; then the answer is `{"ok" false "status" 0 "error" "timeout"}`.
- **`as`**: the event's name (the id when left out).
- **`into`**: a state path to write the answer to.
- **`or`**: steps run instead of the rest of the task when the answer isn't ok.

An answer is ok when it has no `"error"` and its `"ok"` isn't false
(`task-ok?(answer)` says so). One that isn't ok stops the task with a
`"failed"` event that carries the answer, unless the await has `or` steps.

A request sent by `task-fx` is remembered, so its answer is kept for the
`task-await` on its id even when it comes back while the task is still at an
earlier step. A task can also await a request the game sent itself, but then
only the answer in the input of a tick the task is waiting in counts.

Online games drop `http` requests (each machine would get its own answer), so
an `http` await there fails at once.

### Input waits

Two `task-until` steps of one task never pass in the same tick, so two in a
row need two presses. None passes in a task's first step either, so the
press that started a task doesn't count.

## Running

| Function | What it does |
|---|---|
| `task-run(s name steps)` | Start `steps` (a step or a vector of steps) as the task called `name`. A running task with the same name is replaced. |
| `tasks-step(s in [dt])` | Move every task on by this input. `dt` is `in.dt` unless given (pass 1 per turn in a turn-based game, where `in.dt` is 0). Returns `[s effects events]`. |
| `task-running?(s name)` | True while the task runs. |
| `task-stop(s name)` | Stop it where it is (no event). |
| `task-pause(s name paused)` | Pause (`true`) or resume (`false`). |
| `task-signal(s name)` | Wake the `task-wait-signal` steps waiting for `name`, at the next `tasks-step` (signals last until then). |
| `task-ok?(answer)` | Is an await's answer ok? |

Call `tasks-step` once per `update`, after the code that may start a task:
a task started in this update then moves at once, so its first effects go
out with this update. Then handle its events and send its effects, as in the
example above.

Events, in order:

- a `task-call`'s name, with `"data"` when it has some;
- a `task-await`'s `as` (or id), with `"answer"`;
- `"done"` when a task ends (it is then removed);
- `"failed"`, with `"answer"`, when an await's answer wasn't ok and it had no `or` steps (the task
  is then removed).

## Determinism

A task moves only in `tasks-step`, by the input it gets, so it is a pure
function of the state and the inputs: replays, rollback and the online
desync check see the same thing on every machine. Waits count `dt`, like
[timers](timer.md).
