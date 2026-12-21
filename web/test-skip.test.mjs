// node web/test-skip.test.mjs: web/test-skip.mjs, the node tests' skip(): a SKIP line
// that passes locally, a failure under CI (GAY_CI) unless scripts/ci-skips.txt lists the ID.
import { execFileSync } from 'node:child_process';
import { allowedIds } from './test-skip.mjs';

let failed = 0, cases = 0;
const check = (what, ok, got) => {
  cases++;
  if (!ok) { failed++; console.log(`FAIL ${what}${got === undefined ? '' : `: ${JSON.stringify(got)}`}`); }
};

const ids = allowedIds('# what CI may skip\n\nstep:game-tests  why\n  gpu-timestamps # lavapipe\nignored 7\n');
check('reads the IDs of a list', JSON.stringify(ids) === '["step:game-tests","gpu-timestamps"]', ids);

// skip() in a child node, with and without GAY_CI.
const run = (id, env) => {
  const code = `import { skip } from ${JSON.stringify(new URL('./test-skip.mjs', import.meta.url).href)};\n` +
    `skip(${JSON.stringify(id)}, 'a reason'); console.log('went on');`;
  const childEnv = { ...process.env, ...env };
  if (!env.GAY_CI) delete childEnv.GAY_CI;
  try {
    return { ok: true, out: execFileSync(process.execPath, ['--input-type=module', '-e', code], { env: childEnv, encoding: 'utf8', stdio: 'pipe' }) };
  } catch (e) {
    return { ok: false, out: String(e.stdout) };
  }
};
const local = run('no-such-thing', {});
check('locally: a SKIP line, and the test goes on', local.ok && local.out.includes('SKIP no-such-thing: a reason') && local.out.includes('went on'), local);
const ci = run('no-such-thing', { GAY_CI: '1' });
check('under CI: an unlisted ID fails', !ci.ok && ci.out.includes('FAIL no-such-thing') && !ci.out.includes('went on'), ci);
const listed = run('step:game-tests', { GAY_CI: '1' });
check('under CI: a listed ID only says SKIP', listed.ok && listed.out.includes('went on'), listed);
const off = run('no-such-thing', { GAY_CI: '0' });
check('GAY_CI=0 is off', off.ok, off);

console.log(`${cases - failed}/${cases} passed`);
process.exit(failed ? 1 : 0);
