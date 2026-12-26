**`config()` keys are in groups.** **Breaking:** 27 keys moved into six maps: `window` (`zoom`,
`icon`, `resizable`, `fullscreen`, `transparent`, `decorations`, `always-on-top`, `click-through`,
and `moves`, which was `window-moves`), `graphics` (`filter`, `hdr`, `vfx-quality`), `online`
(`relay`, `netcode`, `rollback-window`, `seats`, `max-players`), `http` (`hosts`, which was the list
`http`, and `servers`), `package` (`id`, `version`, `app-id`, `shared`) and `run` (`memory-limit`,
`history`, `take`, `performance-record`). Write `window: {zoom: 2, icon: icon}` for `zoom: 2` and
`icon: icon`. A game that still has one at the top level stops with an error that says what to write
instead, and `gay lint` finds them before a run. Pack a `.gay` game again after the change, and
publish a hosted world's new version before its hub moves to this engine: a version with the old
keys doesn't start there, so it can't hand over its state. `host-config` gives the groups as the
hosted game wrote them ([docs/game-api.md](docs/game-api.md#config-optional)).
