// The relay the browser e2e tests play through when not given --relay:
// examples/server/relay on gay-server (docs/multiplayer.md, "Hosting a
// relay"), on 127.0.0.1, with its database in a temporary folder.
import { mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('..', import.meta.url));

/** target/release/gay-server, which `cargo build --release -p gay-server` makes. */
export const relayBin = `${root}target/release/gay-server`;

/** gay-server's arguments for the relay on `port`; `more` adds options
 *  such as `--lag MS --jitter MS`. */
export function relayArgs(port, more = []) {
  const db = join(mkdtempSync(join(tmpdir(), 'gay-relay-')), 'relay.sqlite');
  return ['run', `${root}examples/server/relay`, '--port', String(port), '--host', '127.0.0.1', '--db', db, '--quiet', ...more];
}
