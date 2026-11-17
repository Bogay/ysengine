# ysc spike: a Rust compiler and runtime for GAY Engine's YS

Spike for the design in the project's `ys-compiler/design.md`. Not wired into the engine.

- `ysc/`: reader, built-in macros, compiler (forms to slot-resolved trees) and runtime (values,
  ~300 clojure.core / clojure.string / clojure.math / ys.std functions) for the Clojure that
  YS compiles to. Builds natively (`cargo build --release`) and for the browser
  (`cargo build --release --lib --target wasm32-unknown-unknown --no-default-features --features web`,
  then `wasm-bindgen --target web --out-dir ../web/pkg target/wasm32-unknown-unknown/release/ysc.wasm`).
- `harness/compile.py`: the front end for now. It asks upstream YS (libys) for the Clojure of
  the prelude or a game (+ driver). A Rust YS front end replaces it in the real build.
- `harness/libys_ref.py`: runs the same Clojure on libys and writes one hash of the canonical
  state (and of the tick's `{fx view}`) per tick.
- `web/`: the page and Playwright script that run the wasm build in Chromium.

```bash
cd spike/harness
python3 make_inputs.py 3000                      # inputs.jsonl + env.json
python3 compile.py prelude prelude.clj
python3 compile.py game ../../games/pong pong.clj
../ysc/target/release/ysc run prelude.clj pong.clj --env env.json --inputs inputs.jsonl --hashes rust.txt
python3 libys_ref.py prelude.clj pong.clj env.json inputs.jsonl libys.txt
diff libys.txt rust.txt                          # no output: identical
# browser: (cd spike && python3 -m http.server 8765) then
(cd ../web && node run.mjs pong ../harness/browser.txt)   # needs playwright on NODE_PATH
```
