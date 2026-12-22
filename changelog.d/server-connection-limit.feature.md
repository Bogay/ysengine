**A connection limit for gay-server.** app.yaml `limits.connections` (10,000 by default, 0 for no
limit) caps the client connections open at once, WebSockets included; one more gets a 503 with
`retry-after`. `/metrics` counts the connections open and turned away
([docs/server.md](docs/server.md)).
