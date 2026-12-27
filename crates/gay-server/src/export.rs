//! `gay-server export <app> [--out DIR]`: the app as a static site. Every
//! page is requested from the app (in this process, asks and all) and
//! written as a file, so any static host (GitHub Pages, Cloudflare Pages,
//! a bucket) can serve it with no server.
//!
//! - The pages: main.ys's `export-paths()` if it has one, else `/`; then
//!   every same-site link and asset (`href`, `src`) the HTML pages hold,
//!   unless `--no-crawl`. A link that doesn't answer 200 is reported as
//!   broken, with the page that has it, and export fails.
//! - A link's `#name` to a page the app made is checked against that
//!   page's `id`s (and `name`s): one that isn't there is reported as a
//!   missing anchor, a warning unless `--strict-anchors`. A `#` part with
//!   `=`, `/`, `?` or `&` in it is data for the page's script, not a
//!   heading, and isn't checked; nor are links to `static:` files.
//! - The files: `/` is `index.html`, `/docs/` is `docs/index.html`, an HTML
//!   page `/about` is `about.html` (which static hosts serve at `/about`,
//!   as gay-server's own `static:` does), and any other path is written as
//!   it is (`/feed.xml`). `/404.html` may answer 404: it is the page static
//!   hosts send for a path they don't have.
//! - The `static:` folder is copied as it is.
//! - A redirect is written as a small page that sends the browser on.
//!
//! The output folder gets a `.gay-export` file. Export only writes into a
//! folder that has one, or that is empty or missing, and clears it first,
//! so files from an earlier export never linger and nothing else is ever
//! deleted.

use crate::isolate::Reply;
use crate::load::percent_decode;
use crate::server::Local;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};

/// The most pages one export writes.
pub const MAX_PAGES: usize = 20_000;

const MARKER: &str = ".gay-export";

#[derive(Debug, Default)]
pub struct Options {
    pub crawl: bool,
    pub db: Option<PathBuf>,
}

impl Options {
    /// Crawl, the default database.
    pub fn new() -> Self {
        Options { crawl: true, db: None }
    }
}

/// What an export did.
#[derive(Debug, Default)]
pub struct Report {
    /// Pages written: path -> file (relative to the output folder).
    pub pages: BTreeMap<String, String>,
    /// Files copied from the static folder.
    pub copied: usize,
    /// Links that didn't answer 200: (page that has it, the path, why).
    pub broken: Vec<(String, String, String)>,
    /// Links left alone because they have a query string.
    pub skipped: BTreeSet<String>,
    /// `#name` links to a page the app made that has no such id: (page
    /// that has the link, the page it goes to, the name).
    pub missing_anchors: Vec<(String, String, String)>,
}

