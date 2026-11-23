// node web/audio.test.mjs: the volume effect's levels in web/audio.js, the
// same cases as src/audio.rs (volume_levels, volume_effect_keeps_levels).
import { GameAudio, isVolumeEffect, withLevels } from './audio.js';

let failed = 0, cases = 0;
const check = (what, ok) => {
  cases++;
  if (!ok) { failed++; console.log(`FAIL ${what}`); }
};
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

const start = { master: 1, music: 1, sound: 1 };
let r = withLevels(start, { master: 0.5, music: 0.25 });
check('named groups change', same(r.levels, { master: 0.5, music: 0.25, sound: 1 }) && r.note === null);
r = withLevels(r.levels, { sound: 7, master: -1 });
check('left-out groups stay, levels clamp', same(r.levels, { master: 0, music: 0.25, sound: 1 }));
const l = r.levels;
r = withLevels(l, { sfx: 0.5, music: 'loud', sound: 0.5 });
check('bad entries are reported', r.note.includes('"sfx"') && r.note.includes('"music"'));
check('the rest still apply', same(r.levels, { ...l, sound: 0.5 }));
r = withLevels(l, 0.5);
check('not a map: unchanged, with a note', same(r.levels, l) && r.note !== null);
check('start levels unchanged', same(start, { master: 1, music: 1, sound: 1 }));

check('volume effect', isVolumeEffect({ volume: { music: 0.5 } }));
check('a sound with a volume is not', !isVolumeEffect({ sound: 'hit', volume: 0.5 }));
check('a music with a volume is not', !isVolumeEffect({ music: 'theme', volume: 0.5 }));

const logs = [];
const a = new GameAudio({ gameUrl: 'http://x/', log: (m) => logs.push(m) });
a.volume({ volume: { music: 0.5 } });
a.volume({ volume: { master: 0.8 } });
check('levels add up', same(a.levels, { master: 0.8, music: 0.5, sound: 1 }));
check('music gain uses music and master', Math.abs(a.musicGain(0.5) - 0.2) < 1e-9);
a.volume({ volume: { sfx: 1 } });
a.volume({ volume: { sfx: 1 } });
check('a bad volume effect is logged once', logs.length === 1);

console.log(`audio: ${cases - failed}/${cases} passed`);
if (failed) process.exit(1);
