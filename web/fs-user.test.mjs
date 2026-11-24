// node web/fs-user.test.mjs: user:// paths in the browser (web/fs.js route),
// as src/files.rs's user_paths_go_to_the_user_folder test does them on the
// desktop.
import { MemoryFolder, Watches } from './fs.js';

let failed = 0;
const check = (what, got, want) => {
  if (JSON.stringify(got) === JSON.stringify(want)) return;
  failed++;
  console.log(`FAIL ${what}\n  got  ${JSON.stringify(got)}\n  want ${JSON.stringify(want)}`);
};

const game = new MemoryFolder({ 'main.ys': '!ys-0\n' });
const user = new MemoryFolder();
game.user = user;
const a = await game.answer([
  { fs: 'list', id: 'empty', path: 'user://' },
  { fs: 'read', id: 'missing', path: 'user://a.json', as: 'json' },
  { fs: 'write', id: 'w', path: 'user://levels/a.json', json: { n: 1 } },
  { fs: 'read', id: 'r', path: 'user://levels/a.json', as: 'json' },
  { fs: 'list', id: 'list', path: 'user://' },
  { fs: 'rename', id: 'across', path: 'user://levels/a.json', to: 'a.json' },
  { fs: 'rename', id: 'back', path: 'main.ys', to: 'user://main.ys' },
  { fs: 'rename', id: 'mv', path: 'user://levels/a.json', to: 'user://b.json' },
  { fs: 'write', id: 'up', path: 'user://../main.ys', text: 'x' },
  { fs: 'write', id: 'root', path: 'user://', text: 'x' },
]);
check('empty user folder', a.empty, { entries: [] });
check('missing names the user:// path', a.missing, { error: 'read user://a.json: not found' });
check('write', a.w, { ok: true });
check('read back', a.r, { data: { n: 1 } });
check('list', a.list, { entries: [{ name: 'levels', dir: true, size: 0 }] });
check('no rename out', /both paths/.test(a.across.error), true);
check('no rename in', /both paths/.test(a.back.error), true);
check('rename inside', a.mv, { ok: true });
check('moved', [...user.files.keys()], ['b.json']);
check('no ..', typeof a.up.error, 'string');
check('no root write', typeof a.root.error, 'string');
check('game folder untouched', [...game.files.keys()], ['main.ys']);

// Watches see user:// files under their user:// names.
const w = new Watches();
await game.answer([{ fs: 'watch', id: 'u', paths: ['user://'] }], w);
await user.write(['d.json'], '3');
check('watch', await w.poll(game), { u: { changed: ['user://d.json'] } });
await game.answer([{ fs: 'write', id: 'own', path: 'user://d.json', text: '4' }], w);
check('own writes not reported', await w.poll(game), null);

// No user folder (the editor game): user:// paths fail.
const ed = new MemoryFolder();
ed.user = null;
check('none here', /no user:\/\/ folder/.test((await ed.answer([{ fs: 'list', id: 'l', path: 'user://' }])).l.error), true);

if (failed) { console.log(`${failed} failed`); process.exit(1); }
console.log('fs-user: ok');
