**A performance record from the player's machine.** With `performance-record: true` in `config()`, a
game reads `engine://performance.json`: the last 600 ticks' times, the spikes, GPU time, memory and
the engine's version, in bundles and in the browser too. The game's own menu can let the player save
it ([docs/performance.md](docs/performance.md#a-record-from-a-player)). `examples/games/sparks` does
so with P.
