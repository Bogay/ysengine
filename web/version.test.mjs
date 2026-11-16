// node web/version.test.mjs: format and engine-version checks in
// web/engine.js, the same cases as src/version.rs.
import { checkEngine, checkFormat, ENGINE_VERSION } from './engine.js';

let failed = 0, cases = 0;
const check = (what, ok) => {
  cases++;
  if (!ok) { failed++; console.log(`FAIL ${what}`); }
};
const throws = (f, part) => { try { f(); return false; } catch (e) { return e.message.includes(part); } };

check('no format is 1', checkFormat('scenes/a.yaml', { entities: [] }) === 1);
check('null file is 1', checkFormat('scenes/a.yaml', null) === 1);
check('format 1', checkFormat('scenes/a.yaml', { format: 1 }) === 1);
check('format 2 is refused by name', throws(() => checkFormat('scenes/a.yaml', { format: 2 }), 'scenes/a.yaml is format 2'));
check('format text is refused', throws(() => checkFormat('x', { format: 'one' }), 'whole number'));
check('format 0 is refused', throws(() => checkFormat('x', { format: 0 }), 'whole number'));

const have = '0.2.3';
check('no engine', checkEngine(undefined, have) === null);
check('same line', checkEngine('0.2', have) === null);
check('same patch', checkEngine('0.2.3', have) === null);
check('v prefix', checkEngine('v0.2.1', have) === null);
check('newer patch', checkEngine('0.2.4', have)?.error?.includes('needs GAY Engine 0.2.4 or newer'));
check('newer minor', !!checkEngine('0.3', have)?.error);
check('newer major', !!checkEngine('1.0', have)?.error);
check('older line warns', checkEngine('0.1', have)?.warning?.includes('made for GAY Engine 0.1'));
check('bad text', checkEngine('0.2.x', have)?.error?.includes('like "0.2"'));
check('one number', !!checkEngine('2', have)?.error);
check('two v prefixes', !!checkEngine('vv0.2', have)?.error);
check('a number', !!checkEngine(0.2, have)?.error);
check('1.x line', checkEngine('1.0', '1.4.0') === null);
check('1.x older major warns', !!checkEngine('0.9', '1.4.0')?.warning);
check('1.x newer minor', !!checkEngine('1.5', '1.4.0')?.error);
check('this engine fits itself', checkEngine(ENGINE_VERSION) === null);

console.log(`${cases - failed}/${cases} version checks passed`);
process.exit(failed ? 1 : 0);
