**`gay-server lint` knows a secret used the wrong way.** `secret-compare` is an error where
`req.secrets.NAME` is compared with `==` or read as text (compare with `same-secret`), and
`secret-in-env` warns of a name under app.yaml `env:` that reads like a key, a token or a
password. The hello, relay, cloud-saves and leaderboard examples keep their keys under
`secrets:` now; their values come from the same variables as before
([docs/lint.md](docs/lint.md)).
