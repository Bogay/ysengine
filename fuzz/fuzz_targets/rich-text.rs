//! Rich text markup (`rich-parse`, `rich-layout`, `rich-plain`): player names and chat put into markup reach it.
//! The case itself is gay_fuzz_cases::run (crates/fuzz-cases).
#![no_main]
use gay_fuzz_cases::{run, InputKind};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Err(f) = run(InputKind::RichText, data) {
        panic!("{f}");
    }
});
