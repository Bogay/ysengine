// The studio's code intelligence (web/studio.js): problems (lint),
// completions, where a name is defined, hover help and formatting, from the
// engine's own analyser (crates/gay-ys-host/src/code.rs, the `code` ops the
// editor's Code tool and `gay-engine lint` use), run in the engine's wasm
// module on the studio's files as they are typed, not as they are saved.
import { codeRequest } from './ysc.js';

/** Files the analyser reads (web/fs.js gameSources): code, manifests,
 *  lint.yaml and lint rule files. */
export const isCodeFile = (path) => path === 'main.ys' || path === 'lint.yaml'
  || /^src\/[^/]+\.ys$/.test(path) || /^lint\/[^/]+\.ys$/.test(path)
  || /^plugins\/[^/]+\/([^/]+\.ys|plugin\.yaml|lint\.yaml|lint\/[^/]+\.ys)$/.test(path);

/** A name under or before the cursor: YS names take - ? ! * < > = + / and . */
const NAME = /[\w\-?!*<>=+/.]/;

/** The name around position `pos` in `text`, as {from, to, name}, or null. */
export function nameAt(text, pos) {
  let from = pos, to = pos;
  while (from > 0 && NAME.test(text[from - 1])) from--;
  while (to < text.length && NAME.test(text[to])) to++;
  // A trailing . or / ends a sentence or a path, not the name.
  while (to > from && /[./]/.test(text[to - 1])) to--;
  if (to <= from) return null;
  const name = text.slice(from, to);
  return /^[\d.]/.test(name) ? null : { from, to, name };
}

/** A problem's place as CodeMirror offsets in `doc` (a Text): its line,
 *  from col to end (1-based columns), at least one character, inside the
 *  line. */
export function problemRange(doc, p) {
  const n = Math.min(Math.max(1, p.line | 0), doc.lines);
  const line = doc.line(n);
  const from = Math.min(line.from + Math.max(0, (p.col | 0) - 1), line.to);
  let to = Math.min(line.from + Math.max(0, (p.end | 0) - 1), line.to);
  if (to <= from) to = Math.min(from + 1, line.to);
  if (to <= from && from > line.from) return { from: from - 1, to: from };
  return { from, to };
}

/** CodeMirror's severity for one of the analyser's. */
export const cmSeverity = (s) => (s === 'error' ? 'error' : s === 'warning' ? 'warning' : 'info');

/**
 * The analyser over one studio project: `files()` answers {path: text} of
 * every file it should read as the studio has them now, `prelude()` the
 * prelude's text. Lints are worked out at most once per set of texts.
 */
export class CodeIntel {
  constructor({ files, prelude, wasmUrl }) {
    Object.assign(this, { files, prelude, wasmUrl });
    this.last = null;   // {key, problems}
  }

  async ask(req) {
    const files = await this.files();
    return { files, answer: await codeRequest(req, files, this.prelude() ?? '', this.wasmUrl) };
  }

  /** Every problem in the game's files: [{file line col end severity rule msg}]. */
  async lint() {
    const files = await this.files();
    const key = JSON.stringify(files);
    if (this.last?.key === key) return this.last.problems;
    const r = await codeRequest({ op: 'lint' }, files, this.prelude() ?? '', this.wasmUrl);
    const problems = (r.problems ?? []).filter((p) => p.file in files);
    this.last = { key, problems };
    return problems;
  }

  /** Names starting with prefix, at file:line: [{name kind sig doc}]. */
  async complete(prefix, file, line, limit = 60) {
    return (await this.ask({ op: 'complete', prefix, file, line, limit })).answer.items ?? [];
  }

  /** Where `name` (used at file:line) is defined: {name kind file line col
   *  sig doc}, or null. */
  async defOf(name, file, line) {
    try {
      return (await this.ask({ op: 'def-of', name, file, line })).answer;
    } catch {
      return null;
    }
  }

  /** text laid out as `gay-engine fmt` does: {text, changed}, or throws
   *  why it can't be (a syntax error). */
  async format(text) {
    return codeRequest({ op: 'format', text }, {}, this.prelude() ?? '', this.wasmUrl);
  }
}
