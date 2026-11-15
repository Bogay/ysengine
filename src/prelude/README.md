# Prelude modules

Every game gets these helpers. Each `NN-name.ys` file here is one module.
`build.rs` (native) and `web/serve.py` / `web/build-artifact.sh` (browser) join
them **in file-name order** in front of `main.ys`, so a module can use anything
from a module with a lower number. User docs live in `docs/prelude/<name>.md`.

`00-core.ys` holds `fx`, `roll`, `clamp`, `hit?` and engine glue, and
`90-shader.ys` holds `defshader`. Numbers 10–80 are free for new modules.
Conventions:

- **Pure functions only.** No clock, no I/O, no atoms (except `defshader`'s
  load-time registry). Anything that changes over time takes and returns the
  state, like `roll` does with `seed`.
- **Everything shares one namespace with `main.ys`.** A game that defines a
  function with the same name replaces the prelude's, including for prelude
  code that calls it. So prefix internal helpers with the module name
  plus `-impl-` (`color-impl-hex`; YS rejects `--` in a name), keep public
  names distinctive, and check `games/*/main.ys` for clashes. Never define
  `update`, `init`, `view` or `config`.
- **YS gotchas.** In anonymous functions write `_1`, not `%1`. A space then `#`
  starts a YAML comment, even inside a string: `"see #3"` breaks the line,
  while `"#fff"` is fine because the `#` follows a quote. In `=::` data,
  write lists with commas (`[1, 2]`); `[1 2]` is the string "1 2".
  `(0.0 == 0)` is false, so test for zero with `zero?`.
- **No `Math/...`.** Write `clojure::math/sin`, `clojure::math/PI` and so on. They
  return the same values, and `Math/...` costs about 170 µs per use in the
  browser's ys.wasm (see `docs/performance.md`). Only `defshader` bodies use `Math/`.
- **Same bits everywhere.** Code whose result lands in the state uses
  `det-sin`, `det-exp`, ... (12-det.ys), not `clojure::math/sin`, `exp`, `pow`:
  those differ in the last bit between the desktop and the browser.
- **Keys are strings.** State comes back from JSON, so use `"x"`, not `:x`.
- **Doc comments.** Start the file with `# ---- name: one-line summary ----`
  and the module's notes, then a blank line. Put `#` lines directly above
  each public definition (no blank line between); `gay-engine doc` shows them
  (see `docs/doc-comments.md`). `# ---- heading` blocks start sections.
- **Tests** go in `tests/<name>.ys` and run with `cargo test prelude_tests`.
  A test file ends with `=>: check(expect(label got want) near(label got want) ...)`
  (see `tests/core.ys`; the helpers are in `src/test-assert.ys`).
