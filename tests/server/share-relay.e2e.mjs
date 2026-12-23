// The share package's relay (plugins/share/server, on
// examples/server/share-relay) against a fake Discord and GitHub, on gay-server and as a
// Cloudflare Worker under `wrangler dev`: files are checked, seen only once
// their report is sent, and nothing is posted twice. The game's half has its
// own tests (plugins/share/tests).
//
//   node tests/server/share-relay.e2e.mjs
//
// GAY_SERVER (default target/release/gay-server) runs the native one; the
// Worker needs wrangler (WRANGLER=path, or on PATH) and is skipped without it.
import { spawn, execFileSync } from 'node:child_process';
import { existsSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { createServer as httpServer } from 'node:http';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { gzipSync } from 'node:zlib';
import { skip } from '../../web/test-skip.mjs';

const root = fileURLToPath(new URL('../..', import.meta.url));
const appDir = join(root, 'examples/server/share-relay');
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
const sleep = (ms) => new Promise((ok) => setTimeout(ok, ms));

let failed = 0;
const check = (what, got, want) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`}`);
};

// ---- a fake Discord and GitHub: it keeps the messages, and answers what `next` says first

let posts = [];
let next = [];
const discord = httpServer((req, res) => {
  const body = [];
  req.on('data', (d) => body.push(d));
  req.on('end', async () => {
    const issue = req.url.startsWith('/repos/');
    const [status, answer] = next.shift() ?? (issue ? [201, { html_url: 'https://github.com/ann/game/issues/7' }] : [200, { id: String(100 + posts.length), channel_id: '7' }]);
    const sent = new Response(Buffer.concat(body), { headers: { 'content-type': req.headers['content-type'] } });
    let post;
    if (req.headers['content-type'].startsWith('multipart/')) {
      const form = await sent.formData();
      post = { ...JSON.parse(form.get('payload_json')), files: [] };
      for (const [k, f] of form) if (typeof f !== 'string') post.files.push([k, f.name, f.type, Buffer.from(await f.arrayBuffer())]);
    } else {
      post = await sent.json();
    }
    if (status < 300) posts.push({ to: req.url, auth: req.headers.authorization, ...post });
    res.writeHead(status, { 'content-type': 'application/json' });
    res.end(JSON.stringify(answer));
  });
});

// ---- a player's side

const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==', 'base64');
const FILES = {
  'screen.png': { bytes: PNG },
  'log.txt': { bytes: Buffer.from('hello'), private: true },
  'run.jsonl.gz': { bytes: gzipSync('{}\n'), private: true },
};

const player = (app) => {
  const post = async (path, body) => {
    const r = await fetch(`${app}${path}`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body ?? {}) });
    return [r.status, await r.json()];
  };
  const p = {
    begin: (files, more) => post('/share', { kind: 'report', game: 'Ledge', version: '1.2', title: 'Fell', files: Object.entries(files).map(([name, f]) => ({ name, size: f.bytes.length, private: f.private })), ...more }),
    put: async (id, name, bytes) => {
      const r = await fetch(`${app}/share/${id}/files/${name}`, { method: 'PUT', headers: { 'content-type': 'application/octet-stream' }, body: bytes });
      return [r.status, await r.json()];
    },
    finish: (id) => post(`/share/${id}/finish`),
    send: async (files, more) => {
      const [, { id }] = await p.begin(files, more);
      for (const [name, f] of Object.entries(files)) await p.put(id, name, f.bytes);
      return id;
    },
  };
  return p;
};
const links = (text) => text.match(/http:\/\/[^\s>)]+/g) ?? [];

