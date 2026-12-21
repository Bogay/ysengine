// node tests/server/live-board.e2e.mjs: the live-board app on gay-server with
// real channels: two event streams on one board see each other arrive and
// leave, a stroke reaches the other but not its sender, and a channel is
// gone once nobody listens. GAY_SERVER names the binary
// (target/release/gay-server by default); without it the test says so and
// passes. With wrangler (WRANGLER=path, or on PATH) the same checks run on
// the app built as a Cloudflare Worker, channels in Durable Objects (the
// build needs the wasm32-unknown-unknown target). cargo xtask check runs it.
import { execFileSync, spawn } from 'node:child_process';
import { existsSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { createServer } from 'node:net';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { skip } from '../../web/test-skip.mjs';

const here = fileURLToPath(new URL('.', import.meta.url));
const root = join(here, '../..');
const appDir = join(root, 'examples/server/live-board');
const bin = resolve(process.env.GAY_SERVER || join(root, 'target/release/gay-server'));
if (!existsSync(bin)) {
  skip('server-binary', `no ${bin} (cargo build --release -p gay-server)`);
  process.exit(0);
}

const freePort = () => new Promise((ok) => {
  const s = createServer().listen(0, '127.0.0.1', () => {
    const { port } = s.address();
    s.close(() => ok(port));
  });
});
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

let failed = 0;
const check = (what, got, want) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`}`);
};

/** An event stream: its events as they come ({event, data}), and close(). */
async function listen(url) {
  const ac = new AbortController();
  const res = await fetch(url, { signal: ac.signal });
  const events = [];
  const waiters = [];
  (async () => {
    const dec = new TextDecoder();
    let buf = '';
    try {
      for await (const part of res.body) {
        buf += dec.decode(part, { stream: true });
        let i;
        while ((i = buf.indexOf('\n\n')) >= 0) {
          const block = buf.slice(0, i);
          buf = buf.slice(i + 2);
          let event = 'message';
          const data = [];
          for (const line of block.split('\n')) {
            if (line.startsWith('event: ')) event = line.slice(7);
            else if (line.startsWith('data: ')) data.push(line.slice(6));
          }
          if (!data.length) continue;
          events.push({ event, data: JSON.parse(data.join('\n')) });
          waiters.splice(0).forEach((w) => w());
        }
      }
    } catch {}
  })();
  return {
    status: res.status,
    type: res.headers.get('content-type'),
    events,
    /** The next event at index n, waiting up to 3 s. */
    async at(n) {
      for (let t = 0; events.length <= n && t < 30; t++) await Promise.race([new Promise((r) => waiters.push(r)), sleep(100)]);
      return events[n];
    },
    close: () => ac.abort(),
  };
}

/** Start a server, wait until it answers, run body(base), stop it. */
async function serve(name, cmd, args, opts, body) {
  const child = spawn(cmd, args, { stdio: ['ignore', 'pipe', 'pipe'], ...opts });
  let log = '';
  child.stdout.on('data', (d) => { log += d; });
  child.stderr.on('data', (d) => { log += d; });
  try {
    const until = Date.now() + 90_000;
    for (;;) {
      try {
        await fetch(opts.base + '/boards');
        break;
      } catch {
        if (Date.now() > until || child.exitCode !== null) throw new Error(`${name} didn't start:\n${log}`);
        await sleep(200);
      }
    }
    console.log(`# ${name}`);
    await body(opts.base);
  } finally {
    child.kill('SIGINT');
    await new Promise((ok) => { child.once('exit', ok); setTimeout(ok, 5000); });
    if (failed) console.log(log);
  }
}

