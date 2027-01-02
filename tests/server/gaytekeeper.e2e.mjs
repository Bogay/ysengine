// GAYtekeeper (apps/gaytekeeper), the merge queue, against a fake
// GitHub: comments from those who may write (r+, r-, retry, p=, try) queue pull
// requests, at once or after a release, which are tested one at a time on top of main, and merged, dropped or
// tested again as GitHub answers. On
// gay-server and as a Cloudflare Worker under `wrangler dev`, each with a
// token (GH_TOKEN) and as a GitHub App (an RS256 token traded for one).
//
//   node tests/server/gaytekeeper.e2e.mjs
//
// GAY_SERVER (default target/release/gay-server) runs the native one; the
// Worker needs wrangler (WRANGLER=path, or on PATH) and is skipped without it.
import { execFileSync } from 'node:child_process';
import { createHash, createHmac, createVerify, generateKeyPairSync } from 'node:crypto';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { createServer as httpServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { check, findGayServer, findWrangler, finish, freePort, root, sleep, start, wranglerDev, wranglerEnv } from './harness.mjs';

const appDir = join(root, 'apps/gaytekeeper');
const gayServer = findGayServer();

const SECRET = 'webhook-secret';
const REPO = 'ann/game';
// A second repository with a queue of its own, one with SHA-256 commits. GitHub spells it OTHER.
const OTHER = 'ann/tools';
const SERVED = `${REPO}, Ann/Tools`;
const { publicKey, privateKey } = generateKeyPairSync('rsa', { modulusLength: 2048 });
const PEM = privateKey.export({ type: 'pkcs1', format: 'pem' });

// ---- a fake GitHub: one repository whose files are a map, so a merge is
// real enough to conflict, and main holds only what was merged

class GitHub {
  constructor(hash = 'sha1') {
    this.hash = hash;
    this.commits = {};
    this.trees = {};
    this.runs = {};
    this.refs = { main: this.commit({ 'a.txt': '1' }, []) };
    this.pulls = {};
    this.releases = ['v0.7.0'];
    this.log = [];
    this.comments = [];
    this.reactions = [];
    this.meanwhile = {};
    this.levels = { ann: 'admin', bo: 'write', tri: 'read', eve: 'read' };
    this.trades = 0;
    this.down = false;
  }

  sha(x) { return createHash(this.hash).update(JSON.stringify([x, Object.keys(this.commits).length])).digest('hex'); }

  commit(files, parents, message = '') {
    const tree = createHash('sha1').update(JSON.stringify(Object.entries(files).sort())).digest('hex');
    this.trees[tree] = files;
    const sha = this.sha([tree, parents, message]);
    this.commits[sha] = { tree, parents, message, date: new Date(1.8e12 + 1000 * Object.keys(this.commits).length).toISOString() };
    return sha;
  }

  files(ref) { return this.trees[this.commits[this.refs[ref] ?? ref].tree]; }

  // A pull request that sets some files, from main as it is now.
  open(n, files) {
    const from = this.refs.main;
    const sha = this.commit({ ...this.files(from), ...files }, [from]);
    this.pulls[n] = { number: n, title: `Change ${n}`, state: 'open', merged: false, draft: false, review: null, head: { sha }, base: { ref: 'main' }, from };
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

  blob(sha, file) {
    const text = this.files(sha)[file];
    return text === undefined ? null : createHash('sha1').update(text).digest('hex');
  }

  // A pull request's files as GitHub lists them: a new one with an old one's text is that one renamed.
  changed({ from, head: { sha } }) {
    const [was, now] = [this.files(from), this.files(sha)];
    const names = [...new Set([...Object.keys(was), ...Object.keys(now)])].filter((f) => was[f] !== now[f]);
    const renamed = (f) => names.find((o) => now[o] === undefined && was[f] === undefined && was[o].split('\n')[0] === now[f]?.split('\n')[0]);
    return names.filter((f) => !names.some((o) => renamed(o) === f)).map((filename) => ({
      filename,
      status: renamed(filename) ? 'renamed' : now[filename] === undefined ? 'removed' : was[filename] === undefined ? 'added' : 'modified',
      previous_filename: renamed(filename),
      sha: this.blob(now[filename] === undefined ? from : sha, filename),
    }));
  }

  // The commits on a branch that changed a file since a time, that one included, the newest first.
  history(sha, file, since) {
    const found = [];
    for (let at = sha; at && this.commits[at].date >= since; [at] = this.commits[at].parents) {
      const [before] = this.commits[at].parents;
      if (!before || this.files(before)[file] !== this.files(at)[file]) found.push({ oid: at, message: this.commits[at].message });
    }
    return found;
  }

  // The fields of a repository a query asks for: just the ones the app knows.
  graph(query, vars) {
    if (query.includes('pullRequest(')) return { pullRequest: { reviewDecision: this.pulls[vars.number].review } };
    return Object.fromEntries([...query.matchAll(/(\w+): ?object\(expression: ?\$(\w+)\)/g)].map(([, name, v]) => {
      const [sha, file] = vars[v].split(/:(.*)/s);
      if (!file) return [name, { history: { nodes: this.history(sha, vars.path, vars.since) } }];
      const oid = this.blob(sha, file);
      const text = this.files(sha)[file];
      return [name, oid && { oid, text: text.includes('\0') ? null : text, isTruncated: text.length > 500000 }];
    }));
  }

  answer(method, path, query, body) {
    const parted = path.match(/^\/compare\/(\w+)\.\.\.(\w+)$/);
    if (method === 'GET' && parted) {
      if (query.get('page') !== '2') return [200, { files: 'x'.repeat(2 << 20) }];
      const pull = Object.values(this.pulls).find((p) => p.head.sha === parted[2]);
      return [200, { merge_base_commit: { sha: pull.from, commit: { committer: { date: this.commits[pull.from].date } } } }];
    }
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
    const who = path.match(/^\/collaborators\/(.+)\/permission$/)?.[1];
    if (method === 'GET' && who) return this.levels[who] ? [200, { permission: this.levels[who] }] : [404, { message: 'Not Found' }];
    const said = path.match(/^\/issues\/comments\/(\d+)\/reactions$/)?.[1];
    if (method === 'POST' && said) return this.reactions.push([+said, body.content]) && [201, {}];
    const tag = path.match(/^\/releases\/tags\/(.+)$/)?.[1];
    if (method === 'GET' && path === '/releases/latest') return [200, { tag_name: this.releases.at(-1) }];
    if (method === 'GET' && tag) return this.releases.includes(decodeURIComponent(tag)) ? [200, { tag_name: tag }] : [404, { message: 'Not Found' }];
    const [, n, rest] = path.match(/^\/(?:pulls|issues)\/(\d+)(.*)$/) || [];
    const pull = this.pulls[n];
    if (!pull) return [404, { message: 'Not Found' }];
    if (method === 'GET' && !rest) return [200, pull];
    if (method === 'GET' && rest === '/files') return [200, this.changed(pull)];
    if (method === 'PUT' && rest === '/merge') {
      if (body.sha !== pull.head.sha) return [409, { message: 'Head branch was modified' }];
      const files = this.merged('main', pull.head.sha);
      if (!files || pull.refuse) return [405, { message: 'Pull Request is not mergeable' }];
      this.refs.main = this.commit(files, [this.refs.main], `${pull.title} (#${n})`);
      Object.assign(pull, { state: 'closed', merged: true, method: body.merge_method });
      return [200, { merged: true }];
    }
    if (method === 'POST' && rest === '/comments') return this.comments.push([+n, body.body]) && [201, {}];
    return [404, { message: 'Not Found' }];
  }

  // CI: the branch a pull request is tested on got its result.
  ci(n, conclusion, name = 'check', branch = `mq/pr-${n}`) {
    const sha = this.refs[branch];
    const runs = (this.runs[sha] ||= []);
    runs.push({ name, status: conclusion ? 'completed' : 'in_progress', conclusion, html_url: `https://ci.example/${name}` });
  }

  branches() { return Object.keys(this.refs).sort(); }
}

let hub;
let hubs;
let appOk = true;
const fake = httpServer((req, res) => {
  let text = '';
  req.on('data', (d) => { text += d; });
  req.on('end', async () => {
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
    const [, name, path] = url.pathname.match(/^\/repos\/([^/]+\/[^/]+)(.*)$/) ?? [];
    const { owner, name: called } = body?.variables ?? {};
    const at = hubs[(name ?? `${owner}/${called}`).toLowerCase()];
    if (!at) return send(404, { message: 'Not Found' });
    if (at.down) return send(502, { message: 'Server Error' });
    if (url.pathname === '/graphql') {
      at.log.push('POST /graphql');
      if (at.mute) return send(200, { data: null, errors: [{ message: 'Something went wrong' }] });
      return send(200, { data: { repository: at.graph(body.query, body.variables) } });
    }
    at.log.push(`${req.method} ${path}`);
    // What happens elsewhere while GitHub is at this request.
    const meanwhile = at.meanwhile[`${req.method} ${path}`];
    delete at.meanwhile[`${req.method} ${path}`];
    if (meanwhile) await meanwhile();
    return send(...at.answer(req.method, path, url.searchParams, body));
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

// A comment on a pull request, and what came of it: the bot's answer or its reaction.
let comments = 100;
async function say(base, n, body, { who = 'ann', action = 'created', issue = { pull_request: {} }, repo = REPO } = {}) {
  const hub = hubs[repo.toLowerCase()];
  const id = ++comments;
  const [before, reacted] = [hub.comments.length, hub.reactions.length];
  const [status, text] = await hook(base, { action, issue: { number: n, ...issue }, comment: { id, body, user: { login: who } } }, { event: 'issue_comment', repo });
  const reaction = hub.reactions.slice(reacted).filter(([to]) => to === id).map(([, r]) => r);
  const answers = hub.comments.slice(before).filter(([to]) => to === n).map(([, t]) => t.replace('**GAYtekeeper:** ', ''));
  return [...answers, ...reaction][0] ?? (status === 200 ? text : `${status} ${text}`);
}

const push = (n, files = { 'evil.txt': 'evil' }) => {
  const pull = hub.pulls[n];
  pull.head = { sha: hub.commit({ ...hub.files(pull.head.sha), ...files }, [pull.head.sha]) };
  return pull;
};
const short = (n) => `\`${hub.pulls[n].head.sha.slice(0, 7)}\``;
const last = () => hub.comments.at(-1)?.[1] ?? '';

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

const html = async (base) => (await fetch(base)).text();
const text = async (base) => (await html(base)).replace(/<style>.*?<\/style>/s, '').replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' ').trim();

async function checks(base, where) {
  hub = new GitHub();
  const other = new GitHub('sha256');
  hubs = { [REPO]: hub, [OTHER]: other };
  const ok = (what, got, want) => check(`${where}: ${what}`, got, want);
  const nothing = 'nothing to do';

  // The webhook lets in only what GitHub signed, for this repository.
  const one = hub.open(1, { 'b.txt': 'one' });
  const event = { action: 'created', issue: { number: 1, pull_request: {} }, comment: { id: 1, body: 'gaytekeeper r+', user: { login: 'ann' } } };
  ok('a wrong signature', await hook(base, event, { secret: 'guess', event: 'issue_comment' }), [401, 'bad signature']);
  ok('another repository', await hook(base, event, { repo: 'eve/game', event: 'issue_comment' }), [403, 'another repository']);
  ok('a ping', await hook(base, {}, { event: 'ping' }), [200, nothing]);

  // What isn't a command asks GitHub nothing.
  for (const [what, body, opts] of [
    ['talk', 'I would gaytekeeper r+ this'],
    ['a quote', '> gaytekeeper r+\n\nWhy?'],
    ['a longer name', 'gaytekeepers r+'],
    ['an edited comment', 'gaytekeeper r+', { action: 'edited' }],
    ['a comment on an issue', 'gaytekeeper r+', { issue: {} }],
  ]) ok(what, await say(base, 1, body, opts), nothing);
  await tick(base);
  ok('an empty queue asks GitHub nothing', hub.log, []);

  // Only those who may write are heard.
  for (const who of ['eve', 'tri', 'stranger']) ok(`r+ from ${who}`, await say(base, 1, 'gaytekeeper r+', { who }), 'confused');
  ok('try from eve', await say(base, 1, 'gaytekeeper try', { who: 'eve' }), 'confused');
  await tick(base);
  ok('none of them queued it', hub.branches(), ['main']);

  // Two wait; the first is tested on a commit with one parent, main.
  hub.open(2, { 'c.txt': 'two' });
  ok('r+', await say(base, 1, 'Looks good!\r\n@GAYtekeeper: r+\r\n', { who: 'bo' }), `Approved ${short(1)} by bo, with 0 ahead of it in the queue.`);
  ok('r+ with the commit', await say(base, 2, `gaytekeeper r+ ${hub.pulls[2].head.sha.slice(0, 10)}`), `Approved ${short(2)} by ann, with 1 ahead of it in the queue.`);
  await tick(base);
  ok('one test branch, no scratch left', hub.branches(), ['main', 'mq/pr-1']);
  ok('the test commit is the squash on main', [hub.commits[hub.refs['mq/pr-1']].parents, hub.files('mq/pr-1')], [[hub.refs.main], { 'a.txt': '1', 'b.txt': 'one' }]);
  ok('the page', await text(base), 'GAYtekeeper GAYtekeeper ann/game In the queue testing for under a minute #1 Change 1 by bo · CI waiting #2 Change 2 by ann Done Nothing yet. Ann/Tools In the queue Nothing is waiting. Done Nothing yet.');
  const queue = await (await fetch(`${base}/queue.json`)).json();
  ok('the same for programs', queue.repos.map((r) => [r.repo, r.queue.map((q) => [q.pr, q.state, q.title, q.url]), r.done]), [
    [REPO, [[1, 'testing', 'Change 1', `https://github.com/${REPO}/pull/1`], [2, 'waiting', 'Change 2', `https://github.com/${REPO}/pull/2`]], []],
    ['Ann/Tools', [], []]]);
  ok('it tells only what the page does', Object.keys(queue.repos[0].queue[0]).sort(), ['added', 'ci', 'kind', 'note', 'pr', 'priority', 'started', 'state', 'title', 'url', 'wait_for', 'who']);
  ok('CI is the test commit until its check is there', (await html(base)).includes(`href="https://github.com/${REPO}/commit/${hub.refs['mq/pr-1']}"`), true);
  await tick(base);
  hub.ci(1, null);
  one.title = '<img src=x onerror=alert(1)> & "one"';
  await tick(base);
  const shown = await html(base);
  ok('then the check, and a new title, as text', [shown.includes('href="https://ci.example/check"'), shown.includes('&lt;img src=x onerror=alert(1)&gt; &amp; &quot;one&quot;'), shown.includes('<img')], [true, true, false]);
  const asked = hub.log.length;
  await html(base);
  ok('a visit asks GitHub nothing', hub.log.length, asked);
  ok('it waits for CI', [one.state, hub.branches()], ['open', ['main', 'mq/pr-1']]);
  const testing = hub.refs['mq/pr-1'];
  await say(base, 1, 'gaytekeeper r+');
  await tick(base);
  ok('r+ again keeps its test', hub.refs['mq/pr-1'], testing);
  hub.runs[testing] = [];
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

  // Red: out of the queue, with why; the one behind it goes on. Priority first, but never
  // before the one being tested.
  hub.open(3, { 'a.txt': 'three' });
  hub.open(4, { 'a.txt': 'four' });
  hub.open(5, { 'a.txt': 'five' });
  await say(base, 3, 'gaytekeeper r+');
  await tick(base);
  await say(base, 4, 'gaytekeeper r+');
  ok('r+ with a priority', await say(base, 5, 'gaytekeeper r+ p=5'), `Approved ${short(5)} by ann, with 1 ahead of it in the queue.`);
  ok('a priority alone', await say(base, 4, 'gaytekeeper p=7'), '+1');
  await tick(base);
  ok('the one being tested stays', hub.branches(), ['main', 'mq/pr-3']);
  hub.ci(3, 'failure');
  await tick(base);
  ok('red: dropped with a comment', [hub.pulls[3].merged, last()], [false, `**GAYtekeeper:** I took this out of the queue at ${short(3)}, as the check \`check\` failed, see https://ci.example/check. \`gaytekeeper retry\` tests it again.`]);
  const [red] = (await (await fetch(`${base}/queue.json`)).json()).repos[0].done;
  ok('so does the JSON', [red.pr, red.result, red.reason.startsWith('the check `check` failed'), red.ci], [3, 'dropped', true, 'https://ci.example/check']);
  ok('the page says why, with the log', /dropped #3 Change 3 the check &quot;check&quot; failed · under a minute ago · by ann · tested for under a minute · log/.test(await text(base)), true);
  ok('the higher priority is up', hub.branches(), ['main', 'mq/pr-4']);
  hub.ci(4, 'success');
  await tick(base);
  ok('a conflict with it is dropped', [hub.pulls[4].merged, hub.comments.at(-1)[0], last(), hub.branches()], [true, 5, `**GAYtekeeper:** I took this out of the queue at ${short(5)}, as it conflicts with main in \`a.txt\` (line 1 there, by #4). \`gaytekeeper retry\` tests it again.`, ['main']]);
  ok('p= out of the queue', await say(base, 5, 'gaytekeeper p=1'), 'It is not in the queue. Use `r+ p=1`.');

  // retry: the same commit again, and only that one.
  hub.open(6, { 'f.txt': 'six' });
  ok('nothing to retry', await say(base, 6, 'gaytekeeper retry'), 'There is no failed test to retry. Use `r+` or `try`.');
  await say(base, 6, 'gaytekeeper r+ p=3');
  await tick(base);
  hub.ci(6, 'failure');
  await tick(base);
  ok('retry is not for eve', await say(base, 6, 'gaytekeeper retry', { who: 'eve' }), 'confused');
  ok('retry', await say(base, 6, 'gaytekeeper retry'), `Approved ${short(6)} by ann, with 0 ahead of it in the queue.`);
  ok('retry twice', await say(base, 6, 'gaytekeeper retry'), 'It is in the queue already.');
  ok('it keeps its priority', /waiting #6 Change 6 by ann, p=3/.test(await text(base)), true);
  await tick(base);
  hub.ci(6, 'failure');
  await tick(base);
  const was = short(6);
  push(6);
  ok('retry after a push', await say(base, 6, 'gaytekeeper retry'), `Not queued, as its newest commit is ${short(6)}, not ${was}.`);

  // Commits pushed after the r+ are never merged: with GitHub's word of the push, and without.
  await say(base, 6, 'gaytekeeper r+');
  await tick(base);
  hub.ci(6, 'success');
  const approved = short(6);
  await hook(base, { action: 'synchronize', pull_request: push(6, { 'x.txt': '1' }) });
  ok('a push after r+', [last(), hub.branches()], [`**GAYtekeeper:** I took this out of the queue at ${approved}, as new commits were pushed. \`gaytekeeper r+\` queues the newest one.`, ['main']]);
  await say(base, 6, 'gaytekeeper r+');
  await tick(base);
  hub.ci(6, 'success');
  push(6, { 'x.txt': '2' });
  await tick(base);
  ok('a push nobody told of', [hub.pulls[6].merged, /new commits were pushed/.test(last()), hub.branches()], [false, true, ['main']]);
  ok('r+ for an older commit', (await say(base, 6, `gaytekeeper r+ ${approved.replaceAll('`', '')}`)).startsWith('Not queued, as its newest commit is'), true);

  // r- while waiting and while testing.
  hub.open(7, { 'g.txt': 'seven' });
  hub.open(8, { 'h.txt': 'eight' });
  await say(base, 7, 'gaytekeeper r+');
  await say(base, 8, 'gaytekeeper r+');
  await tick(base);
  hub.ci(7, 'success');
  const said = hub.comments.length;
  ok('r-', [await say(base, 7, 'gaytekeeper r-'), await say(base, 8, 'gaytekeeper r-')], ['+1', '+1']);
  await tick(base);
  ok('both left, nothing merged or said', [hub.pulls[7].merged, hub.pulls[8].merged, hub.comments.length - said, hub.branches()], [false, false, 0, ['main']]);
  ok('r- out of the queue', await say(base, 7, 'gaytekeeper r-'), 'It is not in the queue.');
  await say(base, 7, 'gaytekeeper r+');
  await say(base, 7, 'gaytekeeper r-');
  await say(base, 7, 'gaytekeeper r+');
  await tick(base);
  ok('r+ after r-', hub.branches(), ['main', 'mq/pr-7']);
  await hook(base, { action: 'closed', pull_request: Object.assign(hub.pulls[7], { state: 'closed' }) });
  await tick(base);
  ok('closed: it left', [hub.branches(), /left #7/.test(await text(base))], [['main'], true]);

  // r- while a run is at it: before CI has its branch, and as GitHub merges it.
  hub.open(12, { 'l.txt': 'twelve' });
  await say(base, 12, 'gaytekeeper r+');
  let told;
  hub.meanwhile['POST /merges'] = async () => { told = await say(base, 12, 'gaytekeeper r-'); };
  await tick(base);
  ok('r- as its branch is made', [told, hub.branches()], ['+1', ['main']]);
  await say(base, 12, 'gaytekeeper r+');
  await tick(base);
  hub.ci(12, 'success');
  hub.meanwhile['GET /git/ref/heads/main'] = async () => { told = await say(base, 12, 'gaytekeeper r-'); };
  await tick(base);
  await tick(base);
  ok('r- right before the merge', [told, hub.pulls[12].merged, hub.branches()], ['+1', false, ['main']]);
  await say(base, 12, 'gaytekeeper r+');
  await tick(base);
  hub.ci(12, 'success');
  hub.meanwhile['PUT /pulls/12/merge'] = async () => { told = await say(base, 12, 'gaytekeeper r-'); };
  await tick(base);
  ok('r- too late', [told, hub.pulls[12].merged, hub.branches()], ['I had already asked GitHub to merge it. If that fails, it leaves the queue.', true, ['main']]);

  // try: tested beside the queue, never merged.
  hub.open(10, { 'j.txt': 'ten' });
  hub.pulls[10].draft = true;
  ok('r+ on a draft', await say(base, 10, 'gaytekeeper r+'), 'Not queued, as it is a draft.');
  ok('try', await say(base, 10, 'gaytekeeper try'), `I will test ${short(10)} with the newest main, without merging it.`);
  await say(base, 8, 'gaytekeeper r+');
  await tick(base);
  ok('beside the queue', hub.branches(), ['main', 'mq/pr-8', 'mq/try-10']);
  const on = hub.refs.main.slice(0, 7);
  hub.ci(8, 'success');
  await tick(base);
  hub.ci(10, 'success', 'check', 'mq/try-10');
  await tick(base);
  ok('a try that passes, on the main it began with', [hub.pulls[8].merged, hub.pulls[10].merged, last(), hub.branches()], [true, false, `**GAYtekeeper:** The try passed, ${short(10)} is green on main at \`${on}\`.`, ['main']]);
  await say(base, 10, 'gaytekeeper try');
  await tick(base);
  hub.ci(10, 'failure', 'check', 'mq/try-10');
  await tick(base);
  ok('a try that fails', /^\*\*GAYtekeeper:\*\* The try of `\w+` did not pass, as the check `check` failed/.test(last()), true);
  ok('retry is a try again', (await say(base, 10, 'gaytekeeper retry')).startsWith('I will test'), true);
  await tick(base);
  ok('try cancel', await say(base, 10, 'gaytekeeper try cancel'), '+1');
  await tick(base);
  ok('its branch is gone', [hub.branches(), await say(base, 10, 'gaytekeeper try cancel')], [['main'], 'There is no try to cancel.']);

  // A review the repository's rules want, a code owner's too: no CI run without it.
  hub.open(11, { 'k.txt': 'eleven' });
  hub.pulls[11].review = 'REVIEW_REQUIRED';
  ok('a review is missing', await say(base, 11, 'gaytekeeper r+'), 'Not queued, as a rule of this repository wants an approving review first, perhaps by a code owner.');
  hub.pulls[11].review = 'APPROVED';
  ok('with the review', (await say(base, 11, 'gaytekeeper r+')).startsWith('Approved'), true);
  hub.pulls[11].review = 'CHANGES_REQUESTED';
  await tick(base);
  ok('changes asked for since', [/a reviewer asked for changes/.test(last()), hub.branches()], [true, ['main']]);
  ok('an unknown command', [(await say(base, 11, 'gaytekeeper rollup')).startsWith('I know `r+`'), (await say(base, 11, 'gaytekeeper r+ please')).startsWith('I know `r+`')], [true, true]);

  // after=: it waits for a release, and others go on meanwhile.
  for (const n of [20, 21, 22, 23]) hub.open(n, { [`n${n}.txt`]: 'x' });
  const waits = (n) => `Approved ${short(n)} by ann. It waits for release 0.8.0 (the newest is v0.7.0), then for its turn.`;
  ok('r+ after a release', await say(base, 20, 'gaytekeeper r+ after=0.8.0'), waits(20));
  ok('with its v, a priority and the commit', await say(base, 21, `gaytekeeper r+ after=v0.8.0 p=9 ${hub.pulls[21].head.sha}`), waits(21));
  ok('after a release that is out', await say(base, 22, 'gaytekeeper r+ after=0.7.0'), `Approved ${short(22)} by ann, with 0 ahead of it in the queue, as release 0.7.0 is out already.`);
  ok('r+ again keeps the wait', await say(base, 20, 'gaytekeeper r+'), `Approved ${short(20)} by ann. It waits for release 0.8.0, then for its turn.`);
  for (const wrong of ['r+ after=12', 'r+ after=', 'r+ after=soon', 'r+ after=#22', 'r+ after=0.8.0 after=0.9.0', 'try after=0.8.0', 'after=0.8.0'])
    ok(wrong, (await say(base, 23, `gaytekeeper ${wrong}`)).startsWith('I know `r+`'), true);
  await tick(base);
  ok('only the one that need not wait is tested', hub.branches(), ['main', 'mq/pr-22']);
  ok('the page says what they wait for', /waiting #21 Change 21 by ann, p=9 · until release 0.8.0 waiting #20 Change 20 by ann · until release 0.8.0/.test(await text(base)), true);

  // An after= for the one being tested: its test stops, green or not.
  await say(base, 22, 'gaytekeeper r+ after=0.8.0');
  hub.ci(22, 'success');
  await tick(base);
  ok('after= during the test', [hub.pulls[22].merged, hub.branches()], [false, ['main']]);
  await say(base, 22, 'gaytekeeper r-');
  await say(base, 22, 'gaytekeeper r+');
  await tick(base);
  await say(base, 22, 'gaytekeeper r+ after=0.8.0');
  await say(base, 22, 'gaytekeeper r-');
  ok('r- and r+ drop the wait during a test too', await say(base, 22, 'gaytekeeper r+'), `Approved ${short(22)} by ann, with 0 ahead of it in the queue.`);
  await tick(base);
  hub.ci(22, 'success');
  hub.meanwhile['GET /git/ref/heads/main'] = async () => { await say(base, 22, 'gaytekeeper r+ after=0.8.0'); };
  await tick(base);
  ok('after= right before the merge', hub.pulls[22].merged, false);
  await tick(base);
  ok('then it waits', hub.branches(), ['main']);

  // A push drops one that waits, and the way back keeps the wait.
  await hook(base, { action: 'synchronize', pull_request: push(22, { 'y.txt': '1' }) });
  ok('a push while it waits', /`gaytekeeper r\+ after=0\.8\.0` queues the newest one\.$/.test(last()), true);

  // GitHub failing is not a release; the release is. Then by priority.
  hub.down = true;
  await tick(base);
  hub.down = false;
  ok('GitHub is down: still waiting', /#20 Change 20 by ann · until release 0.8.0/.test(await text(base)), true);
  hub.releases.push('v0.8.0');
  await tick(base);
  ok('released: the higher priority first', hub.branches(), ['main', 'mq/pr-21']);
  hub.ci(21, 'success');
  await tick(base);
  ok('then the next', [hub.pulls[21].merged, hub.branches()], [true, ['main', 'mq/pr-20']]);
  hub.ci(20, 'success');
  await tick(base);
  ok('and both are in', [hub.pulls[20].merged, hub.branches()], [true, ['main']]);

  // A conflict says where it is, and in whose changes; what isn't sure it says so.
  const page = (change = {}) => Array.from({ length: 30 }, (_, i) => `${change[i + 1] ?? `line ${i + 1}`}\n`).join('');
  const main = (files, message) => { hub.refs.main = hub.commit({ ...hub.files('main'), ...files }, [hub.refs.main], message); };
  const conflict = async (n) => {
    await say(base, n, 'gaytekeeper r+');
    await tick(base);
    return last().replace(/^.*it conflicts with main/, '').replace(/ `gaytekeeper retry`.*$/, '');
  };
  main({ 'code.ys': page(), 'old.ys': page({ 1: 'old' }), 'gone.ys': page({ 1: 'gone' }), 'cut.ys': page({ 1: 'cut' }), 'pic.png': 'a\0' }, 'Files (#30)');
  hub.open(31, { 'code.ys': page({ 3: 'x', 4: 'x', 12: 'x', 20: 'x' }), 'fine.ys': 'x' });
  hub.open(32, { 'code.ys': page({ 3: 'y', 25: 'y' }), 'old.ys': undefined, 'new.ys': page({ 1: 'old', 9: 'y' }), 'pic.png': 'b\0' });
  hub.open(33, { 'code.ys': page({ 27: 'z' }), 'gone.ys': page({ 1: 'gone', 5: 'z' }), 'cut.ys': undefined });
  hub.open(34, { 'both.ys': 'mine\n' });
  main({ 'code.ys': page({ 1: 'one\nmore', 3: 'm', 4: 'm', 12: 'm' }) }, 'Some lines (#40)\n\nWhat they are for (#7)');
  main({ 'code.ys': page({ 1: 'one\nmore', 3: 'm', 4: 'm', 12: 'm', 20: 'm' }), 'old.ys': page({ 1: 'old', 9: 'm' }), 'pic.png': 'c\0' }, 'More of them (#41)');
  main({ 'both.ys': 'theirs\n' }, 'By hand');
  const byHand = hub.refs.main.slice(0, 7);
  ok('a conflict: the lines on main and who changed them', await conflict(31), ' in `code.ys` (lines 4-5, 13 and 21 there, by #41 and #40).');
  ok('a renamed file, and one that is no text', await conflict(32), ' in `code.ys` (lines 4-5 there, by #41 and #40) and `new.ys` (line 9 there, by #41), and perhaps in `pic.png` (not a text, by #41).');
  ok('both added it, in a commit with no pull request', await conflict(34), ` in \`both.ys\` (line 1 there, by \`${byHand}\`).`);
  main({ 'gone.ys': undefined, 'cut.ys': page({ 1: 'cut', 7: 'm' }) }, 'Tidy up (#42)');
  ok('files deleted on one side', await conflict(33), ' in `cut.ys` (deleted here, changed there, by #42), and perhaps in `gone.ys` (deleted or renamed there, by #42).');
  hub.mute = true;
  ok('GitHub does not say: as before', await conflict(31), '.');
  hub.mute = false;
  const many = (x) => Object.fromEntries([1, 2, 3, 4, 5, 6].map((i) => [`many${i}.ys`, x]));
  hub.open(35, many('mine\n'));
  main(many('theirs\n'), 'Many (#43)');
  ok('many files: some of them', / and `many4.ys` \(line 1 there, by #43\), and perhaps in 2 more both changed\.$/.test(await conflict(35)), true);
  ok('and the queue goes on', [hub.branches(), /Nothing is waiting/.test(await text(base))], [['main'], true]);

  // Two repositories, the same number in each: one's CI and commands are nothing to the other.
  hub.open(50, { 'p.txt': 'game' });
  other.open(50, { 'p.txt': 'tools' });
  other.open(51, { 'q.txt': 'tools' });
  const there = { repo: 'ANN/tools' };
  await say(base, 50, 'gaytekeeper r+');
  ok('r+ in another repository, its commit in SHA-256', await say(base, 50, `gaytekeeper r+ ${other.pulls[50].head.sha}`, there), `Approved \`${other.pulls[50].head.sha.slice(0, 7)}\` by ann, with 0 ahead of it in the queue.`);
  ok('one ahead of the next', (await say(base, 51, 'gaytekeeper r+', there)).endsWith('with 1 ahead of it in the queue.'), true);
  await tick(base);
  ok('both are tested at once', [hub.branches(), other.branches()], [['main', 'mq/pr-50'], ['main', 'mq/pr-50']]);
  ok('the page has a part for each', /ann\/game In the queue testing for under a minute #50 .* Ann\/Tools In the queue testing for under a minute #50 Change 50 .* waiting #51/.test(await text(base)), true);
  ok('with its links', (await html(base)).includes('href="https://github.com/Ann/Tools/pull/50"'), true);
  const [mains, kept] = [hub.refs.main, hub.comments.length];
  other.ci(50, 'success');
  await tick(base);
  ok('green there: merged there only', [other.pulls[50].merged, hub.pulls[50].merged, hub.refs.main === mains, hub.branches()], [true, false, true, ['main', 'mq/pr-50']]);
  await tick(base);
  ok('then the next one there', other.branches(), ['main', 'mq/pr-51']);
  ok('r- there', await say(base, 51, 'gaytekeeper r-', there), '+1');
  await hook(base, { action: 'closed', pull_request: { number: 50, merged: false } }, { repo: OTHER });
  await tick(base);
  ok('leaves this one alone', [other.branches(), hub.branches(), hub.comments.length], [['main'], ['main', 'mq/pr-50'], kept]);
  await say(base, 51, 'gaytekeeper r+', there);
  other.down = true;
  hub.ci(50, 'success');
  await tick(base);
  other.down = false;
  ok('and one that GitHub fails holds up no other', [hub.pulls[50].merged, hub.branches()], [true, ['main']]);

  // GitHub down for a while: the queue keeps its place.
  hub.open(9, { 'i.txt': 'nine' });
  await say(base, 9, 'gaytekeeper r+');
  hub.down = true;
  ok('a command GitHub does not vouch for', await say(base, 9, 'gaytekeeper r-'), '502 GitHub did not say who may write here');
  await tick(base);
  await tick(base);
  ok('GitHub is down', /waiting #9 Change 9 by ann · reading the pull request failed \(502, Server Error\)/.test(await text(base)), true);
  hub.down = false;
  await tick(base);
  hub.ci(9, 'success');
  hub.pulls[9].refuse = true;
  const quiet = hub.comments.length;
  await tick(base);
  await tick(base);
  ok('a refused merge is tried again', [hub.comments.length - quiet, /merging it failed \(405/.test(await text(base))], [0, true]);
  await tick(base);
  ok('a merge GitHub refuses', /refused the merge, "Pull Request is not mergeable"/.test(last()), true);
  hub.pulls[9].refuse = false;
  await say(base, 9, 'gaytekeeper retry');
  await tick(base);
  hub.ci(9, 'success');
  // Two runs at the same minute: one has the queue.
  await Promise.all([tick(base), tick(base)]);
  await tick(base);
  ok('merged once', [hub.pulls[9].merged, hub.log.filter((l) => l === 'PUT /pulls/9/merge').length], [true, 4]);
  ok('the page has what became of them', /Done merged #9 .* dropped #9 Change 9 GitHub refused .* left try of #10/.test(await text(base)), true);
  ok('no comment of its own is a command', hub.comments.every(([, t]) => t.startsWith('**GAYtekeeper:** ') && !t.includes('\n')), true);
}

// ---- both targets

const state = mkdtempSync(join(tmpdir(), 'gaytekeeper-e2e-'));
await new Promise((ok) => fake.listen(0, '127.0.0.1', ok));
const fakeHost = `127.0.0.1:${fake.address().port}`;
const common = { GITHUB_REPO: SERVED, GITHUB_API: `http://${fakeHost}`, WEBHOOK_SECRET: SECRET };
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
    const s = await start('gay-server', gayServer, ['run', appDir, '--port', String(port), '--db', join(state, `${port}.sqlite`), '--test-scheduled', '--fetch-also', fakeHost], { base, ready: '/health', env: { ...process.env, ...env } });
    output = s.log;
    try {
      await checks(base, where);
      app(where, way);
    } finally {
      await s.stop();
    }
  }
  const wrangler = findWrangler();
  if (wrangler) {
    const dist = join(state, 'dist');
    execFileSync(gayServer, ['build', appDir, '--target', 'workers', '--out', dist], { stdio: 'inherit' });
    for (const [way, env] of Object.entries(ways)) {
      const port = await freePort();
      const base = `http://127.0.0.1:${port}`;
      const where = `Worker, ${way}`;
      writeFileSync(join(dist, '.dev.vars'), Object.entries({ ...env, GAY_FETCH_ALSO: fakeHost }).map(([k, v]) => `${k}='${v}'\n`).join(''));
      const s = await start('wrangler dev', wrangler, wranglerDev(port, join(state, `wr-${port}`), '--test-scheduled'), { base, ready: '/health', cwd: dist, env: wranglerEnv() });
      output = s.log;
      try {
        await checks(base, where);
        app(where, way);
      } finally {
        await s.stop();
      }
    }
  }
} finally {
  fake.close();
  rmSync(state, { recursive: true, force: true });
}
finish();
