**A Worker gets a file bucket only when its app keeps files.** `gay-server build --target workers`
bound an R2 bucket for any `main.ys` with the word "blob" in it, and missed one that only calls
`plugin-file`. It now looks for the calls that use files, and binds the bucket that app.yaml's
`workers.r2` names ([docs/server.md](docs/server.md#on-cloudflare-workers)).
