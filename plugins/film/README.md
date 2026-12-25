# film

Films a game from a recorded run: a YAML file lists the shots, each with a stretch of the run, a
camera of its own, type and sounds. The film is a small game of its own that hosts the game it
films, so the game does not change.

Load it with `requires: [film]` in the film's `config()`, or copy this folder into its `plugins/`
to change it. The full guide is [docs/plugins/film.md](../../docs/plugins/film.md); tests run with
`scripts/test-packages.sh film`.
