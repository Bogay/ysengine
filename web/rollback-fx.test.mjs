// node web/rollback-fx.test.mjs: rollback sorts effects the way the desktop
// does (crates/gay/src/network/net.rs fx_class, test every_effect_has_a_rollback_class, which
// has the same cases): state effects roll back with the frame, one-shots
// play on a tick's first run, voices follow every run, and the rest wait
// for the tick to settle.
import { readFile } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import { fxClass } from './engine.js';
import { loadEngine } from './wasm.js';
import { skip } from './test-skip.mjs';

// Which sounds are voices is the engine module's to say (crates/gay-formats/src/audio_rules.rs).
if (!existsSync(new URL('engine/pkg/gay_engine_web_bg.wasm', import.meta.url))) {
  skip('web-pkg', 'web/engine/pkg is not built (scripts/build-web.sh)');
  process.exit(0);
}
globalThis.fetch = async (url) => {
  const bytes = await readFile(new URL(url));
  return { ok: true, arrayBuffer: async () => bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) };
};
const engine = await loadEngine();

let failed = 0, cases = 0;
const check = (fx, want) => {
  cases++;
  const got = fxClass(fx, engine);
  if (got === want) return;
  failed++;
  console.log(`FAIL ${JSON.stringify(fx)}: ${got}, want ${want}`);
};

for (const [fx, want] of [
  [{ physics: 'add', id: 1 }, 'state'],
  [{ 'tick-rate': 30 }, 'state'],
  [{ locale: 'fr' }, 'state'],
  [{ locale: null }, 'state'],
  [{ video: 'intro', seek: 2 }, 'state'],
  [{ sound: 'hit' }, 'one-shot'],
  [{ sound: 'hit', volume: 0.5 }, 'one-shot'],
  [{ rumble: 0, strong: 1, ms: 100 }, 'one-shot'],
  [{ log: 'hi' }, 'one-shot'],
  [{ sound: 'engine', id: 'car' }, 'voice'],
  [{ sound: 'wind', loop: true }, 'voice'],
  [{ sound: 'engine', id: 7 }, 'voice'],
  [{ sound: 'hit', id: null }, 'one-shot'],
  [{ sound: 'hit', loop: 'yes' }, 'one-shot'],
  [{ 'sound-stop': 'car' }, 'voice'],
  [{ music: 'theme' }, 'voice'],
  [{ volume: { music: 0.5 } }, 'voice'],
  [{ save: 'slot1', data: {} }, 'commit'],
  [{ 'mesh-make': 'm', positions: [0, 0, 0] }, 'commit'],
  [{ 'mesh-free': 'm' }, 'commit'],
  [{ _save: '_x', data: {} }, 'commit'],
  [{ lobby: 'leave' }, 'commit'],
  [{ copy: 'text' }, 'commit'],
  [{ 'ask-close': true }, 'commit'],
  [{ 'content-scale': 2 }, 'commit'],
  [{ 'font-fallback': 'ja' }, 'commit'],
  [{ title: 't' }, 'commit'],
  [{ fullscreen: true }, 'commit'],
  [{ cursor: 'none' }, 'commit'],
  [{ quit: true }, 'commit'],
  [{ 'something-new': 1 }, 'commit'],
  [{ fs: 'read', path: 'a' }, 'offline'],
  [{ http: 'get', url: 'https://x' }, 'offline'],
  [{ game: 'start', id: 'g' }, 'offline'],
  [{ pick: [1, 2], id: 'p' }, 'offline'],
  [{ open: 'https://example.com' }, 'offline'],
  [{ 'update-again': true }, 'offline'],
  [{ 'wake-in': 1 }, 'offline'],
]) check(fx, want);

console.log(`${cases - failed}/${cases} rollback effect checks passed`);
process.exit(failed ? 1 : 0);
