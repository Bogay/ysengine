// node web/game-packs.test.mjs: kept game packages in the page's storage
// (web/pack-store.js, web/game-packs.js) over a fake OPFS in memory, since node
// has none. What only a browser shows (the real OPFS, a reload, a hosted game
// from a stored copy) is in web/game-pack.e2e.mjs.
import { createHash } from 'node:crypto';
import { HandleFolder } from './fs.js';
import { GamePacks, KeptGame } from './game-packs.js';
import { MAX_STORED, PackStore, keptName, treeHash } from './pack-store.js';

let failed = 0;
const check = (what, got, want) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`}`);
};

// A fake OPFS: the parts of FileSystemDirectoryHandle web/fs.js uses.
const missing = (n) => Object.assign(new Error(`${n}: not found`), { name: 'NotFoundError' });
class FakeFile {
  constructor() { this.kind = 'file'; this.bytes = new Uint8Array(); }
  async getFile() {
    const b = this.bytes;
    return { size: b.length, text: async () => new TextDecoder().decode(b), arrayBuffer: async () => b.slice().buffer };
  }
  async createWritable() {
    const me = this;
    return {
      async write(d) { me.next = typeof d === 'string' ? new TextEncoder().encode(d) : new Uint8Array(d); },
      async close() { me.bytes = me.next; },
    };
  }
}
class FakeDir {
  constructor(moves = true, fail = null, moveFails = false) {
    this.kind = 'directory';
    this.kids = new Map();
    this.moves = moves;
    this.fail = fail;
    this.moveFails = moveFails;
    if (moves) this.move = moveFails ? async () => { throw new Error('moving a folder is not supported'); }
      : async (to, name) => { for (const [n, k] of to.kids) if (k === this) to.kids.delete(n); to.kids.set(name, this); };
  }
  async getDirectoryHandle(n, { create } = {}) {
    let k = this.kids.get(n);
    if (!k && create) this.kids.set(n, (k = new FakeDir(this.moves, this.fail, this.moveFails)));
    if (!k || k.kind !== 'directory') throw missing(n);
    return k;
  }
  async getFileHandle(n, { create } = {}) {
    let k = this.kids.get(n);
    if (!k && create) {
      if (this.fail?.()) throw Object.assign(new Error('quota'), { name: 'QuotaExceededError' });
      this.kids.set(n, (k = new FakeFile()));
    }
    if (!k || k.kind !== 'file') throw missing(n);
    return k;
  }
  async removeEntry(n) {
    if (!this.kids.delete(n)) throw missing(n);
  }
  async *entries() { yield* this.kids; }
}
/** Names of every file under d, as paths. */
const tree = (d, up = '') => [...d.kids].flatMap(([n, k]) => (k.kind === 'directory' ? tree(k, `${up}${n}/`) : [`${up}${n}`]));

const files = new Map([
  ['main.ys', new TextEncoder().encode('!ys-0\ndefn config(): {}\n')],
  ['assets/dot.png', Uint8Array.from([137, 80, 78, 71, 0, 255, 1, 2])],
]);
const hash = await treeHash(files);
const answer = { ok: true, status: 200, pack: 'farm', hash, size: 99, files: 2, game: { title: 'Farm' }, signature: { verified: false, why: 'unsigned' } };

// The name and the hash are the desktop's (runtime_packs.rs kept, package.rs tree_hash).
check('kept name', await keptName(hash), createHash('sha256').update(hash).digest('hex'));
{
  const h = createHash('sha256');
  for (const p of ['assets/dot.png', 'main.ys']) {
    const b = files.get(p);
    const len = Buffer.alloc(8);
    len.writeBigUInt64LE(BigInt(b.length));
    h.update(p).update(Uint8Array.of(0)).update(len).update(b);
  }
  check('tree hash', hash, `sha256-${h.digest('base64')}`);
}

const warnings = [];
const open = (root) => new PackStore(new HandleFolder(root), (t) => warnings.push(t));
/** One page load over `root`: a fresh GamePacks and store. */
const load = (root) => new GamePacks(null, open(root));
const keep = async (packs, h = hash, f = files, a = answer) => {
  packs.set(h, new KeptGame(f, a));
  return (await packs.stored).put(h, f, a);
};

