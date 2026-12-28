// The engine's wasm module (web/engine/pkg) for a test that runs in Node: engine.js then
// finds it loaded, as in a page. The test is skipped when it is not built (scripts/build-web.sh).
import { existsSync, readFileSync } from 'node:fs';
import { skip } from './test-skip.mjs';
import { loadEngine, WASM_URL } from './wasm.js';

export async function nodeEngine() {
  const wasm = new URL(WASM_URL);
  if (!existsSync(wasm)) {
    skip('web-pkg', 'web/engine/pkg is not built (scripts/build-web.sh)');
    process.exit(0);
  }
  // Node's fetch doesn't open file: URLs.
  const { fetch } = globalThis;
  globalThis.fetch = async () => new Response(readFileSync(wasm));
  try {
    return await loadEngine();
  } finally {
    globalThis.fetch = fetch;
  }
}
