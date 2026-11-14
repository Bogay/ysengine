//! Concatenates the prelude modules in `src/prelude/*.ys` (in file-name
//! order) into one `prelude.ys` that `src/game.rs` embeds, and lists the
//! editor game's files (`editor/main.ys`, `editor/src/*.ys`, `editor/assets/`) for
//! `gay-engine edit` to embed (`editor_files.rs`).

use std::{env, fs, path::Path};

fn main() {
    let dir = Path::new("src/prelude");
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
    let dest = Path::new(&env::var("OUT_DIR").unwrap()).join("prelude.ys");
    fs::write(dest, out).unwrap();

    editor_files();
}

/// `&[("main.ys", include_bytes!(...).as_slice()), ("src/10-doc.ys", ...), ...]`.
fn editor_files() {
    let root = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("editor");
    println!("cargo:rerun-if-changed={}", root.display());
    println!("cargo:rerun-if-changed={}", root.join("src").display());
    println!("cargo:rerun-if-changed={}", root.join("assets").display());
    let mut names = vec!["main.ys".to_string()];
    for (sub, ext) in [("src", ".ys"), ("assets", "")] {
        if let Ok(rd) = fs::read_dir(root.join(sub)) {
            let mut files: Vec<String> = rd
                .filter_map(|e| e.ok()?.file_name().into_string().ok())
                .filter(|n| n.ends_with(ext))
                .map(|n| format!("{sub}/{n}"))
                .collect();
            files.sort();
            names.extend(files);
        }
    }
    let mut out = String::from("&[\n");
    for n in &names {
        let p = root.join(n);
        println!("cargo:rerun-if-changed={}", p.display());
        out.push_str(&format!(
            "    ({n:?}, include_bytes!({:?}).as_slice()),\n",
            p.display().to_string()
        ));
    }
    out.push_str("]\n");
    fs::write(
        Path::new(&env::var("OUT_DIR").unwrap()).join("editor_files.rs"),
        out,
    )
    .unwrap();
}