for (const moves of [true, false]) {
  const why = moves ? '' : ' (no folder move)';
  const root = new FakeDir(moves);
  const first = load(root);
  check(`kept${why}`, await keep(first), true);
  check(`no tmp folder left${why}`, [...root.kids.keys()], [await keptName(hash)]);
  check(`the files and the marker${why}`, tree(root.kids.get(await keptName(hash))).sort(),
    ['.gay/answer.json', '.gay/done', '.gay/verdict.json', 'assets/dot.png', 'main.ys']);

  // A reload: a new GamePacks with nothing in memory, over the same storage.
  const again = load(root);
  check(`nothing in memory${why}`, again.has(hash), false);
  const a = await again.keptAnswer({ name: 'farm2', hash });
  const { size: _, signature, ...rest } = answer;
  check(`answered from storage${why}`, a, { ...rest, signature, pack: 'farm2', kept: true, delta: false, fetched: 0 });
  check(`now in memory${why}`, [...again.get(hash).files.keys()].sort(), ['assets/dot.png', 'main.ys']);
  check(`its bytes${why}`, [...again.get(hash).files.get('assets/dot.png')], [...files.get('assets/dot.png')]);
  check(`another hash is not kept${why}`, await again.keptAnswer({ name: 'x', hash: 'sha256-other' }), null);
  check(`no hash is not kept${why}`, await again.keptAnswer({ name: 'x' }), null);

  // A stored file changed: it fails the check and the request goes out.
  const dir = root.kids.get(await keptName(hash));
  const main = dir.kids.get('main.ys');
  const was = main.bytes;
  main.bytes = new TextEncoder().encode('!ys-0\ndefn config(): {evil: 1}\n');
  const tampered = load(root);
  check(`a changed file fails the hash${why}`, await tampered.keptAnswer({ name: 'farm', hash }), null);
  check(`and is not in memory${why}`, tampered.has(hash), false);
  // A file added.
  main.bytes = was;
  dir.kids.set('extra.ys', Object.assign(new FakeFile(), { bytes: Uint8Array.of(1) }));
  check(`an added file fails the hash${why}`, await load(root).keptAnswer({ name: 'farm', hash }), null);
  dir.kids.delete('extra.ys');
  // A file gone.
  dir.kids.delete('assets');
  check(`a missing file fails the hash${why}`, await load(root).keptAnswer({ name: 'farm', hash }), null);
  // Downloaded again, the copy is whole again.
  check(`kept again${why}`, await keep(load(root)), true);
  check(`answered again${why}`, (await load(root).keptAnswer({ name: 'farm', hash }))?.kept, true);

  // A copy without its done marker is not used.
  root.kids.get(await keptName(hash)).kids.get('.gay').kids.delete('done');
  check(`no marker, not used${why}`, await load(root).keptAnswer({ name: 'farm', hash }), null);
  check(`kept over it${why}`, await keep(load(root)), true);
  check(`and used${why}`, (await load(root).keptAnswer({ name: 'farm', hash }))?.kept, true);

  // pack-forget removes the stored copy too, from a page that had not loaded it.
  const forgetter = load(root);
  await forgetter.forget(hash);
  check(`forgotten${why}`, [...root.kids.keys()], []);
  check(`not answered after a forget${why}`, await load(root).keptAnswer({ name: 'farm', hash }), null);
  check(`forgetting what is not kept is quiet${why}`, await forgetter.forget(hash), undefined);
}

// A forget in the page that holds it drops memory and storage.
{
  const root = new FakeDir();
  const p = load(root);
  await keep(p);
  await p.forget(hash);
  check('forget: memory and storage', [p.has(hash), root.kids.size], [false, 0]);
  await p.forget('nope');
}

// Leftover tmp folders go at startup; a young one (another tab's) stays.
{
  const root = new FakeDir();
  root.kids.set(`tmp-${Date.now() - 3_600_000}-0`, new FakeDir());
  root.kids.set('tmp-junk', new FakeDir());
  const young = `tmp-${Date.now()}-0`;
  root.kids.set(young, new FakeDir());
  root.kids.set('0'.repeat(64), new FakeDir());
  await open(root).sweep();
  check('sweep', [...root.kids.keys()].sort(), [young, '0'.repeat(64)].sort());
}

