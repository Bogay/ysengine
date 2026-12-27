// The load-time warnings of web/play.js: what the lint's correctness and shadow rules say about
// the game, the lines `gay run` prints (docs/lint.md). A big game's check takes a second or
// two, so it runs in a worker of its own with its own copy of the engine's module, beside the
// game, and ends with its answer.
import { gameSources, MemoryFolder, ServerFolder } from './fs.js';
import { loadEngine } from './wasm.js';

/** The lines to say about the game a page loaded (web/engine.js Game). */
export async function loadFindings(game) {
  const folder = await ServerFolder.probe(game.gameUrl) ?? new MemoryFolder(game.memoryFiles(await loadEngine()));
  const files = await gameSources(folder);
  const worker = new Worker(new URL('load-lint-worker.js', import.meta.url), { type: 'module' });
  try {
    return await new Promise((ok, fail) => {
      worker.onmessage = (e) => (e.data.error ? fail(new Error(e.data.error)) : ok(e.data.lines));
      worker.onerror = (e) => fail(new Error(e.message || 'its worker did not start'));
      worker.postMessage({ files, prelude: game.prelude ?? '' });
    });
  } finally {
    worker.terminate();
  }
}
