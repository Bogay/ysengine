// node web/fs.test.mjs: the browser's fs folders (web/fs.js) with the engine's
// module deciding (crates/gay-core/src/fs_check.rs through web/engine/src/fs.rs). The checks
// themselves are tested in Rust (cargo test fs_check, files, sandbox); this
// runs the page's side, an in-memory folder, through them, with the cases of
// crates/gay-core/src/files.rs's desktop tests. Skipped when web/engine/pkg is not built
// (scripts/build-web.sh).
import { readFile } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import { skip } from './test-skip.mjs';

const pkg = new URL('engine/pkg/', import.meta.url);
if (!existsSync(new URL('gay_engine_web_bg.wasm', pkg))) {
  skip('web-pkg', 'web/engine/pkg is not built (scripts/build-web.sh)');
  process.exit(0);
}
// web/wasm.js fetches the module; node's fetch doesn't read files.
const netFetch = globalThis.fetch;
globalThis.fetch = async (u, init) => {
  const url = new URL(u);
  if (url.protocol !== 'file:') return netFetch(u, init);
  return new Response(await readFile(url));
};
const { HandleFolder, MemoryFolder, Shipped, Watches, fileDialog, isLater, laterAnswer, shippedFiles } = await import('./fs.js');
const { pickedFile } = await import('./picked.js');
const { LOG_LINES, keepLog, reports } = await import('./report.js');
const { loadEngine } = await import('./wasm.js');

let failed = 0;
/** JSON with sorted keys: two maps with the same values are equal in any key order. */
const canon = (v) => JSON.stringify(v, (k, x) => (x && typeof x === 'object' && !Array.isArray(x)
  ? Object.fromEntries(Object.keys(x).sort().map((k) => [k, x[k]])) : x));
const check = (what, got, want) => {
  if (canon(got) === canon(want)) return;
  failed++;
  console.log(`FAIL ${what}\n  got  ${JSON.stringify(got)}\n  want ${JSON.stringify(want)}`);
};

// A save over a YAML file writes only what changed (crates/gay-formats/src/yaml_patch.rs).
{
  const kept = new MemoryFolder({ 'scenes/a.yaml': '# my level\nsize: [8, 8]  # small\nentities:\n- {id: b, pos: [1, 2]}\n' });
  await kept.answer([{ fs: 'write', id: 'w', path: 'scenes/a.yaml', yaml: { size: [8, 8], entities: [{ id: 'b', pos: [3, 2] }] } }]);
  check('a save keeps comments and layout', kept.files.get('scenes/a.yaml'), '# my level\nsize: [8, 8]  # small\nentities:\n- {id: b, pos: [3, 2]}\n');
}

