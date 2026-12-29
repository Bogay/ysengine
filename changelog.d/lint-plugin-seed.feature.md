**The lint finds a plugin that rolls with the game's seed.** `roll-int(s 1 6)` in a plugin changes
every later roll of the game; the warning `plugin-seed` says to roll on a stream of the plugin's
own, `roll-on(s "trail" roll-int 1 6)` ([docs/lint.md](docs/lint.md)).