// Only the team's channel is set: everything of a report goes there.
async function toTheTeam(app, where) {
  const ok = (what, got, want) => check(`${where}: ${what}`, got, want);
  const p = player(app);
  posts = [];
  const about = 'see https://evil.example/x and discord.gg/abc @everyone';
  const [status, begun] = await p.begin(FILES, { about, nick: 'Ann', engine: '0.7.0', context: { level: 3 } });
  const id = begun.id;
  ok('a report is taken, its files come here', [status, begun.files], [201, Object.keys(FILES).map((name) => ({ name }))]);
  ok('not a picture', await p.put(id, 'screen.png', Buffer.alloc(PNG.length)), [400, { error: 'screen.png is not what its name says' }]);
  ok('another size', (await p.put(id, 'log.txt', Buffer.from('hello, all')))[0], 400);
  ok('a file it did not name', (await p.put(id, 'other.txt', Buffer.from('x')))[0], 404);
  await p.put(id, 'screen.png', PNG);
  ok('not all there yet', await p.finish(id), [409, { error: 'log.txt has not arrived', missing: true }]);
  ok('nothing said so far', posts, []);
  await p.put(id, 'log.txt', FILES['log.txt'].bytes);
  ok('the last file', await p.put(id, 'run.jsonl.gz', FILES['run.jsonl.gz'].bytes), [201, { ok: true }]);

  next = [[500, { message: 'down' }]];
  ok('Discord is down', await p.finish(id), [502, { error: 'Discord did not take the message (500)' }]);
  const both = await Promise.all([p.finish(id), p.finish(id)]);
  ok('sent once by two at once', [posts.length, both.some(([s]) => s === 200)], [1, true]);
  ok('asked again, the same answer', [await p.finish(id), posts.length], [[200, { ok: true, url: null }], 1]);
  ok('too late for a file', (await p.put(id, 'log.txt', FILES['log.txt'].bytes))[0], 409);
  const m = posts[0];
  ok('to the team, calling nobody', [m.to, m.allowed_mentions], ['/team?wait=true', { parse: [] }]);
  ok('the words, without links', m.content.split('\n').slice(0, 5), ['**Fell**', 'see [link] and [link] @everyone', '— Ann', 'Ledge 1.2 · level: 3', 'GAY Engine 0.7.0']);
  const [screen, log, run] = links(m.content);
  const got = await fetch(screen);
  ok('the picture behind its link', [got.headers.get('content-type'), Buffer.from(await got.arrayBuffer()).equals(PNG), got.headers.get('x-content-type-options')], ['image/png', true, 'nosniff']);
  ok('the log', await (await fetch(log)).text(), 'hello');
  ok("the picture's key does not open the log", (await fetch(log.replace(/shared\/\w+/, screen.match(/shared\/\w+/)[0]))).status, 404);
  ok('the recording', (await fetch(run)).headers.get('content-type'), 'application/gzip');

  const [, open] = await p.begin({ 'log.txt': FILES['log.txt'] });
  await p.put(open.id, 'log.txt', FILES['log.txt'].bytes);
  // A long text gives way to the links.
  const long = await p.send({ 'screen.png': FILES['screen.png'] }, { about: 'a '.repeat(3000), context: Object.fromEntries(Array.from({ length: 12 }, (_, i) => [`k${i}`, 'v'.repeat(300)])) });
  await p.finish(long);
  ok('a long one still fits, with its link', [posts[1].content.length <= 2000, links(posts[1].content).length], [true, 1]);
  let last;
  for (let i = 0; i < 12 && last !== 429; i++) [last] = await p.begin({});
  ok('too many from one address', last, 429);
  for (let i = 0; i < 40 && last !== 404; i++) [last] = await p.finish('nope');
  for (let i = 0; i < 40 && last !== 429; i++) [last] = await p.finish('nope');
  ok('too many tries to end one', last, 429);
}

// A forum for everyone and a channel for the team, with the files in the
// messages, and an issue.
async function toAll(app, where) {
  const ok = (what, got, want) => check(`${where}: ${what}`, got, want);
  const p = player(app);
  posts = [];
  const id = await p.send(FILES, { about: 'It fell.\n``` @ann #12', nick: 'Bo' });
  next = [[200, { id: '5', channel_id: '6' }], [429, { retry_after: 0.2 }], [404, { message: 'Unknown Webhook' }], [403, { message: 'Resource not accessible' }]];
  ok('the second message fails', await p.finish(id), [502, { error: 'Discord did not take the message (404)' }]);
  const names = (m) => (m.files ?? []).map(([k, name, type]) => [k, name, type.split(';')[0]]);
  ok('the first is there, with the private files', [posts.length, posts[0].to, names(posts[0])], [1, '/team?wait=true', [['files[0]', 'log.txt', 'text/plain'], ['files[1]', 'run.jsonl.gz', 'application/gzip']]]);
  ok('whole', posts[0].files.every(([, name, , bytes]) => bytes.equals(FILES[name].bytes)), true);
  next = [[429, { retry_after: 0.2 }], undefined, [403, { message: 'Resource not accessible' }]];
  ok('GitHub refuses', await p.finish(id), [502, { error: 'GitHub did not take the issue (403)' }]);
  ok('sent, with a link', await p.finish(id), [200, { ok: true, url: 'https://discord.com/channels/42/7/101' }]);
  ok('each only once', posts.map((m) => m.to), ['/team?wait=true', '/forum?a=1&wait=true', '/repos/ann/game/issues']);
  const [, m, issue] = posts;
  ok('a post of its own that points to the first', [m.thread_name, names(m), m.content.includes('https://discord.com/channels/42/6/5')], ['Fell', [['files[0]', 'screen.png', 'image/png']], true]);
  ok('and names no private file', /log\.txt|run\.jsonl/.test(m.content), false);
  ok('the issue', [issue.auth, issue.title, issue.labels], ['Bearer ghp_x', 'Fell', ['bug', 'player']]);
  const picture = links(issue.body)[0].replace(')', '');
  const fence = '```';
  ok('its words call nobody, its private files stay private', issue.body, [`${fence}text\nIt fell.\n''' @ann #12\n— Bo\n${fence}`, `${fence}text\nLedge 1.2\n${fence}`, `![screen.png](${picture})`, 'Files only the team sees (2) are not here.'].join('\n\n'));
  ok('its picture', (await fetch(picture)).status, 200);

  const clip = await p.send({ 'clip.mp4': { bytes: Buffer.from('....ftypisom') } }, { kind: 'clip', title: '' });
  next = [[413, { message: 'Request entity too large' }]];
  await p.finish(clip);
  ok('a clip has no channel of its own here, and is too big for Discord: a link for the team, no issue', [posts.length, posts[3].to, links(posts[3].content).length], [4, '/team?wait=true', 1]);
  await (await fetch(`${app}/__scheduled?cron=20+*+*+*+*`)).text();
  ok('kept for KEEP_DAYS, then gone', (await fetch(picture)).status, 404);
}

