// Run the spike page in headless Chromium and write its hashes:
//   node run.mjs GAME OUT-HASHES [inputs] [bench]
// Serve spike/ first on port 8765 (python3 -m http.server 8765).
import { createRequire } from "module";
const { chromium } = createRequire(import.meta.url)("playwright");
import { writeFileSync } from "fs";
const [game, out, inputs = "inputs.jsonl", bench] = process.argv.slice(2);
const b = await chromium.launch();
const p = await b.newPage({ deviceScaleFactor: 2 });
p.on("pageerror", e => console.error("page error:", e.message));
await p.goto(`http://localhost:8765/web/index.html?game=${game}&inputs=${inputs}${bench ? "&bench" : ""}`);
await p.waitForFunction(() => window.done, null, { timeout: 600000 });
const r = await p.evaluate(() => window.result);
if (out !== "-") writeFileSync(out, r.hashes);
await p.screenshot({ path: `shot-${game}${bench ? "-bench" : ""}.png` });
console.log(JSON.stringify({ ...r, hashes: undefined }));
await b.close();
