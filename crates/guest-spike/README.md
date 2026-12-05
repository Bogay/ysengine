# SPIKE: run-time plugins (Lua on piccolo, WebAssembly on wasmi / wasmtime)

Spike branch only (2026-12-05). Findings: /mnt/project-files/script-languages/spike-results.md.

- `crates/gay-guest`: one loader for plugins found at load time; each export is `(partial guest-call id index)`.
- `crates/gay-guest-abi`: the byte format for data across the wasm boundary (WIT has no recursive types).
- `crates/gay-lua`: Lua plugin functions on piccolo 0.3.3.
- `crates/gay-wasm`: WebAssembly plugin functions on wasmi 2 (core modules, desktop and browser).
- `crates/guest-bench`: `cargo run --release -p guest-bench` (build `noise` first:
  `cd crates/guest-spike/noise && cargo build --release --target wasm32-unknown-unknown`).
  Under V8: `cargo build --release -p guest-bench --target wasm32-wasip1`, run with node's WASI.
- `noise/`: the Rust guest as a core module. `noise-component/`: the same as a component
  (`cargo build --release --target wasm32-unknown-unknown && wasm-tools component new
  target/wasm32-unknown-unknown/release/noise_component.wasm -o target/noise.component.wasm`).
- `component-host/`: that component on wasmtime 51 (desktop only).
- web/engine features `spike-lua` / `spike-wasm`: only to measure the module's size.
