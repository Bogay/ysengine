// node web/vfx-quality.test.mjs: the share of cosmetic particles the page
// draws (`vfx-quality`): the page's ?vfx-quality=, else the game's config.
// The particles themselves are drawn by the wgpu renderer with
// crates/gay-particles, as on the desktop (crates/gay-particles/src/tests.rs pins them).
import { gpuParticles, vfxQuality } from './engine.js';

let failed = 0;
const check = (what, got, want) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`}`);
};

check('all of them by default', vfxQuality({}, ''), 1);
check('config lowers it', vfxQuality({ 'vfx-quality': 0.3 }, ''), 0.3);
check('config is clamped', vfxQuality({ 'vfx-quality': -2 }, ''), 0);
check('?vfx-quality pins it (screenshots, tests)', vfxQuality({ 'vfx-quality': 0.3 }, '?vfx-quality=1'), 1);
check('?vfx-quality is clamped', vfxQuality({}, '?vfx-quality=7'), 1);
check('a bad ?vfx-quality is ignored', vfxQuality({ 'vfx-quality': 0.4 }, '?vfx-quality=lots'), 0.4);

// ?particles=cpu|gpu picks where particle files are worked out; without
// it the renderer does (the GPU, unless it is a software one).
check('the renderer picks by default', gpuParticles(''), null);
check('?particles=cpu turns them off', gpuParticles('?particles=cpu'), false);
check('?particles=gpu keeps them on', gpuParticles('?particles=gpu'), true);
if (failed) process.exit(1);
