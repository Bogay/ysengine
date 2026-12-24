**Breaking: a gay-server app reaches a local address only by name.** In app.yaml `fetch:`, `*`,
`did:web` and a public name that resolves to a loopback or private address no longer let a request
through to it. Add the host itself, such as `localhost:9000`, `10.0.0.5` or `db.internal`
([docs/server.md](docs/server.md)).
