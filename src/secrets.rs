//! Where the `secret` effect keeps a game's secrets on the desktop (#493):
//! API tokens a player gave the game, which `http` headers name as
//! `{"secret" "github"}` (src/http.rs checks both). They are kept in one
//! file in the player's data folder, readable by its owner only, and never
//! in the game's folder, its state, a recording or a log: only an
//! interactive `run` reads or writes them (replays, `shot` and `test` send
//! no requests). The browser keeps them in the page's storage (web/engine.js).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The secrets file of the game in `dir`: `<data>/<bundle>/secrets.json`
/// for a bundled game (`bundle_data`, next to its saves), else
/// `<data>/GAY Engine/secrets/<folder>-<hash>.json`, keyed by the folder's
/// whole path, so another game in a folder of the same name can't name the
/// secrets in its own requests. None without a data folder.
pub fn file_for(dir: &Path, bundle_data: Option<PathBuf>) -> Option<PathBuf> {
    if let Some(d) = bundle_data {
        return Some(d.join("secrets.json"));
    }
    let base = crate::save::user_dir("GAY Engine")?;
    Some(base.parent()?.join("secrets").join(file_name(&dir.canonicalize().ok()?)))
}

/// `<folder>-<8 hex digits of a SHA-256 of the whole path>.json`.
fn file_name(dir: &Path) -> String {
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let hash = ysc_host::ysc::sha(&dir.to_string_lossy());
    format!("{}-{}.json", crate::save::folder_name(&name), &hash[..8])
}

/// The secrets in `file` (none when it isn't there). A value that isn't a
/// string is dropped.
pub fn load(file: &Path) -> Result<BTreeMap<String, String>, String> {
    let bytes = match std::fs::read(file) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => return Err(format!("{}: {e}", file.display())),
    };
    let json = crate::load::load::<crate::load::Json>(&bytes).map_err(|e| format!("{}: {e}", file.display()))?.0;
    let map = json.as_object().ok_or_else(|| format!("{}: not a map of secrets", file.display()))?;
    Ok(map.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect())
}

/// Write `secrets` to `file`, readable and writable by its owner only.
pub fn save(file: &Path, secrets: &BTreeMap<String, String>) -> std::io::Result<()> {
    let dir = file.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".secrets.{}.tmp", std::process::id()));
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let text = serde_json::to_string_pretty(secrets).unwrap_or_default();
    std::io::Write::write_all(&mut o.open(&tmp)?, text.as_bytes())?;
    std::fs::rename(&tmp, file).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Keep (or, for None, forget) one secret in `secrets`. Err when the game
/// already keeps [`crate::http::MAX_SECRETS`].
pub fn set(secrets: &mut BTreeMap<String, String>, name: String, value: Option<String>) -> Result<(), String> {
    match value {
        None => {
            secrets.remove(&name);
        }
        Some(v) => {
            if !secrets.contains_key(&name) && secrets.len() >= crate::http::MAX_SECRETS {
                return Err(format!("more than {} secrets", crate::http::MAX_SECRETS));
            }
            secrets.insert(name, v);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_for_the_owner_only_and_read_back() {
        let dir = std::env::temp_dir().join(format!("gay-secrets-{}", std::process::id()));
        let file = dir.join("a/secrets.json");
        assert_eq!(load(&file).unwrap(), BTreeMap::new());
        let mut s = BTreeMap::new();
        set(&mut s, "github".into(), Some("ghp_x".into())).unwrap();
        set(&mut s, "other".into(), Some("y".into())).unwrap();
        set(&mut s, "other".into(), None).unwrap();
        save(&file, &s).unwrap();
        assert_eq!(load(&file).unwrap(), s);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        }
        std::fs::write(&file, "[1]").unwrap();
        assert!(load(&file).unwrap_err().contains("not a map"));
        for i in 0..crate::http::MAX_SECRETS {
            let _ = set(&mut s, format!("k{i}"), Some("v".into()));
        }
        assert!(set(&mut s, "one-more".into(), Some("v".into())).unwrap_err().contains("more than"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_of_its_own_per_game() {
        let bundled = file_for(Path::new("."), Some(PathBuf::from("/data/Gaugeloft"))).unwrap();
        assert_eq!(bundled, PathBuf::from("/data/Gaugeloft/secrets.json"));
        if let Some(f) = file_for(Path::new("games/pong"), None) {
            let name = f.file_name().unwrap().to_string_lossy().into_owned();
            assert!(f.parent().unwrap().ends_with("GAY Engine/secrets") && name.starts_with("pong-") && name.len() == "pong-12345678.json".len(), "{}", f.display());
        }
        // Two games in folders of the same name keep apart.
        let a = file_name(Path::new("/home/p/games/gaugeloft"));
        let b = file_name(Path::new("/home/p/Downloads/gaugeloft"));
        assert!(a.starts_with("gaugeloft-") && b.starts_with("gaugeloft-") && a != b, "{a} {b}");
        assert_eq!(a, file_name(Path::new("/home/p/games/gaugeloft")));
    }
}
