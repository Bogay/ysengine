//! The loader for package archives: the `.gay` files `gay pkg pack`
//! writes (a zip underneath) and the `.zip` and `.tgz` (`.tar.gz`) files
//! `gay pkg` downloads (crates/gay-packages/src/pkg/fetch.rs). The format is told by the bytes,
//! not the name. The third part of the loader
//! with crates/gay-formats/src/load.rs and crates/gay-formats/src/load_media.rs (see there), kept apart because
//! only the desktop engine and crates/fuzz-cases need the archive crates.
//!
//! An archive becomes a [`Files`] list: each regular file's path inside the
//! archive and its bytes. Folders are left out (they come back from the
//! paths), and anything that could write outside the package is refused:
//! absolute paths, `..`, links, devices. Sizes are capped, so a small
//! archive that unpacks to gigabytes stops with an error.
#![allow(clippy::disallowed_methods, reason = "the loader, where outside input is parsed")]

use crate::load::{Fuzzable, InputKind, LoadError, Recording};
use std::io::Read;

/// A game package updated by fetching only what changed (#915): the zip read
/// over the parts of it fetched so far.
pub mod delta;

/// The most files one package may hold.
pub const MAX_FILES: usize = 10_000;
/// The most bytes one package may unpack to.
pub const MAX_TOTAL: u64 = 64 << 20;

/// An archive's regular files, by path (`/`-separated, relative), in the
/// archive's order.
#[derive(Debug, Clone, PartialEq)]
pub struct Files(pub Vec<(String, Vec<u8>)>);

/// Is `p` a path a package may hold: relative, `/`-separated, with no `.`,
/// `..` or empty parts, no backslashes or drive letters, no NUL.
pub fn safe_path(p: &str) -> bool {
    !p.is_empty()
        && !p.starts_with('/')
        && !p.contains(['\\', '\0', ':'])
        && p.split('/').all(|c| !c.is_empty() && c != "." && c != "..")
}

fn bad(e: impl std::fmt::Display) -> LoadError {
    LoadError(format!("bad package archive: {e}"))
}

/// Count a file against the caps, then keep it.
fn keep(out: &mut Vec<(String, Vec<u8>)>, total: &mut u64, path: String, bytes: Vec<u8>) -> Result<(), LoadError> {
    if !safe_path(&path) {
        return Err(bad(format!("the path {path:?} would land outside the package")));
    }
    if out.len() >= MAX_FILES {
        return Err(bad(format!("more than {MAX_FILES} files")));
    }
    *total += bytes.len() as u64;
    if *total > MAX_TOTAL {
        return Err(bad(format!("it unpacks to more than {} MB", MAX_TOTAL >> 20)));
    }
    if out.iter().any(|(p, _)| *p == path) {
        return Err(bad(format!("{path} is in it twice")));
    }
    out.push((path, bytes));
    Ok(())
}

/// Read at most what is left of the cap from `r`.
fn read_capped(r: impl Read, total: u64) -> Result<Vec<u8>, LoadError> {
    let room = MAX_TOTAL.saturating_sub(total);
    let mut buf = Vec::new();
    r.take(room + 1).read_to_end(&mut buf).map_err(bad)?;
    if buf.len() as u64 > room {
        return Err(bad(format!("it unpacks to more than {} MB", MAX_TOTAL >> 20)));
    }
    Ok(buf)
}

fn zip_files(bytes: &[u8]) -> Result<Files, LoadError> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(bad)?;
    let mut out = Vec::new();
    let mut total = 0;
    for i in 0..z.len() {
        let f = z.by_index(i).map_err(bad)?;
        if f.is_dir() {
            continue;
        }
        let name = f.name().map_err(bad)?.into_owned();
        if f.is_symlink() || !f.is_file() {
            return Err(bad(format!("{name} is a link or special file")));
        }
        let data = read_capped(f, total)?;
        keep(&mut out, &mut total, name, data)?;
    }
    Ok(Files(out))
}

