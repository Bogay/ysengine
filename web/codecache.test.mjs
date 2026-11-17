// node web/codecache.test.mjs: web/codecache.js uses the same cache key and
// the same loader as src/codecache.rs, so a prelude compiled on the desktop
// (`gay-engine prelude-clj`) loads in the page.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { cacheKey, LOADER, loadSource, compileSource } from './codecache.js';

// The same value the Rust test the_key_follows_version_and_source checks.
assert.equal(await cacheKey('0.3.7', 'x'), '3966a202aa4dfc212c3d8a9150c8d3516ec955588fc39050357878d4eb6a7587');

const rust = readFileSync(new URL('../src/codecache.rs', import.meta.url), 'utf8');
const m = rust.match(/pub const LOADER: &str = r##"([\s\S]*?)"##;/);
assert.ok(m, 'LOADER not found in src/codecache.rs');
assert.equal(LOADER, m[1]);

// The code goes in as one JSON string, `$&` and all.
const s = loadSource('(def a "$& CLJ\n")');
assert.ok(s.startsWith('!ys-0\n=>: !clj |2\n  (let [defs'));
assert.ok(s.includes('(clojure.core/str "[" "(def a \\"$& CLJ\\n\\")" "]")'), s);
assert.equal(compileSource('a =: 1\n'), '!ys-0\n=>: !clj |2\n  (yamlscript.compiler/compile "a =: 1\\n")\n');
console.log('codecache: ok');
