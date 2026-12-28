// node web/effects.test.mjs: the engine names a function of web/effects.js for
// each effect the page carries out (web/engine/src/shell.rs `page`), and Rust
// can't see whether it is there.
import { readFileSync } from 'node:fs';
import { PAGE_EFFECTS } from './effects.js';
import { CoreGame } from './core-game.js';
import { nodeEngine } from './node-engine.mjs';

const engine = await nodeEngine();

let failed = 0;
const check = (what, got, want) => {
  if (JSON.stringify(got) === JSON.stringify(want)) return;
  failed++;
  console.log(`FAIL ${what}\n  got  ${JSON.stringify(got)}\n  want ${JSON.stringify(want)}`);
};

check('the functions the engine names', Object.keys(PAGE_EFFECTS).sort(), engine.pageEffectNames());

// Every method they call on the game is one it has.
const source = readFileSync(new URL('./effects.js', import.meta.url), 'utf8');
const called = [...new Set([...source.matchAll(/\bg\.(\w+)\(/g)].map((m) => m[1]))];
const own = ['log', 'onLogEffect'];   // set on each game, not methods
check('methods the game lacks', called.filter((k) => !own.includes(k) && !(k in CoreGame.prototype)), []);

// What a game's effects come to, and what the console says.
const files = new engine.WebFiles();
files.add('main.ys', new TextEncoder().encode('!ys-0\ndefn config(): hash-map("title" "t")\ndefn init(env): hash-map()\ndefn update(s in): s\ndefn view(s): vector()\n'));
const g = engine.WebGame.open(files, 1, '{}');
const page = (...fx) => JSON.parse(g.pageEffects(JSON.stringify(fx))).map(([name]) => name);
const said = () => JSON.parse(engine.WebGame.takeNotes());
said();
check('one after the other', page({ title: 'a' }, { sound: 'hit', volume: 0.5 }, { 'wake-in': 1 }), ['title', 'audio', 'schedule']);
check('nothing to say', said(), []);
check('two names', page({ copy: 'a', title: 'b' }), ['title']);
check('it says so', said(), ['one effect does one thing: this one did title, not copy. Return a map for each']);
check('a typo', page({ soudn: 'hit' }), []);
check('it is named', said(), ['unknown effect: soudn']);
check('a zoom out of range', page({ 'content-scale': 9 }, { 'content-scale': 2 }), ['contentScale']);
check('it is refused', said(), ['content-scale wants a number from 0.5 to 4, not 9']);
check('only a window has these', [page({ take: 'save' }, { 'screen-keyboard': true }), said()], [[], []]);
g.setHosted(true);
check('a hosted game leaves the page alone', page({ title: 'a' }, { quit: true }, { copy: 'x' }, { sound: 'hit' }, { 'to-host': 1 }), ['audio', 'toHost']);
g.free();

console.log(failed ? `${failed} failed` : 'effects: ok');
process.exit(failed ? 1 : 0);
