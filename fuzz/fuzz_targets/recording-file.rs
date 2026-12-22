//! `--input` recordings as files: JSON lines, plain or gzip'd.
//! The case itself is gay_fuzz_cases::run (crates/fuzz-cases).
#![no_main]
use gay_fuzz_cases::{run, InputKind};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Err(f) = run(InputKind::RecordingFile, data) {
        panic!("{f}");
    }
});
