// node web/zip.test.mjs: the studio's zip writer (web/zip.js); python3's
// zipfile reads what it writes back.
import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { crc32, zipFiles } from './zip.js';

let failed = 0;
const check = (what, got, want) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`}`);
};

check('CRC-32 of "123456789"', crc32(new TextEncoder().encode('123456789')).toString(16), 'cbf43926');
const bytes = zipFiles([['main.ys', '!ys-0\n'], ['scenes/level.yaml', 'a: 1\n'], ['assets/x.bin', new Uint8Array([0, 255, 7])], ['lang/日本.yaml', 'hi: やあ\n']]);
const dir = mkdtempSync(join(tmpdir(), 'zip-test-'));
process.on('exit', () => rmSync(dir, { recursive: true, force: true }));
const file = join(dir, 'g.zip');
writeFileSync(file, bytes);
const py = spawnSync('python3', ['-I', '-c', `
import json, sys, zipfile
z = zipfile.ZipFile(sys.argv[1])
assert z.testzip() is None
print(json.dumps({n: list(z.read(n)) if n.endswith('.bin') else z.read(n).decode() for n in z.namelist()}, ensure_ascii=False))
`, file], { encoding: 'utf8' });
let got = null;
try { got = JSON.parse(py.stdout); } catch { console.log(py.stderr); }
check('python reads it back, CRCs and all', got, { 'main.ys': '!ys-0\n', 'scenes/level.yaml': 'a: 1\n', 'assets/x.bin': [0, 255, 7], 'lang/日本.yaml': 'hi: やあ\n' });

console.log(failed ? `${failed} failed` : 'all passed');
process.exit(failed ? 1 : 0);
