// Runs a browser e2e test with ysc's register VM on in every page it opens:
//   NODE_OPTIONS="--require ./web/vm-e2e.cjs" node web/render.e2e.mjs
// (scripts/vm-parity.sh --web). It wraps Playwright's chromium.launch so each
// new page and context sets globalThis.GAY_YSC_VM before the page's scripts,
// which web/ys.js reads like `?vm=1`. Delete with the tree walker (PR 6).
const playwright = require('playwright');
const VM = "globalThis.GAY_YSC_VM = '1';";
const launch = playwright.chromium.launch.bind(playwright.chromium);
playwright.chromium.launch = async (...args) => {
  const browser = await launch(...args);
  const newContext = browser.newContext.bind(browser);
  browser.newContext = async (...a) => {
    const ctx = await newContext(...a);
    await ctx.addInitScript(VM);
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
