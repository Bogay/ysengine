//! The engine's cache folder: downloaded browser packages (src/web_pkgs.rs)
//! and the language server's scratch files (crates/gay-devtools/src/lsp.rs).

use std::path::PathBuf;

/// The cache folder: `GAY_ENGINE_CACHE` if set ("off" turns the cache
/// off), else the user's cache folder. None when there is none.
pub fn dir() -> Option<PathBuf> {
    let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(d) = env("GAY_ENGINE_CACHE") {
        return Some(d);
    }
    let base = if cfg!(windows) {
        env("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library/Caches"))
    } else {
        env("XDG_CACHE_HOME").or_else(|| env("HOME").map(|h| h.join(".cache")))
    };
    base.map(|b| b.join("gay-engine"))
}

/// True when `GAY_ENGINE_CACHE=off`: cache nothing.
pub fn disabled() -> bool {
    std::env::var("GAY_ENGINE_CACHE").is_ok_and(|v| v == "off")
}
