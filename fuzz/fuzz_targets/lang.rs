//! `lang/<locale>.yaml`: string tables, loaded and looked up by `tr`.
//! The case itself is gay_fuzz_cases::run (crates/fuzz-cases).
#![no_main]
use gay_fuzz_cases::{run, InputKind};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Err(f) = run(InputKind::Lang, data) {
        panic!("{f}");
    }
});
