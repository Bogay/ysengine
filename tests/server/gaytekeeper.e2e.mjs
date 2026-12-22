// GAYtekeeper (examples/server/gaytekeeper), the merge queue, against a fake
// GitHub: pull requests are queued by signed webhooks, tested one at a time
// on top of main, and merged, dropped or tested again as GitHub answers. On
// gay-server and as a Cloudflare Worker under `wrangler dev`, each with a
// token (GH_TOKEN) and as a GitHub App (an RS256 token traded for one).
//
//   node tests/server/gaytekeeper.e2e.mjs
//
// GAY_SERVER (default target/release/gay-server) runs the native one; the
// Worker needs wrangler (WRANGLER=path, or on PATH) and is skipped without it.
import { spawn, execFileSync } from 'node:child_process';
import { createHash, createHmac, createVerify, generateKeyPairSync } from 'node:crypto';
import { existsSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { createServer as httpServer } from 'node:http';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { skip } from '../../web/test-skip.mjs';

const root = fileURLToPath(new URL('../..', import.meta.url));
const appDir = join(root, 'examples/server/gaytekeeper');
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

const SECRET = 'webhook-secret';
const REPO = 'ann/game';
const { publicKey, privateKey } = generateKeyPairSync('rsa', { modulusLength: 2048 });
const PEM = privateKey.export({ type: 'pkcs1', format: 'pem' });

// ---- a fake GitHub: one repository whose files are a map, so a merge is
// real enough to conflict, and main holds only what was merged

class GitHub {
  constructor() {
    this.commits = {};
    this.trees = {};
    this.runs = {};
    this.refs = { main: this.commit({ 'a.txt': '1' }, []) };
    this.pulls = {};
    this.log = [];
    this.comments = [];
    this.trades = 0;
    this.down = false;
  }

  sha(x) { return createHash('sha1').update(JSON.stringify([x, Object.keys(this.commits).length])).digest('hex'); }

  commit(files, parents, message = '') {
    const tree = createHash('sha1').update(JSON.stringify(Object.entries(files).sort())).digest('hex');
    this.trees[tree] = files;
    const sha = this.sha([tree, parents, message]);
    this.commits[sha] = { tree, parents };
    return sha;
  }

  files(ref) { return this.trees[this.commits[this.refs[ref] ?? ref].tree]; }

  // A pull request that sets some files, from main as it is now.
  open(n, files) {
    const from = this.refs.main;
    const sha = this.commit({ ...this.files(from), ...files }, [from]);
    this.pulls[n] = { number: n, state: 'open', merged: false, draft: false, labels: [], head: { sha }, base: { ref: 'main' }, from };
    return this.pulls[n];
  }

  // The files of main with a pull request's changes, or null when both changed one.
  merged(onto, sha) {
    const pull = Object.values(this.pulls).find((p) => p.head.sha === sha);
    const was = this.files(pull.from);
    const now = this.files(onto);
    const theirs = this.files(sha);
    const changed = Object.keys(theirs).filter((f) => theirs[f] !== was[f]);
    if (changed.some((f) => now[f] !== was[f] && now[f] !== theirs[f])) return null;
    return { ...now, ...Object.fromEntries(changed.map((f) => [f, theirs[f]])) };
  }

  answer(method, path, query, body) {
    const ref = path.match(/^\/git\/refs?\/heads\/(.+)$/)?.[1];
    if (method === 'GET' && ref) return this.refs[ref] ? [200, { object: { sha: this.refs[ref] } }] : [404, { message: 'Not Found' }];
    if (method === 'DELETE' && ref) {
      if (!this.refs[ref]) return [422, { message: 'Reference does not exist' }];
      delete this.refs[ref];
      return [204];
    }
    if (method === 'POST' && path === '/git/refs') {
      const name = body.ref.replace('refs/heads/', '');
      if (this.refs[name]) return [422, { message: 'Reference already exists' }];
      if (!this.commits[body.sha]) return [422, { message: 'Object does not exist' }];
      this.refs[name] = body.sha;
      return [201, { object: { sha: body.sha } }];
    }
    if (method === 'POST' && path === '/merges') {
      const files = this.merged(body.base, body.head);
      if (!files) return [409, { message: 'Merge conflict' }];
      if (JSON.stringify(files) === JSON.stringify(this.files(body.base))) return [204];
      const sha = this.commit(files, [this.refs[body.base], body.head]);
      this.refs[body.base] = sha;
      return [201, { sha, commit: { tree: { sha: this.commits[sha].tree } } }];
    }
    if (method === 'POST' && path === '/git/commits') return [201, { sha: this.commit(this.trees[body.tree], body.parents, body.message) }];
    const runs = path.match(/^\/commits\/(\w+)\/check-runs$/);
    if (method === 'GET' && runs) return [200, { check_runs: (this.runs[runs[1]] || []).filter((r) => r.name === query.get('check_name')) }];
    const [, n, rest] = path.match(/^\/(?:pulls|issues)\/(\d+)(.*)$/) || [];
    const pull = this.pulls[n];
    if (!pull) return [404, { message: 'Not Found' }];
    if (method === 'GET' && !rest) return [200, pull];
    if (method === 'PUT' && rest === '/merge') {
      if (body.sha !== pull.head.sha) return [409, { message: 'Head branch was modified' }];
      const files = this.merged('main', pull.head.sha);
      if (!files || pull.refuse) return [405, { message: 'Pull Request is not mergeable' }];
      this.refs.main = this.commit(files, [this.refs.main]);
      Object.assign(pull, { state: 'closed', merged: true, method: body.merge_method });
      return [200, { merged: true }];
    }
    if (method === 'POST' && rest === '/comments') return this.comments.push([+n, body.body]) && [201, {}];
    if (method === 'DELETE' && rest.startsWith('/labels/')) {
      pull.labels = pull.labels.filter((l) => l.name !== decodeURIComponent(rest.slice(8)));
      return [200, pull.labels];
    }
    return [404, { message: 'Not Found' }];
  }

  // CI: the branch a pull request is tested on got its result.
  ci(n, conclusion, name = 'check') {
    const sha = this.refs[`mq/pr-${n}`];
    const runs = (this.runs[sha] ||= []);
    runs.push({ name, status: conclusion ? 'completed' : 'in_progress', conclusion, html_url: `https://ci.example/${name}` });
  }

  branches() { return Object.keys(this.refs).sort(); }
}

let hub;
let appOk = true;
const fake = httpServer((req, res) => {
  let text = '';
  req.on('data', (d) => { text += d; });
  req.on('end', () => {
    const send = (status, body) => {
      res.writeHead(status, { 'content-type': 'application/json' });
      res.end(body ? JSON.stringify(body) : undefined);
    };
    const url = new URL(req.url, 'http://x');
    const token = (req.headers.authorization || '').replace('Bearer ', '');
    const body = text ? JSON.parse(text) : null;
    if (req.method === 'POST' && url.pathname === '/app/installations/77/access_tokens') {
      const [head, claims, sig] = token.split('.');
      const c = JSON.parse(Buffer.from(claims || 'e30', 'base64url'));
      const now = Date.now() / 1000;
      appOk = c.iss === '4242' && c.iat <= now && c.exp > now && c.exp <= now + 600
        && createVerify('RSA-SHA256').update(`${head}.${claims}`).verify(publicKey, sig || '', 'base64url');
      hub.trades++;
      return appOk ? send(201, { token: 'ghs_app' }) : send(401, { message: 'A JSON web token could not be decoded' });
    }
    if (!['ghp_ann', 'ghs_app'].includes(token)) return send(401, { message: 'Bad credentials' });
    if (hub.down) return send(502, { message: 'Server Error' });
    const path = url.pathname.replace(`/repos/${REPO}`, '');
    hub.log.push(`${req.method} ${path}`);
    return send(...hub.answer(req.method, path, url.searchParams, body));
  });
});

// ---- the app, as GitHub and cron see it

async function hook(base, payload, { secret = SECRET, event = 'pull_request', repo = REPO } = {}) {
  // Spaces a parser would lose: the signature is over the text as sent.
  const body = JSON.stringify({ ...payload, repository: { full_name: repo } }, null, 3);
  const sign = createHmac('sha256', secret).update(body).digest('hex');
  const r = await fetch(`${base}/webhook`, {
    method: 'POST', body, headers: { 'content-type': 'application/json', 'x-github-event': event, 'x-hub-signature-256': `sha256=${sign}` },
  });
  return [r.status, await r.text()];
}

const label = async (base, n) => {
  const pull = hub.pulls[n];
  pull.labels.push({ name: 'merge-queue' });
  return hook(base, { action: 'labeled', label: { name: 'merge-queue' }, pull_request: pull });
};

// One minute's run. `wrangler dev` answers before the run ends, so wait for
// the line each run logs.
let output = () => '';
const tick = async (base) => {
  const runs = () => output().split('[main.ys]').length;
  const before = runs();
  const r = await fetch(`${base}/__scheduled?cron=${encodeURIComponent('* * * * *').replaceAll('%20', '+')}`);
  await r.text();
  if (!r.ok) check('a run ends well', r.status, 200);
  for (let i = 0; i < 100 && runs() === before; i++) await sleep(50);
  if (runs() === before) check('a run says how it went', 'nothing in 5 s', 'a line');
};

const text = async (base) => (await (await fetch(base)).text()).replace(/<style>.*?<\/style>/s, '').replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' ').trim();

