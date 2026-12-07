//! Native plugin functions called with any arguments, in a chain where one
//! call's answer goes into the next. The case itself is gay_fuzz_cases::run
//! (crates/fuzz-cases).
#![no_main]
use gay_fuzz_cases::{run, InputKind};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Err(f) = run(InputKind::PluginCall, data) {
        panic!("{f}");
    }
});
