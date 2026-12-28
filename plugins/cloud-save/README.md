# cloud-save

Save slots kept on a server as well as on the player's machine, for GAY Engine
games: saved here at once and sent once they settle, pulled at start, with
accounts that need no password, link codes for a second device and conflicts found by version.
`server/` and `migrations/` are the server's half, for gay-server apps such as
[examples/server/gaymeroom](../../examples/server/gaymeroom/).

Load it with `requires: [cloud-save]` in a game's `config()` (see
`examples/games/keepsake`), or copy this folder into a game's `plugins/` to change it.
The full guide is [docs/plugins/cloud-save.md](../../docs/plugins/cloud-save.md);
the tests are in `tests/cloud-save.ys`.
