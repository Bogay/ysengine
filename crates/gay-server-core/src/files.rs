//! An app's own files, read when it loads: `content:` folders (text the app
//! reads as data: Markdown pages, templates, YAML) and the `static:` folder
//! (files sent as they are: CSS, images, scripts).
//!
//! The native server reads both from disk; a Worker gets the content in
//! app.js, and Cloudflare serves the static folder itself (`[assets]`).

use crate::isolate::Reply;
use crate::load::percent_decode;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

/// The largest file in a content or static folder.
pub const MAX_FILE: u64 = 16 << 20;
/// The most bytes of content, all folders together (each isolate keeps a copy).
pub const MAX_CONTENT: u64 = 32 << 20;
/// The most bytes in the static folder.
pub const MAX_STATIC: u64 = 512 << 20;
/// The most files in one folder.
pub const MAX_FILES: usize = 20_000;

/// The files under `dir/sub`, as paths from the app folder with `/`
/// (`content/guide.md`), sorted, with their bytes. Hidden files and folders
/// (`.git`, `.DS_Store`) are left out, except `.well-known/`.
///
/// Links are followed (the app's author made them: `content/docs` may link
/// to a docs folder elsewhere), but a folder linked from inside itself is an
/// error rather than a loop.
pub fn read_folder(dir: &Path, sub: &str, max_total: u64) -> Result<Vec<(String, Vec<u8>)>, String> {
    let root = dir.join(sub);
    let md = std::fs::metadata(&root).map_err(|e| format!("{}: {e}", root.display()))?;
    if !md.is_dir() {
        return Err(format!("{} is not a folder", root.display()));
    }
    let mut out = Vec::new();
    let mut total = 0u64;
    let real = |p: &Path| p.canonicalize().map_err(|e| format!("{}: {e}", p.display()));
    let mut stack = vec![(real(&root)?, root, sub.trim_end_matches('/').to_string())];
    while let Some((real_d, d, rel)) = stack.pop() {
        let rd = std::fs::read_dir(&d).map_err(|e| format!("{}: {e}", d.display()))?;
        for e in rd {
            let e = e.map_err(|e| format!("{}: {e}", d.display()))?;
            let name = e.file_name().to_string_lossy().into_owned();
            if hidden(&name) {
                continue;
            }
            let p = e.path();
            let path = format!("{rel}/{name}");
            // Follows links, as reading the file would.
            let md = std::fs::metadata(&p).map_err(|e| format!("{}: {e}", p.display()))?;
            if md.is_dir() {
                let r = real(&p)?;
                // A link back up the folders above it would never end.
                if real_d.starts_with(&r) {
                    return Err(format!("{path} links to a folder above it"));
                }
                stack.push((r, p, path));
                continue;
            }
            if md.len() > MAX_FILE {
                return Err(format!("{path} is more than {} MB", MAX_FILE >> 20));
            }
            total += md.len();
            if total > max_total {
                return Err(format!("{sub}/ holds more than {} MB", max_total >> 20));
            }
            let bytes = std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))?;
            out.push((path, bytes));
            if out.len() > MAX_FILES {
                return Err(format!("{sub}/ holds more than {MAX_FILES} files"));
            }
        }
    }
    out.sort();
    Ok(out)
}

/// The `content:` folders' files as text, by path from the app folder.
/// Pictures, sounds, videos and fonts are left out, so a docs folder can be
/// content with its pictures beside the pages (serve those from `static:`
/// or link them elsewhere).
pub fn read_content(dir: &Path, folders: &[String]) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    let mut total = 0u64;
    for f in folders {
        for (path, bytes) in read_folder(dir, f, MAX_CONTENT)? {
            if is_media(&path) {
                continue;
            }
            total += bytes.len() as u64;
            if total > MAX_CONTENT {
                return Err(format!("content: the folders hold more than {} MB", MAX_CONTENT >> 20));
            }
            let text = String::from_utf8(bytes).map_err(|_| format!("{path} is not UTF-8 text (content is text; put other files in static:)"))?;
            out.insert(path, text);
        }
    }
    Ok(out)
}

