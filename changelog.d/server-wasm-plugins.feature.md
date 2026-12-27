**WebAssembly plugins in gay-server.** An app can bring its own `kind: wasm` plugins, the ones games
use: put them in `plugins/` and name them in `app.yaml` `requires:`. gay-server compiles them, which
runs heavy work in them about ten times as fast as a game does, and stops them by `limits.cpu-ms`. A plugin named
under `same-as-game:` runs on the games' interpreter instead, for a server that checks a game's
results ([docs/server.md](docs/server.md#webassembly-plugins)). `gay-server build
--target workers` takes them along to Cloudflare.
