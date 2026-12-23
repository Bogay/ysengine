# share

Clips and bug reports sent from inside a game, for GAY Engine games: F9 sends the last seconds as a
video, F8 opens a window for a bug report with a screenshot, the system info, the log and the run's
input recording. Both go to Discord webhooks given when the game starts, or through a relay of yours
(`server/`, for gay-server apps; `examples/server/share-relay` is one).

Load it with `requires: [share]` in a game's `config()` (see `examples/games/ledge`), or copy this
folder into a game's `plugins/` to change it. The full guide is
[docs/plugins/share.md](../../docs/plugins/share.md); the tests are in `tests/share.ys`.
