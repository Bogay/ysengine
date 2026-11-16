//! Concatenates the prelude modules in `src/prelude/*.ys` (in file-name
//! order) into one `prelude.ys` that `src/game.rs` embeds, and lists the
//! editor game's files (`editor/main.ys`, `editor/src/*.ys`, `editor/assets/`) for
//! `gay-engine edit` to embed (`editor_files.rs`). It also writes the
//! third-party notices for this build (`notices.txt`, see `build/notices.rs`).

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

    prelude_docs(&files);
    editor_files();
    notices::write();
}

#[path = "build/notices.rs"]
mod notices;

/// For `gay-engine doc`: each prelude module's file name, source and user
/// guide (`docs/prelude/<name>.md`, if there is one), in file-name order.
fn prelude_docs(files: &[std::path::PathBuf]) {
    let root = std::path::PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let guides = root.join("docs/prelude");
    println!("cargo:rerun-if-changed={}", guides.display());
    let mut out = String::from("&[\n");
    for f in files {
        let file = f.file_name().unwrap().to_str().unwrap();
        let stem = file.trim_end_matches(".ys");
        let name = stem.split_once('-').map_or(stem, |(n, rest)| if n.chars().all(|c| c.is_ascii_digit()) { rest } else { stem });
        let guide = guides.join(format!("{name}.md"));
        println!("cargo:rerun-if-changed={}", guide.display());
        let guide = if guide.exists() {
            format!("Some(include_str!({:?}))", guide.display().to_string())
        } else {
            "None".to_string()
        };
        out.push_str(&format!(
            "    ({file:?}, include_str!({:?}), {guide}),\n",
            root.join(f).display().to_string()
        ));
    }
    out.push_str("]\n");
    fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join("prelude_docs.rs"), out).unwrap();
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
    // The editor's own plugins (editor/plugins/<name>/*): tools that live
    // apart from editor/src (see docs/plugins.md).
    println!("cargo:rerun-if-changed={}", root.join("plugins").display());
    if let Ok(rd) = fs::read_dir(root.join("plugins")) {
        let mut dirs: Vec<String> = rd
            .filter_map(|e| e.ok())
            .filter(|e| e.path().is_dir())
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        dirs.sort();
        for d in dirs {
            println!("cargo:rerun-if-changed={}", root.join("plugins").join(&d).display());
            let mut files: Vec<String> = fs::read_dir(root.join("plugins").join(&d))
                .map(|rd| rd.filter_map(|e| e.ok()).filter(|e| e.path().is_file()).filter_map(|e| e.file_name().into_string().ok()).collect())
                .unwrap_or_default();
            files.sort();
            names.extend(files.into_iter().map(|f| format!("plugins/{d}/{f}")));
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
