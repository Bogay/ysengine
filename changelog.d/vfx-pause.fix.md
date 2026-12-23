**Pausing effects with a dt of 0 keeps a game real-time.** `vfx-step(s 0)` while an effect played
made a real-time game turn-based once the effect ended, and it stood still. `vfx-step` now asks for
ticks only in a turn game ([docs/vfx.md](docs/vfx.md#time)).
