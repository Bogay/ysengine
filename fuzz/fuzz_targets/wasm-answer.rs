//! The bytes a wasm plugin hands back (gay-guest-abi): decoded, turned into
//! YS values and encoded again. The case itself is gay_fuzz_cases::run
//! (crates/fuzz-cases).
#![no_main]
use gay_fuzz_cases::{run, InputKind};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Err(f) = run(InputKind::WasmAnswer, data) {
        panic!("{f}");
    }
});
