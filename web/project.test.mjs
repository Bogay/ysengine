// node web/project.test.mjs: the studio's projects (web/project.js) and how
// its edits reach a game (web/engine.js overlayYaml, sceneDiff,
// mergeSceneEdit).
import { Copies, MemoryStore, Project, gameFromArchive, editable, fileKind, newFileProblem, pathTree, starterText } from './project.js';
import { mergeSceneEdit, overlayYaml, sceneDiff } from './engine.js';
import { ProjectFolder } from './project-folder.js';

let failed = 0;
const check = (what, got, want) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`}`);
};

// What each file is to the studio.
const kinds = {
  'main.ys': 'code', 'src/10-a.ys': 'code', 'plugins/hex/05-hex.ys': 'code', 'plugins/hex/plugin.yaml': 'code',
  'scenes/level.yaml': 'scene', 'prefabs/ball.yml': 'scene', 'particles/fire.yaml': 'scene', 'vfx/hit.yaml': 'scene',
  'input.yaml': 'scene', 'dialogue/intro.yarn': 'scene', 'story/main.ir.json': 'scene',
  'data/cards.json': 'data', 'data/cards.yaml': 'data', 'lang/es.yaml': 'data',
  'assets/hero.png': 'binary', 'assets/font.ttf': 'binary', 'assets/level.ldtk': 'text', 'README.md': 'text',
  'src/deep/x.ys': 'text', 'scenes/deep/x.yaml': 'text', 'plugins/hex/assets/t.png': 'binary', 'dialogue/.yarn': 'text',
};
check('fileKind', Object.fromEntries(Object.keys(kinds).map((p) => [p, fileKind(p)])), kinds);
check('editable: code, scenes and data only', ['main.ys', 'data/a.json', 'README.md', 'assets/a.png'].map(editable), [true, true, false, false]);
check('starter text', ['src/a.ys', 'data/a.json', 'scenes/a.yaml'].map(starterText), ['!ys-0\n\n', '{}\n', '']);

