// node web/shaders.e2e.mjs [--gay PATH] [GAME-DIR...]: Chrome compiles every game's shaders.
// The engine checks a shader with naga, but in a browser with WebGPU the browser's own
// compiler has the last word, and it refuses WGSL that naga takes: an image read inside a
// branch ("'textureSample' must only be called from uniform control flow") draws on the
// desktop and leaves the browser's screen black. This asks `gay dump` for the WGSL of each
// game's defshaders, drawn or not, and compiles it all in headless Chromium.
// GAME-DIR defaults to every game in examples/games. Needs target/release/gay (or --gay) and
// Playwright with Chromium (run with NODE_PATH=$(npm root -g)); no wasm build and no GPU:
// Chromium's software WebGPU adapter has the same compiler in front as a real one.
// It doesn't see a wrong colour, or a fault of one GPU's driver.
import { execFile } from 'node:child_process';
import { existsSync, readdirSync } from 'node:fs';
import { createServer } from 'node:http';
import { createRequire } from 'node:module';
import { availableParallelism } from 'node:os';
import { basename, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';
import { skip } from './test-skip.mjs';

const root = fileURLToPath(new URL('..', import.meta.url));

const args = process.argv.slice(2);
const at = args.indexOf('--gay');
const gay = resolve(at < 0 ? `${root}/target/release/gay` : args.splice(at, 2)[1]);
const dirs = args.length ? args.map((d) => resolve(d))
  : readdirSync(`${root}/examples/games`).map((g) => `${root}/examples/games/${g}`).filter((d) => existsSync(`${d}/main.ys`)).sort();

let chromium;
try {
  ({ chromium } = createRequire(import.meta.url)('playwright'));
} catch {
  skip('web-shaders', 'no Playwright (run with NODE_PATH=$(npm root -g))');
  process.exit(0);
}

// Printed last, a line each: scripts/examples-check.ys shows a check's last line.
const failures = [];
const fail = (what, why) => failures.push(`FAIL ${what}: ${why}`);

/** What `gay dump` says of a game: {shaders: {name: {'2d', '3d'}}, shader_problems}. */
async function dump(dir) {
  const { stdout } = await promisify(execFile)(gay, ['dump', dir], { maxBuffer: 1 << 28 });
  return JSON.parse(stdout);
}

/** The line of the module Chrome points at: its number says nothing without the module. */
const quoted = (code, line) => (line ? `, in: ${code.split('\n')[line - 1]?.trim().slice(0, 120)}` : '');

// navigator.gpu needs a secure context, which about:blank isn't: an empty page on localhost.
const server = createServer((_, res) => res.setHeader('content-type', 'text/html').end('<!doctype html>'));
await new Promise((ok) => server.listen(0, '127.0.0.1', ok));
const browser = await chromium.launch({ args: ['--enable-unsafe-webgpu'] });
try {
  const page = await browser.newPage();
  await page.goto(`http://localhost:${server.address().port}/`);
  const adapter = await page.evaluate(async () => {
    const a = await navigator.gpu?.requestAdapter();
    window.device = await a?.requestDevice();
    return a && `${a.info.vendor} ${a.info.architecture}`;
  });
  if (!adapter) throw new Error('Chromium has no WebGPU adapter');
  // A module may ask the browser to take an image read inside a branch
  // (`diagnostic(off, derivative_uniformity);`), so that the game draws all the same. The
  // mistake is still one, so here the browser is always strict.
  const strict = (code) => code.replace(/diagnostic\s*\(\s*(off|info|warning)\s*,\s*derivative_uniformity\s*\)\s*;/g, '');
  /** The errors of one module: [{line, message}]. */
  const compile = (code) => page.evaluate(async (code) => {
    const { messages } = await window.device.createShaderModule({ code }).getCompilationInfo();
    return messages.filter((m) => m.type === 'error').map((m) => ({ line: m.lineNum, message: m.message }));
  }, strict(code));

  // The browser must refuse the very thing this test is for, or a pass says nothing.
  const branchy = `diagnostic(off, derivative_uniformity);
    @group(0) @binding(0) var t: texture_2d<f32>; @group(0) @binding(1) var s: sampler;
    @fragment fn fs(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
      if (uv.x > 0.5) { return textureSample(t, s, uv); } return vec4<f32>(0.0); }`;
  if (!(await compile(branchy)).length) fail('self-test', 'Chromium took an image read inside a branch');

  const todo = [...dirs];
  let shaders = 0;
  await Promise.all(Array.from({ length: Math.min(availableParallelism(), dirs.length) }, async () => {
    for (let dir = todo.shift(); dir; dir = todo.shift()) {
      const game = basename(dir);
      let got;
      try { got = await dump(dir); } catch (e) { fail(game, `gay dump failed: ${String(e.stderr || e).trim().split('\n').pop()}`); continue; }
      const before = failures.length;
      for (const p of got.shader_problems) fail(game, p);
      const names = Object.keys(got.shaders);
      for (const name of names) {
        // The 2D and the 3D module hold the same body: one report is enough.
        for (const kind of ['2d', '3d']) {
          const code = got.shaders[name][kind];
          const [e] = code ? await compile(code) : [];
          if (e) { fail(`${game}: defshader ${name} (${kind})`, e.message + quoted(code, e.line)); break; }
        }
      }
      shaders += names.length;
      if (failures.length === before && names.length) console.log(`ok   ${game}: ${names.length} shaders`);
    }
  }));
  console.log(`${shaders} shaders of ${dirs.length} games compiled on ${adapter}, ${failures.length} failed`);
  for (const f of failures) console.log(f);
} finally {
  await browser.close();
  server.close();
}
process.exit(failures.length ? 1 : 0);
