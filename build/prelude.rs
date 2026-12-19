//! The prelude for a build script: `crates/gay/src/prelude/*.ys` (in file-name order)
//! as one `prelude.ys` in OUT_DIR, which crates/gay/src/game/ embeds, and
//! `prelude_docs.rs`: each module's file name, source and, with `guides`, its
//! user guide (`docs/prelude/<name>.md`, if there is one) for `gay doc`.
//! It also lists the built-in plugins (`plugins/<name>/`) as `packages.rs`,
//! and their manifests and asset files as `builtin_packs.rs` ([`packs_index`]).
//! Each package's lint.yaml and lint/*.ys go in `packages_lint.rs`.
//! `prelude_modules.rs` lists each module's file name and line count.
//! `plugin_docs.rs` has each built-in plugin's README.md and, with
//! `guides`, its guide (`docs/plugins/<name>.md`) for `gay doc`.
//! The engine's build.rs and crates/game-core's both call [`write`];
//! web/engine's calls only [`packages`] and [`modules`].

use std::{env, fs, path::Path};

/// `root` is the repository (where src/ and docs/ are).
pub fn write(root: &Path, guides: bool) {
    let (out, files) = joined(root);
    let dest = Path::new(&env::var("OUT_DIR").unwrap()).join("prelude.ys");
    fs::write(dest, out).unwrap();
    docs(root, &files, guides);
    modules(root);
    packages(root);
    plugin_docs(root, guides);
}

/// The prelude modules joined (each ending in a newline), and their paths in order.
pub fn joined(root: &Path) -> (String, Vec<std::path::PathBuf>) {
    let dir = root.join("crates/gay/src/prelude");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<_> = fs::read_dir(&dir)
        .expect("reading crates/gay/src/prelude")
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
    (out, files)
}

/// Each built-in plugin's README.md and guide (`docs/plugins/<name>.md`), as
/// `plugin_docs.rs`: `&[("hex", Some(include_str!(...)), Some(...)), ...]`
/// by name, for `gay doc`'s plugin pages. Without `guides` both are None, so
/// a build that never writes docs doesn't carry them.
fn plugin_docs(root: &Path, guides: bool) {
    let dir = root.join("plugins");
    let guide_dir = root.join("docs/plugins");
    if guides {
        println!("cargo:rerun-if-changed={}", guide_dir.display());
    }
    let mut names: Vec<_> = fs::read_dir(&dir).map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_dir()).collect()).unwrap_or_default();
    names.sort();
    // A missing file gets no rerun-if-changed of its own (cargo would rerun
    // the script on every build): the plugins/ and docs/plugins watches see
    // a new one appear.
    let text = |p: &Path| if guides && p.is_file() { format!("Some(include_str!({:?}))", p.display().to_string()) } else { "None".to_string() };
    let mut out = String::from("&[\n");
    for d in names {
        let name = d.file_name().unwrap().to_str().unwrap().to_string();
        let readme = text(&d.join("README.md"));
        let guide = text(&guide_dir.join(format!("{name}.md")));
        out.push_str(&format!("    ({name:?}, {readme}, {guide}),\n"));
    }
    out.push_str("]\n");
    fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join("plugin_docs.rs"), out).unwrap();
}

/// Each prelude module's file name and line count, in file-name order, as
/// `prelude_modules.rs`: `&[("00-core.ys", 120), ...]`. The browser, which
/// loads the modules joined into one prelude.ys, names a prelude line's
/// module with it (web/engine/src/profiling.rs preludePlace), as crates/gay/src/tools/profiler.rs
/// prelude_place does on the desktop.
pub fn modules(root: &Path) {
    let dir = root.join("crates/gay/src/prelude");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<_> = fs::read_dir(&dir)
        .expect("reading crates/gay/src/prelude")
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "ys"))
        .collect();
    files.sort();
    let mut out = String::from("&[\n");
    for f in &files {
        println!("cargo:rerun-if-changed={}", f.display());
        let lines = fs::read_to_string(f).unwrap().lines().count();
        out.push_str(&format!("    ({:?}, {lines}),\n", f.file_name().unwrap().to_str().unwrap()));
    }
    out.push_str("]\n");
    fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join("prelude_modules.rs"), out).unwrap();
}

/// The built-in plugins (`plugins/<name>/`): each one's top-level `.ys`
/// files and `plugin.yaml`, as `packages.rs`: `&[("hex", "05-hex.ys",
/// include_str!(...)), ...]`, by package then file name. A game loads one
/// when its config's `requires:` names it (crates/gay/src/game/).
pub fn packages(root: &Path) {
    let dir = root.join("plugins");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut out = String::from("&[\n");
    let mut names: Vec<_> = fs::read_dir(&dir).map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_dir()).collect()).unwrap_or_default();
    names.sort();
    for d in names {
        println!("cargo:rerun-if-changed={}", d.display());
        let name = d.file_name().unwrap().to_str().unwrap().to_string();
        let mut files: Vec<_> = fs::read_dir(&d)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.is_file() && (p.extension().is_some_and(|x| x == "ys") || p.file_name().is_some_and(|n| n == "plugin.yaml")))
            .collect();
        files.sort();
        for f in files {
            println!("cargo:rerun-if-changed={}", f.display());
            let file = f.file_name().unwrap().to_str().unwrap();
            out.push_str(&format!("    ({name:?}, {file:?}, include_str!({:?})),\n", f.display().to_string()));
        }
    }
    out.push_str("]\n");
    fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join("packages.rs"), out).unwrap();
    packages_lint(&dir);
    packs_index(root);
}

