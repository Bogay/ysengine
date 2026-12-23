**The auth plugin reads a client secret from `secrets:`.** **Breaking**: move `GITHUB_CLIENT_SECRET` (and
`OIDC_CLIENT_SECRET`, `<PREFIX>_CLIENT_SECRET`) from the app's `env:` to its `secrets:`, with the
host of the token request: `GITHUB_CLIENT_SECRET: {hosts: [github.com], in: [body, header]}`
([docs/plugins/auth.md](docs/plugins/auth.md)). For this, a secret's `hosts` take `env:NAME`, the
host a setting names, and a header takes `{"oauth-basic" [id handle]}`, an OAuth client's HTTP
Basic ([docs/server.md](docs/server.md#sending-a-secret-with-fetch)).