// list, read, write, rename, delete (crates/gay-core/src/files.rs list_read_write_rename_delete).
const f = new MemoryFolder({});
check('writes', await f.answer([
  { fs: 'write', id: 'w', path: 'scenes/one.yaml', yaml: { id: 'x', pos: [1.0, 2.5] } },
  { fs: 'write', id: 't', path: 'notes.txt', text: 'hi' },
  { fs: 'write', id: 'j', path: 'd.json', json: { b: 1, a: [true] } },
  { fs: 'mkdir', id: 'm', path: 'empty/inner' },
]), { w: { ok: true }, t: { ok: true }, j: { ok: true }, m: { ok: true } });
check('yaml text', f.files.get('scenes/one.yaml'), 'id: x\npos: [1, 2.5]\n');
check('json text', f.files.get('d.json'), '{\n  "a": [\n    true\n  ],\n  "b": 1\n}\n');
let a = await f.answer([
  { fs: 'list', id: 'root' },
  { fs: 'read', id: 'y', path: 'scenes/one.yaml', as: 'yaml' },
  { fs: 'read', id: 't', path: 'notes.txt' },
  { fs: 'read', id: 'j', path: 'd.json', as: 'json' },
  { fs: 'read', id: 'gone', path: 'nope.txt' },
  { fs: 'read', id: 'as', path: 'notes.txt', as: 'toml' },
  { fs: 'read', id: 'img', path: 'notes.txt', as: 'image' },
  { fs: 'read', id: 7, path: '../x' },
]);
check('list', a.root.entries, [
  { name: 'd.json', dir: false, size: 36 },
  { name: 'empty', dir: true, size: 0 },
  { name: 'notes.txt', dir: false, size: 2 },
  { name: 'scenes', dir: true, size: 0 },
]);
check('read yaml', a.y, { data: { id: 'x', pos: [1, 2.5] } });
check('read text', a.t, { text: 'hi' });
check('read json', a.j, { data: { a: [true], b: 1 } });
check('not found', a.gone, { error: 'read nope.txt: not found' });
check('unknown as', a.as, { error: 'read: unknown "as" "toml" (use text, yaml, json, bytes, image, alpha or picture)' });
check('not a PNG', a.img, { error: 'read notes.txt: not a PNG image' });
check('a number id, a path out', /no empty, \. or \.\./.test(a['7'].error), true);
a = await f.answer([
  { fs: 'rename', id: 'r', path: 'notes.txt', to: 'old/notes.txt' },
  { fs: 'rename', id: 'clash', path: 'd.json', to: 'scenes/one.yaml' },
  { fs: 'rename', id: 'missing', path: 'nope', to: 'nope2' },
  { fs: 'delete', id: 'full', path: 'empty' },
  { fs: 'delete', id: 'inner', path: 'empty/inner' },
  { fs: 'delete', id: 'root', path: '' },
  { fs: 'frobnicate', id: 'op' },
]);
check('rename', a.r, { ok: true });
check('moved', f.files.has('old/notes.txt') && !f.files.has('notes.txt'), true);
check('rename clash', a.clash, { error: 'rename: scenes/one.yaml already exists' });
check('rename missing', a.missing, { error: 'rename nope: not found' });
check('delete a full folder', a.full, { error: 'delete empty: the folder is not empty' });
check('delete', a.inner, { ok: true });
check('no root delete', a.root, { error: "delete can't remove the folder itself" });
check('unknown op', /^unknown fs operation "frobnicate"/.test(a.op.error), true);

// A PNG's size and a yaml header (read_a_png_size, a_yaml_write_can_start_with_comment_lines).
const png = new Uint8Array(24);
png.set([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, 0x49, 0x48, 0x44, 0x52, 0, 0, 1, 2, 0, 0, 0, 40]);
const bin = new MemoryFolder({ 'a.png': png });
a = await bin.answer([
  { fs: 'read', id: 'i', path: 'a.png', as: 'image' },
  { fs: 'write', id: 'h', path: 'scenes/gen.yaml', yaml: { size: [8, 8] }, header: 'Generated by a tool\n\nedit the source\n' },
  { fs: 'write', id: 'bad', path: 'x.yaml', yaml: {}, header: 3 },
]);
check('PNG size', a.i, { data: { size: [258, 40] } });

// copy: the bytes as they are, never over a file (list_read_write_rename_delete).
const cp = await bin.answer([
  { fs: 'copy', id: 'c', path: 'a.png', to: 'assets/ui/a.png' },
  { fs: 'copy', id: 'again', path: 'a.png', to: 'assets/ui/a.png' },
  { fs: 'copy', id: 'none', path: 'nope.png', to: 'x.png' },
]);
check('copy', cp.c, { ok: true });
check('copied bytes', [...await bin.readBytes(['assets', 'ui', 'a.png'])], [...png]);
check('copy clash', cp.again, { error: 'copy: assets/ui/a.png already exists' });
check('copy missing', cp.none, { error: 'copy nope.png: not found' });
// handle: a file under user:// for an http upload; the screen needs a renderer (the_screen_and_handles).
bin.user = new MemoryFolder({ 'clips/a.png': png });
const up = await bin.answer([
  { fs: 'handle', id: 'h', path: 'user://clips/a.png' },
  { fs: 'handle', id: 'gone', path: 'user://no.png' },
  { fs: 'write', id: 's', path: 'user://s.png', screen: true },
]);
check('handle', [up.h.name, up.h.size], ['a.png', 24]);
const own = pickedFile(up.h.file);
check('its File', [own?.name, own?.type, [...new Uint8Array(await own.arrayBuffer())]], ['a.png', 'image/png', [...png]]);
check('handle missing', up.gone, { error: 'handle user://no.png: not found' });
check('no renderer', up.s, { error: 'write user://s.png: the screen: no renderer here, so nothing is drawn' });
bin.noCapture = true;
const no = await bin.answer([{ fs: 'handle', id: 'h', path: 'user://clips/a.png' }]);
check('handle in a sandbox', no.h.error.includes('--allow capture'), true);
delete bin.noCapture;
delete bin.user;
check('header write', [a.h, a.bad], [{ ok: true }, { error: 'write: header must be a string' }]);
check('header text', bin.files.get('scenes/gen.yaml'), '# Generated by a tool\n#\n# edit the source\nsize: [8, 8]\n');

