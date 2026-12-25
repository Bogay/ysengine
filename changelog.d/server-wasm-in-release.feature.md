**Deploying a server app to Cloudflare Workers needs no source checkout.** The release's Linux
downloads have `gay-server.wasm` next to `gay-server`, and `gay-server build --target workers` takes it
from there. It is also a download of its own, `gay-server-<version>.wasm`, for `--wasm FILE`
([docs/server.md](docs/server.md#on-cloudflare-workers)).
