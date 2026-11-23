//! YS compiled by ys-front and run by ysc, as the REPL and the editor's
//! Code tool run it: a fresh runtime per input, a short time limit.
//! Errors (including "stack overflow" and timeouts) are fine; a panic is a bug.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|src: &str| {
    // Without big inputs, runs stay fast and crashes small.
    if src.len() > 4096 {
        return;
    }
    let mut ys = ysc_host::Instance::new();
    let _ = ys.eval_within(src, 20.0);
});