// user:// paths (user_paths_go_to_the_user_folder).
const game = new MemoryFolder({ 'main.ys': '!ys-0\n' });
const user = new MemoryFolder();
game.user = user;
a = await game.answer([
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
check('user write', a.w, { ok: true });
check('user read back', a.r, { data: { n: 1 } });
check('user list', a.list, { entries: [{ name: 'levels', dir: true, size: 0 }] });
check('no rename out', /both paths/.test(a.across.error), true);
check('no rename in', /both paths/.test(a.back.error), true);
check('rename inside', a.mv, { ok: true });
check('user files', [...user.files.keys()], ['b.json']);
check('no ..', typeof a.up.error, 'string');
check('no root write', typeof a.root.error, 'string');
check('game folder untouched', [...game.files.keys()], ['main.ys']);

// Bytes, written as base64 or a list and read back as they are (bytes_are_written_and_read_as_they_are).
const all = [...Array(256).keys()];
a = await game.answer([
  { fs: 'write', id: 'list', path: 'user://ghosts/run.bin', bytes: all },
  { fs: 'write', id: 'b64', path: 'user://level.bin', bytes: 'AP+A++8=' },
  { fs: 'write', id: 'big', path: 'user://a.bin', bytes: [256] },
  { fs: 'write', id: 'both', path: 'user://a.bin', bytes: [1], text: 'x' },
]);
check('bytes writes', [a.list, a.b64], [{ ok: true }, { ok: true }]);
check('bytes out of range', a.big, { error: 'write: bytes are integers 0 to 255, not 256' });
check('bytes and text', a.both, { error: 'write: bytes or text, yaml, json, not both' });
check('bytes from a list', [...await user.readBytes(['ghosts', 'run.bin'])], all);
check('bytes from base64', [...await user.readBytes(['level.bin'])], [0, 255, 128, 251, 239]);
a = await game.answer([
  { fs: 'read', id: 'b', path: 'user://level.bin', as: 'bytes' },
  { fs: 'read', id: 't', path: 'user://level.bin' },
]);
check('read bytes', a.b, { bytes: 'AP+A++8=', size: 5 });
check('read bytes as text', a.t, { error: 'read user://level.bin: not UTF-8 text' });

// A browser folder: a rename where handles have no move() keeps the bytes, and a watch sees a change
// between bytes that both read as U+FFFD.
const blobs = new Map();
const handle = new HandleFolder({
  async getFileHandle(name, { create } = {}) {
    if (!blobs.has(name) && !create) throw new DOMException('gone', 'NotFoundError');
    return {
      kind: 'file',
      getFile: async () => blobs.get(name),
      createWritable: async () => ({ write: async (v) => { blobs.set(name, new Blob([v])); }, close: async () => {} }),
    };
  },
  async getDirectoryHandle() { throw new DOMException('gone', 'NotFoundError'); },
  async removeEntry(name) { blobs.delete(name); },
  async* entries() { for (const name of blobs.keys()) yield [name, await this.getFileHandle(name)]; },
});
a = await handle.answer([
  { fs: 'write', id: 'w', path: 'a.bin', bytes: [0, 128, 255] },
  { fs: 'rename', id: 'r', path: 'a.bin', to: 'b.bin' },
  { fs: 'read', id: 'b', path: 'b.bin', as: 'bytes' },
]);
check('rename keeps bytes', a, { w: { ok: true }, r: { ok: true }, b: { bytes: 'AID/', size: 3 } });
const seen = new Watches();
await handle.answer([{ fs: 'watch', id: 'w', paths: ['b.bin'] }], seen);
check('nothing changed', await seen.poll(handle), null);
await handle.write(['b.bin'], new Uint8Array([0, 129, 255]));
check('a watch sees bytes change', await seen.poll(handle), { w: { changed: ['b.bin'] } });

const ed = new MemoryFolder();
ed.user = null;
check('no user folder', (await ed.answer([{ fs: 'list', id: 'l', path: 'user://' }])).l, { error: '"user://": there is no user:// folder here' });

// engine://log.txt and system.yaml: what the page knows (web/report.js).
{
  const said = [];
  const game = { renderer: { backend: 'Gl', adapter: 'Test GPU' }, canvas: { width: 8, height: 6 } };
  const log = keepLog(game, (t) => said.push(t));
  for (let i = 0; i < LOG_LINES; i++) log(`line ${i}`);
  log('two\nlines');
  check('the log goes on as before', [said.length, said.at(-1)], [LOG_LINES + 1, 'two\nlines']);
  const f = Object.assign(new MemoryFolder(), reports(game));
  const asks = [
    { fs: 'read', id: 'log', path: 'engine://log.txt', as: 'text' },
    { fs: 'read', id: 'sys', path: 'engine://system.yaml', as: 'yaml' },
  ];
  const got = await f.answer(asks);
  const lines = got.log.text.split('\n');
  check('the last lines are kept', [lines.length, lines[0], lines.slice(-3)], [LOG_LINES + 1, 'line 2', ['two', 'lines', '']]);
  const sys = got.sys.data;
  check('the system file', [sys.os, sys.gpu.name, sys.window, typeof sys.engine], ['web', 'Test GPU', [8, 6], 'string']);
  f.noCapture = true;
  check('neither in a sandbox', Object.values(await f.answer(asks)).every((a) => a.error.includes('--allow capture')), true);
  check('not known without a page', (await new MemoryFolder().answer(asks)).log, { error: 'read engine://log.txt: not known here' });
}

// engine://notices.yaml: the module's own copy, read-only.
a = await new MemoryFolder({}).answer([
  { fs: 'read', id: 'y', path: 'engine://notices.yaml', as: 'yaml' },
  { fs: 'write', id: 'w', path: 'engine://notices.yaml', text: 'x' },
]);
check('engine notices', typeof a.y.data?.native?.crates?.[0]?.name, 'string');
check('engine notices list the plugins', a.y.data?.plugins?.map((p) => p.name).includes('spatial'), true);
check('engine read-only', /read-only/.test(a.w.error), true);

// Watches (watches_report_outside_changes_only), user:// ones too.
const folder = new MemoryFolder({ 'scenes/a.yaml': 'n: 1\n', 'main.ys': '!ys-0\n' });
const w = new Watches();
check('watch answers ok', await folder.answer([{ fs: 'watch', id: 'disk', paths: ['scenes', 'main.ys', 'prefabs'] }], w), { disk: { ok: true } });
check('nothing changed yet', await w.poll(folder), null);
await folder.write(['scenes', 'a.yaml'], 'n: 2\n');
await folder.write(['scenes', 'b.yaml'], 'n: 3\n');
await folder.write(['prefabs', 'coin.yaml'], 'id: coin\n');
check('outside changes', await w.poll(folder), { disk: { changed: ['prefabs/coin.yaml', 'scenes/a.yaml', 'scenes/b.yaml'] } });
check('reported once', await w.poll(folder), null);
await folder.answer([
  { fs: 'write', id: 'w', path: 'scenes/a.yaml', text: 'n: 333\n' },
  { fs: 'rename', id: 'r', path: 'scenes/b.yaml', to: 'scenes/c.yaml' },
  { fs: 'delete', id: 'd', path: 'prefabs/coin.yaml' },
], w);
check('own writes', await w.poll(folder), null);
await folder.remove(['main.ys']);
check('a removed file', await w.poll(folder), { disk: { changed: ['main.ys'] } });
check('bad paths', (await folder.answer([{ fs: 'watch', id: 'x', paths: ['a', 1] }], w)).x, { error: 'watch: paths are strings' });
await folder.answer([{ fs: 'watch', id: 'disk', paths: [] }], w);
await folder.write(['main.ys'], 'x');
check('no paths stop it', [w.size, await w.poll(folder)], [0, null]);
check('without watches, a watch fails', Object.keys((await folder.answer([{ fs: 'watch', id: 'x', paths: [] }])).x), ['error']);
const uw = new Watches();
await game.answer([{ fs: 'watch', id: 'u', paths: ['user://'] }], uw);
await user.write(['d.json'], '3');
check('user watch', await uw.poll(game), { u: { changed: ['user://d.json'] } });
await game.answer([{ fs: 'write', id: 'own', path: 'user://d.json', text: '4' }], uw);
check('own user writes not reported', await uw.poll(game), null);

// code requests: "root" picks the folder whose YS files reach the analysis,
// and "files" outside main.ys, src/*.ys, plugins/<name>/*.ys are refused
// (crates/gay-core/src/files.rs code_root_checks_another_folder_and_refuses_unchecked_files).
const code = new MemoryFolder({ 'main.ys': 'own', 'machine/main.ys': 'm', 'machine/src/h.ys': 'h', 'machine/notes.txt': 'n' });
code.user = new MemoryFolder({ 'prog/main.ys': 'u' });
code.codeIntel = (r, files) => ({ files: Object.keys(files).sort() });
a = await code.answer([
  { fs: 'code', id: 'own', op: 'lint' },
  { fs: 'code', id: 'sub', op: 'lint', root: 'machine' },
  { fs: 'code', id: 'user', op: 'lint', root: 'user://prog' },
  { fs: 'code', id: 'nodir', op: 'lint', root: 'nope' },
  { fs: 'code', id: 'file', op: 'lint', root: 'main.ys' },
  { fs: 'code', id: 'up', op: 'lint', root: '../x' },
  { fs: 'code', id: 'num', op: 'lint', root: 3 },
  { fs: 'code', id: 'ignored', op: 'lint', files: { 'machine/src/bot.ys': '' } },
]);
check('code own', a.own, { files: ['main.ys'] });
check('code root', a.sub, { files: ['main.ys', 'src/h.ys'] });
check('code user root', a.user, { files: ['main.ys'] });
check('code root missing', a.nodir, { error: 'code: root "nope" is not a folder' });
check('code root a file', a.file, { error: 'code: root "main.ys" is not a folder' });
check('code root out', /^code: root "\.\.\/x": no empty/.test(a.up.error), true);
check('code root a number', a.num, { error: 'code: root must be a string, got 3' });
check('code unchecked files', /machine\/src\/bot\.ys.*not checked/.test(a.ignored.error), true);

// A web export's shipped files (game/files.json): listed with their sizes,
// fetched on the first read only, text when UTF-8, else bytes (#466, #508).
const served = { 'http://x/game/decks/a.md': new TextEncoder().encode('# Hi\n'), 'http://x/game/b.bin': new Uint8Array([0xff, 0, 1]) };
const fetched = [];
globalThis.fetch = async (url) => {
  fetched.push(String(url));
  const body = served[String(url)];
  return { ok: !!body, status: body ? 200 : 404, arrayBuffer: async () => body.buffer, json: async () => JSON.parse(new TextDecoder().decode(body)) };
};
const shipped = new MemoryFolder({
  'decks/a.md': new Shipped('http://x/game/decks/a.md', 5),
  'b.bin': new Shipped('http://x/game/b.bin', 3),
  'gone.txt': new Shipped('http://x/game/gone.txt', 1),
});
a = await shipped.answer([{ fs: 'list', id: 'l', path: 'decks' }, { fs: 'list', id: 'r' }, { fs: 'read', id: 't', path: 'decks/a.md' }]);
check('shipped list', a.l, { entries: [{ name: 'a.md', dir: false, size: 5 }] });
check('shipped root', a.r.entries.map((e) => e.name).sort(), ['b.bin', 'decks', 'gone.txt']);
check('shipped read', a.t, { text: '# Hi\n' });
await shipped.read(['decks', 'a.md']);
check('shipped fetched once', fetched, ['http://x/game/decks/a.md']);
check('shipped bytes', [...(await shipped.readBytes(['b.bin']))], [0xff, 0, 1]);
a = await shipped.answer([{ fs: 'read', id: 'g', path: 'gone.txt' }]);
check('shipped missing', /gone\.txt: 404/.test(a.g.error), true);

// The list itself: the paths under the game's folder, none that climbs out, and
// none at all where the folder has no files.json (web/engine.js asks it which
// assets the export has before it fetches one).
served['http://x/game/files.json'] = new TextEncoder().encode(JSON.stringify([['assets/a b.obj', 7], ['../x', 1], ['main.ys', 2]]));
const list = await shippedFiles({ gameUrl: new URL("http://x/game/") });
check('shipped names', Object.keys(list), ['assets/a b.obj', 'main.ys']);
check('shipped url and size', [String(list['assets/a b.obj'].url), list['assets/a b.obj'].size], ['http://x/game/assets/a%20b.obj', 7]);
check('no files.json', await shippedFiles({ gameUrl: new URL("http://x/other/") }), {});

// save-as, offer and open-file (crates/gay-core/src/dialogs.rs on the desktop), with a fake page.
{
  const m = await loadEngine();
  const saved = [];
  const fakeDoc = (pick) => ({
    body: { append() {} },
    createElement(tag) {
      const el = { style: {}, remove() {}, listeners: {}, addEventListener(t, f) { this.listeners[t] = f; } };
      el.click = () => {
        if (tag === 'a') saved.push([el.download, el.href]);
        else { el.files = pick ? [pick] : []; el.listeners[pick ? 'change' : 'cancel']?.(); }
      };
      return el;
    },
  });
  const folder = new MemoryFolder({ 'out/a.svg': '<svg/>' });
  folder.user = new MemoryFolder({ 'exports/b.txt': 'b' });
  const ask = async (r, win) => {
    const req = JSON.parse(m.fsCheck(JSON.stringify(r), true));
    return req.error != null ? { error: req.error } : fileDialog(m, folder, req, win);
  };
  const plain = { document: fakeDoc(null) };
  // A bus recorded into the player's folder: two answers, the file between them.
  {
    const sound = { fs: 'write', id: 'b', path: 'user://b.wav', sound: { secs: 2 } };
    const stop = { fs: 'stop-sound', id: 'b' };
    let done, fails = null, on = true;
    const game = { fsEvents: {}, audio: {
      record: async (id, bus, secs) => { if (fails) throw new Error(fails); check('records what was asked', [id, bus, secs], ['b', 'master', 2]); return { ended: new Promise((ok) => { done = ok; }) }; },
      stopRecording: () => on } };
    const later = (r) => laterAnswer(game, m, folder, JSON.parse(m.fsCheck(JSON.stringify(r), true)));
    check('which are later', [sound, stop, { fs: 'offer' }, { fs: 'write', text: 'a' }].map(isLater), [true, true, true, false]);
    const answer = later(sound);
    await new Promise((ok) => setTimeout(ok));
    check('recording', game.fsEvents, { b: { recording: true } });
    done({ wav: new Uint8Array([82, 73]), secs: 1.5 });
    check('its file', [await answer, [...await folder.user.readBytes(['b.wav'])]], [{ ok: true, secs: 1.5 }, [82, 73]]);
    check('a stop has no answer of its own', await later(stop), null);
    on = false;
    check('nothing to stop', await later(stop).catch((e) => e.message), 'stop-sound: nothing records as "b"');
    game.fsEvents = {};
    game.audio.record = ((record) => async (...a) => (fails === 'restarted' ? null : record(...a)))(game.audio.record);
    fails = 'restarted';
    check('a restart while it starts: no answer', [await later(sound), game.fsEvents], [null, {}]);
    fails = 'no sound';
    check('no sound', await later(sound).catch((e) => e.message), 'write user://b.wav: no sound');
    check('a header for the samples', m.wavHeader(48000, 2, 10).length, 44);
  }
  check('save-as downloads', await ask({ fs: 'save-as', name: 'board.yaml', text: 'n: 1\n' }, plain), { ok: true, name: 'board.yaml' });
  check('the download is named', saved.at(-1)[0], 'board.yaml');
  check('offer downloads the file', await ask({ fs: 'offer', path: 'user://exports/b.txt' }, plain), { ok: true, name: 'b.txt' });
  check('offer of a missing file', /offer out\/gone.svg: not found/.test((await ask({ fs: 'offer', path: 'out/gone.svg' }, plain).catch((e) => ({ error: e.message }))).error), true);
  const written = [];
  const picker = (name, fail) => ({ document: fakeDoc(null), showSaveFilePicker: async ({ suggestedName }) => {
    if (fail) { const e = new Error('no'); e.name = fail; throw e; }
    return { name: name ?? suggestedName, createWritable: async () => ({ write: async (b) => written.push(new TextDecoder().decode(b)), close: async () => {} }) };
  } });
  check('save-as through a picker', await ask({ fs: 'offer', path: 'out/a.svg', name: 'mine.svg' }, picker('there.svg')), { ok: true, name: 'there.svg' });
  check('writes the bytes', written, ['<svg/>']);
  check('a cancelled picker', await ask({ fs: 'save-as', name: 'x.txt', text: 'x' }, picker(null, 'AbortError')), { cancelled: true });
  check('no gesture left: downloads', await ask({ fs: 'save-as', name: 'y.txt', text: 'y' }, picker(null, 'SecurityError')), { ok: true, name: 'y.txt' });
  const file = { name: 'level.yaml', size: 4, arrayBuffer: async () => new TextEncoder().encode('n: 2').buffer };
  check('open-file reads the pick', await ask({ fs: 'open-file', accept: ['.yaml'], as: 'yaml' }, { document: fakeDoc(file) }), { name: 'level.yaml', data: { n: 2 } });
  check('open-file cancelled', await ask({ fs: 'open-file' }, { document: fakeDoc(null) }), { cancelled: true });
  // "as" "file": a handle to the File (web/picked.js), not its bytes.
  const picture = new File([new Uint8Array([1, 2, 3])], 'cat.png', { type: 'image/png' });
  const handled = await ask({ fs: 'open-file', as: 'file' }, { document: fakeDoc(picture) });
  const dot = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==', 'base64');
  const pic = await ask({ fs: 'open-file', as: 'picture', side: 8 }, { document: fakeDoc({ name: 'dot.png', size: dot.length, arrayBuffer: async () => dot }) });
  check('open-file as picture', [pic.name, pic.size, pic.bytes?.startsWith('iVBORw0KGgo')], ['dot.png', [1, 1], true]);
  check('open-file as file', [handled.name, handled.size, /^file-\d+-[0-9a-f]{8}$/.test(handled.file)], ['cat.png', 3, true]);
  check('the handle names the File', pickedFile(handled.file) === picture, true);
  check('a bad request', (await ask({ fs: 'save-as', text: 'x' }, plain)).error, 'save-as needs a name to offer, like "level.yaml"');
}

console.log(failed ? `${failed} failed` : 'fs: ok');
process.exit(failed ? 1 : 0);
