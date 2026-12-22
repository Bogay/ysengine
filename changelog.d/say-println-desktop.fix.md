**`say`, `out` and `println` print on the desktop.** A game's `say`, `out` and `println` lines
showed only in the browser's console. `gay run` and the other commands dropped them, and kept
every line in memory for the whole run. They now go to the terminal (stderr) after the call that
printed them, and nothing is kept ([docs/game-api.md](docs/game-api.md)).
