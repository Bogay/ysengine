**gay-server reads `env:` values from files.** A name under app.yaml `env:` may come from the
file `NAME_FILE` points at, or from the file `NAME` in `--secrets-dir DIR` (systemd's
`$CREDENTIALS_DIRECTORY` by default), as Docker, Kubernetes and Vault Agent hand secrets over. A
file is read again every few seconds, so a rotated secret arrives without a restart
([docs/server.md](docs/server.md#where-env-values-come-from)). A name set in two places now stops
the server.
