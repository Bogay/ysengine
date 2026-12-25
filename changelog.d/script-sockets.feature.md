**Scripts can open WebSockets and streams.** In a `gay script`, `open-socket(url)` and
`open-stream(url)` give a connection, and `conn-next`, `conn-send` and `conn-close` use it, so a
script can play a client of an actor or read server-sent events
([docs/scripts.md](docs/scripts.md)).
