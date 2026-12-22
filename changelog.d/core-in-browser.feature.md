**The desktop's game core in the browser, to try.** `play.html?core=1` runs a game on the same
core as `gay run` (inside the engine's wasm module) in place of the page's own copy of the game
flow. Loading, updates, physics and save slots are the core's; `http`, `fs`, picks, hosted games
and online play are not in this mode yet, so the default page stays as it was
([web/ENGINE.md](web/ENGINE.md)).
