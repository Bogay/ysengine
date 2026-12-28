// node web/packs.test.mjs: pack://<pack>/<path> addresses in the browser
// (web/engine.js packDir), the same files crates/gay-core/src/packs.rs reads on the desktop.
import { mergeSourceNames, packDir, redirect } from './engine.js';

let failed = 0;
const check = (what, got, want) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`}`);
};

const names = ['src/a.ys', 'plugins/ui/plugin.yaml', 'plugins/hex/05-hex.ys', 'plugins/hex/plugin.yaml'];
check('a plain name is the game\'s', packDir('hero.png', names), undefined);
check('a plugin\'s asset', packDir('pack://ui/buttons/blue.png', names), 'plugins/ui/assets/buttons/blue.png');
check('a built-in plugin\'s asset', packDir('pack://hex/tile.png', names), 'plugins/hex/assets/tile.png');
check('a package the game lacks', packDir('pack://nope/x.png', names), null);
for (const bad of ['pack://ui/../x.png', 'pack://ui//x.png', 'pack://ui/', 'pack://../x', 'pack://ui/a\\b.png', 'pack://ui/%2e%2e/%2e%2e/x.png', 'pack://ui/C:x.png', 'pack://ui/a?b.png', 'pack://ui/a#b.png']) {
  check(`refused: ${bad}`, packDir(bad, names), null);
}

// The override map (crates/gay-core/src/pack_override.rs), longest address first.
const map = [['pack://ui/blue/dark', 'dark'], ['pack://ui/click', 'pack://sfx/tick'], ['pack://ui/blue', 'my-blue']];
check('an overridden image', redirect(map, 'pack://ui/blue.png'), 'my-blue.png');
check('its atlas', redirect(map, 'pack://ui/blue.atlas.json'), 'my-blue.atlas.json');
check('to another package', redirect(map, 'pack://ui/click.ogg'), 'pack://sfx/tick.ogg');
check('the deeper address', redirect(map, 'pack://ui/blue/dark.png'), 'dark.png');
check('a name that only starts the same', redirect(map, 'pack://ui/blue2.png'), 'pack://ui/blue2.png');
check('a plain name', redirect(map, 'blue.png'), 'blue.png');
check('no map', redirect(undefined, 'pack://ui/blue.png'), 'pack://ui/blue.png');
check('a renamed file', redirect([['pack://ui/old', 'pack://ui/new']], 'pack://ui/old.png'), 'pack://ui/new.png');

// A hosted game's files in memory join the listed sources in load order.
check('memory files join the sources', mergeSourceNames(['src/20-b.ys', 'plugins/hex/05-hex.ys', 'plugins/hex/plugin.yaml'], ['main.ys', 'src/10-a.ys', 'src/20-b.ys', 'data/x.json', 'plugins/p/05-p.ys']),
  ['plugins/hex/05-hex.ys', 'plugins/p/05-p.ys', 'src/10-a.ys', 'src/20-b.ys', 'plugins/hex/plugin.yaml']);
check('no sources.json, only memory', mergeSourceNames([], ['src/b.ys', 'src/a.ys']), ['src/a.ys', 'src/b.ys']);

if (failed) {
  console.log(`${failed} failed`);
  process.exit(1);
}
