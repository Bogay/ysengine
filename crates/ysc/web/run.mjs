// Run the games of the last desktop parity run (out/parity/) on ysc built
// as wasm in headless Chromium, and check that every tick's hashes equal
// desktop ysc's. Used by scripts/parity.sh --browser; the page is
// crates/ysc/web/index.html.
//   node crates/ysc/web/run.mjs [--games a,b]
import { createRequire } from "module";
import { createServer } from "http";
import { readFileSync, existsSync, readdirSync } from "fs";
import { join, extname, dirname } from "path";
import { fileURLToPath } from "url";
const { chromium } = createRequire(import.meta.url)("playwright");

const root = join(dirname(fileURLToPath(import.meta.url)), "../../..");
const out = join(root, "out/parity");
const args = process.argv.slice(2);
const want = args.includes("--games") ? args[args.indexOf("--games") + 1].split(",") : null;
const games = readdirSync(out).filter(f => f.endsWith(".files.json")).map(f => f.slice(0, -".files.json".length))
  .filter(g => existsSync(join(out, `${g}.ysc.txt`)) && (!want || want.includes(g))).sort();

const types = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm", ".json": "application/json" };
const server = createServer((req, res) => {
  const p = join(root, decodeURIComponent(new URL(req.url, "http://x").pathname));
  if (!p.startsWith(root) || !existsSync(p)) { res.writeHead(404); return res.end(); }
  res.writeHead(200, { "content-type": types[extname(p)] || "text/plain" });
  res.end(readFileSync(p));
}).listen(0);
const port = server.address().port;

const browser = await chromium.launch();
let failed = 0;
for (const g of games) {
  const page = await browser.newPage();
  page.on("pageerror", e => console.error(`${g}: page error: ${e.message}`));
  await page.goto(`http://localhost:${port}/crates/ysc/web/index.html?game=${encodeURIComponent(g)}`);
  await page.waitForFunction(() => window.done, null, { timeout: 600000 });
  const r = await page.evaluate(() => window.result);
  await page.close();
  const desktop = readFileSync(join(out, `${g}.ysc.txt`), "utf8");
  let line;
  if (r.error) line = `FAIL  ${g.padEnd(36)} ${r.error}`;
  else if (r.hashes !== desktop) {
    const a = desktop.split("\n"), b = r.hashes.split("\n");
    const i = a.findIndex((x, k) => x !== b[k]);
    line = `FAIL  ${g.padEnd(36)} browser differs from desktop at tick ${i}`;
  } else line = `ok    ${g.padEnd(36)} browser == desktop, ${a_len(desktop)} ticks (load ${r.tLoad.toFixed(0)} ms, median tick ${r.median.toFixed(3)} ms)`;
  if (line.startsWith("FAIL")) failed++;
  console.log(line);
}
function a_len(t) { return t.trim().split("\n").length - 1; }
await browser.close();
server.close();
console.log(`\nbrowser: ${games.length - failed} ok, ${failed} failed`);
process.exit(failed ? 1 : 0);
