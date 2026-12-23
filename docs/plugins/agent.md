# agent: a game's own tools for agents

An optional package for games that AI agents play through [`gay mcp`](../mcp.md). An agent can press
keys in every game, but walking across a map takes it many calls. With this package the game offers
bigger tools of its own (walk to a cell, build this, start level 3), next to those of `gay mcp`. It is
plain YS in [`plugins/agent/`](../../plugins/agent/). `examples/games/delve` shows it.

## Using it

```yaml
!ys-0
defn config()::
  title: Lift
  requires: [agent]
  plugins:
    agent:
      guide: The lift starts on floor 0 and moves one floor an update.
      tools:
        ride:
          about: Ride the lift to a floor. Answers when it is there.
          params: {floor: {type: int, min: 0, max: 9}}
          returns: {type: map, keys: {floor: int}}

defn init(env): hash-map("floor" 0)

defn update(s in):
  call =: agent-call(in "ride") || s.call
  cond:
    nil?(call): s
    agent-stopped?(in call): dissoc(s "call")
    call.args.floor == s.floor: fx(dissoc(s "call") agent-answer(call {"floor" s.floor}))
    else: merge(s {"call" call "floor" (s.floor + sign((call.args.floor - s.floor)))})

defn view(s):
  =>: vector(hash-map("text" "Floor $(s.floor)" "x" 20 "y" 20 "size" 4))
```

The agent calls `ride {"floor": 7}`, the game runs until it answers, and the agent gets
`{"floor": 7}` as the reply's `value`.

## Answering a call

A call comes in one update only, so a tool that takes longer keeps it in the state, as `ride` does.
The game goes on updating until it answers, a turn-based one too.

- `agent-answer` ends the call with a value. Return what the agent needs for its next decision (where
  the hero is now, what went wrong), so it does not have to look for it in the state.
- `agent-refuse` ends it with an error, such as "there is no way to the cell".
- A tool that has run for `ticks` updates without an answer is told to stop, and so is one whose agent
  gave up. `agent-stopped?` is true in that update, which is the last one of the call: an answer in it
  still arrives.
- An error in the game ends the call too. `agent-stopped?` is true in the first update after the fix.

Answer early when something happens that the agent should know. Delve's `go-to` stops when a monster
stands beside the hero.

Calls and answers are messages in `input.from-host` and `to-host` effects, so a
[recording](../testing.md#input-recordings-run---record-shot---input) has them and plays the same in
`gay replay` and `gay test`. Keys that the agent holds stay held while a tool runs.

## Describing the tools

The settings are under `plugins: agent:` in `config()`. Changing them while an agent plays changes its
list of tools with its next call.

| Key | Meaning |
|---|---|
| `guide` | A few sentences for every agent, before it plays: the rules it can't see and what the state's main keys mean. A longer procedure is a [skill](../mcp.md#skills). |
| `tools` | A map of name to tool. A name is up to 64 letters, digits, `-` and `_`, and none of `gay mcp`'s own. |

Each tool is a map:

| Key | Default | Meaning |
|---|---|---|
| `about` | needed | What it does and when it answers. The agent picks tools by this text. |
| `params` | `{}` | Its arguments: a map of name to [schema](../schema.md). A call that doesn't fit is refused before the game sees it, and `default` is filled in. A schema's `doc` tells the agent what the argument is. |
| `returns` | anything | The schema of the answer's value, for agents that write code to call tools. |
| `ticks` | 600 | How many updates it may take, up to 36000. |

A tool with a mistake is left out, and the agent is told why.

## Functions

| Function | What it does |
|---|---|
| `agent-call(in name)` | Returns the call of the tool `name` that came in this update, `{"id" "name" "args"}`, or nil. Without `name`, the call of any tool. |
| `agent-stopped?(in call)` | Is `call` given up in this update? Then stop what it started. |
| `agent-answer(call value)` | The effect that ends `call` and gives the agent `value`. |
| `agent-refuse(call why)` | The effect that ends `call` with an error, the text `why`. |

## In the browser

The package loads there and does nothing: no agent can call a game on a page. The same goes for a
bundled game, whose players' machines run no `gay mcp`.

## Limits

- One call runs at a time. A second one waits until the first is answered.
- A game does not hear which agent calls, or whether one is there.

## Tests

`plugins/agent/tests/agent.ys` (`scripts/test-packages.sh agent`) checks the messages, and
`crates/gay/tests/mcp.rs` calls a game's tools through the protocol.