/// Export the app in `dir` into `out`.
pub fn export(dir: &Path, out: &Path, opts: &Options) -> Result<Report, String> {
    let app = crate::wasm::read_app(dir)?;
    clear(out)?;
    let statics = app.statics.clone();
    let local = Local::start(app, opts.db.as_deref())?;
    let seeds = local.export_paths()?.unwrap_or_else(|| vec!["/".to_string()]);

    let mut report = Report::default();
    for (url, f) in &statics.files {
        write(out, &url[1..], &f.body)?;
        report.copied += 1;
    }
    // Paths to get, each with the page that linked to it ("" for a seed).
    let mut todo: VecDeque<(String, String)> = VecDeque::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for s in seeds {
        if s.contains(['?', '#']) {
            return Err(format!("export-paths: {s:?} has a query or fragment; a static file can't answer one"));
        }
        let p = normalize(&s).ok_or_else(|| format!("export-paths: {s:?} is not a path in the site"))?;
        if seen.insert(p.clone()) {
            todo.push_back((p, String::new()));
        }
    }
    // Files the pages wrote, so two paths can't write one file.
    let mut files: BTreeMap<String, String> = BTreeMap::new();
    // The ids of each HTML page the app made, and the `#name` links to check against them.
    let mut ids: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut anchors: Vec<(String, String, String)> = Vec::new();
    while let Some((path, from)) = todo.pop_front() {
        if statics.files.contains_key(&path) {
            continue;
        }
        if report.pages.len() >= MAX_PAGES {
            return Err(format!("the site has more than {MAX_PAGES} pages"));
        }
        let r = local.get(&path);
        let html = is_html(&r);
        let body = match r.status {
            200 => r.body.clone(),
            404 if path == "/404.html" => r.body.clone(),
            301 | 302 | 303 | 307 | 308 => {
                let to = header(&r, "location").unwrap_or("/").to_string();
                // Follow a same-site redirect; one that leaves the site or
                // has a query is only written as the page that sends on.
                let bare = to.split('#').next().unwrap_or("");
                if bare.contains('?') {
                    report.skipped.insert(bare.to_string());
                } else if !bare.is_empty()
                    && !is_external(bare)
                    && let Some(next) = resolve(&path, bare)
                    && seen.insert(next.clone())
                {
                    todo.push_back((next, path.clone()));
                }
                redirect_page(&to).into_bytes()
            }
            s => {
                // An error page says little; a JSON error says why.
                let text = String::from_utf8_lossy(&r.body);
                let why = match text.trim() {
                    b if !b.is_empty() && !html => format!("{s}: {}", b.chars().take(200).collect::<String>()),
                    _ => format!("{s}"),
                };
                report.broken.push((from, path, why));
                continue;
            }
        };
        let file = file_for(&path, html || r.status != 200);
        if let Some(other) = files.get(&file) {
            return Err(format!("{path} and {other} would both be {file}"));
        }
        files.insert(file.clone(), path.clone());
        write(out, &file, &body)?;
        report.pages.insert(path.clone(), file);
        if opts.crawl && html && r.status == 200 {
            let text = String::from_utf8_lossy(&body);
            ids.insert(path.clone(), attrs(&text, &["id", "name"]).into_iter().collect());
            for link in links(&text) {
                if is_external(&link) {
                    continue;
                }
                let (bare, frag) = link.split_once('#').unwrap_or((&link, ""));
                if is_anchor(frag) && !bare.contains('?') {
                    let target = if bare.is_empty() { Some(path.clone()) } else { resolve(&path, bare) };
                    if let Some(t) = target {
                        anchors.push((path.clone(), t, frag.to_string()));
                    }
                }
                if bare.is_empty() {
                    continue;
                }
                if bare.contains('?') {
                    report.skipped.insert(bare.to_string());
                    continue;
                }
                match resolve(&path, bare) {
                    Some(next) => {
                        if seen.insert(next.clone()) {
                            todo.push_back((next, path.clone()));
                        }
                    }
                    None => report.broken.push((path.clone(), bare.to_string(), "it goes above the site's root".into())),
                }
            }
        }
    }
    for (from, target, frag) in anchors {
        // Only pages the app made: a static file's page may read its `#` in script.
        let Some(have) = ids.get(&target) else { continue };
        if !have.contains(&frag) && !have.contains(&percent_decode(&frag, false)) {
            report.missing_anchors.push((from, target, frag));
        }
    }
    Ok(report)
}

/// True for a `#` part that names a place on the page, not data for its
/// script (`#pong`, `#install` but not `#room=a&seat=2` or `#/route`).
fn is_anchor(frag: &str) -> bool {
    !frag.is_empty() && !frag.contains(['=', '/', '?', '&'])
}

/// Make `out` ready: missing or empty is fine, an earlier export's is
/// cleared, anything else is refused.
fn clear(out: &Path) -> Result<(), String> {
    match std::fs::read_dir(out) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("{}: {e}", out.display())),
        Ok(mut rd) => {
            if rd.next().is_some() {
                if !out.join(MARKER).is_file() {
                    return Err(format!(
                        "{} has files gay-server export didn't write (no {MARKER} in it): export into an empty or new folder",
                        out.display()
                    ));
                }
                std::fs::remove_dir_all(out).map_err(|e| format!("clearing {}: {e}", out.display()))?;
            }
        }
    }
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    // The marker goes in first, so an export that fails part way still
    // leaves a folder the next export may clear.
    std::fs::write(out.join(MARKER), "Written by gay-server export: the next export clears this folder.\n")
        .map_err(|e| format!("{}: {e}", out.join(MARKER).display()))
}

fn write(out: &Path, rel: &str, bytes: &[u8]) -> Result<(), String> {
    // Paths are normalized before they get here; this is the last guard
    // against a file outside `out` (`..`, a root, a Windows drive) or
    // over the marker.
    let safe = Path::new(rel).components().all(|c| matches!(c, std::path::Component::Normal(_)));
    if !safe || rel.is_empty() || rel == MARKER {
        return Err(format!("{rel:?} can't be a file in the export"));
    }
    let p = out.join(rel);
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    std::fs::write(&p, bytes).map_err(|e| format!("{}: {e}", p.display()))
}

