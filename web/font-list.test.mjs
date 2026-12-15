// node web/font-list.test.mjs: the config's `fonts` list in the page
// (web/engine.js fontList): which fonts it loads and each entry's fallback
// list, as crates/gay-render/src/fonts.rs fallbacks reads them (#507).
import { fontList } from './engine.js';

let failed = 0;
const check = (what, got, want) => {
  if (JSON.stringify(got) !== JSON.stringify(want)) {
    failed++;
    console.log(`FAIL ${what}: ${JSON.stringify(got)}, want ${JSON.stringify(want)}`);
  }
};

check('names', fontList(['outfit', 'mono']), { names: ['outfit', 'mono'], fallbacks: {} });
check('fallbacks load too', fontList(['outfit', { name: 'mono', fallback: ['huninn', 'mono', 'outfit'] }, { name: 'huninn' }]), {
  names: ['outfit', 'mono', 'huninn'],
  fallbacks: { mono: ['huninn', 'outfit'], huninn: [] },
});
check('not a list', fontList('outfit'), { names: [], fallbacks: {} });
check('no name', fontList([{ fallback: ['x'] }, 3, null]), { names: [], fallbacks: {} });

console.log(failed ? `${failed} failed` : 'font-list: ok');
process.exit(failed ? 1 : 0);
