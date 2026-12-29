**A secret that only goes to its own host.** `secret-set("github" token ["api.github.com"])` and
`secret-make(name hosts)` bind a secret to hosts; a request that would take it to another one isn't sent, and its
answer names the secret ([docs/prelude/http.md](docs/prelude/http.md#keeping-a-secret-to-its-own-host)). The keys that
`cloud-save` and `creation-links` make are bound to their server. `server-hosts(server)` gives the list for an address.