/// The most bytes a `.tgz`'s tar stream may unpack to, headers included: the
/// files' cap, a header for each file, and room for long names and pax
/// records. The tar reader keeps a long name or pax record in memory whole,
/// so without this cap a header claiming gigabytes of (well-compressed)
/// zeros would fill memory before any file is counted.
const MAX_TAR_STREAM: u64 = MAX_TOTAL + (MAX_FILES as u64) * 4096;

/// A reader that fails, rather than ending, past `left` bytes.
struct Capped<R> {
    inner: R,
    left: u64,
    /// The whole cap, for the error.
    cap: u64,
}

impl<R: Read> Read for Capped<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.left == 0 {
            // One byte more means the stream really is too big.
            let mut one = [0u8];
            return match self.inner.read(&mut one)? {
                0 => Ok(0),
                _ => Err(std::io::Error::other(format!("it unpacks to more than {} MB", self.cap >> 20))),
            };
        }
        let n = buf.len().min(self.left.min(usize::MAX as u64) as usize);
        let got = self.inner.read(buf.get_mut(..n).unwrap_or_default())?;
        self.left -= got as u64;
        Ok(got)
    }
}

fn tgz_files(bytes: &[u8]) -> Result<Files, LoadError> {
    let gz = Capped { inner: flate2::read::GzDecoder::new(bytes), left: MAX_TAR_STREAM, cap: MAX_TAR_STREAM };
    let mut a = tar::Archive::new(gz);
    let mut out = Vec::new();
    let mut total = 0;
    for e in a.entries().map_err(bad)? {
        let e = e.map_err(bad)?;
        let kind = e.header().entry_type();
        let path = String::from_utf8(e.path_bytes().into_owned()).map_err(|_| bad("a path is not UTF-8"))?;
        if kind.is_dir() || kind.is_pax_global_extensions() || kind.is_pax_local_extensions() || kind.is_gnu_longname() {
            continue;
        }
        if !kind.is_file() && kind != tar::EntryType::Continuous {
            return Err(bad(format!("{path} is a link or special file")));
        }
        let data = read_capped(e, total)?;
        keep(&mut out, &mut total, path, data)?;
    }
    Ok(Files(out))
}

/// A zip's comment, if `bytes` is a zip and has one in UTF-8. `pkg pack`
/// writes `gay-package 1` there, so tools can tell a `.gay` from a renamed
/// zip (the files are still read with [`Files`]).
pub fn zip_comment(bytes: &[u8]) -> Option<String> {
    if !bytes.starts_with(b"PK") {
        return None;
    }
    let z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).ok()?;
    let c = std::str::from_utf8(z.comment()).ok()?;
    (!c.is_empty()).then(|| c.to_string())
}

/// The most bytes a game package (`"as" "pack" "game" true`, read with
/// [`zip_each`]) may unpack to.
pub const MAX_GAME_TOTAL: u64 = 1 << 30;

/// Read a zip that may be too big to hold in memory (a downloaded game
/// package, kept in a file) one file at a time: `visit` gets each regular
/// file's path and a reader of its bytes, with the same checks as
/// [`Files`] (safe paths, no links, no file twice, at most [`MAX_FILES`])
/// and at most `max_total` bytes in all. Gives the zip's comment.
pub fn zip_each<R: Read + std::io::Seek>(r: R, max_total: u64, mut visit: impl FnMut(&str, &mut dyn Read) -> Result<(), String>) -> Result<String, LoadError> {
    let mut z = zip::ZipArchive::new(r).map_err(bad)?;
    let comment = String::from_utf8_lossy(z.comment()).into_owned();
    let mut seen = std::collections::HashSet::new();
    let mut total = 0u64;
    for i in 0..z.len() {
        let f = z.by_index(i).map_err(bad)?;
        if f.is_dir() {
            continue;
        }
        let name = f.name().map_err(bad)?.into_owned();
        if f.is_symlink() || !f.is_file() {
            return Err(bad(format!("{name} is a link or special file")));
        }
        if !safe_path(&name) {
            return Err(bad(format!("the path {name:?} would land outside the package")));
        }
        if seen.len() >= MAX_FILES {
            return Err(bad(format!("more than {MAX_FILES} files")));
        }
        if !seen.insert(name.clone()) {
            return Err(bad(format!("{name} is in it twice")));
        }
        let mut capped = Capped { inner: f, left: max_total - total, cap: max_total };
        visit(&name, &mut capped).map_err(|e| bad(format!("{name}: {e}")))?;
        // Whatever the visitor left unread still counts.
        std::io::copy(&mut capped, &mut std::io::sink()).map_err(|e| bad(format!("{name}: {e}")))?;
        total = max_total - capped.left;
    }
    Ok(comment)
}

