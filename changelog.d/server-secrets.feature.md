**gay-server apps can hold a key without reading it.** A name under app.yaml `secrets:` gives the
app a handle in `req.secrets` instead of the value in `req.env`. The server fills the handle where
an ask takes a key (`hmac-sha256`, `sign-jwt`, `verify-jwt`, `same-secret`, `upload-url`), and no
ask's answer holds the value. A test file sets made-up values with `secrets:`
([docs/server.md](docs/server.md#secrets-keys-the-app-never-reads)). The `fetch` ask and Workers
don't fill handles yet.
