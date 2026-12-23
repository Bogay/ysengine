// What a bug report says of the browser and the run: the engine files
// `engine://log.txt`, `engine://system.yaml` (docs/prelude/fs.md) and
// `engine://performance.json` (web/perf.js) as the page knows them. crates/gay-core/src/system.rs is the desktop's.

/** The lines the log keeps, and the most characters of one
 *  (crates/gay-formats/src/notes.rs LOG_LINES and LOG_WIDTH). */
export const LOG_LINES = 2000;
export const LOG_WIDTH = 2000;

/** `log`, also keeping what it is given in game.logLines, the newest last. */
export function keepLog(game, log) {
  const kept = [];
  game.logLines = kept;
  return (text) => {
    for (const line of String(text).split('\n')) kept.push(line.slice(0, LOG_WIDTH));
    if (kept.length > LOG_LINES) kept.splice(0, kept.length - LOG_LINES);
    log(text);
  };
}

/** What a folder asks its page for: the text of an engine file only the
 *  page knows. */
export const reports = (game) => ({ engineText: (path) => engineText(game, path) });

/** That text (JSON for the system file: the engine's module adds its version
 *  and writes it as YAML), or undefined for the module's own files. */
function engineText(game, path) {
  if (path === 'engine://performance.json') return game.perf.record();
  if (path === 'engine://log.txt') return game.logLines.map((l) => `${l}\n`).join('');
  if (path !== 'engine://system.yaml') return undefined;
  const { renderer: r, canvas } = game;
  const nav = globalThis.navigator;
  return JSON.stringify({
    os: 'web',
    arch: 'wasm32',
    browser: nav?.userAgent ?? null,
    gpu: r?.backend ? { name: r.adapter ?? '', driver: '', backend: r.backend } : null,
    window: canvas ? [canvas.width, canvas.height] : null,
    language: nav?.language ?? null,
  });
}
