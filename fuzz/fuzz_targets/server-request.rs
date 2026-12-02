//! gay-server: an HTTP request's target and body as gay-server reads them, then routed.
//! The case itself is gay_fuzz_cases::run (crates/fuzz-cases).
#![no_main]
use gay_fuzz_cases::{run, InputKind};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Err(f) = run(InputKind::ServerRequest, data) {
        panic!("{f}");
    }
});