// A project over a fake site.
const site = { 'files.json': JSON.stringify([['main.ys', 10], ['scenes/level.yaml', 5], ['assets/a.png', 99], ['../x', 1]]), 'main.ys': 'main text', 'scenes/level.yaml': 'a: 1\n' };
const fetchFn = async (url) => {
  const path = decodeURIComponent(new URL(url).pathname.replace(/^\/g\//, ''));
  return path in site ? { ok: true, status: 200, text: async () => site[path], json: async () => JSON.parse(site[path]) } : { ok: false, status: 404 };
};
const store = new MemoryStore();
const p = await new Project('g', 'http://x/g/', store, fetchFn).open();
check('paths: the listed ones, no ..', p.paths(), ['assets/a.png', 'main.ys', 'scenes/level.yaml']);
check('read: the site\'s text', await p.read('main.ys'), 'main text');
await p.write('main.ys', 'new text');
check('an edit is read back and kept', [await p.read('main.ys'), p.isEdited('main.ys'), await store.all('g')], ['new text', true, { 'main.ys': 'new text' }]);
await p.write('main.ys', 'main text');
check('the site\'s text again is no edit', [p.isEdited('main.ys'), await store.all('g')], [false, {}]);
check('a new file can\'t clash or leave the folder', [
  newFileProblem('main.ys', p), newFileProblem('../a.ys', p), newFileProblem('a/b.png', p) != null, newFileProblem('src/new.ys', p),
], ['main.ys is already there', '../a.ys: a path inside the game\'s folder, with no empty parts or ..', true, null]);
await p.write('src/new.ys', '!ys-0\n');
check('a new file', [p.isNew('src/new.ys'), p.paths().includes('src/new.ys'), p.overlay()], [true, true, { 'src/new.ys': '!ys-0\n' }]);
const again = await new Project('g', 'http://x/g/', store, fetchFn).open();
check('edits come back on the next visit', again.overlay(), { 'src/new.ys': '!ys-0\n' });
await again.revert('src/new.ys');
check('revert of a new file takes it away', [again.has('src/new.ys'), await store.all('g')], [false, {}]);
check('another game\'s edits are its own', await store.all('h'), {});
check('pathTree', pathTree(['main.ys', 'src/a.ys', 'src/b.ys', 'assets/x/y.png']), {
  dirs: { src: { dirs: {}, files: ['src/a.ys', 'src/b.ys'] }, assets: { dirs: { x: { dirs: {}, files: ['assets/x/y.png'] } }, files: [] } },
  files: ['main.ys'],
});

// A folder without files.json lists its code from sources.json (a bundle).
{
  const bundle = { 'sources.json': JSON.stringify(['src/a.ys']), 'main.ys': 'm' };
  const f = async (url) => {
    const path = new URL(url).pathname.replace(/^\/b\//, '');
    return path in bundle ? { ok: true, status: 200, json: async () => JSON.parse(bundle[path]), text: async () => bundle[path] } : { ok: false, status: 404 };
  };
  check('no files.json: sources.json\'s files', (await new Project('b', 'http://x/b/', new MemoryStore(), f).open()).paths(), ['main.ys', 'src/a.ys']);
}

// The studio's copies.
{
  const mem = new Map();
  const storage = { getItem: (k) => mem.get(k) ?? null, setItem: (k, v) => mem.set(k, v) };
  const c = new Copies(storage);
  const a = c.add('pong', 'My Pong!', 1);
  const b = c.add('pong', 'my pong', 2);
  check('copies get names from their titles, unique', [a.id, b.id, a.title], ['my-pong', 'my-pong-2', 'My Pong!']);
  check('and are kept', new Copies(storage).all().map((x) => [x.id, x.from]), [['my-pong', 'pong'], ['my-pong-2', 'pong']]);
  c.remove('my-pong');
  check('remove', [c.get('my-pong'), c.get('my-pong-2')?.from], [null, 'pong']);
  mem.set(Copies.KEY, 'not json');
  check('a broken list is no copies', c.all(), []);
}

// A zip's files as a game's.
{
  const enc = (t) => new TextEncoder().encode(t);
  const g = gameFromArchive([['pong/main.ys', enc('!ys-0\n')], ['pong/assets/a.png', new Uint8Array([137, 80])], ['pong/.git/HEAD', enc('x')], ['pong/data/x.json', new Uint8Array([0xff, 0xfe])]]);
  check('the one folder comes off, text is text, bytes stay bytes', [...g.files].map(([p, v]) => [p, typeof v]), [['main.ys', 'string'], ['assets/a.png', 'object'], ['data/x.json', 'object']]);
  check('no main.ys: refused', (() => { try { gameFromArchive([['a/b.ys', enc('x')]]); return 'ok'; } catch (e) { return /no main\.ys/.test(e.message); } })(), true);
  const p = await new Project('z', 'http://x/z/', new MemoryStore(), async () => { throw new Error('no fetching'); }, { siteless: true }).open();
  check('a siteless project has no site\'s files', p.paths(), []);
  for (const [path, v] of g.files) await p.write(path, v);
  check('its bytes count as bytes, and stay out of the overlay', [p.size('assets/a.png'), Object.keys(p.overlay())], [2, ['main.ys']]);
}

// The project as the scene editor's folder (web/project-folder.js).
{
  const told = [];
  const f = new ProjectFolder(await new Project('f', 'http://x/g/', new MemoryStore(), fetchFn).open(), (paths) => told.push(...paths));
  const names = (es) => es.map((e) => `${e.name}${e.dir ? '/' : ''}`).sort();
  check('list: the project\'s files and folders', names(await f.list([])), ['assets/', 'main.ys', 'scenes/']);
  check('read: the site\'s text', await f.read(['scenes', 'level.yaml']), 'a: 1\n');
  await f.write(['scenes', 'level.yaml'], 'a: 2\n');
  check('a write is an edit, and the studio hears of it', [await f.project.read('scenes/level.yaml'), told], ['a: 2\n', ['scenes/level.yaml']]);
  await f.write(['assets', 'b.png'], new Uint8Array([137, 80, 78]));
  check('bytes are written as bytes (an imported asset)', [f.project.size('assets/b.png'), (await f.project.read('assets/b.png')) instanceof Uint8Array], [3, true]);
  check('a missing file is not found', await f.read(['nope.yaml']).then(() => 'read', (e) => e.name), 'NotFoundError');
  await f.mkdir(['scenes', 'more']);
  check('mkdir makes an empty folder', names(await f.list(['scenes'])), ['level.yaml', 'more/']);
  await f.write(['scenes', 'two.yaml'], 'b: 1\n');
  await f.rename(['scenes', 'two.yaml'], ['scenes', 'three.yaml']);
  check('a new file renames', [f.project.has('scenes/two.yaml'), await f.project.read('scenes/three.yaml')], [false, 'b: 1\n']);
  check('the site\'s files don\'t', await f.rename(['main.ys'], ['x.ys']).then(() => 'renamed', (e) => /site's files/.test(e.message)), true);
  await f.remove(['scenes', 'three.yaml']);
  check('a new file is removed', f.project.has('scenes/three.yaml'), false);
}

// Edits over scenes.json's texts, where web/sources.py puts each file.
const yaml = { scenes: { level: 'old' }, prefabs: {}, lang: { en: 'hi: Hi' }, data: { 'a.yaml': 'x' }, dialogue: { intro: 'old' } };
check('overlayYaml', overlayYaml(yaml, {
  'scenes/level.yaml': 'new', 'scenes/two.yml': 'two', 'lang/es.yaml': 'hi: Hola', 'data/b.yaml': 'y', 'data/c.json': '{}',
  'input.yaml': 'actions: {}', 'dialogue/intro.yarn': 'new', 'story/s.ir.json': '{}', 'main.ys': 'code', 'scenes/deep/x.yaml': 'no',
}), {
  scenes: { level: 'new', two: 'two' }, prefabs: {}, lang: { en: 'hi: Hi', es: 'hi: Hola' }, data: { 'a.yaml': 'x', 'b.yaml': 'y' },
  dialogue: { intro: 'new' }, input: 'actions: {}', story: { s: '{}' },
});
check('overlayYaml leaves its input as it was', yaml.scenes.level, 'old');

// What a scene edit sends (crates/gay-core/src/scenes.rs diff).
const a = { scenes: { level: { n: 1 }, gone: {} }, prefabs: {}, animations: {}, tilesets: {}, particles: {}, vfx: {}, input: {}, dialogue: {}, story: {} };
const b = { ...a, scenes: { level: { n: 2 }, added: { m: 1 } }, input: { actions: {} }, dialogue: { intro: 'x' } };
check('sceneDiff', sceneDiff(a, b), {
  scenes: { level: { n: 2 }, added: { m: 1 }, gone: null }, prefabs: {}, animations: {}, tilesets: {}, particles: {}, vfx: {},
  input: { actions: {} }, dialogue: { intro: 'x' },
});
check('sceneDiff: nothing changed', sceneDiff(a, structuredClone(a)), null);
check('mergeSceneEdit: the later file wins', mergeSceneEdit({ scenes: { a: 1, b: 1 }, input: { x: 1 } }, { scenes: { b: 2 }, input: { y: 1 } }), { scenes: { a: 1, b: 2 }, input: { y: 1 } });

console.log(failed ? `${failed} failed` : 'all passed');
process.exit(failed ? 1 : 0);
