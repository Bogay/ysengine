// Runs a browser e2e test with ysc's tree evaluator in every page it opens,
// in place of the register VM (the default):
//   NODE_OPTIONS="--require ./web/tree-e2e.cjs" node web/render.e2e.mjs
// It wraps Playwright's chromium.launch so each new page and context sets
// globalThis.GAY_YSC_VM = '0' before the page's scripts, which web/ys.js reads
// like `?vm=0`. Delete with the tree evaluator (PR 6).
const playwright = require('playwright');
const TREE = "globalThis.GAY_YSC_VM = '0';";
const launch = playwright.chromium.launch.bind(playwright.chromium);
playwright.chromium.launch = async (...args) => {
  const browser = await launch(...args);
  const newContext = browser.newContext.bind(browser);
  browser.newContext = async (...a) => {
    const ctx = await newContext(...a);
    await ctx.addInitScript(TREE);
    return ctx;
  };
  // browser.newPage makes its own context, so make it from ours.
  browser.newPage = async (opts) => {
    const ctx = await browser.newContext(opts);
    const page = await ctx.newPage();
    page.on('close', () => ctx.close().catch(() => {}));
    return page;
  };
  return browser;
};
