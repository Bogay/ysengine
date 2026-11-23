//! ysc's Clojure reader on any text (`eval` covers the code ys-front makes;
//! this one reaches what it never emits).
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|src: &str| {
    let _ = ysc::reader::read_all_with_positions(src, 0);
    let _ = ysc::reader::read_all_with_offsets(src);
});
