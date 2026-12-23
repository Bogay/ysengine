//! Where the editor and its saves live, and user editor plugins.

use super::*;
use gay_core::save;

/// The editor game's folder for `gay edit`: `--editor DIR`, or the
/// editor built into the binary, written out to a temp folder named by a
/// hash of its files, with the user's own editor plugins
/// (`gay pkg add --editor`, crates/gay-packages/src/pkg.rs `editor_root`) in its plugins/.
pub(crate) fn editor_dir(args: &Args) -> Result<PathBuf> {
    if let Some(d) = &args.editor {
        return Ok(d.clone());
    }
    let user = pkg::editor_root()
        .map(|r| {
            warn_user_editor_plugins(&r);
            user_editor_plugins(&r.join("plugins"))
        })
        .unwrap_or_default();
    let files: Vec<(String, &[u8])> = EDITOR_FILES.iter().map(|(n, t)| (n.to_string(), *t)).chain(user.iter().map(|(n, t)| (n.clone(), t.as_slice()))).collect();
    let dir = std::env::temp_dir().join(format!("gay-engine-editor-{:016x}", {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        files.hash(&mut h);
        h.finish()
    }));
    for (name, text) in &files {
        let p = dir.join(name);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
        }
        // Editors started at once (tests run in parallel) share the folder: a
        // file another one is loading is never truncated, only replaced
        // whole, and an unchanged one is left alone.
        if std::fs::read(&p).is_ok_and(|old| old == **text) {
            continue;
        }
        let tmp = p.with_file_name(format!(".{}.{}.tmp", p.file_name().unwrap_or_default().to_string_lossy(), std::process::id()));
        std::fs::write(&tmp, text).with_context(|| format!("writing {}", tmp.display()))?;
        std::fs::rename(&tmp, &p).with_context(|| format!("writing {}", p.display()))?;
    }
    Ok(dir)
}

/// Say which of the user's editor plugins `gay pkg --editor` didn't
/// install, or that changed since it did: an editor plugin runs with the
/// editor's access to every folder it edits, so none loads unnoticed.
pub(crate) fn warn_user_editor_plugins(root: &Path) {
    let plugins = root.join("plugins");
    match pkg::packages_json(root) {
        Ok(serde_json::Value::Array(ps)) => {
            for p in ps {
                let name = p["name"].as_str().unwrap_or_default();
                match p["state"].as_str() {
                    Some("changed") => eprintln!("edit: editor plugin {} changed since it was installed (gay pkg verify --editor)", plugins.join(name).display()),
                    Some("local") => eprintln!("edit: editor plugin {} was not installed with gay pkg; loading it", plugins.join(name).display()),
                    _ => {}
                }
            }
        }
        Ok(_) => {}
        Err(e) => eprintln!("edit: editor plugins in {}: {e:#}", plugins.display()),
    }
}

/// The files of the user's editor plugins in `dir` (`<name>/...`), as
/// `plugins/<name>/<path>` for the editor's folder. One named like a plugin
/// the editor ships with is left out, with a warning.
pub(crate) fn user_editor_plugins(dir: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(d: &Path, rel: &str, out: &mut Vec<(String, Vec<u8>)>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        let mut es: Vec<_> = rd.flatten().collect();
        es.sort_by_key(|e| e.file_name());
        for e in es {
            let name = e.file_name().to_string_lossy().into_owned();
            let Ok(t) = e.file_type() else { continue };
            if name.starts_with('.') || t.is_symlink() {
                continue;
            }
            let r = format!("{rel}/{name}");
            if t.is_dir() {
                walk(&e.path(), &r, out);
            } else if let Ok(bytes) = std::fs::read(e.path()) {
                out.push((r, bytes));
            }
        }
    }
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else { return out };
    let mut names: Vec<String> = rd.flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    for name in names {
        if !gay_formats::package::valid_name(&name) {
            continue;
        }
        let prefix = format!("plugins/{name}/");
        if EDITOR_FILES.iter().any(|(n, _)| n.starts_with(&prefix)) {
            eprintln!("edit: {} has the name of a plugin the editor ships with; left out", dir.join(&name).display());
            continue;
        }
        walk(&dir.join(&name), &format!("plugins/{name}"), &mut out);
    }
    out
}

/// The editor game (editor/main.ys, editor/src/*.ys and editor/assets/; see build.rs).
pub(crate) const EDITOR_FILES: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/editor_files.rs"));

/// The folder `edit <dir>` edits (a new folder is made: the editor offers
/// to write a starter game in it).
pub(crate) fn edit_root(args: &Args) -> Result<PathBuf> {
    anyhow::ensure!(args.net.is_none(), "edit: no --net (editing is local)");
    let root = args.dir.clone();
    if !root.exists() {
        std::fs::create_dir_all(&root).with_context(|| format!("edit: making {}", root.display()))?;
        eprintln!("edit: made the new folder {}", root.display());
    }
    anyhow::ensure!(root.is_dir(), "edit: {} is not a folder", root.display());
    Ok(root)
}

/// Where `run` keeps a game's save slots: `<game>/saves/` while developing,
/// and the player's data folder for a bundled game (see save::user_dir), so
/// saves survive an update and a read-only install folder. Slots an older
/// bundle left in `game/saves/` are copied over the first time.
pub(crate) fn saves_dir(game: &Path, bundled: bool) -> PathBuf {
    let local = game.join("saves");
    if !(bundled || bundle::is_bundled_game(game)) {
        return local;
    }
    let Some(dir) = bundle_data_dir().map(|d| d.join("saves")) else {
        gay_formats::note!("saves: no user data folder (HOME is not set); saving in {}", local.display());
        return local;
    };
    match save::adopt(&local, &dir) {
        Ok(0) => {}
        Ok(n) => eprintln!("saves: copied {n} slot(s) from {}", local.display()),
        Err(e) => gay_formats::note!("saves: could not copy the old slots: {e:#}"),
    }
    eprintln!("saves: {}", dir.display());
    dir
}

/// This bundle's folder in the player's data folder (`<data>/<name>`, which
/// holds `saves/` and `crash.log`), or None when there is no data folder.
pub(crate) fn bundle_data_dir() -> Option<PathBuf> {
    save::user_dir(&bundle::bundled_name()?)?.parent().map(Path::to_path_buf)
}

/// The editor's save slots (its settings, such as zoom and high contrast)
/// in the user's data folder (`<data>/GAY Engine editor/saves`), or kept in
/// memory when there is none.
pub(crate) fn editor_saves() -> Result<Saves> {
    match save::user_dir("GAY Engine editor") {
        Some(dir) => Saves::open(&dir),
        None => Ok(Saves::default()),
    }
}
