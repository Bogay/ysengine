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
/// `<data>/GAY Engine/secrets/<folder>.json`. None without a data folder.
pub fn file_for(dir: &Path, bundle_data: Option<PathBuf>) -> Option<PathBuf> {
    if let Some(d) = bundle_data {
        return Some(d.join("secrets.json"));
    }
    let name = dir.canonicalize().ok().and_then(|d| d.file_name().map(|n| n.to_string_lossy().into_owned()))?;
    let base = crate::save::user_dir("GAY Engine")?;
    Some(base.parent()?.join("secrets").join(format!("{}.json", crate::save::folder_name(&name))))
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
            assert!(f.ends_with("GAY Engine/secrets/pong.json"), "{}", f.display());
        }
    }
}
