//! A line a process source writes on stdout: one JSON object.
//! The case itself is gay_fuzz_cases::run (crates/fuzz-cases).
#![no_main]
use gay_fuzz_cases::{run, InputKind};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Err(f) = run(InputKind::SourceLine, data) {
        panic!("{f}");
    }
});
