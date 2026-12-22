//! `pack://<pack>/<path>` addresses: a package's own assets and data files
//! (docs/plugins.md, "Package assets"). A pack is a game's `plugins/<name>/`
//! or a built-in `plugins/<name>/` the game asks for with `requires:`; its
//! files are laid out like a game's (`assets/`, `prefabs/`, `lang/`, ...).
//! `pack://kenney-ui/buttons/blue` as a sprite reads
//! `plugins/kenney-ui/assets/buttons/blue.png`, as a prefab
//! `plugins/kenney-ui/prefabs/buttons/blue.yaml`.

use crate::platform::Disk;
use std::path::{Component, Path, PathBuf};

/// What every address starts with.
pub const SCHEME: &str = "pack://";

/// A package name: a plugin folder's (crates/gay-formats/src/package.rs `valid_name`, kept
/// here so the browser's game core needs no more of package.rs).
fn valid_name(name: &str) -> bool {
    let mut c = name.chars();
    c.next().is_some_and(|f| f.is_ascii_alphanumeric()) && c.all(|ch| ch.is_ascii_alphanumeric() || "-_.".contains(ch)) && name.len() <= 64
}

/// Split an address into (pack, path), or None for a plain name. A pack
/// name is a plugin name (crates/gay-formats/src/package.rs `valid_name`); the path is
/// relative, with no empty, `.` or `..` parts, and none of `\ : % ? #`
/// (a drive prefix on Windows; in the browser, where the address becomes a
/// URL, `%2e%2e` is a `..` part and `?`/`#` would cut the path short, so
/// web/engine.js packDir refuses the same addresses).
pub fn split(name: &str) -> Option<(&str, &str)> {
    let rest = name.strip_prefix(SCHEME)?;
    let (pack, path) = rest.split_once('/')?;
    let ok_pack = valid_name(pack);
    let ok_path = !path.is_empty() && !path.contains(['\\', ':', '%', '?', '#']) && path.split('/').all(|s| !s.is_empty() && s != "." && s != "..");
    (ok_pack && ok_path).then_some((pack, path))
}

/// Asset packs a game loaded while running (`http` `"as" "pack"`,
/// crates/gay-packages/src/runtime_packs.rs): (game folder, name, the folder its files are in).
static MOUNTED: std::sync::Mutex<Vec<(PathBuf, String, PathBuf)>> = std::sync::Mutex::new(Vec::new());

/// Use `dir`'s files as `pack://<pack>/...` for the game in `game_dir`,
/// in place of an earlier one of that name.
pub fn mount(game_dir: &Path, pack: &str, dir: &Path) {
    let mut m = MOUNTED.lock().unwrap_or_else(|e| e.into_inner());
    m.retain(|(g, n, _)| !(g == game_dir && n == pack));
    m.push((game_dir.to_path_buf(), pack.to_string(), dir.to_path_buf()));
}

/// Stop using `dir` for the game in `game_dir` (`{"pack-forget" hash}`).
/// Gives how many other games here still use it.
pub fn unmount_dir(game_dir: &Path, dir: &Path) -> usize {
    let mut m = MOUNTED.lock().unwrap_or_else(|e| e.into_inner());
    m.retain(|(g, _, d)| !(g == game_dir && d == dir));
    m.iter().filter(|(_, _, d)| d == dir).count()
}

/// Does the game in `game_dir` use `dir` as a pack it loaded while running?
pub fn uses_dir(game_dir: &Path, dir: &Path) -> bool {
    MOUNTED.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|(g, _, d)| g == game_dir && d == dir)
}

/// The folder of a pack the game loaded while running, if any.
pub fn mounted(game_dir: &Path, pack: &str) -> Option<PathBuf> {
    MOUNTED.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(g, n, _)| g == game_dir && n == pack).map(|(_, _, d)| d.clone())
}

