//! The engine's prelude as one file, the way the engine's build.rs makes it,
//! so the YS-side cases run what games run.

use std::{env, fs, path::Path};

fn main() {
    let dir = Path::new("../../src/prelude");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<_> = fs::read_dir(dir)
        .expect("reading src/prelude")
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "ys"))
        .collect();
    files.sort();
    let mut out = String::new();
    for f in &files {
        println!("cargo:rerun-if-changed={}", f.display());
        let text = fs::read_to_string(f).unwrap();
        out.push_str(&text);
        if !text.ends_with('\n') {
            out.push('\n');
        }
    }
    fs::write(
        Path::new(&env::var("OUT_DIR").unwrap()).join("prelude.ys"),
        out,
    )
    .unwrap();
}