/// The most bytes a gzip'd recording may unpack to.
pub const MAX_RECORDING: u64 = 512 << 20;

/// A recording's file: JSON lines, or the same gzip'd (told by its first
/// bytes; one gzip member or several).
pub struct RecordingFile(pub Recording);

impl Fuzzable for RecordingFile {
    const KINDS: &'static [InputKind] = &[InputKind::RecordingFile];
    type Input<'a> = &'a [u8];
    fn parse(bytes: &[u8]) -> Result<RecordingFile, LoadError> {
        let unpacked;
        let bytes = if bytes.starts_with(&[0x1f, 0x8b]) {
            unpacked = gunzip(bytes, MAX_RECORDING)?;
            &unpacked
        } else {
            bytes
        };
        Recording::parse(std::str::from_utf8(bytes).map_err(|_| bad("not text"))?).map(RecordingFile)
    }
}

fn gunzip(bytes: &[u8], cap: u64) -> Result<Vec<u8>, LoadError> {
    let mut out = Vec::new();
    Capped { inner: flate2::read::MultiGzDecoder::new(bytes), left: cap, cap }.read_to_end(&mut out).map_err(bad)?;
    Ok(out)
}

/// Bytes [`gzip`] packed in this process, or a build script of the engine's.
pub fn gunzip_own(bytes: &[u8]) -> Vec<u8> {
    gunzip(bytes, u64::MAX).unwrap_or_default()
}

/// One gzip member, packed quickly.
pub fn gzip(bytes: &[u8]) -> Vec<u8> {
    gzip_at(bytes, flate2::Compression::fast())
}

/// One gzip member, a third smaller than [`gzip`]'s for a wasm module, in a few times as long.
pub fn gzip_small(bytes: &[u8]) -> Vec<u8> {
    gzip_at(bytes, flate2::Compression::default())
}

fn gzip_at(bytes: &[u8], level: flate2::Compression) -> Vec<u8> {
    use std::io::Write;
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), level);
    gz.write_all(bytes).and_then(|_| gz.finish()).unwrap_or_default()
}

