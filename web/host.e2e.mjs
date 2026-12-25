// node web/host.e2e.mjs: hosted games in the browser (web/host.js), as
// crates/gay/tests/host.rs checks them on the desktop. It starts web/serve.py on a free
// port and checks, in Playwright's Chromium (run with NODE_PATH=$(npm root -g)), that:
//   - examples/games/studio opens its games from its own folder ("../tumble");
//   - "files" in memory run a game whose folder doesn't exist;
//   - a "time-limit" stops a runaway update with an error, and a restart
//     with new files runs it again;
//   - a game nested in a game's folder gets its src/ (serve.py sources.json);
//   - a folder only the page's root has still opens, with a warning (until 0.3);
//   - a dir out of the root, or with a prefix such as root://, is refused;
//   - host-send reaches the hosted game as from-host, and its to-host
//     messages come back as host-messages-of.
//   - host-eval runs YS in the hosted game (S is its state; "set" replaces
//     it), and its log lines come back as host-logs-of;
//   - host-step's input: the first update gets it, the rest hold its keys.
//   - host-keep and host-recall: the state and tick go back to the kept ones;
//   - the renderer gets the view of the update before too (a viewport's
//     between), however many ran, and none after a recall;
//   - a hosted game's reload keeps its state and runs the changed file;
//   - host-debug stops a hosted game at its next tick.
// `node web/host.e2e.mjs old` runs it all on play.html?core=0, where the
// hosting game and each hosted game run on engine.js's own game flow.
// It writes its games under examples/games/zzh-*/ and removes them after.
// Needs web/engine/pkg and web/physics/pkg (scripts/build-web.sh).
import { spawn } from 'node:child_process';
import { createServer } from 'node:net';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import fs from 'node:fs';

const require = createRequire(import.meta.url);
const { chromium } = require('playwright');
const root = fileURLToPath(new URL('..', import.meta.url));
const freePort = () => new Promise((ok) => {
  const s = createServer().listen(0, '127.0.0.1', () => { const { port } = s.address(); s.close(() => ok(port)); });
});
const port = await freePort();
const server = spawn('python3', ['web/serve.py', String(port)], { cwd: root, stdio: 'ignore' });
const base = `http://localhost:${port}/web/`;
const PLAYER = 'defn init(env):\n  hash-map("n" 0)\n\ndefn update(s in):\n  assoc(s "n" bump(get(s "n")))\n\ndefn view(s):\n  vector:\n    hash-map("rect" [0 0 4 4] "color" "#fff")\n';
const ysFiles = (f) => `hash-map(${Object.entries(f).map(([k, v]) => `${JSON.stringify(k)} ${JSON.stringify(v)}`).join(' ')})`;
const hosting = (name, init, update = '') => {
  const d = `${root}examples/games/${name}`;
  fs.mkdirSync(d, { recursive: true });
  fs.writeFileSync(`${d}/main.ys`, `defn init(env):\n  fx({} ${init} host-play("b"))\n\ndefn update(s in):\n  ${update || 's'}\n\ndefn view(s):\n  vector:\n    hash-map("rect" [0 0 10 10] "color" "#fff")\n`);
  return d;
};
const CORE = !process.argv.includes('old');
const made = [];
let failed = 0;
const check = (what, ok, detail = '') => { if (!ok) failed++; console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: ${detail}`}`); };
const good = { 'main.ys': PLAYER, 'src/10-bump.ys': 'defn bump(n):\n  n + 1\n' };
const bad = { 'main.ys': PLAYER, 'src/10-bump.ys': 'defn spin(n):\n  recur(n + 1)\n\ndefn bump(n):\n  spin(n)\n' };
made.push(hosting('zzh-mem', `host-open("b" "player" hash-map("files" ${ysFiles(good)}))`));
made.push(hosting('zzh-run', `host-open("b" "player" hash-map("files" ${ysFiles(bad)} "time-limit" 100))`,
  `t =: get(s "t" 0)\n  s2 =: assoc(s "t" (t + 1))\n  =>: if((t == 120) fx(s2 host-restart("b" hash-map("files" ${ysFiles(good)}))) s2)`));
