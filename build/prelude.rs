//! The prelude for a build script: `src/prelude/*.ys` (in file-name order)
//! as one `prelude.ys` in OUT_DIR, which src/game.rs embeds, and
//! `prelude_docs.rs`: each module's file name, source and, with `guides`, its
//! user guide (`docs/prelude/<name>.md`, if there is one) for `gay-engine doc`.
//! It also lists the built-in packages (`packages/<name>/`) as `packages.rs`.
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
    packages(root);
}

/// The built-in packages (`packages/<name>/`): each one's top-level `.ys`
/// files and `plugin.yaml`, as `packages.rs`: `&[("hex", "05-hex.ys",
/// include_str!(...)), ...]`, by package then file name. A game loads one
/// when its config's `requires:` names it (src/game.rs).
fn packages(root: &Path) {
    let dir = root.join("packages");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut out = String::from("&[\n");
    let mut names: Vec<_> = fs::read_dir(&dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    for d in names {
        println!("cargo:rerun-if-changed={}", d.display());
        let name = d.file_name().unwrap().to_str().unwrap().to_string();
        let mut files: Vec<_> = fs::read_dir(&d)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| {
                p.is_file()
                    && (p.extension().is_some_and(|x| x == "ys")
                        || p.file_name().is_some_and(|n| n == "plugin.yaml"))
            })
            .collect();
        files.sort();
        for f in files {
            println!("cargo:rerun-if-changed={}", f.display());
            let file = f.file_name().unwrap().to_str().unwrap();
            out.push_str(&format!(
                "    ({name:?}, {file:?}, include_str!({:?})),\n",
                f.display().to_string()
            ));
        }
    }
    out.push_str("]\n");
    fs::write(
        Path::new(&env::var("OUT_DIR").unwrap()).join("packages.rs"),
        out,
    )
    .unwrap();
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
        let name = stem.split_once('-').map_or(stem, |(n, rest)| {
            if n.chars().all(|c| c.is_ascii_digit()) {
                rest
            } else {
                stem
            }
        });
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
        out.push_str(&format!(
            "    ({file:?}, include_str!({:?}), {guide}),\n",
            f.display().to_string()
        ));
    }
    out.push_str("]\n");
    fs::write(
        Path::new(&env::var("OUT_DIR").unwrap()).join("prelude_docs.rs"),
        out,
    )
    .unwrap();
}