/// The folder a pack's files are in, for the game in `game_dir`: its own
/// `plugins/<pack>/`, else the built-in plugin when the game requires it,
/// else one it loaded while running.
pub fn folder(disk: &dyn Disk, game_dir: &Path, pack: &str) -> Result<PathBuf, String> {
    if let Some(d) = mounted(game_dir, pack) {
        return Ok(d);
    }
    let own = game_dir.join("plugins").join(pack);
    if disk.is_dir(&own) {
        if !wanted(disk, game_dir).0.iter().any(|w| w == pack) {
            return Err(format!("{SCHEME}{pack}/: plugins/{pack}/ isn't turned on; add it to config's requires: [{pack}] to use its files"));
        }
        return Ok(own);
    }
    if crate::game::builtin_names().contains(&pack) {
        if !wanted(disk, game_dir).1.iter().any(|w| w == pack) {
            return Err(format!("{SCHEME}{pack}/: {pack} is a built-in plugin; add it to config's requires: [{pack}] to use its files"));
        }
        return builtin_folder(game_dir, pack)
            .ok_or_else(|| format!("{SCHEME}{pack}/: the built-in plugin's files aren't next to the engine (no plugins/{pack}/ folder)"));
    }
    Err(format!("{SCHEME}{pack}/: the game has no package {pack:?} (add it with `gay pkg add`, into plugins/{pack}/)"))
}

/// Where a built-in plugin's files (not its code, which is in the binary)
/// are: copied beside the game by `bundle` (`<game>/builtin-plugins/`),
/// beside the binary (`builtin-plugins/`), or in the engine's source tree
/// (`plugins/`).
fn builtin_folder(game_dir: &Path, pack: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf));
    [Some(game_dir.join("builtin-plugins")), exe.map(|e| e.join("builtin-plugins")), Some(PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../..", "/plugins")))]
        .into_iter()
        .flatten()
        .map(|d| d.join(pack))
        .find(|d| d.is_dir())
}

/// The plugins each game loads, (its own, built-in), by game folder, so a
/// sound played every frame doesn't read the sources again. Game::load
/// sets it.
type Wanted = (Vec<String>, Vec<String>);
static WANTED: std::sync::Mutex<Vec<(PathBuf, Wanted)>> = std::sync::Mutex::new(Vec::new());

/// Each game's override map (config `assets: {override: ...}`,
/// crates/gay-core/src/pack_override.rs), by game folder. Game::load sets it from config().
static OVERRIDES: std::sync::Mutex<Vec<(PathBuf, crate::pack_override::Overrides)>> = std::sync::Mutex::new(Vec::new());

/// The override map of the game in `game_dir`, from its config.
pub fn set_overrides(game_dir: &Path, o: crate::pack_override::Overrides) {
    let mut w = OVERRIDES.lock().unwrap_or_else(|e| e.into_inner());
    w.retain(|(d, _)| d != game_dir);
    if !o.is_empty() {
        w.push((game_dir.to_path_buf(), o));
    }
}

/// The override map of the game in `game_dir` (empty before its config ran).
pub fn overrides(game_dir: &Path) -> crate::pack_override::Overrides {
    OVERRIDES.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(d, _)| d == game_dir).map(|(_, o)| o.clone()).unwrap_or_default()
}

/// Say once that a game uses an address its package renamed.
fn warn_renamed(old: &str, new_file: &str) {
    static SEEN: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if seen.iter().any(|s| s == old) {
        return;
    }
    seen.push(old.to_string());
    let pack = split(old).map(|(p, _)| p).unwrap_or("its package");
    crate::note!("warning: {old} was renamed in {pack}'s plugin.yaml (renamed:): reading {new_file}; use the new address");
}

/// The plugins the game in `game_dir` loads, (its own plugins/<name>/
/// folders, built-in), as its last load found them (src/game/
/// `wanted_plugins`).
pub fn set_wanted(game_dir: &Path, wanted: Wanted) {
    let mut w = WANTED.lock().unwrap_or_else(|e| e.into_inner());
    w.retain(|(d, _)| d != game_dir);
    w.push((game_dir.to_path_buf(), wanted));
}

