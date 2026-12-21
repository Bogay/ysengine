// For the node tests (web/*.test.mjs, web/*.e2e.mjs, tests/server/, plugins/*/e2e.mjs):
// skip(id, why) when a prerequisite is missing (web/engine/pkg not built, no wrangler,
// no Playwright). Locally it prints `SKIP ID: WHY` and the caller goes on without that
// part. Under CI (GAY_CI set) it throws instead, failing the script, unless
// scripts/ci-skips.txt lists ID: a test CI never runs must be a choice written down
// there. crates/gay-test-skip is the same for the Rust tests; `cargo xtask check`
// collects the SKIP lines into out/check/skips.tsv.
import { readFileSync } from 'node:fs';

const ci = !!process.env.GAY_CI && process.env.GAY_CI !== '0';

/** The IDs scripts/ci-skips.txt allows CI to skip. */
export function allowedIds(text) {
  // `ignored N` is the #[ignore] limit (crates/xtask/src/skips.rs), not an ID.
  return text.split('\n').map((l) => l.split('#')[0].trim().split(/\s+/)[0]).filter((id) => id && id !== 'ignored');
}

let allowed = null;
const isAllowed = (id) => {
  allowed ??= allowedIds(readFileSync(new URL('../scripts/ci-skips.txt', import.meta.url), 'utf8'));
  return allowed.includes(id);
};

/** Say that a test, or a part of it, is skipped (see the top). Throws under CI unless allowed. */
export function skip(id, why) {
  console.log(`SKIP ${id}: ${why}`);
  if (ci && !isAllowed(id)) {
    const msg = `${id}: ${why}: under CI (GAY_CI) a missing prerequisite fails instead of skipping. ` +
      `Provide it in scripts/ci-setup.sh, or list \`${id}\` in scripts/ci-skips.txt with why CI can't have it.`;
    console.log(`FAIL ${msg}`);
    // A throw, not process.exit: a script's finally blocks still stop the servers it started.
    throw new Error(msg);
  }
}
