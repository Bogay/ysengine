// A cache of compiled Clojure for big YS sources that rarely change (the
// prelude, the editor's code), like src/codecache.rs on the desktop: the
// same key, the same loader. ys.wasm takes about 19 s to load the prelude
// as YS; the compiled Clojure loads in about 3 s.
//
// Where the Clojure comes from, in order: IndexedDB (an earlier visit), a
// shipped file whose first line carries the key (`src/prelude.clj` from
// `gay-engine prelude-clj`), or compiling in the page. Any failure ends in
// the plain eval, so errors read exactly as they did before.

const FORMAT = 'gay-engine-clj-1';
const KEEP = 4;   // entries kept per label

// Evaluates compiled Clojure (CLJ, a string) a top-level form at a time.
// A definition first unmaps a name the namespace refers to from elsewhere,
// as libys's own eval does. A copy of LOADER in src/codecache.rs.
export const LOADER = `(let [defs #{'def 'defn 'defn- 'defmacro 'defmulti 'defonce}
      here clojure.core/*ns*
      names (fn [x] (clojure.core/cond
                      (clojure.core/not (clojure.core/seq? x)) nil
                      (clojure.core/= 'declare (clojure.core/first x)) (clojure.core/rest x)
                      (defs (clojure.core/first x)) [(clojure.core/second x)]))
      foreign? (fn [s] (clojure.core/let [v (clojure.core/ns-resolve here s)]
                         (clojure.core/and (clojure.core/var? v)
                           (clojure.core/not= (clojure.core/str v) (clojure.core/str "#'" (clojure.core/ns-name here) "/" s)))))]
  (clojure.core/doseq [f (clojure.core/read-string (clojure.core/str "[" CLJ "]"))]
    (clojure.core/doseq [x (clojure.core/tree-seq clojure.core/seq? clojure.core/seq f)
                         s (names x)
                         :when (clojure.core/and (clojure.core/symbol? s) (foreign? s))]
      (clojure.core/ns-unmap here s))
    (clojure.core/eval f))
  nil)`;

/** The cache key of a YS program for a YS version (hex SHA-256), or null
 *  where the page has no crypto.subtle (not a secure context). */
export async function cacheKey(version, src) {
  if (!globalThis.crypto?.subtle) return null;
  const bytes = new TextEncoder().encode(`${FORMAT}\nys ${version}\n${src}`);
  const digest = await crypto.subtle.digest('SHA-256', bytes);
  return [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, '0')).join('');
}

const indent = (text) => text.split('\n').map((l) => `  ${l}`).join('\n');

/** The YS program that compiles `src` and returns the Clojure text. */
export const compileSource = (src) => `!ys-0\n=>: !clj |2\n  (yamlscript.compiler/compile ${JSON.stringify(src)})\n`;

/** The YS program that evaluates compiled Clojure and returns nil. */
export const loadSource = (clj) => `!ys-0\n=>: !clj |2\n${indent(LOADER.replace('CLJ', () => JSON.stringify(clj)))}\n`;

// IndexedDB: one store, entries {key, label, clj, at}. One connection per
// page, reused by every load (a hot reload loads the prelude again).
let dbPromise = null;
function openDb() {
  dbPromise ??= new Promise((resolve) => {
    try {
      const req = indexedDB.open('gay-engine-clj', 1);
      req.onupgradeneeded = () => req.result.createObjectStore('clj', { keyPath: 'key' });
      req.onsuccess = () => resolve(req.result);
      req.onerror = () => resolve(null);
    } catch { resolve(null); }
  });
  return dbPromise;
}

function tx(db, mode, fn) {
  return new Promise((resolve) => {
    try {
      const t = db.transaction('clj', mode);
      const out = fn(t.objectStore('clj'));
      t.oncomplete = () => resolve(out?.result ?? null);
      t.onerror = t.onabort = () => resolve(null);
    } catch { resolve(null); }
  });
}

async function remember(db, label, key, clj) {
  if (!db) return;
  await tx(db, 'readwrite', (s) => s.put({ key, label, clj, at: Date.now() }));
  const all = (await tx(db, 'readonly', (s) => s.getAll())) ?? [];
  const old = all.filter((e) => e.label === label && e.key !== key).sort((a, b) => b.at - a.at).slice(KEEP - 1);
  if (old.length) await tx(db, 'readwrite', (s) => old.forEach((e) => s.delete(e.key)));
}

const versionOf = new WeakMap();
async function ysVersion(ys) {
  if (!versionOf.has(ys)) {
    const r = await ys.eval('!ys-0\n=>: !clj |\n  ys.v0.global/VERSION\n');
    versionOf.set(ys, r.error ? 'unknown' : String(r.data));
  }
  return versionOf.get(ys);
}

/**
 * Evaluate the YS program `src` (whose value is not needed) through the
 * cache, under `label`. `shippedUrl`, if given, is a compiled file to try
 * before compiling. Resolves to {data: null} or {error}, like ys.eval.
 */
export async function evalCached(ys, label, src, shippedUrl = null) {
  // ysc (web/ysc.js) compiles the prelude in well under a second: no cache.
  // The prelude loads under its own name, so an error inside a prelude
  // function names the prelude's line, not a line of the game.
  if (ys.kind === 'ysc') return label === 'prelude' && ys.evalFile ? ys.evalFile('prelude', src) : ys.eval(src);
  // Without a known YS version a key can't tell compilers apart.
  const version = await ysVersion(ys);
  if (version === 'unknown') return ys.eval(src);
  const key = await cacheKey(version, src);
  const db = key ? await openDb() : null;
  const tryLoad = async (clj) => clj != null && !(await ys.eval(loadSource(clj))).error;
  if (db) {
    const hit = await tx(db, 'readonly', (s) => s.get(key));
    if (await tryLoad(hit?.clj)) return { data: null };
  }
  if (key && shippedUrl) {
    try {
      const res = await fetch(shippedUrl);
      const text = res.ok ? await res.text() : '';
      const nl = text.indexOf('\n');
      if (nl > 0 && text.slice(0, nl) === `;; gay-engine-clj ${key}` && await tryLoad(text.slice(nl + 1))) {
        await remember(db, label, key, text.slice(nl + 1));
        return { data: null };
      }
    } catch { /* no file: compile below */ }
  }
  const compiled = await ys.eval(compileSource(src));
  if (!compiled.error && typeof compiled.data === 'string' && await tryLoad(compiled.data)) {
    if (key) await remember(db, label, key, compiled.data);
    return { data: null };
  }
  return ys.eval(src);
}
