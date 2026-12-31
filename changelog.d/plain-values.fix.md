**A plain value from a gay-server handler is always data.** A map with a key named `reply`, `ask` or
`end`, such as a request's own JSON, is sent as JSON: only `json`, `text`, `ask` and the other prelude
functions make a reply or an ask. At most 256 fetches run at once, so the database keeps answering
while other servers are slow, and the html plugin's `comment` can't be ended from its text
([docs/server.md](docs/server.md)).
