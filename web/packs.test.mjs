// node web/packs.test.mjs: pack://<pack>/<path> addresses in the browser
// (web/engine.js packDir), the same files src/packs.rs reads on the desktop.
import { packDir } from './engine.js';

let failed = 0;
const check = (what, got, want) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`}`);
};

const names = ['src/a.ys', 'plugins/ui/plugin.yaml', 'packages/hex/05-hex.ys', 'packages/hex/plugin.yaml'];
check('a plain name is the game\'s', packDir('hero.png', names), undefined);
check('a plugin\'s asset', packDir('pack://ui/buttons/blue.png', names), 'plugins/ui/assets/buttons/blue.png');
check('a built-in package\'s asset', packDir('pack://hex/tile.png', names), 'packages/hex/assets/tile.png');
check('a package the game lacks', packDir('pack://nope/x.png', names), null);
for (const bad of ['pack://ui/../x.png', 'pack://ui//x.png', 'pack://ui/', 'pack://../x', 'pack://ui/a\\b.png', 'pack://ui/%2e%2e/%2e%2e/x.png', 'pack://ui/C:x.png', 'pack://ui/a?b.png', 'pack://ui/a#b.png']) {
  check(`refused: ${bad}`, packDir(bad, names), null);
}

if (failed) {
  console.log(`${failed} failed`);
  process.exit(1);
}
