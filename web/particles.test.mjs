// node web/particles.test.mjs: the browser's particle evaluator
// (web/particles/pkg, crates/gay-particles through wasm) draws the very same
// particles as the desktop: crates/gay-particles/tests/pinned.json pins the
// expanded commands' JSON text by hash, and src/tests.rs checks the same
// pin natively. Skipped when web/particles/pkg is not built
// (scripts/build-web.sh particles).
import { readFile } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import { gpuParticles, vfxQuality } from './engine.js';

let failed = 0;
const check = (what, got, want) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`}`);
};

// vfx-quality: the page's ?vfx-quality=, else config; Canvas 2D at most half.
check('wgpu draws them all', vfxQuality({}, false, ''), 1);
check('Canvas 2D draws half', vfxQuality({}, true, ''), 0.5);
check('config lowers it', vfxQuality({ 'vfx-quality': 0.3 }, false, ''), 0.3);
check('Canvas 2D: config lowers it further', vfxQuality({ 'vfx-quality': 0.3 }, true, ''), 0.3);
check('?vfx-quality pins it (screenshots, tests)', vfxQuality({ 'vfx-quality': 0.3 }, true, '?vfx-quality=1'), 1);
check('?vfx-quality is clamped', vfxQuality({}, false, '?vfx-quality=7'), 1);

// ?particles=cpu|gpu picks where particle files are worked out; without
// it the renderer does (the GPU, unless it is a software one).
check('the renderer picks by default', gpuParticles(''), null);
check('?particles=cpu turns them off', gpuParticles('?particles=cpu'), false);
check('?particles=gpu keeps them on', gpuParticles('?particles=gpu'), true);

const pkg = new URL('particles/pkg/', import.meta.url);
if (!existsSync(new URL('gay_particles_web_bg.wasm', pkg))) {
  console.log('skip: web/particles/pkg is not built');
} else {
  const m = await import(new URL('gay_particles_web.js', pkg).href);
  await m.default({ module_or_path: await readFile(new URL('gay_particles_web_bg.wasm', pkg)) });
  const pin = JSON.parse(await readFile(new URL('../crates/gay-particles/tests/pinned.json', import.meta.url), 'utf8'));
  const p = new m.Particles();
  check('systems taken', p.setSystems(JSON.stringify(pin.systems)), true);
  check('the same systems again change nothing', p.setSystems(JSON.stringify(pin.systems)), false);
  const out = p.expand(JSON.stringify(pin.command), pin.quality);
  // FNV-1a, 64 bits, of the UTF-8 text (math::name_hash).
  let h = 0xcbf29ce484222325n;
  for (const b of new TextEncoder().encode(out)) h = BigInt.asUintN(64, (h ^ BigInt(b)) * 0x100000001b3n);
  check('the same particles as the desktop', h.toString(16).padStart(16, '0'), pin.fnv);
  let err = '';
  try { p.expand(JSON.stringify({ particles: 'nope' }), 1); } catch (e) { err = String(e.message ?? e); }
  check('an unknown system is an error', err.includes('no particle system "nope"'), true);
}
if (failed) process.exit(1);