/// True for a picture (but not SVG, which is text), sound, video or font.
fn is_media(path: &str) -> bool {
    let t = content_type(path);
    (t.starts_with("image/") && t != "image/svg+xml") || t.starts_with("audio/") || t.starts_with("video/") || t.starts_with("font/")
}

/// A file of the static folder, ready to send.
#[derive(Debug, Clone, PartialEq)]
pub struct StaticFile {
    /// Shared, so that a reply can send it without a copy.
    pub body: Arc<[u8]>,
    pub content_type: &'static str,
    /// A strong validator: a hash of the bytes, quoted.
    pub etag: String,
}

/// The static folder: files by URL path (`/css/site.css`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Statics {
    pub files: BTreeMap<String, StaticFile>,
    /// The `cache-control` sent with each file.
    pub cache: String,
    /// More headers for every reply (app.yaml `static-headers`).
    pub headers: Vec<(String, String)>,
}

/// What `cache-control` says by default: a browser keeps the file, but asks
/// each time whether it changed (a 304 when not), so a new version shows at
/// once.
pub const DEFAULT_CACHE: &str = "public, max-age=0, must-revalidate";

impl Statics {
    /// Read `dir/sub`: `public/css/site.css` is served at `/css/site.css`.
    pub fn read(dir: &Path, sub: &str, cache: Option<&str>) -> Result<Statics, String> {
        let mut files = BTreeMap::new();
        let prefix = sub.trim_end_matches('/').len();
        for (path, body) in read_folder(dir, sub, MAX_STATIC)? {
            let url = path[prefix..].to_string();
            files.insert(url, StaticFile::new(&path, body));
        }
        Ok(Statics { files, cache: cache.unwrap_or(DEFAULT_CACHE).to_string(), headers: Vec::new() })
    }

    /// The reply for a GET or HEAD of `target` (path and query, as sent), when the folder has it,
    /// with no body: the file comes beside it. A request whose `if-none-match` names the file's tag
    /// gets a 304.
    ///
    /// [`resolve`] says which file a path names.
    pub fn find(&self, method: &str, target: &str, headers: &[(String, String)]) -> Option<(Reply, Option<&StaticFile>)> {
        if self.files.is_empty() || !(method == "GET" || method == "HEAD") {
            return None;
        }
        let found = match resolve(target, |p| self.files.contains_key(p))? {
            Found::File(path) => self.files.get(&path)?,
            Found::Folder(to) => {
                let mut r = redirect(&to);
                r.headers.extend(self.headers.iter().cloned());
                return Some((r, None));
            }
        };
        let not_modified = headers
            .iter()
            .filter(|(k, _)| k == "if-none-match")
            // Weak comparison (RFC 9110 13.1.2): W/"x" matches "x".
            .any(|(_, v)| v.split(',').map(str::trim).any(|t| t.strip_prefix("W/").unwrap_or(t) == found.etag || t == "*"));
        let mut h = vec![
            ("content-type".to_string(), found.content_type.to_string()),
            ("etag".to_string(), found.etag.clone()),
            ("cache-control".to_string(), self.cache.clone()),
        ];
        h.extend(self.headers.iter().cloned());
        if not_modified {
            h.remove(0);
            return Some((Reply { status: 304, headers: h, body: Vec::new(), data: json!({"status": 304}), own_error: false }, None));
        }
        let data = json!({"status": 200, "bytes": found.body.len()});
        Some((Reply { status: 200, headers: h, body: Vec::new(), data, own_error: false }, Some(found)))
    }

    /// [`find`](Statics::find), with the file copied into the reply, and its text (when it is
    /// UTF-8) into the data: for tests and the export.
    pub fn serve(&self, method: &str, target: &str, headers: &[(String, String)]) -> Option<Reply> {
        let (mut r, file) = self.find(method, target, headers)?;
        if let Some(f) = file {
            r.body = f.body.to_vec();
            if let Ok(t) = std::str::from_utf8(&f.body) {
                r.data["text"] = json!(t);
            }
        }
        Some(r)
    }
}

/// What a path names in a folder of files.
#[derive(Debug, Clone, PartialEq)]
pub enum Found {
    /// A file, by its path from the folder (`/docs/index.html`).
    File(String),
    /// A folder with an `index.html`, asked for without its last slash: where to send the browser.
    Folder(String),
}