async function checks(base, where) {
  hub = new GitHub();
  const ok = (what, got, want) => check(`${where}: ${what}`, got, want);

  // The webhook lets in only what GitHub signed, for this repository.
  const one = hub.open(1, { 'b.txt': 'one' });
  const labeled = { action: 'labeled', label: { name: 'merge-queue' }, pull_request: one };
  ok('a wrong signature', await hook(base, labeled, { secret: 'guess' }), [401, 'bad signature']);
  ok('another repository', await hook(base, labeled, { repo: 'eve/game' }), [403, 'another repository']);
  ok('a ping', await hook(base, {}, { event: 'ping' }), [200, 'nothing to do']);
  ok('another label', await hook(base, { ...labeled, label: { name: 'bug' } }), [200, 'nothing to do']);
  await tick(base);
  ok('an empty queue asks GitHub nothing', hub.log, []);

  // Two wait; the first is tested on a commit with one parent, main.
  hub.open(2, { 'c.txt': 'two' });
  ok('a label queues', await label(base, 1), [200, 'queued']);
  await label(base, 2);
  await tick(base);
  ok('one test branch, no scratch left', hub.branches(), ['main', 'mq/pr-1']);
  ok('the test commit is the squash on main', [hub.commits[hub.refs['mq/pr-1']].parents, hub.files('mq/pr-1')], [[hub.refs.main], { 'a.txt': '1', 'b.txt': 'one' }]);
  ok('the page', await text(base), 'GAYtekeeper GAYtekeeper In the queue #1 testing #2 waiting Done');
  await tick(base);
  hub.ci(1, null);
  await tick(base);
  ok('it waits for CI', [one.state, hub.branches()], ['open', ['main', 'mq/pr-1']]);
  hub.runs[hub.refs['mq/pr-1']] = [];
  hub.ci(1, 'success');
  const tested = hub.files('mq/pr-1');
  await tick(base);
  ok('green: squashed into main', [one.merged, one.method, hub.files('main')], [true, 'squash', tested]);
  ok('the next is tested at once, with the first in it', [hub.branches(), hub.files('mq/pr-2')], [['main', 'mq/pr-2'], { 'a.txt': '1', 'b.txt': 'one', 'c.txt': 'two' }]);

  // Main moved during the test: test again on the new one.
  hub.ci(2, 'success');
  hub.refs.main = hub.commit({ ...hub.files('main'), 'd.txt': 'by hand' }, [hub.refs.main]);
  await tick(base);
  ok('main moved: not merged, tested again', [hub.pulls[2].merged, hub.commits[hub.refs['mq/pr-2']].parents[0] === hub.refs.main], [false, true]);
  hub.ci(2, 'success');
  await tick(base);
  ok('then merged', [hub.pulls[2].merged, hub.branches()], [true, ['main']]);

  // Red: out of the queue, with why; the one behind it goes on.
  hub.open(3, { 'a.txt': 'three' });
  hub.open(4, { 'a.txt': 'four' });
  hub.open(5, { 'a.txt': 'five' });
  await label(base, 3);
  await label(base, 4);
  await label(base, 5);
  await tick(base);
  hub.ci(3, 'failure');
  await tick(base);
  ok('red: dropped with a comment, label off', [hub.pulls[3].merged, hub.pulls[3].labels, hub.comments.length, hub.comments[0][0], /check `check` failed, see https:\/\/ci\.example\/check/.test(hub.comments[0][1])], [false, [], 1, 3, true]);
  ok('the next one is up', hub.branches(), ['main', 'mq/pr-4']);
  hub.ci(4, 'success');
  await tick(base);
  ok('a conflict with it is dropped', [hub.pulls[4].merged, hub.comments[1][0], /conflicts with main/.test(hub.comments[1][1]), hub.branches()], [true, 5, true, ['main']]);

  // Commits pushed after the label are never merged, even when they come during the test.
  hub.open(6, { 'f.txt': 'six' });
  await label(base, 6);
  await tick(base);
  hub.ci(6, 'success');
  hub.pulls[6].head = { sha: hub.commit({ 'f.txt': 'evil' }, [hub.refs.main]) };
  await tick(base);
  ok('a push after the label', [hub.pulls[6].merged, /new commits were pushed/.test(hub.comments[2]?.[1]), hub.branches()], [false, true, ['main']]);

  // The label taken off while waiting, and while testing.
  hub.open(7, { 'g.txt': 'seven' });
  hub.open(8, { 'h.txt': 'eight' });
  await label(base, 7);
  await label(base, 8);
  await tick(base);
  for (const n of [7, 8]) {
    hub.pulls[n].labels = [];
    await hook(base, { action: 'unlabeled', label: { name: 'merge-queue' }, pull_request: hub.pulls[n] });
  }
  await tick(base);
  ok('unlabelled: both left, nothing said', [hub.pulls[7].merged, hub.pulls[8].merged, hub.comments.length, hub.branches()], [false, false, 3, ['main']]);

  // GitHub down for a while: the queue keeps its place.
  hub.open(9, { 'i.txt': 'nine' });
  await label(base, 9);
  hub.down = true;
  await tick(base);
  await tick(base);
  ok('GitHub is down', /#9 waiting reading the pull request failed \(502, Server Error\)/.test(await text(base)), true);
  hub.down = false;
  await tick(base);
  hub.ci(9, 'success');
  hub.pulls[9].refuse = true;
  await tick(base);
  await tick(base);
  ok('a refused merge is tried again', [hub.comments.length, /merging it failed \(405/.test(await text(base))], [3, true]);
  await tick(base);
  ok('a merge GitHub refuses', /refused the merge, "Pull Request is not mergeable"/.test(hub.comments[3]?.[1]), true);
  hub.pulls[9].refuse = false;
  await label(base, 9);
  await tick(base);
  hub.ci(9, 'success');
  // Two runs at the same minute: one has the queue.
  await Promise.all([tick(base), tick(base)]);
  await tick(base);
  ok('back with the label, merged once', [hub.pulls[9].merged, hub.log.filter((l) => l === 'PUT /pulls/9/merge').length], [true, 4]);
  ok('the page has what became of them', /Done #9 merged #9 dropped GitHub refused .* #8 left|Done #9 merged #9 dropped GitHub refused .* #7 left/.test(await text(base)), true);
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

const state = mkdtempSync(join(tmpdir(), 'gaytekeeper-e2e-'));
await new Promise((ok) => fake.listen(0, '127.0.0.1', ok));
const fakeHost = `127.0.0.1:${fake.address().port}`;
const common = { GITHUB_REPO: REPO, GITHUB_API: `http://${fakeHost}`, WEBHOOK_SECRET: SECRET };
const ways = {
  'a token': { ...common, GH_TOKEN: 'ghp_ann' },
  // GH_TOKEN emptied: the shell that runs this may have one of its own.
  'an app': { ...common, GH_TOKEN: '', GITHUB_APP_ID: '4242', GITHUB_INSTALLATION_ID: '77', GITHUB_APP_KEY: PEM.replaceAll('\n', '\\n') },
};
const app = (where, way) => check(`${where}: the app's token is asked for once`, [hub.trades, appOk], [way === 'an app' ? 1 : 0, true]);
try {
  for (const [way, env] of Object.entries(ways)) {
    const port = await freePort();
    const base = `http://127.0.0.1:${port}`;
    const where = `gay-server, ${way}`;
    const s = await start('gay-server', gayServer, ['run', appDir, '--port', String(port), '--db', join(state, `${port}.sqlite`), '--test-scheduled', '--fetch-also', fakeHost], { base, env: { ...process.env, ...env } });
    output = s.log;
    try {
      await checks(base, where);
      app(where, way);
    } finally {
      await s.stop();
      if (failed) console.log(s.log().slice(-4000));
    }
  }
  const wrangler = findWrangler();
  if (!wrangler) {
    skip('wrangler', 'the Worker (no wrangler on PATH or in WRANGLER)');
  } else {
    const dist = join(state, 'dist');
    execFileSync(gayServer, ['build', appDir, '--target', 'workers', '--out', dist], { stdio: 'inherit' });
    for (const [way, env] of Object.entries(ways)) {
      const port = await freePort();
      const base = `http://127.0.0.1:${port}`;
      const where = `Worker, ${way}`;
      writeFileSync(join(dist, '.dev.vars'), Object.entries({ ...env, GAY_FETCH_ALSO: fakeHost }).map(([k, v]) => `${k}='${v}'\n`).join(''));
      const s = await start('wrangler dev', wrangler, ['dev', '--port', String(port), '--ip', '127.0.0.1', '--test-scheduled', '--persist-to', join(state, `wr-${port}`), '--show-interactive-dev-session=false'], { base, cwd: dist, env: { ...process.env, CI: '1', WRANGLER_SEND_METRICS: 'false' } });
      output = s.log;
      try {
        await checks(base, where);
        app(where, way);
      } finally {
        await s.stop();
        if (failed) console.log(s.log().slice(-4000));
      }
    }
  }
} finally {
  fake.close();
  rmSync(state, { recursive: true, force: true });
}
console.log(failed ? `\n${failed} failed` : '\nall passed');
process.exit(failed ? 1 : 0);
