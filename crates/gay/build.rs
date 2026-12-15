//! Concatenates the prelude modules in `crates/gay/src/prelude/*.ys` (in file-name
//! order) into one `prelude.ys` that `src/game/` embeds (`build/prelude.rs`,
//! shared with crates/game-core), and lists the
//! editor game's files (`editor/main.ys`, `editor/src/*.ys`, `editor/assets/`) for
//! `gay edit` to embed (`editor_files.rs`). It also writes the
//! third-party notices for this build (`notices.txt`, see `build/notices.rs`),
//! and the prelude compiled ahead of time (`build/precompile.rs`).

use std::{env, fs, path::Path};

fn main() {
    // The repo's root: the prelude, plugins, docs and editor are found from it.
    let root = std::path::PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    prelude::write(&root, true);
    let out = std::path::PathBuf::from(env::var("OUT_DIR").unwrap());
    precompile::write(&fs::read_to_string(out.join("prelude.ys")).unwrap(), true);
    editor_files();
    notices::write();
    git_rev(&root);
}

/// `GAY_ENGINE_GIT_REV`: the short commit this was built from, for `--version`.
/// Empty when the source is not a git checkout (a crate from crates.io) or git is missing.
fn git_rev(root: &Path) {
    let git = root.join(".git");
    if git.is_dir() {
        // HEAD names the branch; a commit changes the branch's ref, not HEAD.
        println!("cargo:rerun-if-changed={}", git.join("HEAD").display());
        if let Some(r) = std::fs::read_to_string(git.join("HEAD")).ok().and_then(|h| h.strip_prefix("ref: ").map(|r| r.trim().to_string())) {
            for p in [git.join(&r), git.join("packed-refs")] {
                if p.exists() {
                    println!("cargo:rerun-if-changed={}", p.display());
                }
            }
        }
    }
    let rev = if git.exists() {
        std::process::Command::new("git")
            .args(["rev-parse", "--short=7", "HEAD"])
            .current_dir(root)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    } else {
        String::new()
    };
    println!("cargo:rustc-env=GAY_ENGINE_GIT_REV={rev}");
}

#[path = "../../build/notices.rs"]
mod notices;
#[path = "../../build/precompile.rs"]
mod precompile;
#[path = "../../build/prelude.rs"]
mod prelude;

/// `&[("main.ys", include_bytes!(...).as_slice()), ("src/10-doc.ys", ...), ...]`.
fn editor_files() {
    let root = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../editor");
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
