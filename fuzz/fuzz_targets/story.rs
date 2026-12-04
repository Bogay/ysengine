//! `story/<name>.ir.json`: an AVG story IR from avgc, read and played by
//! the avg native plugin. The case itself is gay_fuzz_cases::run (crates/fuzz-cases).
#![no_main]
use gay_fuzz_cases::{run, InputKind};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Err(f) = run(InputKind::Story, data) {
        panic!("{f}");
    }
});