impl Fuzzable for Files {
    const KINDS: &'static [InputKind] = &[InputKind::PackageArchive];
    type Input<'a> = &'a [u8];
    /// A zip, such as a `.gay` (starts with `PK`), or a gzip'd tar (starts
    /// with 1f 8b).
    fn parse(bytes: &[u8]) -> Result<Files, LoadError> {
        match bytes {
            [b'P', b'K', ..] => zip_files(bytes),
            [0x1f, 0x8b, ..] => tgz_files(bytes),
            _ => Err(LoadError("not a package archive: want a .gay, .zip or .tgz (.tar.gz)".into())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::load;
    use std::io::Write;

    fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (p, b) in files {
            w.start_file(*p, zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(b).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    fn tgz_of(files: &[(&str, &[u8])]) -> Vec<u8> {
        let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut t = tar::Builder::new(gz);
        for (p, b) in files {
            let mut h = tar::Header::new_gnu();
            h.set_size(b.len() as u64);
            h.set_mode(0o644);
            h.set_cksum();
            t.append_data(&mut h, p, *b).unwrap();
        }
        t.into_inner().unwrap().finish().unwrap()
    }

    #[test]
    fn recordings_come_plain_or_packed() {
        let lines = "{\"seed\":1}\n{\"dt\":0}\n";
        let want = Recording { head: serde_json::json!({"seed": 1}), inputs: vec![serde_json::json!({"dt": 0})] };
        assert_eq!(load::<RecordingFile>(lines.as_bytes()).unwrap().0, want);
        let (a, b) = lines.split_at(11);
        assert_eq!(load::<RecordingFile>(&[gzip(a.as_bytes()), gzip(b.as_bytes())].concat()).unwrap().0, want);
        let whole = gzip(lines.as_bytes());
        assert!(load::<RecordingFile>(&whole[..whole.len() - 9]).is_err(), "cut short");
        assert!(gunzip(&gzip(&[b'x'; 100]), 99).is_err());
        assert_eq!(gunzip_own(&whole), lines.as_bytes());
    }

    #[test]
    fn zips_and_tarballs_give_their_files() {
        let want = Files(vec![("pkg/a.ys".into(), b"x".to_vec()), ("pkg/plugin.yaml".into(), b"name: a".to_vec())]);
        let files: &[(&str, &[u8])] = &[("pkg/a.ys", b"x"), ("pkg/plugin.yaml", b"name: a")];
        assert_eq!(load::<Files>(&zip_of(files)).unwrap(), want);
        assert_eq!(load::<Files>(&tgz_of(files)).unwrap(), want);
        assert!(load::<Files>(b"hello").is_err());
    }

    #[test]
    fn paths_out_of_the_package_are_refused() {
        for p in ["../x.ys", "/etc/x", "a/../../x", "a\\b", "C:/x", "a//b", "./a"] {
            assert!(!safe_path(p), "{p}");
        }
        assert!(safe_path("a/b.ys"));
        let e = load::<Files>(&zip_of(&[("../evil.ys", b"x")])).unwrap_err();
        assert!(e.0.contains("outside the package"), "{e}");
    }

    #[test]
    fn a_zip_is_read_a_file_at_a_time() {
        let bytes = zip_of(&[("g/main.ys", b"x"), ("g/assets/a.png", b"png")]);
        let mut got = Vec::new();
        zip_each(std::io::Cursor::new(&bytes), 100, |p, r| {
            let mut s = String::new();
            r.read_to_string(&mut s).map_err(|e| e.to_string())?;
            got.push((p.to_string(), s));
            Ok(())
        })
        .unwrap();
        assert_eq!(got, vec![("g/main.ys".into(), "x".into()), ("g/assets/a.png".into(), "png".into())]);
        // Unread bytes count against the cap too.
        let e = zip_each(std::io::Cursor::new(&bytes), 3, |_, _| Ok(())).unwrap_err();
        assert!(e.0.contains("more than"), "{e}");
        let e = zip_each(std::io::Cursor::new(zip_of(&[("../x", b"x")])), 100, |_, _| Ok(())).unwrap_err();
        assert!(e.0.contains("outside"), "{e}");
        let e = zip_each(std::io::Cursor::new(&bytes), 100, |p, _| if p.ends_with(".png") { Err("no".into()) } else { Ok(()) }).unwrap_err();
        assert!(e.0.contains("a.png: no"), "{e}");
    }

    #[test]
    fn a_tar_link_is_refused() {
        let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut t = tar::Builder::new(gz);
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(tar::EntryType::Symlink);
        h.set_size(0);
        t.append_link(&mut h, "pkg/link", "/etc/passwd").unwrap();
        let bytes = t.into_inner().unwrap().finish().unwrap();
        let e = load::<Files>(&bytes).unwrap_err();
        assert!(e.0.contains("link"), "{e}");
    }

    #[test]
    fn a_huge_tar_header_is_refused_before_it_is_read() {
        // A pax record that claims 200 MB of zeros: tiny once gzip'd, and
        // the tar reader would hold it all in memory.
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        let mut h = tar::Header::new_ustar();
        h.set_entry_type(tar::EntryType::XHeader);
        h.set_path("pax").unwrap();
        h.set_size(200 << 20);
        h.set_cksum();
        gz.write_all(h.as_bytes()).unwrap();
        let zeros = vec![0u8; 1 << 20];
        for _ in 0..200 {
            gz.write_all(&zeros).unwrap();
        }
        let bytes = gz.finish().unwrap();
        assert!(bytes.len() < 1 << 20);
        let e = load::<Files>(&bytes).unwrap_err();
        assert!(e.0.contains("more than"), "{e}");
    }
}