// With a bucket's keys, a file gets a signed address of its own.
async function toABucket(app, where) {
  const [, begun] = await player(app).begin({ 'clip.mp4': { bytes: Buffer.alloc(50_000_000) } }, { kind: 'clip' });
  const f = begun.files[0];
  check(`${where}: a signed address`, [new URL(f.url).host, /^\/files\/share\/\w+\/clip\.mp4$/.test(new URL(f.url).pathname), f.headers['content-type']], ['acc.r2.cloudflarestorage.com', true, 'video/mp4']);
}

// ---- both targets

async function start(name, cmd, args, opts) {
  const child = spawn(cmd, args, { stdio: ['ignore', 'pipe', 'pipe'], ...opts });
  let log = '';
  child.stdout.on('data', (d) => { log += d; });
  child.stderr.on('data', (d) => { log += d; });
  const until = Date.now() + 90_000;
  for (;;) {
    try {
      await fetch(`${opts.base}/health`);
      break;
    } catch {
      if (child.exitCode !== null || Date.now() > until) throw new Error(`${name} didn't start:\n${log}`);
      await sleep(200);
    }
  }
  return { stop: () => new Promise((ok) => { child.on('exit', ok); child.kill('SIGTERM'); }), log: () => log };
}

const state = mkdtempSync(join(tmpdir(), 'share-relay-e2e-'));
await new Promise((ok) => discord.listen(0, '127.0.0.1', ok));
const fakeHost = `127.0.0.1:${discord.address().port}`;
const none = { SHARE_OFF: '', KEEP_DAYS: '', DISCORD_CLIPS: '', DISCORD_REPORTS: '', DISCORD_FORUM: '', DISCORD_GUILD: '', DISCORD_ATTACH_MB: '0', GITHUB_REPO: '', GITHUB_TOKEN: '', GITHUB_LABELS: '', GITHUB_PRIVATE: '', GITHUB_API: '', R2_ACCOUNT: '', R2_BUCKET: '', R2_KEY_ID: '', R2_SECRET: '' };
const team = { ...none, DISCORD_HOST: fakeHost, DISCORD_PRIVATE: `http://${fakeHost}/team` };
const ways = [
  [toTheTeam, team],
  [toAll, { ...team, DISCORD_ATTACH_MB: '', GITHUB_REPO: 'ann/game', GITHUB_TOKEN: 'ghp_x', GITHUB_LABELS: 'bug,player', GITHUB_API: `http://${fakeHost}`, DISCORD_REPORTS: `http://${fakeHost}/forum?a=1`, DISCORD_FORUM: '1', DISCORD_GUILD: '42', KEEP_DAYS: '0' }],
  [toABucket, { ...team, R2_ACCOUNT: 'acc', R2_BUCKET: 'files', R2_KEY_ID: 'k', R2_SECRET: 's' }],
];
const run = async (name, cmd, args, opts, checks) => {
  const s = await start(name, cmd, args, opts);
  try {
    await checks(opts.base, name);
  } finally {
    await s.stop();
    if (failed) console.log(s.log().slice(-4000));
  }
};
try {
  for (const [checks, env] of ways) {
    const port = await freePort();
    const base = `http://127.0.0.1:${port}`;
    await run('gay-server', gayServer, ['run', appDir, '--port', String(port), '--db', join(state, `${port}`, 'app.sqlite'), '--test-scheduled', '--fetch-also', fakeHost], { base, env: { ...process.env, ...env, SHARE_URL: base } }, checks);
  }
  const wrangler = findWrangler();
  if (!wrangler) {
    skip('wrangler', 'the Worker (no wrangler on PATH or in WRANGLER)');
  } else {
    const dist = join(state, 'dist');
    execFileSync(gayServer, ['build', appDir, '--target', 'workers', '--out', dist], { stdio: 'inherit' });
    for (const [checks, env] of ways) {
      const port = await freePort();
      const base = `http://127.0.0.1:${port}`;
      writeFileSync(join(dist, '.dev.vars'), Object.entries({ ...env, SHARE_URL: base, GAY_FETCH_ALSO: fakeHost }).map(([k, v]) => `${k}='${v}'\n`).join(''));
      await run('Worker', wrangler, ['dev', '--port', String(port), '--ip', '127.0.0.1', '--test-scheduled', '--persist-to', join(state, `wr-${port}`), '--show-interactive-dev-session=false'], { base, cwd: dist, env: { ...process.env, CI: '1', WRANGLER_SEND_METRICS: 'false' } }, checks);
    }
  }
} finally {
  discord.close();
  rmSync(state, { recursive: true, force: true });
}
console.log(failed ? `\n${failed} failed` : '\nall passed');
process.exit(failed ? 1 : 0);
