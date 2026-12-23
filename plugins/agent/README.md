# agent

A game's own tools for the AI agents that play it with `gay mcp`: the game names what an agent can
ask of it (walk to a cell, build this, start level 3), gets the call in `update` and answers when it
is done. Plain YS, with no engine support needed.

Load it with `requires: [agent]` in a game's `config()` (see `examples/games/delve`), or copy this
folder into a game's `plugins/` to change it. The full guide is
[docs/plugins/agent.md](../../docs/plugins/agent.md); the tests are in `tests/agent.ys`.
