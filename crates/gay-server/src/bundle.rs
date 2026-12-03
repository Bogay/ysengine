//! One-file builds: `gay-server build <app> --out FILE` copies this binary
//! and appends the app's files (the format is src/load.rs's
//! `ServerBundle`). A binary with an app inside runs it when started:
//! `./my-api --port 8080` is `gay-server run my-api --port 8080`.
//!
//! The files are written out once to a folder in the temp directory named
//! by their hash, and run from there. The database stays where the binary
//! is started: app.yaml `db:` is relative to the working directory.

use crate::load::{BUNDLE_MAGIC, BUNDLE_TRAILER, MAX_BUNDLE_BYTES, ServerBundle, load};
use crate::server::app_files;
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// The app inside the binary at `exe`, if there is one; and where the
/// binary itself ends.
pub fn inside(exe: &Path) -> Result<Option<(ServerBundle, u64)>, String> {
    let mut f = std::fs::File::open(exe).map_err(|e| format!("{}: {e}", exe.display()))?;
    let size = f.metadata().map_err(|e| e.to_string())?.len();
    if size < 16 {
        return Ok(None);
    }
    let mut tail = [0u8; 16];
    f.seek(SeekFrom::End(-16))
        .and_then(|_| f.read_exact(&mut tail))
        .map_err(|e| e.to_string())?;
    if &tail[8..] != BUNDLE_TRAILER {
        return Ok(None);
    }
    let len = u64::from_le_bytes(tail[..8].try_into().expect("8 bytes"))
        .min(MAX_BUNDLE_BYTES)
        .min(size - 16);
    let mut bytes = Vec::with_capacity(len as usize + 16);
    f.seek(SeekFrom::End(-16 - len as i64))
        .map_err(|e| e.to_string())?;
    f.take(len + 16)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    let bundle = load::<ServerBundle>(&bytes[..]).map_err(|e| e.to_string())?;
    Ok(Some((bundle, size - 16 - len)))
}

/// Write the bundle's files out (once per content) and give the folder.
pub fn unpack(bundle: &ServerBundle) -> Result<PathBuf, String> {
    let mut h = Sha256::new();
    for (name, data) in &bundle.0 {
        h.update((name.len() as u64).to_le_bytes());
        h.update(name.as_bytes());
        h.update((data.len() as u64).to_le_bytes());
        h.update(data);
    }
    let hex: String = h.finalize()[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let dir = std::env::temp_dir().join(format!("gay-server-app-{hex}"));
    if dir.join(".complete").exists() && ours(&dir) {
        return Ok(dir);
    }
    let tmp = std::env::temp_dir().join(format!("gay-server-app-{hex}.{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    private_dir(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    for (name, data) in &bundle.0 {
        let p = tmp.join(name);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::write(&p, data).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    std::fs::write(tmp.join(".complete"), b"").map_err(|e| e.to_string())?;
    // Another start may have won the race: then its copy is the same.
    if std::fs::rename(&tmp, &dir).is_ok() || (dir.join(".complete").exists() && ours(&dir)) {
        let _ = std::fs::remove_dir_all(&tmp);
        return Ok(dir);
    }
    // The shared name is taken by a folder this user didn't make (the temp
    // directory is shared): run from this start's own copy.
    eprintln!(
        "[gay-server] {} isn't this user's; running from {}",
        dir.display(),
        tmp.display()
    );
    Ok(tmp)
}

/// A folder only this user can read or change.
fn private_dir(p: &Path) -> std::io::Result<()> {
    let mut b = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(p)
}

/// Whether `dir` is a folder this user made for an app and nobody else can
/// change: the temp directory is shared, so another user could otherwise
/// put an app of their own where this binary looks.
fn ours(dir: &Path) -> bool {
    let Ok(m) = std::fs::symlink_metadata(dir) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid has no preconditions and can't fail.
        m.is_dir() && m.uid() == unsafe { libc::geteuid() } && m.mode() & 0o077 == 0
    }
    #[cfg(not(unix))]
    {
        m.is_dir()
    }
}

/// The bytes appended for the app in `dir`: what `dev` watches (no test/,
/// dist/, hidden files or databases).
pub fn payload(dir: &Path) -> Result<Vec<u8>, String> {
    let mut out = BUNDLE_MAGIC.to_vec();
    let mut count = 0;
    for (path, _, _) in app_files(dir) {
        let name = path
            .strip_prefix(dir)
            .map_err(|e| e.to_string())?
            .to_string_lossy()
            .replace('\\', "/");
        let data = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let (nl, dl) = (u32::try_from(name.len()), u32::try_from(data.len()));
        let (Ok(nl), Ok(dl)) = (nl, dl) else {
            return Err(format!("{}: too big for a bundle", path.display()));
        };
        out.extend_from_slice(&nl.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&dl.to_le_bytes());
        out.extend_from_slice(&data);
        count += 1;
    }
    if out.len() as u64 > MAX_BUNDLE_BYTES {
        return Err(format!(
            "the app is more than {} MB",
            MAX_BUNDLE_BYTES >> 20
        ));
    }
    eprintln!("[gay-server] {count} files, {} KB", out.len() >> 10);
    Ok(out)
}

/// Build `out`: this binary (without any app it already holds) and the app
/// in `dir`.
pub fn build(dir: &Path, out: &Path) -> Result<(), String> {
    let app = crate::isolate::App::read(dir)?;
    // Fail here, not when the binary starts: the app must load.
    crate::isolate::Isolate::load(&app)?;
    let exe = std::env::current_exe().map_err(|e| format!("finding this binary: {e}"))?;
    let end = match inside(&exe)? {
        Some((_, end)) => end,
        None => std::fs::metadata(&exe).map_err(|e| e.to_string())?.len(),
    };
    let mut bytes = Vec::new();
    std::fs::File::open(&exe)
        .and_then(|f| f.take(end).read_to_end(&mut bytes))
        .map_err(|e| format!("{}: {e}", exe.display()))?;
    let p = payload(dir)?;
    bytes.extend_from_slice(&p);
    bytes.extend_from_slice(&(p.len() as u64).to_le_bytes());
    bytes.extend_from_slice(BUNDLE_TRAILER);
    if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    std::fs::write(out, &bytes).map_err(|e| format!("{}: {e}", out.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(out, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| e.to_string())?;
    }
    eprintln!(
        "[gay-server] {} as one file: {} ({} MB)",
        dir.display(),
        out.display(),
        bytes.len() >> 20
    );
    Ok(())
}
