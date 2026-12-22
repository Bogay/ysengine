**The desktop's game core in the browser, to try.** `play.html?core=1` runs a game on the same
core as `gay run` (inside the engine's wasm module) in place of the page's own copy of the game
flow. Loading, updates, physics, save slots and `http` requests are the core's, and `fs` requests
reach the page's folders through it. Picks, stored secrets, hosting other games (each on the core
as well), hot reload, the debugger, the profiler, packs over `http` and online play (the lobby, lockstep and
rollback) work. The default page stays as it was ([web/ENGINE.md](web/ENGINE.md)).
