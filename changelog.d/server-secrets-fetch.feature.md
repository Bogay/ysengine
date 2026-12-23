**A gay-server app's `fetch` can send a secret it never reads.** app.yaml `secrets:` may be a map
that says where each secret goes: `GH_TOKEN: {hosts: [api.github.com], in: header}` (`in`: the
authorization header by default, `header:<name>`, `url` or `body`). The handle goes in the
request where the value belongs, and a header also takes `{"bearer" handle}` or
`{"basic" [id handle]}`. A secret in another place or to another host fails the ask. A handle is
now good for the request that got it alone
([docs/server.md](docs/server.md#sending-a-secret-with-fetch)).
