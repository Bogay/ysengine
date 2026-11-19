//! Print the canonical text of every stage for YS files, one block per file:
//! `cargo run --example canon -- FILE...` (see crates/ys-front/parity/parity.py).

use ys_front::canon;

fn main() {
    for path in std::env::args().skip(1) {
        let src = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        println!("=== {path}\n{}", canon::source(&src));
    }
}