/// The plugins the game loads, (own, built-in): as its last load found
/// them, or read from its config now.
fn wanted(disk: &dyn Disk, game_dir: &Path) -> Wanted {
    if let Some((_, p)) = WANTED.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(d, _)| d == game_dir) {
        return p.clone();
    }
    crate::game::wanted_plugins(disk, game_dir)
}

/// Every pack the game has, by name, with its folder: its plugins, then the
/// built-in plugins it requires (those whose files are found). A plugin
/// of the same name hides the built-in one.
pub fn all(disk: &dyn Disk, game_dir: &Path) -> Vec<(String, PathBuf)> {
    let (own, builtin) = wanted(disk, game_dir);
    let mut out: Vec<(String, PathBuf)> =
        own.into_iter().filter(|n| valid_name(n)).map(|n| (n.clone(), game_dir.join("plugins").join(n))).filter(|(_, p)| disk.is_dir(p)).collect();
    out.sort();
    for w in builtin {
        if !out.iter().any(|(n, _)| *n == w)
            && let Some(d) = builtin_folder(game_dir, &w) {
            out.push((w, d));
        }
    }
    out
}

/// `path` under the folder `assets`, unless a symlink on the way (a dangling
/// one too) leads out of it. `file` is the name errors give.
fn contained(assets: &Path, path: &str, file: &str) -> Result<PathBuf, String> {
    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(root) = assets.canonicalize() {
        let mut cur = assets.to_path_buf();
        for part in Path::new(path).components() {
            cur.push(part);
            match std::fs::symlink_metadata(&cur) {
                Ok(m) if m.file_type().is_symlink() && !cur.canonicalize().is_ok_and(|real| real.starts_with(&root)) => {
                    return Err(format!("{file:?}: asset path leaves assets/"));
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
    }
    #[cfg(target_arch = "wasm32")]
    let _ = file;
    Ok(assets.join(path))
}

/// The file `file` names under a game's `assets/` folder (`assets` is that
/// folder): `assets/<file>`, or for an address, the file under its pack's
/// `assets/`. An address the game's config overrides reads the
/// replacement's file (crates/gay-core/src/pack_override.rs).
pub fn asset_path(assets: &Path, file: &str) -> Result<PathBuf, String> {
    let game = assets.parent().unwrap_or(Path::new("."));
    let o = overrides(game);
    if let Some((old, new)) = o.renamed(file) {
        warn_renamed(&old, &new);
    }
    let file = o.redirect(file);
    let file = file.as_ref();
    match split(file) {
        None if file.starts_with(SCHEME) => Err(format!("{file:?}: a pack address is pack://<package>/<path>")),
        None => {
            if file.is_empty() || file.contains('\0') || file.contains('\\') || file.starts_with('/') {
                return Err(format!("{file:?}: asset path must be a relative path inside assets/"));
            }
            // `..` may go up inside assets/ (a glTF's ../textures/x.png).
            let mut parts = Vec::new();
            for part in Path::new(file).components() {
                match part {
                    Component::Normal(s) => parts.push(s.to_str().unwrap_or_default()),
                    Component::CurDir => {}
                    Component::ParentDir if parts.pop().is_some() => {}
                    _ => return Err(format!("{file:?}: asset path leaves assets/")),
                }
            }
            contained(assets, &parts.join("/"), file)
        }
        Some((pack, path)) => {
            #[cfg(not(target_arch = "wasm32"))]
            return contained(&folder(&crate::platform::Native, game, pack)?.join("assets"), path, file);
            // The browser's game core has no folders: the page fetches a
            // package's files itself (web/engine.js assetUrl).
            #[cfg(target_arch = "wasm32")]
            Err(format!("{file:?}: no package folders here ({game:?}, {pack}, {path})"))
        }
    }
}

/// A game's assets as the renderer reads them, with pack addresses.
#[cfg(not(target_arch = "wasm32"))]
pub struct GameAssets(pub PathBuf);

#[cfg(not(target_arch = "wasm32"))]
impl GameAssets {
    /// The assets of the game in `dir`.
    pub fn of(dir: &Path) -> GameAssets {
        GameAssets(dir.join("assets"))
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl crate::gpu::Assets for GameAssets {
    fn read(&mut self, file: &str) -> Result<Option<Vec<u8>>, String> {
        let path = asset_path(&self.0, file)?;
        std::fs::read(&path).map(Some).map_err(|e| format!("{}: {e}", path.display()))
    }

    fn background(&self) -> Option<Box<dyn crate::gpu::Assets + Send>> {
        Some(Box::new(GameAssets(self.0.clone())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::Assets;

    #[test]
    fn addresses_name_a_pack_and_a_path() {
        assert_eq!(split("pack://kenney-ui/buttons/blue"), Some(("kenney-ui", "buttons/blue")));
        assert_eq!(split("blue"), None);
        for bad in ["pack://", "pack://ui", "pack://ui/", "pack://ui/../x", "pack://ui//x", "pack://../x", "pack://UI x/y", "pack://ui/a\\b", "pack://ui/C:x", "pack://ui/%2e%2e/x", "pack://ui/a?b", "pack://ui/a#b"] {
            assert_eq!(split(bad), None, "{bad}");
        }
    }

    #[test]
    fn pack_assets_come_from_the_plugin_folder() {
        let dir = std::env::temp_dir().join(format!("gay-packs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        std::fs::create_dir_all(dir.join("plugins/ui/assets/buttons")).unwrap();
        std::fs::write(dir.join("main.ys"), "!ys-0\ndefn config():: {requires: [ui]}\n").unwrap();
        std::fs::write(dir.join("assets/a.png"), b"own").unwrap();
        std::fs::write(dir.join("plugins/ui/assets/buttons/blue.png"), b"pack").unwrap();
        let mut a = GameAssets::of(&dir);
        assert_eq!(a.read("a.png").unwrap(), Some(b"own".to_vec()));
        assert_eq!(a.read("pack://ui/buttons/blue.png").unwrap(), Some(b"pack".to_vec()));
        let e = a.read("pack://nope/x.png").unwrap_err();
        assert!(e.contains("no package \"nope\"") && e.contains("pkg add"), "{e}");
        assert!(a.read("pack://ui/../x.png").unwrap_err().contains("pack://<package>/<path>"));
        // hex is built in: the game has to ask for it.
        let e = a.read("pack://hex/x.png").unwrap_err();
        assert!(e.contains("requires: [hex]"), "{e}");
        assert_eq!(all(&crate::platform::Native, &dir), [("ui".to_string(), dir.join("plugins/ui"))]);
        // A folder config doesn't require has no addresses.
        std::fs::create_dir_all(dir.join("plugins/idle/assets")).unwrap();
        std::fs::write(dir.join("plugins/idle/assets/x.png"), b"idle").unwrap();
        assert!(GameAssets::of(&dir).read("pack://idle/x.png").unwrap_err().contains("requires: [idle]"));
        // Traversal and escaping symlinks are refused.
        assert!(a.read("../main.ys").unwrap_err().contains("leaves assets/"));
        assert!(a.read("/etc/passwd").unwrap_err().contains("must be a relative path"));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join("main.ys"), dir.join("assets/escape.ys")).unwrap();
            assert!(a.read("escape.ys").unwrap_err().contains("leaves assets/"));
            // A package's assets too, and through a linked folder.
            std::os::unix::fs::symlink(&dir, dir.join("plugins/idle/assets/up")).unwrap();
            assert!(contained(&dir.join("plugins/idle/assets"), "up/main.ys", "pack://idle/up/main.ys").unwrap_err().contains("leaves assets/"));
            // Up and down inside assets/ is fine, and so is a link that stays inside.
            assert_eq!(asset_path(&dir.join("assets"), "models/../a.png").unwrap(), dir.join("assets/a.png"));
            assert!(a.read("models/../../main.ys").unwrap_err().contains("leaves assets/"));
            std::fs::write(dir.join("assets/real.txt"), b"real").unwrap();
            std::os::unix::fs::symlink("real.txt", dir.join("assets/link.txt")).unwrap();
            assert_eq!(a.read("link.txt").unwrap().unwrap(), b"real");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
