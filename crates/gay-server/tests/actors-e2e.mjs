// node crates/gay-server/tests/actors-e2e.mjs: tests/actors-app (app.yaml
// `actors`) on gay-server and as a Cloudflare Worker under `wrangler dev`,
// with the same checks on each: joining by path (and the index key), the
// open event's socket id and query, sends to others, schema refusals, replays
// of the log, alarms, tells to another actor, closes with an app code, the
// socket cap (503), a frame over message-bytes (1009) and plain HTTP beside.
//
// GAY_SERVER (default target/release/gay-server) runs the native one; the
// Worker needs wrangler (WRANGLER=path, or on PATH) and is skipped without
// it. `gay-server build --target workers` builds the Worker into a temp
// folder (the wasm module needs the wasm32-unknown-unknown target).
import { spawn, execFileSync } from 'node:child_process';
import { existsSync, mkdtempSync, rmSync } from 'node:fs';
import { request as httpRequest } from 'node:http';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { skip } from '../../../web/test-skip.mjs';

const here = fileURLToPath(new URL('.', import.meta.url));
const root = join(here, '../../..');
const appDir = join(here, 'actors-app');
const gayServer = resolve(process.env.GAY_SERVER || join(root, 'target/release/gay-server'));
if (!existsSync(gayServer)) {
  skip('server-binary', `no ${gayServer} (cargo build --release -p gay-server)`);
  process.exit(0);
}

function findWrangler() {
  if (process.env.WRANGLER) return process.env.WRANGLER;
  try {
    return execFileSync('sh', ['-c', 'command -v wrangler'], { encoding: 'utf8' }).trim() || null;
  } catch {
    return null;
  }
}

const freePort = () => new Promise((ok) => {
  const s = createServer().listen(0, '127.0.0.1', () => {
    const { port } = s.address();
    s.close(() => ok(port));
  });
});

let failed = 0;
const check = (what, got, want) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`}`);
};

