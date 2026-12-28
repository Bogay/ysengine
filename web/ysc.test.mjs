// node web/ysc.test.mjs: the browser's ysc (in the engine's module,
// web/engine/pkg) computes what the desktop's does. Skipped when web/engine/pkg
// is not built (scripts/build-web.sh).
import { readFile } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import { skip } from './test-skip.mjs';

const pkg = new URL('engine/pkg/', import.meta.url);
if (!existsSync(new URL('gay_engine_web_bg.wasm', pkg))) {
  skip('web-pkg', 'web/engine/pkg is not built (scripts/build-web.sh)');
  process.exit(0);
}
const m = await import(new URL('gay_engine_web.js', pkg).href);
await m.default({ module_or_path: await readFile(new URL('gay_engine_web_bg.wasm', pkg)) });

let failed = 0;
const check = (what, got, want) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`}`);
};
// A game whose console runs the checks: `eval` is what `code` gives, or {error}.
const open = (main) => {
  const files = new m.WebFiles();
  files.add('main.ys', new TextEncoder().encode(main));
  const game = m.WebGame.open(files, 1, '');
  const said = game.error();
  if (said) throw new Error(said);
  return game;
};
const MAIN = `!ys-0
defn init(env):: {}
defn update(state input): state
defn view(state):: []
`;
const game = open(`${MAIN}defn plus(a b): a + b\n`);
const ev = (code) => { const r = JSON.parse(game.console(`=>: ${code}`, false)); return 'error' in r ? r : { ok: r.value }; };
check('a game function', ev('plus(40 2)'), { ok: 42 });
check('floats', ev('plus(1 2.5)'), { ok: 3.5 });
// Floats from JavaScript (physics bodies, inputs) parse to the very double
// sent: without serde_json's float_roundtrip this one came out a bit off and
// a desktop and a browser peer desynced in tumble at tick 60.
game.setState('{"x": 179.85015368852459}');
check('floats round-trip', ev('S.x'), { ok: 179.85015368852459 });
// The desync check's hash (driver.ys engine-hash): the same number as
// crates/gay-core/src/game/ state_hashes_for_the_desync_check pins for the desktop.
const state = JSON.stringify(JSON.stringify({ seed: 1, n: 2, x: 0.1, v: [1, 2] }));
check('desync hash', ev(`hash(ys::v0::json/load(${state}))`), { ok: 2851622638 });
check('errors', /nope/.test(ev('nope()').error), true);
const other = open(MAIN);
check('games are separate', /plus/.test(JSON.parse(other.console('=>: plus(1 2)', false)).error), true);
other.free();
// Regex script classes, with their libys meaning (crates/gay-ys-host/tests/server_gaps.rs).
check('regex script class', ev("re-seq(/\\p{Greek}+/ 'abc αβγ ΔΕ x')"), { ok: ['αβγ', 'ΔΕ'] });
check('regex Go spelling', ev("re-find(/\\p{^Greek}+/ 'αβabc')"), { ok: 'abc' });
check('regex unknown class', /greek/.test(ev("re-find(/\\p{greek}/ 'a')").error), true);
game.free();
check('version', m.version().startsWith('ysc '), true);
// The Code tool: the built-in plugins a game requires are part of it (crates/gay-formats/src/plugin_manifest.rs
// add_builtin_texts), so their names are known as on the desktop.
const lint = (files) => JSON.parse(m.code_request(JSON.stringify({ fs: 'code', op: 'lint' }), JSON.stringify(files), '')).ok.problems;
const hexGame = "!ys-0\ndefn config():: {requires: [hex]}\ndefn init(env): hex-layout(\"pointy\" 16)\n";
check('code: a required package\'s names', lint({ 'main.ys': hexGame }).filter((p) => p.file === 'main.ys').map((p) => p.rule), []);
check('code: without requires they are unknown', lint({ 'main.ys': hexGame.replace('{requires: [hex]}', '{}') }).map((p) => p.msg), ['unknown name hex-layout']);
process.exit(failed ? 1 : 0);
