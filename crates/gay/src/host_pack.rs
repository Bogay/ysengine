//! Hosted games from game packages, and sandboxed hosted games
//! (docs/prelude/host.md, "Games from game packages").
//!
//! `host-open(id nil {"pack" hash "allow" [..]})` opens a game package the
//! hosting game downloaded (`http` `"as" "pack" "game" true`,
//! crates/gay-packages/src/runtime_packs.rs) as a hosted game: the same rule as
//! `launch` (src/launch.rs), only a package this game loaded, never a path.
//! Its process (`gay host <kept folder> --sandboxed --allow ..`) runs
//! sandboxed with only what `"allow"` lists (crates/gay-core/src/sandbox.rs).
//!
//! A hosted game's process runs its own `update`, which starts sources and
//! sends requests itself, so a sandboxed hosting game hands its sandbox on
//! to every game it hosts: a folder inside a game package can't get out of
//! the sandbox by being hosted.

use gay_core::sandbox::Allow;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Where an open effect's game comes from, and the sandbox its process
/// gets.
pub struct Opened {
    /// The kept package's folder, for `"pack"` (else the effect's `dir`).
    pub pack: Option<PathBuf>,
    pub sandbox: Option<Allow>,
}

/// Read an open effect's `"pack"` and `"allow"`, for the hosting game in
/// `game_dir` (None under `gay edit`).
pub fn opened(e: &Value, game_dir: Option<&Path>) -> Result<Opened, String> {
    let host = gay_core::sandbox::current().filter(|a| !a.all).cloned();
    let Some(pack) = e.get("pack").filter(|p| !p.is_null()) else {
        if e.get("allow").is_some_and(|a| !a.is_null()) {
            return Err("game open: \"allow\" is for a game package (\"pack\" hash)".into());
        }
        return Ok(Opened { pack: None, sandbox: host });
    };
    if host.is_some() {
        return Err("game open: a sandboxed game can't open game packages".into());
    }
    let hash = pack.as_str().filter(|h| h.starts_with("sha256-")).ok_or_else(|| format!("game open: \"pack\" wants a game package's hash (sha256-...), not {pack}"))?;
    let not_ours = || format!("game open: {hash} is not a game package this game loaded: load it with http \"as\" \"pack\" \"game\" true first");
    let dir = crate::runtime_packs::kept_game(hash).ok_or_else(not_ours)?;
    if !game_dir.is_some_and(|g| gay_core::packs::uses_dir(g, &dir)) {
        return Err(not_ours());
    }
    let allow = Allow::from_effect(e.get("allow")).map_err(|w| format!("game open: {w}"))?;
    Ok(Opened { pack: Some(dir), sandbox: Some(allow) })
}

/// The arguments that sandbox a hosted game's process.
pub fn args(sandbox: Option<&Allow>) -> Vec<String> {
    let Some(a) = sandbox else { return Vec::new() };
    let mut out = vec!["--sandboxed".to_string()];
    let list = a.to_arg();
    if !list.is_empty() {
        out.extend(["--allow".to_string(), list]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_pack_must_be_one_this_game_loaded() {
        let e = |v: Value| opened(&v, Some(Path::new("/nowhere/game"))).err().unwrap_or_default();
        assert!(e(json!({"pack": "farm"})).contains("sha256-"));
        assert!(e(json!({"pack": "sha256-none"})).contains("not a game package this game loaded"));
        assert!(e(json!({"dir": "x", "allow": ["net"]})).contains("for a game package"));
        // A plain folder in an unsandboxed process: no sandbox.
        let o = opened(&json!({"dir": "x"}), None).unwrap();
        assert!(o.pack.is_none() && o.sandbox.is_none());
    }

    #[test]
    fn the_sandbox_goes_to_the_child_as_arguments() {
        assert!(args(None).is_empty());
        assert_eq!(args(Some(&Allow::default())), ["--sandboxed"]);
        let a = Allow::from_effect(Some(&json!(["net", "http=api.example.org"]))).unwrap();
        assert_eq!(args(Some(&a)), ["--sandboxed", "--allow", "net,http=api.example.org"]);
        assert!(Allow::from_effect(Some(&json!(["disk"]))).is_err());
    }
}
