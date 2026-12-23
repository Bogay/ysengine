**A gay-server app with `secrets:` runs on Cloudflare Workers.** The values are the Worker's
secrets (`wrangler secret put NAME`); main.ys holds handles, as on gay-server, and answers and
the log lines of failed `later` work never show a value. `workers.vars` and `--var` refuse a
secret's name ([docs/server.md](docs/server.md#on-cloudflare-workers)).
