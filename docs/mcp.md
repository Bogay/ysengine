# Letting an agent play a game

`gay mcp` gives an AI agent such as Claude Code the tools to play a game and look into it: it presses
keys, sees pictures, reads the state, tries things from a checkpoint and saves what it did as a
recording. It speaks the [Model Context Protocol](https://modelcontextprotocol.io) (MCP). Use it when
an agent works on a game and should see for itself what a change does.

The agent starts the server by itself. Claude Code reads it from `.mcp.json` in the project's
folder, one entry for each game:

```json
{"mcpServers": {"ledge": {"command": "gay", "args": ["mcp", "examples/games/ledge"]}}}
```

Then an agent that looks into a jump calls these tools:

```text
step       {"ticks": 30, "keys": ["right"], "picture": true}
checkpoint {"save": "edge"}
step       {"ticks": 20, "keys": ["right", "space"], "paths": {"hero": "entities.hero.pos"}}
checkpoint {"load": "edge"}
recording  {"out": "tests/jump.jsonl"}
```

The game runs without a window, in a process of its own beside the server. A game that crashes or
hangs leaves the agent connected, and a bundled game has no server in it. Agents with a shell can
also use [`gay shot`](testing.md#input-recordings-run---record-shot---input),
[`gay fuzz`](testing.md#random-input-gay-fuzz) and
[`gay edit --cmd`](editor.md#commands-for-agents-and-scripts); `gay mcp` keeps one game open across
many calls and shows its pictures to the model directly.

## Time stands still between calls

The game only moves when `step` moves it, so an agent that thinks for ten seconds finds everything
where it was. The same steps give the same result every time.

- `step` runs up to 600 updates. A game with `tick-rate: 60` runs 60 a second.
- A key that the next `step` names too stays held, and one it leaves out is released. To press a key
  twice, leave it out for a step between.
- A turn-based game (`tick-rate: 0`) runs one update for each event, so a `step` with one key and one
  tick is one move. The updates it asks for itself (`update-again`) run with it. After a `wake-in`
  effect the reply has `wake-in`, and a `step` with nothing pressed wakes the game.

## Editing while it runs

Before each call the server looks whether the game's files changed and loads them again, keeping the
state, as `gay run` does. The reply then has `reloaded`. With `restarted` the game had to start over:
its macros changed, or it did not load before.

A mistake in the code does not end the session. The reply's `error` has the message and the line, the
game stands still, and once the file is fixed it goes on from before the update that failed.

## Recordings that check themselves

`recording` saves the inputs since the start as a file for `gay replay`, `gay shot --input` and
`gay test`'s [recordings](testing.md#input-recordings-run---record-shot---input). It then plays them
on the game's current files and compares the state on the way:

- `same: true` means that the recording shows what the agent saw, also when it ends in an error.
- `same: false` comes with `differs`, which says from which update. `eval` with `set` changes the
  state outside the inputs, and so can an edit in the middle of the session. After `restart` a
  session is clean again.

Loading a checkpoint takes the recording back to that point too, so it always holds one path that
can be played.

## Tools of the game's own

Walking across a map key by key takes an agent many calls. A game can offer it a tool for that:
`requires: [agent]`, the tool's name and parameters in `config()`, and an answer from `update` when the
hero is there. The [agent](plugins/agent.md) package has the details, and `examples/games/delve` has a
`go-to`. The tools are listed after those below and work with checkpoints and recordings too.

## Skills

A skill is a procedure an agent reads when a task needs it: how to test the levels, what a good
performance run looks like. Each folder in the game's `skills/` with a `SKILL.md` is one:

```text
skills/check-levels/SKILL.md
```

```markdown
---
name: check-levels
description: Check that every level can be finished. Use it after a change to the levels.
---

For each seed from 1 to 3: `restart` with it, then `go-to` the stairs. ...
```

The name is the folder's name in lower case letters, digits and `-`. The description is all the agent
sees until it loads the skill, so say in it when to use it. More files in the folder are read when
`SKILL.md` names them. The format is that of [Agent Skills](https://agentskills.io/specification), so
the same folder also works in an agent's own skills folder.

`gay mcp` brings one of its own, `play-testing`: how to explore a game, try things from a checkpoint
and turn a bug into a recording. A game's skill of that name replaces it.

Skills go out over the protocol's [skills extension](https://modelcontextprotocol.io/extensions/skills/overview).
In Claude Code (2.1.331 or later) `/ledge:play-testing` runs one of the server named `ledge`, and Claude
Code asks before it loads a skill and again when the skill has changed. A client without the extension
gets the skills' names in the server's instructions and can read them as resources. List `skills/` in
[`bundle.ignore`](sharing.md), so players don't get them.

## Agents that call tools from code

Some agents write a program that calls the tools ("code mode"), which suits a game: a loop loads a
checkpoint, jumps a little later each time and reports which jumps worked. Every tool has an output
schema and returns `structuredContent`. Calls that arrive together run one after the other in the
order they came. A call that is wrong comes back as an MCP error (`isError`), while a game that
stopped is a normal reply with `error`, so the program can go on.

A program can't read a picture, and some clients drop it, so decide by `state` or `paths` and ask for
pictures to look at.

## Commands

| Option | Meaning |
|---|---|
| `gay mcp [<game-dir>]` | Serve the game in this folder (the current one without it) on stdin and stdout. |
| `--seed N` | The seed of the game's random numbers, 1 without it. `restart` can change it. |
| `--read-only` | Leave out `eval`, so the agent changes the game only by playing it. |
| `--live` | Send the game's `http` requests, `source` calls and notifications. Without it they wait unanswered, as in `gay shot`. The answers are kept in the recording, and playing it sends nothing. |

## Tools

| Tool | What it does |
|---|---|
| `step` | Runs `ticks` updates (1) with the `keys` held and the `mouse` at `[x, y]`; `wheel` and `text` go to the first update, and so does `input`, a map with anything else of [`update`'s input](game-api.md#updatestate-input). `paths` and `picture` also return parts of the state (`values`) and the picture after it. |
| `picture` | The picture now as a PNG, `width` pixels wide (640). |
| `state` | The state's outline, two levels deep with long lists given by their size. `paths` (`{"hero": "entities.hero.pos"}`) returns those parts whole, and `depth` sets the levels. |
| `eval` | Runs YS `code` in the game with `S` bound to the state and returns its value. With `set` the value becomes the state. |
| `checkpoint` | Saves the game under a name (`save`) or goes back to one (`load`), and lists them. |
| `recording` | Saves the inputs in the file `out` in the game's folder and plays them back to check them. |
| `restart` | Starts the game over, with another `seed` if given. |

Every reply has the game's `tick` and the session's `updates`, and when there are any the `logs` and
the engine's `notes` since the last reply.

## Limits

- The agent is one that starts its own servers (stdio); there is no HTTP address to connect to.
- It plays the game it started, not a window that is already open or a game on a phone.
- The game reads its files (`fs`) but writes none, has no saved games and plays no sound.
- A game that hosts other games ([host](prelude/host.md)) has no checkpoints.
- A checkpoint does not keep what `feedback` canvases have drawn, so their picture can differ for a
  while after loading one.
- Give an agent only games you trust: their texts reach its model.

## Tests

`crates/gay/tests/mcp.rs` plays two small games through both the 2026-07-28 revision of the protocol
and the older ones with a handshake. The tools are in `crates/gay-mcp/`, with the engine's skill in
`crates/gay-mcp/skills/`, and the game's side is in `crates/gay/src/mcp/`.
