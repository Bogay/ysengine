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

## Looking with `eval`

`eval` runs a piece of YS in the game, with `S` bound to the state. One line is an expression. With
several lines, each names a value and the last starts with `=>:`.

```yaml
near =: filter(fn([e] (e.hp > 0)) S.enemies)
=>: frequencies(map(\(_.kind) near))
```

Code with a mistake that [`gay lint`](lint.md) calls an error doesn't run, since it would give a
wrong value without a word: `fn([e] e.hp > 0)`, without the inner parentheses, keeps every enemy.
Code that doesn't compile gets the error with examples of how to write it.

A misspelt name is told too. `step` refuses a key that does not exist (`ArrowLeft`), and says which
one it is most like. A path that leads nowhere gives null, and the reply's `notes` say where it
leaves the state: `enemies.0.hpp: enemies.0 has no "hpp"; did you mean "hp"?`.

## Recordings that check themselves

`recording` saves the inputs since the start as a file for `gay replay`, `gay shot --input` and
`gay test`'s [recordings](testing.md#input-recordings-run---record-shot---input). It then plays them
on the game's current files and compares the state on the way:

- `same: true` means that the recording shows what the agent saw, also when it ends in an error.
- `same: false` comes with `differs`, which says from which update. `eval` with `set` changes the
  state outside the inputs, and so can an edit in the middle of the session. After `restart` a
  session is clean again.

The check runs every update again, so it takes about as long as the session's updates took. A client
that asks for progress hears how far it is. `check: false` only saves the file.

Loading a checkpoint takes the recording back to that point too, so it always holds one path that
can be played.

## In a window, with you

`gay mcp --window <dir>` plays the game in a window on this machine instead. You see what the agent
does at the game's own speed, and can take over:

```json
{"mcpServers": {"ledge": {"command": "gay", "args": ["mcp", "--window", "examples/games/ledge"]}}}
```

```text
step      {"ticks": 60, "keys": ["right"]}
play      {"seconds": 20}
recording {"out": "tests/found.jsonl"}
```

`play` gives you the game with your own keys, mouse and gamepad for that long, and then holds it
again. Use it to show the agent a bug or to get past a part that is hard for it. What you do is part
of the recording, so the bug you ran into plays back like one the agent found. Between calls the
window stands still and takes no keys.

The game picks up its files as they change and keeps its state, so an agent that edits the code sees
the result with its next `step`, and so do you.

What the game saves stays in memory: it starts with copies of the [save slots](game-api.md) it has on
disk and changes none of them. When the game quits, the window stays until `restart`, and when you
close the window, `restart` opens another.

## On another device

