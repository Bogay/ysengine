**gay-server can keep its data outside the app's folder.** `GAY_SERVER_DATA=DIR` in the environment makes
app.yaml's relative `db:` and `blobs:` start from `DIR`, for `run`, `db`, `jobs` and `export`
([docs/server.md](docs/server.md#in-production)).
