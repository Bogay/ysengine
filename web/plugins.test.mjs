// node web/plugins.test.mjs: plugin manifests in web/engine.js, the same
// cases as src/plugin_manifest.rs.
import { checkPluginManifest, pluginSetup, pluginsLine, pluginConfigWarnings } from './engine.js';

let failed = 0, cases = 0;
const check = (what, ok) => {
  cases++;
  if (!ok) { failed++; console.log(`FAIL ${what}`); }
};
const throws = (f, part) => { try { f(); return false; } catch (e) { return e.message.includes(part) || (console.log(e.message), false); } };
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

const d = checkPluginManifest('trail', null);
check('defaults', same(d.manifest, { name: 'trail', kind: 'ys', requires: [] }) && d.warnings.length === 0);
const full = checkPluginManifest('trail', { name: 'trail', version: '1.2', requires: ['math'], extra: { a: 1 } }).manifest;
check('keeps fields and unknown keys', full.version === '1.2' && same(full.requires, ['math']) && same(full.extra, { a: 1 }));

const bad = (v, part) => throws(() => checkPluginManifest('trail', v, '0.2.3'), part);
check('not a map', bad([1, 2], 'must be a map'));
check('name must match the folder', bad({ name: 'other' }, 'plugins/trail'));
check('version is text', bad({ version: 1.2 }, 'in quotes'));
check('requires is a list', bad({ requires: 'trail' }, 'list of plugin names'));
check('requires holds names', bad({ requires: ['a/b'] }, 'plugin names'));
check('newer format', bad({ format: 99 }, 'format 99'));
check('newer engine', bad({ engine: '99.0' }, 'plugin trail needs GAY Engine 99.0'));
check('engine as a number', bad({ engine: 0.1 }, 'plugins/trail/plugin.yaml: engine: want'));
check('component is refused by name', bad({ kind: 'component' }, 'WebAssembly component'));
check('unknown kind needs a newer engine', bad({ kind: 'native' }, 'newer engine'));
check('kind is text', bad({ kind: 3 }, 'kind should be text'));
check('older engine line warns', checkPluginManifest('trail', { engine: '0.1' }, '0.2.3').warnings[0]?.includes('plugin trail was made for'));

const files = [{ name: 'src/a.ys' }, { name: 'plugins/b/x.ys' }, { name: 'plugins/math/m.ys' }];
const s = pluginSetup(files, [{ name: 'plugins/a/plugin.yaml', text: 'requires: [math]\n' }]);
check('names from code and manifests', same(s.names, ['a', 'b', 'math']));
check('the line', s.line === 'engine-plugins =:: ["a","b","math"]\nengine-plugin-info =:: {"a":{"requires":["math"],"name":"a","kind":"ys"}}\n');
check('a missing required plugin', throws(() => pluginSetup(files, [{ name: 'plugins/a/plugin.yaml', text: 'requires: [noise]\n' }]), 'needs the plugin noise'));
check('bad YAML names the file', throws(() => pluginSetup([], [{ name: 'plugins/a/plugin.yaml', text: 'a: [' }]), 'plugins/a/plugin.yaml'));
check('no plugins', pluginsLine([]) === 'engine-plugins =:: []\nengine-plugin-info =:: {}\n');

check('config plugins for a plugin there', pluginConfigWarnings({ plugins: { b: {} } }, ['b']).length === 0);
check('config plugins for a missing one', pluginConfigWarnings({ plugins: { b: {}, c: {} } }, ['b'])[0]?.includes('no plugin c'));
check('config plugins not a map', pluginConfigWarnings({ plugins: [1] }, []).length === 1);
check('no config plugins', pluginConfigWarnings({ width: 3 }, []).length === 0);

console.log(`${cases - failed}/${cases} plugin manifest checks passed`);
if (failed) process.exit(1);