const nest = hosting('zzh-nest', 'host-open("b" "inner")');
made.push(nest);
fs.mkdirSync(`${nest}/inner/src`, { recursive: true });
fs.writeFileSync(`${nest}/inner/main.ys`, PLAYER);
fs.writeFileSync(`${nest}/inner/src/10-bump.ys`, 'defn bump(n):\n  n + 1\n');
const ECHO = 'defn init(env):\n  hash-map("n" 0)\n\ndefn echo(m):\n  to-host(hash-map("echo" m))\n\ndefn update(s in):\n  apply(fx s map(echo from-host(in)))\n\ndefn view(s):\n  vector:\n    hash-map("rect" [0 0 4 4] "color" "#fff")\n';
made.push(hosting('zzh-msg', `host-open("b" "echo" hash-map("files" ${ysFiles({ 'main.ys': ECHO })})) host-send("b" "ping") host-send("b" hash-map("n" 2))`,
  'assoc(s "got" concat(get(s "got" []) host-messages-of(in "b")))'));
{
  // The Console's effect: host-eval, then its answers and the log lines.
  const d = `${root}examples/games/zzh-eval`;
  fs.mkdirSync(d, { recursive: true });
  const child = 'defn init(env):\n  hash-map("n" 2)\n\ndefn update(s in):\n  fx(s hash-map("log" "hello"))\n\ndefn view(s):\n  vector()\n';
  fs.writeFileSync(`${d}/main.ys`, `EV =: "=>: S.n + 40"\nSET =: "assoc(S \\"n\\" 7)"\n\n` +
    `defn init(env):\n  fx({} host-open("b" "c" hash-map("files" ${ysFiles({ 'main.ys': child })})) host-play("b"))\n\n` +
    'defn ask(t):\n  cond:\n    (t == 30): vector(host-eval("b" EV {"n" 1}))\n    (t == 60): vector(host-eval("b" SET {"n" 2 "set" true}))\n    (t == 90): vector(host-eval("b" EV {"n" 3}))\n    else: vector()\n\n' +
    'defn update(s in):\n  t =: get(s "t" 0)\n  a =: host-eval-of(in "b")\n' +
    '  s2 =: assoc(s "t" (t + 1) "evals" if(a conj(get(s "evals" []) a) get(s "evals" [])) "logs" (get(s "logs" 0) + count(host-logs-of(in "b"))))\n' +
    '  =>: apply(fx s2 ask(t))\n\ndefn view(s):\n  vector()\n');
  made.push(d);
}
{
  // Three updates with a key: held in all three, pressed in the first.
  const d = `${root}examples/games/zzh-step`;
  fs.mkdirSync(d, { recursive: true });
  const child = 'defn init(env):\n  hash-map("got" [])\n\ndefn update(s in):\n  assoc(s "got" conj(get(s "got") [get-in(in ["keys" "z"]) get-in(in ["pressed" "z"])]))\n\ndefn view(s):\n  vector()\n';
  fs.writeFileSync(`${d}/main.ys`, `defn init(env):\n  fx({} host-open("b" "c" hash-map("files" ${ysFiles({ 'main.ys': child })})) host-step("b" 3 {"keys" {"z" true} "pressed" {"z" true}}))\n\ndefn update(s in): s\n\ndefn view(s):\n  vector()\n`);
  made.push(d);
}
{
  // Keep at t 20, recall at t 40, and note its tick and state after each.
  const d = `${root}examples/games/zzh-keep`;
  fs.mkdirSync(d, { recursive: true });
  fs.writeFileSync(`${d}/main.ys`, `defn init(env):\n  fx({} host-open("b" "c" hash-map("files" ${ysFiles(good)})) host-step("b" 3))\n\n` +
    'defn ask(t):\n  cond:\n    (t == 20): vector(host-keep("b" "here") host-step("b" 4) host-state("b"))\n    (t == 40): vector(host-recall("b" "here") host-state("b"))\n' +
    '    (t == 60): vector(host-recall("b" "nowhere") host-step("b" 1) host-state("b"))\n    else: vector()\n\n' +
    'defn update(s in):\n  t =: get(s "t" 0)\n  a =: host-state-of(in "b")\n' +
    '  s2 =: assoc(s "t" (t + 1) "seen" if(a conj(get(s "seen" []) [host-tick(in "b") get(a "n")]) get(s "seen" [])))\n' +
    '  =>: apply(fx s2 ask(t))\n\ndefn view(s):\n  vector()\n');
  made.push(d);
}
{
  // Its rect stands at x = its tick; the check below steps it.
  const child = 'defn init(env):\n  hash-map("n" 0)\n\ndefn update(s in):\n  assoc(s "n" (s.n + 1))\n\ndefn view(s):\n  vector:\n    hash-map("rect" vector(s.n 0 4 4) "color" "#fff")\n';
  const d = hosting('zzh-pair', `host-open("b" "c" hash-map("files" ${ysFiles({ 'main.ys': child })}))`);
  fs.writeFileSync(`${d}/main.ys`, fs.readFileSync(`${d}/main.ys`, 'utf8').replace(' host-play("b")', ''));
  made.push(d);
}
made.push(hosting('zzh-old', 'host-open("b" "examples/games/tumble")'));
made.push(hosting('zzh-out', 'host-open("b" "../../../../etc")'));
made.push(hosting('zzh-rootp', 'host-open("b" "root://games/tumble")'));
const hostOf = (p, id) => p.evaluate((id) => { const h = window.game.hosts?.games.get(id); return h ? { err: h.problem, tick: h.tick, url: h.game?.gameUrl?.href, busy: h.busy } : null; }, id);
try {
  for (let i = 0; i < 50; i++) { try { if ((await fetch(base)).ok) break; } catch {} await new Promise((r) => setTimeout(r, 100)); }
  const b = await chromium.launch();
  const open = async (name) => {
    const p = await b.newPage();
    const logs = [];
    p.on('console', (m) => logs.push(m.text()));
    await p.goto(`${base}play.html${CORE ? '' : '?core=0'}#${name}`);
    await p.waitForFunction(() => window.game?.hasState, null, { timeout: 120000 });
    return [p, logs];
  };
  const until = (p, id, f, ms = 60000) => p.waitForFunction(([id, f]) => { const h = window.game.hosts?.games.get(id); return h && new Function('h', `return ${f}`)(h); }, [id, f], { timeout: ms }).then(() => true, () => false);
  {
    const [p] = await open('studio');
    for (const id of ['tumble', 'sprites', 'picking']) {
      await until(p, id, '!h.busy && (h.game?.hasState || h.problem)');
      const h = await hostOf(p, id);
      check(`studio: ${id} opens from ../${id}`, !h.err && /\/games\/(tumble|sprites|picking)\/$/.test(h.url), JSON.stringify(h));
    }
    await p.close();
  }
  {
    const [p] = await open('zzh-mem');
    const ok = await until(p, 'b', 'h.tick >= 10');
    check('files in memory: runs with no folder', ok, JSON.stringify(await hostOf(p, 'b')));
    // host-debug: a hosted game stops at its next tick and runs again after a continue.
    const dbg = await p.evaluate(async () => {
      const hs = window.game.hosts;
      const h = hs.games.get('b');
      const wait = async (f) => { for (let t = Date.now(); !f() && Date.now() - t < 20000;) await new Promise((r) => setTimeout(r, 50)); return f(); };
      await h.send('debug', () => hs.request(h, { game: 'debug', id: 'b', on: true, 'break-next': true }));
      const paused = await wait(() => h.game.ys.debugPaused());
      const at = h.tick;
      await new Promise((r) => setTimeout(r, 300));
      const held = h.tick === at;
      await h.send('debug', () => hs.request(h, { game: 'debug', id: 'b', on: false }));
      const ran = await wait(() => h.tick > at + 2);
      return { paused, held, ran, err: h.problem };
    });
    check('host-debug: the hosted game stops at its next tick and runs on once it is off', dbg.paused && dbg.held && dbg.ran && !dbg.err, JSON.stringify(dbg));
    const on = await p.evaluate(() => [!!window.game.core, !!window.game.hosts.games.get('b').game?.core]);
    check(`the hosting game and the hosted game run on ${CORE ? 'the game core' : 'engine.js'}`, on[0] === CORE && on[1] === CORE, JSON.stringify(on));
    await p.close();
  }
  {
    const [p] = await open('zzh-run');
    const t0 = Date.now();
    const ok = await until(p, 'b', '/kept running|time|endless/i.test(h.problem ?? "")', 30000);
    const h = await hostOf(p, 'b');
    check(`time-limit 100: stops with an error (${Date.now() - t0} ms)`, ok, JSON.stringify(h));
    console.log('     error:', (h.err ?? '').split('\n')[0]);
    const fixed = await until(p, 'b', '!h.problem && h.tick >= 5', 60000);
    check('restart with new files runs again', fixed, JSON.stringify(await hostOf(p, 'b')));
    await p.close();
  }
  {
    const [p] = await open('zzh-nest');
    const ok = await until(p, 'b', 'h.tick >= 10');
    check('nested folder with src/ (serve.py sources.json)', ok, JSON.stringify(await hostOf(p, 'b')));
    // Hot reload of a hosted game: the changed file runs on its state.
    fs.writeFileSync(`${nest}/inner/src/10-bump.ys`, 'defn bump(n):\n  n + 1000\n');
    const hot = await p.evaluate(async () => {
      const h = window.game.hosts.games.get('b');
      window.game.hosts.pause?.('b');
      const before = { tick: h.tick, n: (await h.game.getState())?.n };
      await h.reload();
      const kept = { tick: h.tick, n: (await h.game.getState())?.n };
      for (let t = Date.now(); h.tick < kept.tick + 3 && Date.now() - t < 20000;) await new Promise((r) => setTimeout(r, 50));
      return { before, kept, after: (await h.game.getState())?.n, err: h.problem };
    });
    check('reload of a hosted game keeps its state and runs the new code', !hot.err && hot.kept.n >= hot.before.n && hot.kept.n < 1000 && hot.kept.tick >= hot.before.tick && hot.after >= 1000, JSON.stringify(hot));
    await p.close();
  }
  {
    const [p] = await open('zzh-msg');
    // getState is async, so poll it from here (waitForFunction takes a
    // promise as a true answer).
    let got;
    for (let t = Date.now(); Date.now() - t < 60000; await new Promise((r) => setTimeout(r, 200))) {
      got = await p.evaluate(async () => (await window.game.getState())?.got);
      if (got?.length >= 2) break;
    }
    check('messages: host-send in, to-host out', JSON.stringify(got) === JSON.stringify([{ echo: 'ping' }, { echo: { n: 2 } }]), JSON.stringify(got));
    await p.close();
  }
  {
    const [p] = await open('zzh-step');
    await until(p, 'b', 'h.problem || (h.tick >= 3 && !h.busy)');
    const got = await p.evaluate(async () => (await window.game.hosts.games.get('b').game.getState())?.got);
    check('host-step with input: held in every update, pressed in the first', JSON.stringify(got) === '[[true,true],[true,null],[true,null]]', JSON.stringify(got));
    await p.close();
  }
  {
    const [p] = await open('zzh-pair');
    await until(p, 'b', 'h.problem || (h.game?.hasState && !h.busy)');
    const got = await p.evaluate(async () => {
      const hs = window.game.hosts;
      const h = hs.games.get('b');
      const x = (v) => (Array.isArray(v) ? v[0].rect[0] : v);
      const out = [];
      for (const e of [{ game: 'step', ticks: 1 }, { game: 'keep' }, { game: 'step', ticks: 3 }, { game: 'step', ticks: 1 }, { game: 'recall' }]) {
        await h.send(e.game, () => hs.request(h, { ...e, id: 'b' }));
        const given = h.shown; // the page's own frames may have given one already
        const v = h.forRenderer();
        out.push([x(v.before === true ? given : v.before), x(v.view)]);
      }
      return out;
    });
    check('the view of the update before goes with the view', JSON.stringify(got) === '[[0,1],[0,1],[3,4],[4,5],[null,1]]', JSON.stringify(got));
    await p.close();
  }
  {
    const [p] = await open('zzh-eval');
    let st;
    for (let t = Date.now(); Date.now() - t < 60000; await new Promise((r) => setTimeout(r, 200))) {
      st = await p.evaluate(async () => await window.game.getState());
      if (st?.evals?.length >= 3) break;
    }
    check('eval: S is the state', JSON.stringify(st?.evals?.[0]) === '{"n":1,"value":42}', JSON.stringify(st?.evals));
    check('eval: set replaces it', JSON.stringify(st?.evals?.[2]) === '{"n":3,"value":47}', JSON.stringify(st?.evals));
    check('logs: its log lines come back', st?.logs > 0, JSON.stringify(st?.logs));
    await p.close();
  }
  {
    const [p, logs] = await open('zzh-keep');
    let st;
    for (let t = Date.now(); Date.now() - t < 60000; await new Promise((r) => setTimeout(r, 200))) {
      st = await p.evaluate(async () => await window.game.getState());
      if (st?.seen?.length >= 3) break;
    }
    check('keep and recall: the tick and state go back to the kept ones', JSON.stringify(st?.seen) === '[[7,7],[3,3],[4,4]]', JSON.stringify(st?.seen));
    check('recall of a name nothing was kept as says so', logs.some((l) => /recall: nothing kept as "nowhere"/.test(l)), logs.filter((l) => /host/.test(l)).join('|'));
    await p.close();
  }
  {
    const [p, logs] = await open('zzh-old');
    await until(p, 'b', '!h.busy && (h.game?.hasState || h.problem)');
    const h = await hostOf(p, 'b');
    check('page-root fallback works with a warning', !h.err && logs.some((l) => /goes away in 0.3/.test(l)), JSON.stringify(h) + logs.filter((l) => /host/.test(l)).join('|'));
    await p.close();
  }
  for (const [name, what] of [['zzh-out', 'out of the root'], ['zzh-rootp', 'root:// prefix']]) {
    const [p] = await open(name);
    await until(p, 'b', '!!h.problem', 10000);
    const h = await hostOf(p, 'b');
    check(`${what}: refused`, /relative path inside the root/.test(h.err ?? ''), JSON.stringify(h));
    await p.close();
  }
  await b.close();
} finally {
  for (const d of made) fs.rmSync(d, { recursive: true, force: true });
  server.kill();
}
console.log(failed ? `${failed} failed` : 'all ok');
process.exit(failed ? 1 : 0);