async function serve(name, cmd, args, opts, body) {
  const child = spawn(cmd, args, { stdio: ['ignore', 'pipe', 'pipe'], ...opts });
  let log = '';
  child.stdout.on('data', (d) => { log += d; });
  child.stderr.on('data', (d) => { log += d; });
  try {
    const until = Date.now() + 90_000;
    for (;;) {
      try {
        await fetch(opts.base);
        break;
      } catch {
        if (Date.now() > until || child.exitCode !== null) throw new Error(`${name} didn't start:\n${log}`);
        await new Promise((ok) => setTimeout(ok, 300));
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

/** A socket whose frames and close queue up, to be taken in order. */
function open(base, path) {
  const ws = new WebSocket(base.replace(/^http/, 'ws') + path);
  const got = [];
  let wake = null;
  const push = (x) => {
    got.push(x);
    if (wake) wake();
  };
  ws.onmessage = (e) => push(String(e.data));
  ws.onclose = (e) => push(`close ${e.code} ${e.reason}`);
  const opened = new Promise((ok, no) => {
    ws.onopen = ok;
    ws.onerror = () => no(new Error(`${path}: no WebSocket`));
  });
  return {
    opened,
    send: (x) => ws.send(typeof x === 'string' ? x : JSON.stringify(x)),
    close: () => ws.close(),
    async next(ms = 5000) {
      const until = Date.now() + ms;
      while (!got.length) {
        const left = until - Date.now();
        if (left <= 0) return 'nothing';
        await new Promise((ok) => {
          wake = ok;
          setTimeout(ok, left);
        });
        wake = null;
      }
      return got.shift();
    },
  };
}

/** The status a WebSocket handshake gets (101 when it is taken). */
const handshake = (base, path) => new Promise((ok, no) => {
  const u = new URL(base);
  const req = httpRequest({
    host: u.hostname,
    port: u.port,
    path,
    headers: { connection: 'Upgrade', upgrade: 'websocket', 'sec-websocket-version': '13', 'sec-websocket-key': 'dGhlIHNhbXBsZSBub25jZQ==' },
  });
  req.on('upgrade', (res, socket) => {
    socket.destroy();
    ok(res.statusCode);
  });
  req.on('response', (res) => {
    res.resume();
    ok(res.statusCode);
  });
  req.on('error', no);
  req.end();
});

const json = (t) => {
  try {
    return JSON.parse(t);
  } catch {
    return t;
  }
};

async function checks(base) {
  check('plain HTTP beside', await (await fetch(base + '/')).text(), 'a chat actor at /c/<key>');
  const a = open(base, '/c/room?name=ann');
  await a.opened;
  check('open: hi', json(await a.next()), { type: 'hi', you: 1, key: 'room', q: { name: 'ann' }, joined: 1 });
  const b = open(base, '/c/room');
  await b.opened;
  check('second socket', json(await b.next()), { type: 'hi', you: 2, key: 'room', q: {}, joined: 2 });
  b.send({ type: 'say', text: 'hello' });
  check('say goes to the others', json(await a.next()), { type: 'say', text: 'hello' });
  b.send({ type: 'say', text: 'x'.repeat(60) });
  check('a message outside its schema is refused', json(await b.next()).type, 'error');
  b.send({ type: 'nope' });
  check('an unknown type is refused', json(await b.next()).type, 'error');
  b.send('{type: "say", text: "yaml"}');
  check('the socket stays, KYAML is read', json(await a.next()), '{type: "say", text: "yaml"}');
  b.send({ type: 'replay', from: 2 });
  // Each open logged one (at 1), two (at 2) and note (no at).
  check('replay from 2', [await b.next(), await b.next(), await b.next(), await b.next()], ['two', 'note', 'two', 'note']);
  a.send({ type: 'alarm' });
  check('alarm', [await a.next(), await b.next()], ['ding', 'ding']);
  const o = open(base, '/c/');
  await o.opened;
  check('the index key', json(await o.next()).key, 'lobby');
  a.send({ type: 'tell', key: 'lobby', text: 'psst' });
  check('tell another actor', json(await o.next()), { told: 'psst', from: 'room' });
  const c = open(base, '/c/room');
  await c.opened;
  check('third socket', json(await c.next()).you, 3);
  check('a fourth is refused (sockets: 3)', await handshake(base, '/c/room'), 503);
  c.send({ type: 'kick' });
  check('close with an app code', await c.next(), 'close 4000 bye');
  b.send('x'.repeat(201));
  const big = [await b.next(), await b.next()];
  check('over message-bytes: error, then 1009', [json(big[0]).type, big[1].split(' ')[1]], ['error', '1009']);
  a.send({ type: 'boom' });
  a.send({ type: 'say', text: 'after' });
  const d = open(base, '/c/room');
  await d.opened;
  check('an error in the reducer keeps the actor', json(await d.next()).joined, 4);
  for (const s of [a, d, o]) s.close();
  await new Promise((ok) => setTimeout(ok, 500));
  const e = open(base, '/c/room');
  await e.opened;
  check('once nil with no sockets, the actor ends: a new one starts', json(await e.next()), { type: 'hi', you: 1, key: 'room', q: {}, joined: 1 });
  e.close();
}

const state = mkdtempSync(join(tmpdir(), 'gay-actors-e2e-'));
try {
  const port = await freePort();
  await serve('gay-server', gayServer, ['run', appDir, '--port', String(port), '--db', join(state, 'e2e.sqlite')], { base: `http://127.0.0.1:${port}` }, checks);
  const wrangler = findWrangler();
  if (!wrangler) {
    skip('wrangler', 'the Worker: no wrangler (WRANGLER=path, or on PATH)');
  } else {
    const dist = join(state, 'dist');
    execFileSync(gayServer, ['build', appDir, '--target', 'workers', '--out', dist], { stdio: 'inherit' });
    const wport = await freePort();
    const args = ['dev', '--port', String(wport), '--ip', '127.0.0.1', '--persist-to', join(state, 'wrangler'), '--show-interactive-dev-session=false'];
    await serve('Worker (wrangler dev)', wrangler, args, { cwd: dist, base: `http://127.0.0.1:${wport}`, env: { ...process.env, CI: '1', WRANGLER_SEND_METRICS: 'false' } }, checks);
  }
} finally {
  rmSync(state, { recursive: true, force: true });
}
console.log(failed ? `${failed} failed` : 'all passed');
process.exit(failed ? 1 : 0);
