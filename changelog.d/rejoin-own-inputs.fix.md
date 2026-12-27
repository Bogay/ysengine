**A restarted engine stays in sync when it comes back.** On a slow connection, an engine that took
its seat back in a running match could make new input for ticks the relay already had, and the
machines went out of sync. It waits for the relay's log now, and the relay keeps the first input of
a tick ([docs/multiplayer.md](docs/multiplayer.md#rejoining)).