// Storage that fails (quota): memory only, one warning, no half copy, no error.
{
  warnings.length = 0;
  const root = new FakeDir(true, () => true);
  const p = load(root);
  check('quota: not kept', await keep(p), false);
  check('quota: still in memory', p.has(hash), true);
  check('quota: answered from memory', (await p.keptAnswer({ name: 'farm', hash }))?.kept, true);
  await keep(p);
  check('quota: nothing left, one warning', [[...root.kids.keys()], warnings.length], [[], 1]);
}

// No storage at all: as before, memory only.
{
  const p = new GamePacks(null, null);
  p.set(hash, new KeptGame(files, answer));
  check('memory only: answered', (await p.keptAnswer({ name: 'farm', hash }))?.kept, true);
  check('memory only: another page has nothing', await new GamePacks(null, null).keptAnswer({ name: 'farm', hash }), null);
  await p.forget(hash);
  check('memory only: forgotten', p.has(hash), false);
}

const tick = () => new Promise((r) => setTimeout(r, 0));
/** A game as much as GamePacks needs of one. */
const fakeGame = () => ({ http: {}, runtimePacks: new Map(), assetUrl: () => null, log: () => {}, assetsChanged: () => {}, headless: false });
const stored = async (root) => (await new PackStore(new HandleFolder(root), () => {}).get(hash))?.answer.hash ?? null;

// A move the browser refuses: written in place, the marker last; later copies too.
{
  const root = new FakeDir(true, null, true);
  const store = open(root);
  check('move refused: kept', await store.put(hash, files, answer), true);
  check('move refused: in place, no tmp', [...root.kids.keys()], [await keptName(hash)]);
  check('move refused: whole', await stored(root), hash);
  check('move refused: kept again', await store.put(hash, files, answer), true);
  check('move refused: still one folder', root.kids.size, 1);
  // A write that fails is not a refused move: it is not remembered as one.
  const quota = new PackStore(new HandleFolder(new FakeDir(true, () => true)), () => {});
  check('quota is not a refused move', [await quota.put(hash, files, answer), quota.inPlace], [false, false]);
}

// The package is answered once it is in memory; the storage follows, in the background.
{
  warnings.length = 0;
  const root = new FakeDir();
  const p = load(root);
  const r = p.keep('farm', [...files], answer);
  check('keep answers at once', [r, p.has(hash), root.kids.size], [undefined, true, 0]);
  await p.idle();
  check('and is stored after', await stored(root), hash);
  // A store that fails never reaches the game: no throw, one warning.
  const bad = load(new FakeDir(true, () => true));
  bad.keep('farm', [...files], answer);
  await bad.idle();
  check('a failing store is a warning', [bad.has(hash), warnings.length], [true, 1]);
}

// Forgetting while the storage is busy with the same package.
{
  const root = new FakeDir();
  const p = load(root);
  const store = await p.stored;
  // (c) A write under way, then the forget: nothing is left behind.
  const write = store.write.bind(store);
  store.write = async (...a) => { await tick(); await tick(); return write(...a); };
  p.keep('farm', [...files], answer);
  await tick();
  await p.forget(hash);
  await p.idle();
  check('forget after a write under way', [p.has(hash), root.kids.size], [false, 0]);
  // ... and one forgotten before its write began is never written.
  p.keep('farm', [...files], answer);
  const f = p.forget(hash);
  await f;
  await p.idle();
  check('forget before the write', [p.has(hash), root.kids.size], [false, 0]);
}
{
  // (a) A read from storage under way when the forget comes does not bring the package back.
  const root = new FakeDir();
  await keep(load(root));
  const game = fakeGame();
  const p = new GamePacks(game, open(root));
  const store = await p.stored;
  const read = store.read.bind(store);
  let release;
  const gate = new Promise((r) => { release = r; });
  store.read = async (h) => { await gate; return read(h); };
  const asked = p.keptAnswer({ name: 'farm', hash });
  await tick();
  const forgotten = p.forget(hash);
  release();
  check('forget during a read: not answered', await asked, null);
  await forgotten;
  check('forget during a read: not in memory, not mounted, not stored', [p.has(hash), game.runtimePacks.size, root.kids.size], [false, 0, 0]);
  // (b) A pinned request right after a forget is not answered from the copy being deleted.
  await keep(load(root));
  const q = new GamePacks(fakeGame(), open(root));
  const gone = q.forget(hash);
  check('pinned right after a forget', await q.keptAnswer({ name: 'farm', hash }), null);
  await gone;
  check('and nothing is left', root.kids.size, 0);
}

