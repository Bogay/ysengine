// node web/fs-watch.test.mjs: fs watch requests in the browser (web/fs.js
// Watches), as src/files.rs's watches_report_outside_changes_only test does
// them on the desktop.
import { MemoryFolder, Watches, pngSize } from './fs.js';

let failed = 0;
const check = (what, got, want) => {
  if (JSON.stringify(got) === JSON.stringify(want)) return;
  failed++;
  console.log(`FAIL ${what}\n  got  ${JSON.stringify(got)}\n  want ${JSON.stringify(want)}`);
};

const folder = new MemoryFolder({ 'scenes/a.yaml': 'n: 1\n', 'main.ys': '!ys-0\n' });
const w = new Watches();
check('watch answers ok', await folder.answer([{ fs: 'watch', id: 'disk', paths: ['scenes', 'main.ys', 'prefabs'] }], w), { disk: { ok: true } });
check('nothing changed yet', await w.poll(folder), null);

// Someone else edits a scene (same size), adds one, and a folder appears.
await folder.write(['scenes', 'a.yaml'], 'n: 2\n');
await folder.write(['scenes', 'b.yaml'], 'n: 3\n');
await folder.write(['prefabs', 'coin.yaml'], 'id: coin\n');
check('outside changes', await w.poll(folder), { disk: { changed: ['prefabs/coin.yaml', 'scenes/a.yaml', 'scenes/b.yaml'] } });
check('reported once', await w.poll(folder), null);

// The game's own writes, renames and deletes are not reported.
await folder.answer([
  { fs: 'write', id: 'w', path: 'scenes/a.yaml', text: 'n: 333\n' },
  { fs: 'rename', id: 'r', path: 'scenes/b.yaml', to: 'scenes/c.yaml' },
  { fs: 'delete', id: 'd', path: 'prefabs/coin.yaml' },
], w);
check('own writes', await w.poll(folder), null);

await folder.remove(['main.ys']);
check('a removed file', await w.poll(folder), { disk: { changed: ['main.ys'] } });

await folder.answer([{ fs: 'watch', id: 'disk', paths: [] }], w);
await folder.write(['main.ys'], 'x');
check('no paths stop it', [w.size, await w.poll(folder)], [0, null]);
check('without watches, a watch fails', Object.keys((await folder.answer([{ fs: 'watch', id: 'x', paths: [] }])).x), ['error']);

// Reading a PNG's size (the editor's sprite sheet slicer), as src/files.rs does.
const png = new Uint8Array(24);
png.set([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, 0x49, 0x48, 0x44, 0x52, 0, 0, 1, 2, 0, 0, 0, 40]);
check('a PNG header gives its size', pngSize(png), [258, 40]);
check('anything else gives null', pngSize(new TextEncoder().encode('not a png at all, really no')), null);
const bin = new MemoryFolder({ 'a.png': 'nope' });
check('read as image', (await bin.answer([{ fs: 'read', id: 'i', path: 'a.png', as: 'image' }])).i, { error: 'read a.png: not a PNG image' });

console.log(failed ? `${failed} failed` : 'ok');
process.exit(failed ? 1 : 0);
