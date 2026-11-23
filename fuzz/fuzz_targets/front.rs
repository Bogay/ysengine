//! ys-front on any text: YAML, the YS AST and the Clojure it compiles to.
//! Errors are fine; a panic is a bug (the editor and the LSP compile
//! half-typed code on every keystroke).
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|src: &str| {
    let _ = ys_front::read(src);
    let _ = ys_front::compile(src);
    let _ = ys_front::compile_blocks_mapped(src);
});
