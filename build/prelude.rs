//! The prelude for a build script: `src/prelude/*.ys` (in file-name order)
//! as one `prelude.ys` in OUT_DIR, which src/game.rs embeds, and
//! `prelude_docs.rs`: each module's file name, source and, with `guides`, its
//! user guide (`docs/prelude/<name>.md`, if there is one) for `gay-engine doc`.
//! The engine's build.rs and crates/game-core's both call [`write`].

use std::{env, fs, path::Path};

/// `root` is the repository (where src/ and docs/ are).
pub fn write(root: &Path, guides: bool) {
    let dir = root.join("src/prelude");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<_> = fs::read_dir(&dir)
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
    docs(root, &files, guides);
}

fn docs(root: &Path, files: &[std::path::PathBuf], guides: bool) {
    let guide_dir = root.join("docs/prelude");
    if guides {
        println!("cargo:rerun-if-changed={}", guide_dir.display());
    }
    let mut out = String::from("&[\n");
    for f in files {
        let file = f.file_name().unwrap().to_str().unwrap();
        let stem = file.trim_end_matches(".ys");
        let name = stem.split_once('-').map_or(stem, |(n, rest)| if n.chars().all(|c| c.is_ascii_digit()) { rest } else { stem });
        let guide = guide_dir.join(format!("{name}.md"));
        let guide = if guides && guide.exists() {
            println!("cargo:rerun-if-changed={}", guide.display());
            format!("Some(include_str!({:?}))", guide.display().to_string())
        } else {
            if guides {
                println!("cargo:rerun-if-changed={}", guide.display());
            }
            "None".to_string()
        };
        out.push_str(&format!("    ({file:?}, include_str!({:?}), {guide}),\n", f.display().to_string()));
    }
    out.push_str("]\n");
    fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join("prelude_docs.rs"), out).unwrap();
}
