**A gay-server secret can be opaque.** `secrets: {NAME: {opaque: true}}` gives the app a value
that is no text in `req.secrets.NAME`: asks take it where they take a handle, and no text the app
builds or a caller sends stands for the secret. A fetch's `"url"` may be a list of parts, so an
opaque secret can be one of them
([docs/server.md](docs/server.md#opaque-secrets-a-value-that-is-no-text)).