async function checks(base, seesDisconnects = true) {
  const ann = await listen(`${base}/boards/art/events?name=ann`);
  check('a stream of server-sent events', [ann.status, ann.type], [200, 'text/event-stream']);
  const a0 = await ann.at(0);
  check('ann is subscribed, alone', [a0.event, a0.data.members], ['subscribed', { 'board:art': [] }]);

  const bo = await listen(`${base}/boards/art/events?name=bo`);
  const b0 = await bo.at(0);
  check('bo sees ann already there', [b0.event, b0.data.members], ['subscribed', { 'board:art': [{ name: 'ann' }] }]);
  const a1 = await ann.at(1);
  check('ann sees bo join', [a1.event, a1.data], ['joined', { channel: 'board:art', joined: { name: 'bo' } }]);

  const who = await (await fetch(`${base}/boards/art/who`)).json();
  check('who is on the board', who, { count: 2, names: ['ann', 'bo'] });
  check('the boards in use', await (await fetch(`${base}/boards`)).json(), { boards: [{ board: 'art', count: 2 }] });

  const post = await fetch(`${base}/boards/art/strokes`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ points: [1, 2, 30, 40], color: '#ff0000', from: a0.data.id }),
  });
  check('the stroke went to one other', await post.json(), { 'seen-by': 1 });
  const b1 = await bo.at(1);
  check('bo gets ann\'s stroke', [b1.event, b1.data], ['message', { channel: 'board:art', data: { points: [1, 2, 30, 40], color: '#ff0000' } }]);

  // Another board doesn't hear it.
  const cy = await listen(`${base}/boards/other/events?name=cy`);
  await cy.at(0);
  await fetch(`${base}/boards/art/strokes`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: '{"points":[5,5]}' });
  check('bo gets the second stroke', (await bo.at(2)).data.data.points, [5, 5]);
  check('ann (who never sent it) gets it too', (await ann.at(2)).data.data.points, [5, 5]);
  check('nothing on the other board', cy.events.length, 1);

  bo.close();
  if (!seesDisconnects) {
    // wrangler dev doesn't pass a client's disconnect on to the Worker (in
    // production request.signal does); crates/gay-server/workers/e2e.mjs
    // checks leaving a channel there with a request that ends by itself.
    skip('wrangler-dev-close', 'ann sees bo leave, no boards once everyone left (wrangler dev keeps a closed client\'s request open)');
    ann.close();
    cy.close();
    check('a too long name is refused', (await fetch(`${base}/boards/art/events?name=${'x'.repeat(41)}`)).status, 400);
    return;
  }
  const a3 = await ann.at(3);
  check('ann sees bo leave', a3 && [a3.event, a3.data], ['left', { channel: 'board:art', left: { name: 'bo' } }]);
  ann.close();
  cy.close();
  let boards;
  for (let t = 0; t < 30; t++) {
    boards = await (await fetch(`${base}/boards`)).json();
    if (!boards.boards.length) break;
    await sleep(100);
  }
  check('no boards once everyone left', boards, { boards: [] });
  check('a too long name is refused', (await fetch(`${base}/boards/art/events?name=${'x'.repeat(41)}`)).status, 400);
}

function findWrangler() {
  if (process.env.WRANGLER) return process.env.WRANGLER;
  try {
    return execFileSync('sh', ['-c', 'command -v wrangler'], { encoding: 'utf8' }).trim() || null;
  } catch {
    return null;
  }
}

const state = mkdtempSync(join(tmpdir(), 'gay-live-board-'));
try {
  const port = await freePort();
  await serve('gay-server', bin, ['run', appDir, '--port', String(port), '--quiet'], { base: `http://127.0.0.1:${port}` }, checks);
  const wrangler = findWrangler();
  if (!wrangler) {
    skip('wrangler', 'the Worker: no wrangler (WRANGLER=path, or on PATH)');
  } else {
    const dist = join(state, 'dist');
    execFileSync(bin, ['build', appDir, '--target', 'workers', '--out', dist], { stdio: 'inherit' });
    const wport = await freePort();
    const args = ['dev', '--port', String(wport), '--ip', '127.0.0.1', '--persist-to', join(state, 'wrangler'), '--show-interactive-dev-session=false'];
    await serve('Worker (wrangler dev)', wrangler, args,
      { cwd: dist, base: `http://127.0.0.1:${wport}`, env: { ...process.env, CI: '1', WRANGLER_SEND_METRICS: 'false' } }, (b) => checks(b, false));
  }
} finally {
  rmSync(state, { recursive: true, force: true });
}
console.log(failed ? `${failed} failed` : 'all passed');
process.exit(failed ? 1 : 0);