`gay mcp --listen <dir>` waits for the game on another device, or in a browser, to
[link to it](commands.md#remote-debugging). It prints how when it starts, and the `link` tool tells the
agent the same.

A phone needs nothing but its browser: open the address in `page`, or point its camera at the QR code
(`link` with `qr` returns it as text). The address plays the game's browser build, made from the
files here the first time it is opened. The phone has to be on the same network.

A device with GAY Engine, such as a Steam Deck, runs the game itself. It has to be there already, with
the same files and a `gay` of the same version. `run` is the command to start it:

```bash
gay run . --remote 'ws://192.168.1.20:7781/?token=abcd2345efgh'
```

Once it is linked it starts over for the agent, which then plays it as in a window. Text files you
change here go to the device, as in remote debugging. A game that loses the link dials again by
itself, and starts over when it is back. When the agent's session ends, the game says so and goes on
for the person. Only a machine on the local network with the token can link, one at a time, and every
start of `gay mcp` makes a new token.

Away from home, the two can meet over [Tailscale](https://tailscale.com). Give `--address` this
machine's address there (`tailscale ip -4`) or its name in Tailscale, and the page's address, the QR code and
`run` have that one:

```bash
gay mcp --listen --address 100.101.102.103 examples/games/ledge
```

With an address of Tailscale's (100.64.0.0/10), machines of your Tailscale network can link at that
address, as well as those on the local network. Some systems give their own name the address
127.0.1.1; there, use the number. Tailscale encrypts what goes between them. The token is still needed.

In a browser the game keeps its [save slots](game-api.md) and `user://` files in memory while an
agent plays, as in a window, so the player's own stay as they are. `recording` notes that the game ran
on a page, and playing it gives the game the same `env.platform`, `"web"`.

`recording` checks itself on this machine. Another kind of processor can round `sin` or `cos`
differently in the last digit, so `differs` may name an update where nothing looks wrong.

## Tools of the game's own

Walking across a map key by key takes an agent many calls. A game can offer it a tool for that:
`requires: [agent]`, the tool's name and parameters in `config()`, and an answer from `update` when the
hero is there. The [agent](plugins/agent.md) plugin has the details, and `examples/games/delve` has a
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

## Editing scenes

`gay mcp --edit <dir>` is a second server for the same game: the [scene editor](editor.md) without its
window. An agent adds and moves entities, paints tiles and edits clips with the
[commands of `gay edit --cmd`](editor.md#commands-for-agents-and-scripts), and looks at the scene as the
game draws it. Name both servers in `.mcp.json`:

```json
{"mcpServers": {
  "ledge": {"command": "gay", "args": ["mcp", "examples/games/ledge"]},
  "ledge-editor": {"command": "gay", "args": ["mcp", "--edit", "examples/games/ledge"]}
}}
```

```text
commands {"names": ["add", "set"]}
run      {"commands": [{"cmd": "add", "entity": {"id": "step", "pos": [200, 120]}}, {"cmd": "select", "id": "step"}]}
picture  {}
run      {"commands": [{"cmd": "save"}]}
```

Scene files are written only by `save`, and the game's own server loads them with its next call.
`undo` takes a change back. A plugin of the editor that describes its commands adds them as tools: the
built-in ones do for paths, graphs, cartridges and imports from Blender, the LDtk and Aseprite importers do once
installed, and [yours can](plugins.md#editor-tools). After a change to a plugin, `restart` loads it again. Commands
that publish a game to a server are refused without `--live`.

## In the editor window you have open

`gay mcp --edit --window <dir>` connects the agent to the editor window you are working in instead of
starting an editor of its own. You select a crate and ask "why does this one fall through the floor?",
and the agent sees which one you mean:

```json
{"mcpServers": {"ledge-window": {"command": "gay", "args": ["mcp", "--edit", "--window", "examples/games/ledge"]}}}
```

1. Open the game with `gay edit examples/games/ledge`.
2. Turn on **Agent may only look** or **Agent may edit** in the Aa menu, at the right end of the
   toolbar. Both are off until you do, and your choice stays for the editor windows you open later.
3. Ask the agent. The status bar says "agent connected" while one is, and what it may do.

```text
run      {"commands": [{"cmd": "view"}, {"cmd": "get", "id": "crate3"}]}
picture  {}
```

`view` replies the entities you have selected (`selection`), the picked tool, the camera and, while you
play, the game's values of the selected entity (`live`). `picture` is your window as you see it. An
agent that may look changes nothing: other commands are refused, `commands` lists the ones it has, and
what you have open, selected and in view stays as it is.

An agent that may edit works on the same scene as you, and you see each change at once:

```text
run      {"commands": [{"cmd": "set", "id": "crate3", "path": "scale", "value": [1, 1.5]},
                       {"cmd": "set", "id": "crate4", "path": "scale", "value": [1, 1.5]}]}
```

- What one call changes is one undo step, called "Agent - 2 changes" in the status bar and over the
  Undo button. Ctrl+Z takes back the last step, whether it is yours or the agent's; the agent can only
  take back its own, while it is the last. A clip, `input.yaml` and a model have steps of their own, so
  a call that changes the scene and a clip makes one in each.
- A change waits while you hold a mouse button or type in a field, and fails after a minute of
  dragging. A field you have left alone for 5 seconds doesn't hold it up.
- You save. Commands that write files are refused, such as `save`, `new-scene`, `delete-scene` and
  `prefab-from`, and so are those whose change Undo doesn't take back: tilesets, effects and frame clips.
  Your Save writes the agent's changes along with yours.
- Your tool, selection and camera stay as they are, unless the agent uses a command that is there to
  change them (`select`, `tool`, `open`, `play`, `view-3d`), which it is told to do only when you ask.
  A key binding and a model change only while their tool is picked, and a clip not while the Timeline
  is open on another, so that you see what happens.

The window listens on this machine only (127.0.0.1) and wants a key that is new each time. The agent's
side finds both in your data folder, in a file that only you can read. One agent connects at a time, and
one that finds no window looks again with its next call.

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
| `gay mcp --edit [<game-dir>]` | Serve the scene editor on that folder instead. It takes `--live`, and `--editor DIR` as `gay edit` does, to work on the editor's plugins, or `--window`; none of the others. |
| `--seed N` | The seed of the game's random numbers, 1 without it. `restart` can change it. |
| `--read-only` | Leave out `eval`, so the agent changes the game only by playing it. |
| `--window` | Play in a window on this machine ([In a window, with you](#in-a-window-with-you)). With `--edit`: connect to the editor window that is open on the folder ([In the editor window you have open](#in-the-editor-window-you-have-open)). |
| `--listen [PORT]` | Play the game on another device or in a browser, which links to this port, 7781 without one ([On another device](#on-another-device)). |
| `--address HOST` | With `--listen`: this machine's IPv4 address or name to give other devices, instead of the one on the local network. One of Tailscale's also lets its machines link. |
| `--live` | Send the game's `http` requests, `source` calls and notifications. Without it they wait unanswered, as in `gay shot`. The answers are kept in the recording, and playing it sends nothing. With `--edit`, let the commands run that publish to a server. |

## Tools

| Tool | What it does |
|---|---|
| `step` | Runs `ticks` updates (1) with the `keys` held and the `mouse` at `[x, y]`; `wheel` and `text` go to the first update, and so does `input`, a map with anything else of [`update`'s input](game-api.md#updatestate-input). `paths` and `picture` also return parts of the state (`values`, `depth` levels deep) and the picture after it. |
| `picture` | The picture now as a PNG, `width` pixels wide (640). |
| `state` | The state's outline, two levels deep with long lists given by their size. `paths` (`{"hero": "entities.hero.pos"}`) returns those parts whole, and `depth` sets the levels. |
| `eval` | Runs YS `code` in the game with `S` bound to the state and returns its value ([Looking with `eval`](#looking-with-eval)). With `set` the value becomes the state. |
| `checkpoint` | Saves the game under a name (`save`) or goes back to one (`load`), and lists them. |
| `recording` | Saves the inputs in the file `out` in the game's folder and plays them back to check them, or only saves them with `check` false. |
| `restart` | Starts the game over, with another `seed` if given. |
| `play` | With `--window` and `--listen`: lets the person at the game play it for `seconds` (30), then holds it again. Cancelling the call ends it at once. `pressed` lists what they pressed: when it is empty, their keys may have gone to another window. |
| `link` | With `--listen`: how to start the game, in a browser (`page`, with `qr` also as a QR code) or on a device with GAY Engine (`run`), whether one is `linked`, and which was `refused` last. |

Every reply has the game's `tick` and the session's `updates`, and when there are any the `logs` and
the engine's `notes` since the last reply.

The tools of `gay mcp --edit`:

| Tool | What it does |
|---|---|
| `run` | Runs editor `commands` in order, up to 200, and returns what each replied as `replies`. It stops at the first that fails, with its `error`. When the editor itself ends halfway, the replies say what was done before. |
| `commands` | Says what the commands do: all of them in short, or the ones in `names` in full. |
| `picture` | The editor's window as a PNG, with the scene as it is now. `size` sets its width and height; an open window (`--window`) keeps its own. |
| `restart` | Starts the editor again, without the changes that were not saved. With `--window` there is none. |

Their replies have the open `scene` and `dirty`, which is true while it has changes to save.

## Limits

- The agent is one that starts its own servers (stdio); there is no HTTP address to connect to.
- The editor's server does not see edits to the open scene's file from outside until it saves, which
  merges the two; `restart` reads everything again.
- It doesn't play a game's window or page that was open before it.
- With `--edit --window` the agent changes no files of the game through the editor, but one that can
  edit files itself still can. The editor merges such a change into the open scene.
- With `--edit --window` the agent and the editor run on the same system: one in WSL doesn't find a
  window of Windows. The editor in the browser takes no agent.
- A browser slows down a page in a hidden tab, and a phone stops it when the screen is off: keep the
  game in view while the agent plays.
- With `--window` and `--listen` there are no checkpoints, and pictures are never bigger than the
  game's own size.
- The game reads its files (`fs`) but writes none. Without `--window` or `--listen` it has no saved
  games and plays no sound.
- A game played with `--listen` keeps its saves in memory until it is started again, also after the
  agent is gone.
- A game that hosts other games ([host](prelude/host.md)) has no checkpoints.
- A checkpoint does not keep what `feedback` canvases have drawn, so their picture can differ for a
  while after loading one.
- Give an agent only games you trust: their texts reach its model.

## Tests

`crates/gay/tests/mcp.rs` plays two small games through both the 2026-07-28 revision of the protocol
and the older ones with a handshake. The tools are in `crates/gay-mcp/`, with the engine's skill in
`crates/gay-mcp/skills/`, and the game's side is in `crates/gay/src/mcp/`.
`scripts/mcp-remote-test.py` (in `cargo xtask check --full`) plays in a real window under Xvfb, with
`xdotool` as the person, and on a second game linked with `--listen`, and
looks into an open editor window (`editor/tests/agent.ys` has what an agent may do there). `web/mcp.e2e.ys` does the same
on a page in Chromium, and compares its recordings with the desktop engine.
