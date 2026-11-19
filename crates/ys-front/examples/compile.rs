//! Compile YS files to Clojure text, one block per file, or `ERROR message`:
//! `cargo run --example compile -- FILE...` (see crates/ys-front/parity/parity.py).

fn main() {
    for path in std::env::args().skip(1) {
        let src = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        match ys_front::compile(&src) {
            Ok(code) => println!("=== {path}\n{code}"),
            Err(e) => println!("=== {path}\nERROR {}", e.message),
        }
    }
}