/// What a request's `target` (path and query, as sent) names, where `is_file` knows the files.
///
/// `/a/b.css` is that file, `/docs/` `docs/index.html`, and `/about` `about.html` when there is
/// no `about`. `/docs` redirects to `/docs/`, so the page's relative links work.
pub fn resolve(target: &str, is_file: impl Fn(&str) -> bool) -> Option<Found> {
    let (raw, query) = match target.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (target, None),
    };
    let path = percent_decode(raw, false);
    // `..`, `.` and empty parts never name a file here.
    let parts: Vec<&str> = path.strip_prefix('/')?.split('/').collect();
    let last = parts.len() - 1;
    if parts.iter().enumerate().any(|(i, p)| *p == ".." || *p == "." || (p.is_empty() && i != last) || p.contains('\\') || p.contains('\0')) {
        return None;
    }
    let file = |p: String| is_file(&p).then_some(Found::File(p));
    if path.ends_with('/') {
        return file(format!("{path}index.html"));
    }
    if is_file(&format!("{path}/index.html")) && !is_file(&path) {
        return Some(Found::Folder(match query {
            Some(q) => format!("{raw}/?{q}"),
            None => format!("{raw}/"),
        }));
    }
    file(path.clone()).or_else(|| file(format!("{path}.html")))
}

/// A hidden file or folder (`.git`, `.DS_Store`), which is never sent; `.well-known` isn't one.
pub fn hidden(name: &str) -> bool {
    name.starts_with('.') && name != ".well-known"
}

pub fn redirect(to: &str) -> Reply {
    Reply {
        status: 301,
        headers: vec![("location".into(), to.into()), ("cache-control".into(), DEFAULT_CACHE.into())],
        body: Vec::new(),
        data: json!({"status": 301, "headers": {"location": to}}),
        own_error: false,
    }
}

impl StaticFile {
    pub fn new(path: &str, body: Vec<u8>) -> StaticFile {
        let hash = Sha256::digest(&body);
        let etag = format!("\"{}\"", hash[..12].iter().map(|b| format!("{b:02x}")).collect::<String>());
        StaticFile { content_type: content_type(path), etag, body: body.into() }
    }
}

