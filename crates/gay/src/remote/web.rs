//! The browser build of the game being debugged, served by the editor to a
//! phone or another machine's browser on the local network (#906): the
//! page links back to the editor with `?remote=` (web/remote.js). Plain http
//! on the editor's own port, under the listener's token, so the page's
//! WebSocket to the same address is allowed (an https page could not open a
//! `ws://` one). The page runs on WebGL2 there: WebGPU needs https.

use anyhow::{Context, Result};
use std::collections::BTreeMap;
use std::io::Write;
use std::net::TcpStream;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The page's side of the link. A bundle doesn't ship it (play.js says so on
/// `?remote=`), so only this page, made for debugging, links.
const REMOTE_JS: &str = include_str!("../../../../web/remote.js");

/// The export's files by their path in it.
type Files = BTreeMap<PathBuf, Vec<u8>>;

/// The game's web export, made the first time a browser asks for it. It is
/// kept in memory: a folder would stay in the temp folder (30 MB) whenever
/// the program ends by Ctrl-C, which runs no destructor.
pub(super) struct Web {
    game: PathBuf,
    built: Mutex<Option<Arc<Files>>>,
}

impl Web {
    pub(super) fn new(game: PathBuf) -> Web {
        Web { game, built: Mutex::new(None) }
    }

    /// The export's files (`gay bundle --web` into a temporary folder, gone
    /// once they are read), made once.
    fn files(&self) -> Result<Arc<Files>> {
        self.files_from(|out| {
            let args = [self.game.to_string_lossy().into_owned(), "--web".into(), "--out".into(), out.to_string_lossy().into_owned()];
            // Nothing goes to stdout: `gay mcp --listen` speaks to its agent there.
            crate::bundle::make(args.into_iter(), &crate::licenses::Notices)?;
            Ok(std::fs::write(out.join("remote.js"), REMOTE_JS)?)
        })
    }

    /// The same, with `make` writing the export into the folder it is given.
    pub(super) fn files_from(&self, make: impl FnOnce(&Path) -> Result<()>) -> Result<Arc<Files>> {
        let mut built = self.built.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(files) = &*built {
            return Ok(files.clone());
        }
        let out = std::env::temp_dir().join(format!("gay-remote-web-{}-{}", std::process::id(), super::wire::token()));
        let mut files = Files::new();
        let made = make(&out).and_then(|()| Ok(read_all(&out, Path::new(""), &mut files)?));
        let _ = std::fs::remove_dir_all(&out);
        // A failure is tried again on the next request (the packages may be built by then).
        made.context("the web export failed")?;
        Ok(built.insert(Arc::new(files)).clone())
    }

    /// Answer one GET (`target` is the request's path and query): `/TOKEN/`
    /// and below are the export's files, anything else is refused. With `gzip` the browser takes a
    /// file packed: the engine's module is a third of its size then.
    pub(super) fn answer(&self, stream: &mut TcpStream, target: &str, token: &str, gzip: bool) {
        if let Err(e) = self.try_answer(stream, target, token, gzip) {
            let path = target.split(['?', '#']).next().and_then(|p| p.rsplit('/').next()).unwrap_or("");
            eprintln!("[remote] sending {path:?} broke off: {e}");
        }
    }

    fn try_answer(&self, stream: &mut TcpStream, target: &str, token: &str, gzip: bool) -> std::io::Result<()> {
        let path = target.split(['?', '#']).next().unwrap_or("");
        // A browser asks for it beside any page: no icon, and no error in its console.
        if path == "/favicon.ico" {
            return send(stream, "204 No Content", "image/x-icon", b"");
        }
        let Some(rest) = path.strip_prefix('/').and_then(|p| p.split_once('/')).filter(|(t, _)| super::wire::same(t, token)).map(|(_, r)| r) else {
            return send(stream, "403 Forbidden", "text/plain", b"a wrong or old token: use the address the editor shows now");
        };
        let rel = if rest.is_empty() || rest.ends_with('/') { format!("{rest}index.html") } else { rest.to_string() };
        let rel = Path::new(&rel);
        if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
            return send(stream, "404 Not Found", "text/plain", b"not found");
        }
        let files = match self.files() {
            Ok(f) => f,
            Err(e) => return send(stream, "500 Internal Server Error", "text/plain", format!("{e:#}").as_bytes()),
        };
        match files.get(rel) {
            Some(body) if gzip && body.len() >= PACK && packs(rel) => {
                send_as(stream, "200 OK", kind(rel), &format!("Content-Encoding: gzip\r\nX-Unpacked-Length: {}\r\n{KEEP}", body.len()), &gay_formats::load_archive::gzip_small(body))
            }
            Some(body) => send_as(stream, "200 OK", kind(rel), if kind(rel).starts_with("text/html") { FRESH } else { KEEP }, body),
            None => send(stream, "404 Not Found", "text/plain", b"not found"),
        }
    }
}

/// Read every file under `root`/`at` into `files`.
fn read_all(root: &Path, at: &Path, files: &mut Files) -> std::io::Result<()> {
    for e in std::fs::read_dir(root.join(at))? {
        let rel = at.join(e?.file_name());
        let path = root.join(&rel);
        if path.is_dir() {
            read_all(root, &rel, files)?;
        } else {
            files.insert(rel, std::fs::read(path)?);
        }
    }
    Ok(())
}

/// A file's Content-Type, by its extension.
fn kind(rel: &Path) -> &'static str {
    match rel.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript",
        "wasm" => "application/wasm",
        "json" => "application/json",
        "css" => "text/css",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "mp3" => "audio/mpeg",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "ys" | "yaml" | "yml" | "txt" | "md" | "csv" | "yarn" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// The export is made once and its address has the token, so a reload needs none of it again.
const KEEP: &str = "Cache-Control: private, max-age=86400, immutable\r\n";
const FRESH: &str = "Cache-Control: no-store\r\n";

/// Smaller files go as they are.
const PACK: usize = 4 << 10;

/// Is this a kind of file that packs well (pictures and sounds are packed already)?
fn packs(rel: &Path) -> bool {
    let kind = kind(rel);
    kind.starts_with("text/") || ["application/wasm", "application/json", "image/svg+xml"].contains(&kind)
}

/// One whole answer, with the headers the pages want (web/serve.py's).
fn send(stream: &mut TcpStream, status: &str, kind: &str, body: &[u8]) -> std::io::Result<()> {
    send_as(stream, status, kind, FRESH, body)
}

fn send_as(stream: &mut TcpStream, status: &str, kind: &str, more: &str, body: &[u8]) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\n{more}Content-Length: {}\r\n\
         Cross-Origin-Opener-Policy: same-origin\r\nCross-Origin-Embedder-Policy: require-corp\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}
