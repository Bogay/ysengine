# creation-links

Players' creations (files of the `creation` plugin) shared by a link, for GAY Engine games: a game
uploads one and gets a link, whoever has the link opens it, and the player who uploaded it deletes it.
There are no accounts and no public list. The server's half is in `server/`, for gay-server apps;
`examples/server/creation-links` is one.

Load it with `requires: [creation, creation-links]` in a game's `config()`, or copy this folder into a
game's `plugins/` to change it. The full guide is
[docs/plugins/creation-links.md](../../docs/plugins/creation-links.md); the tests are in
`tests/creation-links.ys` and `tests/server/creation-links.e2e.ys`.