/// The media type for a file name, by its extension.
pub fn content_type(path: &str) -> &'static str {
    let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" | "map" => "application/json",
        "webmanifest" => "application/manifest+json",
        "txt" => "text/plain; charset=utf-8",
        "md" => "text/markdown; charset=utf-8",
        "xml" => "application/xml",
        "rss" => "application/rss+xml",
        "atom" => "application/atom+xml",
        "csv" => "text/csv; charset=utf-8",
        "yaml" | "yml" => "application/yaml",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "wasm" => "application/wasm",
        "pdf" => "application/pdf",
        "mp3" => "audio/mpeg",
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn statics() -> Statics {
        let mut files = BTreeMap::new();
        for (p, b) in [("/index.html", "home"), ("/css/site.css", "body{}"), ("/docs/index.html", "docs"), ("/about.html", "about"), ("/a b.txt", "sp")] {
            files.insert(p.to_string(), StaticFile::new(p, b.as_bytes().to_vec()));
        }
        Statics { files, cache: DEFAULT_CACHE.into(), headers: Vec::new() }
    }

    #[test]
    fn extra_headers() {
        let s = Statics { headers: vec![("access-control-allow-origin".into(), "*".into())], ..statics() };
        let cors = |r: Reply| r.headers.iter().any(|(k, v)| k == "access-control-allow-origin" && v == "*");
        assert!(cors(s.serve("GET", "/css/site.css", &[]).unwrap()));
        assert!(cors(s.serve("GET", "/docs", &[]).unwrap()));
        let tag = s.files["/index.html"].etag.clone();
        assert!(cors(s.serve("GET", "/", &[("if-none-match".into(), tag)]).unwrap()));
        assert!(!cors(statics().serve("GET", "/", &[]).unwrap()));
    }

    fn body(r: Option<Reply>) -> (u16, String) {
        let r = r.expect("a reply");
        (r.status, String::from_utf8(r.body).unwrap())
    }

    #[test]
    fn finds_files() {
        let s = statics();
        assert_eq!(body(s.serve("GET", "/", &[])), (200, "home".into()));
        assert_eq!(body(s.serve("HEAD", "/css/site.css?v=2", &[])), (200, "body{}".into()));
        assert_eq!(body(s.serve("GET", "/docs/", &[])), (200, "docs".into()));
        assert_eq!(body(s.serve("GET", "/about", &[])), (200, "about".into()));
        assert_eq!(body(s.serve("GET", "/a%20b.txt", &[])), (200, "sp".into()));
        let r = s.serve("GET", "/docs?x=1", &[]).unwrap();
        assert_eq!((r.status, r.headers[0].1.as_str()), (301, "/docs/?x=1"));
        let r = s.serve("GET", "/css/site.css", &[]).unwrap();
        assert_eq!(r.headers[0], ("content-type".to_string(), "text/css; charset=utf-8".to_string()));
        assert!(r.headers.iter().any(|(k, v)| k == "cache-control" && v == DEFAULT_CACHE));
        for t in ["/nope", "/css/", "/css", "/../index.html", "/css/../index.html", "/%2e%2e/index.html", "//index.html", "/css//site.css", "index.html"] {
            assert!(s.serve("GET", t, &[]).is_none(), "{t}");
        }
        assert!(s.serve("POST", "/", &[]).is_none());
        assert!(Statics::default().serve("GET", "/", &[]).is_none());
    }

    #[test]
    fn not_modified() {
        let s = statics();
        let tag = s.files["/index.html"].etag.clone();
        let r = s.serve("GET", "/", &[("if-none-match".into(), format!("\"x\", {tag}"))]).unwrap();
        assert_eq!(r.status, 304);
        assert!(r.body.is_empty());
        assert!(r.headers.iter().any(|(k, v)| k == "etag" && *v == tag));
        assert_eq!(s.serve("GET", "/", &[("if-none-match".into(), "\"other\"".into())]).unwrap().status, 200);
        assert_eq!(s.serve("GET", "/", &[("if-none-match".into(), format!("W/{tag}"))]).unwrap().status, 304);
    }

    #[cfg(unix)]
    #[test]
    fn folders() {
        let d = gay_test_tmp::dir().join(format!("gs-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("public/.well-known")).unwrap();
        std::fs::create_dir_all(d.join("public/.git")).unwrap();
        std::fs::write(d.join("public/.well-known/security.txt"), "x").unwrap();
        std::fs::write(d.join("public/.git/HEAD"), "x").unwrap();
        std::fs::write(d.join("public/.env"), "x").unwrap();
        std::fs::write(d.join("public/a.css"), "x").unwrap();
        let s = Statics::read(&d, "public", None).unwrap();
        assert_eq!(s.files.keys().collect::<Vec<_>>(), ["/.well-known/security.txt", "/a.css"]);
        std::os::unix::fs::symlink("..", d.join("public/up")).unwrap();
        assert!(Statics::read(&d, "public", None).unwrap_err().contains("above it"));
        // Content leaves pictures out, but not SVG, and other bytes are an error.
        std::fs::create_dir_all(d.join("content")).unwrap();
        std::fs::write(d.join("content/a.md"), "# A").unwrap();
        std::fs::write(d.join("content/a.png"), [0x89, b'P', b'N', b'G', 0xff]).unwrap();
        std::fs::write(d.join("content/b.svg"), "<svg/>").unwrap();
        let c = read_content(&d, &["content".into()]).unwrap();
        assert_eq!(c.keys().collect::<Vec<_>>(), ["content/a.md", "content/b.svg"]);
        std::fs::write(d.join("content/c.bin"), [0xff, 0xfe]).unwrap();
        assert!(read_content(&d, &["content".into()]).unwrap_err().contains("not UTF-8"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn types() {
        assert_eq!(content_type("a/B.PNG"), "image/png");
        assert_eq!(content_type("x"), "application/octet-stream");
        assert_eq!(content_type("x.woff2"), "font/woff2");
    }
}