fn header<'a>(r: &'a Reply, name: &str) -> Option<&'a str> {
    r.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

fn is_html(r: &Reply) -> bool {
    header(r, "content-type").is_some_and(|t| t.trim_start().to_ascii_lowercase().starts_with("text/html"))
}

/// The file a path is written to, relative to the output folder.
pub fn file_for(path: &str, html: bool) -> String {
    let p = percent_decode(&path[1..], false);
    if p.is_empty() || p.ends_with('/') {
        return format!("{p}index.html");
    }
    let last = p.rsplit('/').next().unwrap_or("");
    if html && !last.contains('.') { format!("{p}.html") } else { p }
}

/// A path in the site with `.` and `..` worked out, or None when it goes
/// above the root or has a part that can't be a file name.
pub fn normalize(path: &str) -> Option<String> {
    if !path.starts_with('/') {
        return None;
    }
    let decoded = percent_decode(path, false);
    if decoded.contains(['\\', '\0']) {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    let segs: Vec<&str> = path[1..].split('/').collect();
    for (i, s) in segs.iter().enumerate() {
        let d = percent_decode(s, false);
        match d.as_str() {
            "." => {}
            ".." => {
                parts.pop()?;
            }
            "" if i + 1 < segs.len() => {}
            _ => parts.push(s),
        }
        if d.contains('/') {
            return None;
        }
    }
    let mut out = format!("/{}", parts.join("/"));
    let dir_like = path.ends_with('/') || matches!(segs.last(), Some(&".") | Some(&".."));
    if dir_like && !out.ends_with('/') {
        out.push('/');
    }
    Some(out)
}

/// A link on the page at `page`, as a path in the site.
pub fn resolve(page: &str, link: &str) -> Option<String> {
    if link.starts_with('/') {
        return normalize(link);
    }
    let base = &page[..page.rfind('/').map(|i| i + 1).unwrap_or(1)];
    normalize(&format!("{base}{link}"))
}

/// True for a link that leaves the site: a scheme (`https:`, `mailto:`) or `//host`.
pub fn is_external(link: &str) -> bool {
    let end = link.find(['/', '?', '#']).unwrap_or(link.len());
    link.starts_with("//") || link[..end].contains(':')
}

/// The values of the `href` and `src` attributes in HTML, with the five
/// entities the html plugin and md-page write decoded. Only inside tags:
/// `href="x"` in a page's text (code showing HTML, where `<` is `&lt;`) is
/// not a link.
pub fn links(html: &str) -> Vec<String> {
    attrs(html, &["href", "src"])
}

/// The values of the attributes named in `names` (lower case) in HTML,
/// as [`links`] reads them.
pub fn attrs(html: &str, names: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    let lower = html.to_ascii_lowercase();
    let b = lower.as_bytes();
    let mut i = 0;
    // How far the tags have been followed, and whether that is inside one.
    let (mut seen, mut in_tag) = (0, false);
    while let Some(at) = lower[i..].find("=").map(|k| k + i) {
        i = at + 1;
        for &c in &b[seen..at] {
            match c {
                b'<' => in_tag = true,
                b'>' => in_tag = false,
                _ => {}
            }
        }
        seen = at;
        if !in_tag {
            continue;
        }
        // The attribute name before the `=`, after a space.
        let mut j = at;
        while j > 0 && b[j - 1] == b' ' {
            j -= 1;
        }
        let name_end = j;
        while j > 0 && (b[j - 1].is_ascii_alphanumeric() || b[j - 1] == b'-') {
            j -= 1;
        }
        let name = &lower[j..name_end];
        if name.is_empty() || j == 0 || !b[j - 1].is_ascii_whitespace() {
            continue;
        }
        let mut k = at + 1;
        while k < b.len() && b[k] == b' ' {
            k += 1;
        }
        let Some(&q) = b.get(k) else { break };
        let (start, end) = if q == b'"' || q == b'\'' {
            let start = k + 1;
            match lower[start..].find(q as char) {
                Some(e) => (start, start + e),
                None => break,
            }
        } else {
            let e = lower[k..].find(|c: char| c.is_ascii_whitespace() || c == '>').map(|e| e + k).unwrap_or(b.len());
            (k, e)
        };
        if names.contains(&name) {
            let v = html[start..end].replace("&quot;", "\"").replace("&#39;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&");
            let v = v.trim().to_string();
            if !v.is_empty() {
                out.push(v);
            }
        }
        i = end;
        // Any attribute's value is skipped whole: a `>` in it doesn't end the tag.
        seen = end.min(b.len());
    }
    out
}

/// A page that sends the browser to `to`.
fn redirect_page(to: &str) -> String {
    let t = to.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;");
    format!(
        "<!doctype html>\n<meta charset=\"utf-8\">\n<meta http-equiv=\"refresh\" content=\"0; url={t}\">\n<link rel=\"canonical\" href=\"{t}\">\n<p><a href=\"{t}\">{t}</a></p>\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files() {
        assert_eq!(file_for("/", true), "index.html");
        assert_eq!(file_for("/docs/", true), "docs/index.html");
        assert_eq!(file_for("/about", true), "about.html");
        assert_eq!(file_for("/feed.xml", false), "feed.xml");
        assert_eq!(file_for("/data", false), "data");
        assert_eq!(file_for("/a%20b", true), "a b.html");
        assert_eq!(file_for("/v1.2", true), "v1.2");
    }

    #[test]
    fn writes_only_inside() {
        let out = std::env::temp_dir().join(format!("gay-export-unit-{}", std::process::id()));
        for bad in ["../x", "/etc/x", "a/../../x", "", MARKER] {
            assert!(write(&out, bad, b"").is_err(), "{bad:?}");
        }
        write(&out, "a/b.html", b"x").unwrap();
        assert!(out.join("a/b.html").is_file());
        std::fs::remove_dir_all(&out).unwrap();
    }

    #[test]
    fn paths() {
        assert_eq!(normalize("/a/./b/../c").as_deref(), Some("/a/c"));
        assert_eq!(normalize("/a//b").as_deref(), Some("/a/b"));
        assert_eq!(normalize("/a/..").as_deref(), Some("/"));
        assert_eq!(normalize("/docs/").as_deref(), Some("/docs/"));
        assert_eq!(normalize("/..").as_deref(), None);
        assert_eq!(normalize("/%2e%2e/x").as_deref(), None);
        assert_eq!(normalize("/a%2Fb").as_deref(), None);
        assert_eq!(normalize("x").as_deref(), None);
        assert_eq!(resolve("/docs/setup", "install").as_deref(), Some("/docs/install"));
        assert_eq!(resolve("/docs/", "../about").as_deref(), Some("/about"));
        assert_eq!(resolve("/docs/a", "./").as_deref(), Some("/docs/"));
        assert_eq!(resolve("/", "site.css").as_deref(), Some("/site.css"));
        assert_eq!(resolve("/about", "/x/../y").as_deref(), Some("/y"));
        assert_eq!(resolve("/a", "../../x"), None);
        for l in ["https://x.org", "mailto:a@b", "//cdn.x/y.js", "javascript:x"] {
            assert!(is_external(l), "{l}");
        }
        for l in ["/a", "a.html", "a/b:c", "#top", "?q=1"] {
            assert!(!is_external(l), "{l}");
        }
    }

    #[test]
    fn finds_links() {
        let h = r#"<a href="/a">x</a><A HREF='b.html'>y</A> <img src=c.png alt="href=no"> <link rel=stylesheet href = "/s.css"> <a data-href="/no">z</a> <a href="/q?a=1&amp;b=2">q</a> <a href="">e</a>"#;
        assert_eq!(links(h), ["/a", "b.html", "c.png", "/s.css", "/q?a=1&b=2"]);
        assert!(links("<a href=\"unclosed").is_empty());
        assert!(links("=").is_empty());
        // Text and code that show HTML aren't links; a `>` in a value doesn't end the tag.
        let code = r#"<pre><code>&lt;a href="/no"&gt;</code></pre> a(href="/no2") <a title="x>y" href="/yes">"#;
        assert_eq!(links(code), ["/yes"]);
        assert_eq!(attrs(r#"<h2 id="setup">Setup</h2><a name='old'></a><p data-id="no">id="no"</p>"#, &["id", "name"]), ["setup", "old"]);
    }

    #[test]
    fn anchors_or_data() {
        for f in ["install", "gay-fmt", "%E5%AE%89%E8%A3%9D", "pong"] {
            assert!(is_anchor(f), "{f}");
        }
        for f in ["", "room=a", "/route", "a&b", "x?y"] {
            assert!(!is_anchor(f), "{f}");
        }
    }
}