// Another game on the page's storage that has it keeps it, as on the desktop.
{
  const root = new FakeDir();
  const shared = open(root);
  const a = new GamePacks(fakeGame(), shared);
  const b = new GamePacks(fakeGame(), shared);
  a.keep('farm', [...files], answer);
  b.keep('farm', [...files], answer);
  await a.idle();
  await b.idle();
  await a.forget(hash);
  check('forget: another game still has it', [a.has(hash), b.has(hash), root.kids.size], [false, true, 1]);
  check('and it answers', (await b.keptAnswer({ name: 'farm', hash }))?.kept, true);
  await b.forget(hash);
  check('the last one forgets it', [b.has(hash), root.kids.size], [false, 0]);
}

// A request a restart dropped mounts nothing.
{
  const game = fakeGame();
  const p = new GamePacks(game, null);
  p.set(hash, new KeptGame(files, answer));
  check('dropped by a restart: not answered', await p.keptAnswer({ name: 'farm', hash }, () => false), null);
  check('dropped by a restart: not mounted', game.runtimePacks.size, 0);
  check('still wanted: answered and mounted', [(await p.keptAnswer({ name: 'farm', hash }, () => true))?.kept, game.runtimePacks.get('farm')?.hash], [true, hash]);
}

// One warning for each kind of failure, not one per page.
{
  warnings.length = 0;
  const failing = (fail) => new PackStore(new HandleFolder(new FakeDir(true, fail)), (t) => warnings.push(t));
  const s = failing(() => true);
  await s.put(hash, files, answer);
  await s.put(hash, files, answer);
  check('quota twice: one warning', warnings.length, 1);
  await s.put(hash, new Map([['../x', Uint8Array.of(1)]]), answer);
  check('another kind of failure: a second warning', warnings.length, 2);
}

// A package above the size a stored copy may have stays in memory only.
{
  warnings.length = 0;
  const root = new FakeDir();
  const s = open(root);
  const big = new Map([['assets/big.bin', new Uint8Array(MAX_STORED + 1)]]);
  check('too big: not stored', [await s.put('sha256-big', big, { ok: true, hash: 'sha256-big' }), root.kids.size, warnings.length], [false, 0, 1]);
}

// Storage is opened on the first request that needs it, not with the game.
{
  let opened = 0;
  Object.defineProperty(globalThis.navigator, 'storage', { configurable: true, value: { getDirectory: async () => { opened++; return new FakeDir(); }, persist: async () => true } });
  globalThis.FileSystemFileHandle = function FileSystemFileHandle() {};
  globalThis.FileSystemFileHandle.prototype.createWritable = () => {};
  const p = new GamePacks(fakeGame());
  const q = new GamePacks(fakeGame());
  await tick();
  check('a game that loads no package does not open storage', opened, 0);
  p.set(hash, new KeptGame(files, answer));
  check('a memory hit does not either', (await p.keptAnswer({ name: 'farm', hash }))?.kept, true);
  check('nor a plain request', [opened, await p.keptAnswer({ name: 'x' })], [0, null]);
  await q.keptAnswer({ name: 'farm', hash });
  check('a pinned request opens it', opened, 1);
  await p.forget(hash);
  check('and a forget (once for the page)', opened, 1);
  delete globalThis.navigator.storage;
}

if (failed) {
  console.log(`${failed} failed`);
  process.exit(1);
}
console.log('game packs tests passed');
