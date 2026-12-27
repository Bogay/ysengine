// The worker of web/load-lint.js: one message {files, prelude} in, {lines} or {error} out.
import { loadEngine } from './wasm.js';

addEventListener('message', async (e) => {
  try {
    const m = await loadEngine();
    postMessage({ lines: JSON.parse(m.loadFindings(JSON.stringify(e.data.files), e.data.prelude)) });
  } catch (err) {
    postMessage({ error: String(err?.message ?? err) });
  }
});
