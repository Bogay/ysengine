//! Finds the gay-server program for `gay server build`. Every other `gay server` command
//! runs in this process (crates/gay-server/src/cli.rs).

use std::ffi::OsString;
use std::path::{Path, PathBuf};

const EXE: &str = if cfg!(windows) { "gay-server.exe" } else { "gay-server" };

/// Where gay-server is: `$GAY_SERVER`, else next to this program, else on PATH.
pub fn find(env_var: Option<OsString>, exe_dir: Option<&Path>, path: Option<OsString>) -> Option<PathBuf> {
    if let Some(p) = env_var.filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    if let Some(p) = exe_dir.map(|d| d.join(EXE)).filter(|p| runnable(p)) {
        return Some(p);
    }
    std::env::split_paths(&path?).map(|d| d.join(EXE)).find(|p| runnable(p))
}

/// A file this user may run (on Unix, with an execute bit), so a stray
/// non-executable copy doesn't hide a working one later on PATH.
fn runnable(p: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    p.is_file()
}

fn missing() -> String {
    format!(
        "gay server build puts the app in the gay-server program, which is small and needs no sound or window libraries: build it with `cargo build --release -p gay-server` (it goes next to gay), download gay-server-{} for Linux from the release page, or set GAY_SERVER",
        gay_formats::version::VERSION
    )
}

/// The gay-server program that `gay server build` puts an app in.
pub fn program() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().ok();
    find(std::env::var_os("GAY_SERVER"), exe.as_deref().and_then(Path::parent), std::env::var_os("PATH")).ok_or_else(missing)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let p = gay_test_tmp::dir().join(format!("gay-server-find-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn fake(d: &Path) -> PathBuf {
        let p = d.join(EXE);
        std::fs::write(&p, "").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        p
    }

    #[test]
    fn lookup_order() {
        let (a, b) = (dir("exe"), dir("path"));
        let (in_exe, in_path) = (fake(&a), fake(&b));
        let path = std::env::join_paths([&b]).unwrap();
        let set = Some(OsString::from("/x/custom"));
        // The variable wins, even when it names nothing.
        assert_eq!(find(set, Some(&a), Some(path.clone())), Some(PathBuf::from("/x/custom")));
        // An empty variable counts as unset.
        assert_eq!(find(Some("".into()), Some(&a), Some(path.clone())), Some(in_exe.clone()));
        assert_eq!(find(None, Some(&a), Some(path.clone())), Some(in_exe));
        assert_eq!(find(None, None, Some(path.clone())), Some(in_path.clone()));
        // The exe folder has none: PATH.
        let empty = dir("empty");
        assert_eq!(find(None, Some(&empty), Some(path)), Some(in_path));
        assert_eq!(find(None, Some(&empty), None), None);
        // A copy that can't be run is passed over for the one on PATH.
        #[cfg(unix)]
        {
            std::fs::write(empty.join(EXE), "").unwrap();
            assert_eq!(find(None, Some(&empty), Some(std::env::join_paths([&b]).unwrap())), Some(b.join(EXE)));
        }
        for d in [a, b, empty] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn message_names_the_ways_to_get_it() {
        let m = missing();
        assert!(m.contains("-p gay-server") && m.contains("GAY_SERVER") && m.contains(gay_formats::version::VERSION));
    }
}
