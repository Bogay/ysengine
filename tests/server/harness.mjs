// What the end-to-end tests of server apps still in JavaScript share
// (tests/server/*.e2e.mjs, crates/gay-server/tests/actors-e2e.mjs,
// crates/gay-server/workers/e2e.mjs; harness.ys is the YS tests'): finding gay-server and wrangler, starting an app and
// waiting until it answers, checks that count their failures, and the exit code.
import { spawn, execFileSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { createServer } from 'node:net';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { skip } from '../../web/test-skip.mjs';

/** The repo's top folder. */
export const root = fileURLToPath(new URL('../..', import.meta.url));

/** The binary a variable names (target/release/<name> without it). Skips the whole script when it isn't built. */
function binary(variable, name) {
  const bin = resolve(process.env[variable] || join(root, 'target/release', name));
  if (!existsSync(bin)) {
    skip('server-binary', `no ${bin} (cargo build --release)`);
    process.exit(0);
  }
  return bin;
}

export const findGayServer = () => binary('GAY_SERVER', 'gay-server');

/** The wrangler to run: WRANGLER, else the one on PATH. Null, and a skip line, without one. */
export function findWrangler() {
  if (process.env.WRANGLER) return process.env.WRANGLER;
  try {
    const found = execFileSync('sh', ['-c', 'command -v wrangler'], { encoding: 'utf8' }).trim();
    if (found) return found;
  } catch { /* not on PATH */ }
  skip('wrangler', 'the Worker: no wrangler (WRANGLER=path, or on PATH)');
  return null;
}

/** The environment `wrangler dev` runs in: no questions, no metrics. */
export const wranglerEnv = () => ({ ...process.env, CI: '1', WRANGLER_SEND_METRICS: 'false' });

/** The arguments of a `wrangler dev` on `port` that keeps its data in the folder `state`. */
export const wranglerDev = (port, state, ...more) =>
  ['dev', '--port', String(port), '--ip', '127.0.0.1', '--persist-to', state, '--show-interactive-dev-session=false', ...more];

/** A port nothing listens on. */
export const freePort = () => new Promise((ok) => {
  const s = createServer().listen(0, '127.0.0.1', () => {
    const { port } = s.address();
    s.close(() => ok(port));
  });
});

export const sleep = (ms) => new Promise((ok) => setTimeout(ok, ms));

let failed = 0;

/** Check that got is want (as JSON, so the order of a map's keys counts). */
export function check(what, got, want) {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`}`);
}

/**
 * Start a server and wait until `base` + `ready` answers (anything: an error
 * page counts). The other options are spawn's. Gives { stop, log }: `log()` is
 * what it has printed, which `stop()` prints when a check failed.
 */
export async function start(name, cmd, args, { base, ready = '', ...opts }) {
  const child = spawn(cmd, args, { stdio: ['ignore', 'pipe', 'pipe'], ...opts });
  let log = '';
  child.stdout.on('data', (d) => { log += d; });
  child.stderr.on('data', (d) => { log += d; });
  // A server that crashed has a signal and no exit code.
  const gone = () => child.exitCode !== null || child.signalCode !== null;
  const stop = async () => {
    child.kill('SIGINT');
    if (!gone()) await new Promise((ok) => { child.once('exit', ok); setTimeout(ok, 5000); });
    if (failed) console.log(log);
  };
  const until = Date.now() + 90_000;
  for (;;) {
    try {
      await fetch(base + ready);
      break;
    } catch {
      if (Date.now() > until || gone()) {
        child.kill('SIGINT');
        throw new Error(`${name} didn't start:\n${log}`);
      }
      await sleep(200);
    }
  }
  console.log(`# ${name}`);
  return { stop, log: () => log };
}

/** `start`, then body(base, log), then stop it. */
export async function serve(name, cmd, args, opts, body) {
  const { stop, log } = await start(name, cmd, args, opts);
  try {
    await body(opts.base, log);
  } finally {
    await stop();
  }
}

/** Say how the checks went, and exit with 1 if one failed. */
export function finish() {
  console.log(failed ? `${failed} failed` : 'all passed');
  process.exit(failed ? 1 : 0);
}