/// Each built-in plugin's lint rules, as `packages_lint.rs`: `&[("hex",
/// "lint.yaml", include_str!(...)), ("hex", "lint/odd.ys", ...)]`, by
/// package then file. The browser's Code tool reads them from there, as
/// the desktop reads plugins/<name>/lint.yaml and lint/*.ys
/// (crates/gay-formats/src/plugin_manifest.rs `builtin_lint`).
fn packages_lint(dir: &Path) {
    let mut names: Vec<_> = fs::read_dir(dir).map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_dir()).collect()).unwrap_or_default();
    names.sort();
    let mut out = String::from("&[\n");
    for d in names {
        let name = d.file_name().unwrap().to_str().unwrap().to_string();
        let mut files: Vec<(String, std::path::PathBuf)> = Vec::new();
        if d.join("lint.yaml").is_file() {
            files.push(("lint.yaml".into(), d.join("lint.yaml")));
        }
        let mut rules: Vec<_> = fs::read_dir(d.join("lint"))
            .map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "ys")).collect())
            .unwrap_or_default();
        rules.sort();
        files.extend(rules.into_iter().map(|p| (format!("lint/{}", p.file_name().unwrap().to_str().unwrap()), p)));
        for (file, p) in files {
            println!("cargo:rerun-if-changed={}", p.display());
            out.push_str(&format!("    ({name:?}, {file:?}, include_str!({:?})),\n", p.display().to_string()));
        }
    }
    out.push_str("]\n");
    fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join("packages_lint.rs"), out).unwrap();
}

/// What the editor's Assets tool shows of each built-in plugin
/// (`engine://packages.yaml`, crates/gay/src/data/fs_check.rs): `builtin_packs.rs`,
/// `&[(name, plugin.yaml text, &[(path under assets/, size, atlas text)])]`,
/// by package then path. Only the asset kinds the engine reads are listed;
/// an `.atlas.json`'s text is included (the editor shows its regions).
pub fn packs_index(root: &Path) {
    let dir = root.join("plugins");
    println!("cargo:rerun-if-changed={}", dir.display());
    const KINDS: &[&str] = &["png", "json", "glb", "gltf", "obj", "ttf", "otf", "wav", "ogg", "mp3", "flac"];
    fn walk(base: &Path, d: &Path, out: &mut Vec<(String, std::path::PathBuf)>) {
        let Ok(rd) = fs::read_dir(d) else { return };
        let mut ps: Vec<_> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
        ps.sort();
        for p in ps {
            if p.is_dir() {
                walk(base, &p, out);
            } else if let Ok(rel) = p.strip_prefix(base) {
                out.push((rel.to_string_lossy().replace('\\', "/"), p.clone()));
            }
        }
    }
    let mut names: Vec<_> = fs::read_dir(&dir).map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_dir()).collect()).unwrap_or_default();
    names.sort();
    let mut out = String::from("&[\n");
    for d in names {
        let name = d.file_name().unwrap().to_str().unwrap().to_string();
        let manifest = d.join("plugin.yaml");
        let manifest = if manifest.is_file() { format!("include_str!({:?})", manifest.display().to_string()) } else { "\"\"".into() };
        // No rerun-if-changed of its own: a missing path would rerun this
        // script on every build, and the `packages` watch above covers it.
        let assets = d.join("assets");
        let mut files = Vec::new();
        walk(&assets, &assets, &mut files);
        out.push_str(&format!("    ({name:?}, {manifest}, &[\n"));
        for (rel, p) in files {
            let ext = rel.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
            if !KINDS.contains(&ext.as_str()) || (ext == "json" && !rel.ends_with(".atlas.json")) {
                continue;
            }
            let size = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            let atlas = if rel.ends_with(".atlas.json") { format!("Some(include_str!({:?}))", p.display().to_string()) } else { "None".into() };
            out.push_str(&format!("        ({rel:?}, {size}, {atlas}),\n"));
        }
        out.push_str("    ]),\n");
    }
    out.push_str("]\n");
    fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join("builtin_packs.rs"), out).unwrap();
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
            // No rerun-if-changed for a missing guide: cargo reruns the script
            // on every build when a watched path is missing, and the
            // `docs/prelude` watch above already sees a new guide appear.
            "None".to_string()
        };
        out.push_str(&format!("    ({file:?}, include_str!({:?}), {guide}),\n", f.display().to_string()));
    }
    out.push_str("]\n");
    fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join("prelude_docs.rs"), out).unwrap();
}
