# Cloud saves on gay-server

The server for the [cloud-save plugin](../../../docs/plugins/cloud-save.md): a
game's save slots per account, with a version number each, token accounts and
link codes for a second device. YS for every rule, SQLite for the rows
(`migrations/001-saves.sql`).

```bash
cargo build --release -p gay-server
target/release/gay-server dev examples/server/cloud-saves       # http://127.0.0.1:8788
target/release/gay-server test examples/server/cloud-saves --db # test/saves.yaml
target/release/gay script tests/server/cloud-saves.e2e.ys   # every flow over HTTP
```

The [cloud-save](../../../docs/plugins/cloud-save.md) plugin talks to it, on port 8788. New servers use the plugin's own
server half ([gaymeroom](../../../apps/gaymeroom/)). The API and the settings
(`ALLOW_ORIGIN`, `SIGNUP_KEY`, `PER_MINUTE`, `SLOTS`, `SLOT_KB`, `KEEP_DAYS`) are in
[docs/plugins/cloud-save.md](../../../docs/plugins/cloud-save.md#the-older-server).
