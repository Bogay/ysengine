**Limits on a Worker apply while it reads.** On Cloudflare Workers, a fetched response over 1 MB is
no longer read to its end, an actor's message over `message-bytes` closes the socket before it is
checked, and an actor's replay reads its log in pages, once for all its sockets
([docs/server.md](docs/server.md)).
