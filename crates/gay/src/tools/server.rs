//! `gay server <args..>`: run the gay-server program with the same arguments.
//! It is not linked in: gay-server turns on gay-ys's `json-order` feature,
//! which would change map key order in every game (crates/gay/Cargo.toml).

use std::ffi::OsString;
use std::path::{Path, PathBuf};

const EXE: &str = if cfg!(windows) { "gay-server.exe" } else { "gay-server" };

/// Where gay-server is: `$GAY_SERVER`, else next to this program, else on PATH.
pub(crate) fn find(env_var: Option<OsString>, exe_dir: Option<&Path>, path: Option<OsString>) -> Option<PathBuf> {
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
        "gay server needs the gay-server program: build it with `cargo build -p gay-server` (it goes next to gay), download gay-server-{} for Linux from the release page, or set GAY_SERVER",
        gay_formats::version::VERSION
    )
}

/// Runs gay-server with `args` and exits with its status; exits 2 when it is not found.
pub(crate) fn run(args: Vec<OsString>) -> ! {
    let exe = std::env::current_exe().ok();
    let dir = exe.as_deref().and_then(Path::parent);
    let Some(server) = find(std::env::var_os("GAY_SERVER"), dir, std::env::var_os("PATH")) else {
        eprintln!("{}", missing());
        std::process::exit(2);
    };
    let mut cmd = std::process::Command::new(&server);
    cmd.args(&args);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Only returns on an error.
        let e = cmd.exec();
        eprintln!("gay server: cannot run {}: {e}", server.display());
        std::process::exit(2);
    }
    #[cfg(not(unix))]
    match cmd.status() {
        Ok(s) => std::process::exit(s.code().unwrap_or(1)),
        Err(e) => {
            eprintln!("gay server: cannot run {}: {e}", server.display());
            std::process::exit(2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("gay-server-find-{}-{name}", std::process::id()));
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
        assert!(m.contains("cargo build -p gay-server") && m.contains("GAY_SERVER") && m.contains(gay_formats::version::VERSION));
    }
}
