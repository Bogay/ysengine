**`gay-server dev` reads the app's `.dev.vars`.** A name under `env:` or `secrets:` that the
environment doesn't set takes its value from the app's `.dev.vars`, the dotenv file `wrangler dev`
reads for a Worker; `gay-server run` never reads it
([docs/server.md](docs/server.md#while-you-develop-devvars)). The same page says how secrets work
behind a sandbox's proxy that adds the credential on the way out.
