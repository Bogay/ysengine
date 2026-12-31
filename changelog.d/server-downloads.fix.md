**Large downloads take little memory on gay-server.** A `blob-reply` reads its file in small parts as
the client takes them, at most 16 files at once on one connection. A file of `static:` is sent
without a copy, and a HEAD reads no file. A connection whose client takes nothing for two minutes is
closed ([docs/server.md](docs/server.md)).
