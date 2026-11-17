// node web/errors.test.mjs: call sites in ysc errors name the game file and
// its line (fixSites in web/engine.js, the same case as SourceMap::fix_sites
// in src/game.rs).
import { fixSites } from './engine.js';

// Joined lines 11-12 are src/a.ys 2-3, 13 is src/b.ys 1, 14-15 main.ys 2-3.
const map = [
  { name: 'src/a.ys', start: 11, len: 2, header: 1 },
  { name: 'src/b.ys', start: 13, len: 1, header: 0 },
  { name: 'main.ys', start: 14, len: 2, header: 1 },
];
const got = fixSites('boom\n  in a, calling b (L12)\n  in update, calling a (L15)\n  in engine-tick, calling update (L99)', map);
const want = 'boom\n  in a, calling b (src/a.ys L3)\n  in update, calling a (main.ys L3)\n  in engine-tick, calling update';
if (got !== want) {
  console.log(`FAIL fixSites\n got: ${JSON.stringify(got)}\nwant: ${JSON.stringify(want)}`);
  process.exit(1);
}
console.log('errors: 1 case ok');
