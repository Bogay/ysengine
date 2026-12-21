//! gay-server export: examples/server/docs-site as static files, and an app with
//! the cases around it (redirects, streams, assets, broken links, a folder
//! that isn't an export's).
use gay_server::export::{export, Options};
use std::path::{Path, PathBuf};

// As gay-server's main.rs: counts allocations for limits.memory-mb.
#[global_allocator]
static GLOBAL: gay_ys::mem::Counting<std::alloc::System> = gay_ys::mem::Counting(std::alloc::System);

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("gay-export-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn opts() -> Options {
    Options { crawl: true, db: None }
}

#[test]
fn docs_site() {
    let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/server/docs-site");
    let out = tmp("docs");
    let r = export(&app, &out, &opts()).unwrap();
    assert!(r.broken.is_empty(), "{:?}", r.broken);
    assert!(r.missing_anchors.is_empty(), "{:?}", r.missing_anchors);
    let files: Vec<&str> = r.pages.values().map(String::as_str).collect();
    assert_eq!(files, ["index.html", "404.html", "docs/care.html", "docs/getting-started.html", "docs/lighting.html"]);
    assert_eq!(r.copied, 1);
    let lighting = read(&out.join("docs/lighting.html"));
    assert!(lighting.contains("<h2 id=\"safety\">Safety</h2>"), "{lighting}");
    assert!(lighting.contains("<a href=\"care#storing\">care</a>"), "{lighting}");
    assert!(read(&out.join("404.html")).contains("<h1>Not found</h1>"));
    assert!(out.join("style.css").is_file() && out.join(".gay-export").is_file());
    // Again into the same folder: cleared and written again.
    std::fs::write(out.join("stale.html"), "old").unwrap();
    export(&app, &out, &opts()).unwrap();
    assert!(!out.join("stale.html").exists());
    std::fs::remove_dir_all(&out).unwrap();
}

#[test]
fn crawls_redirects_streams_and_broken_links() {
    let app = tmp("app");
    std::fs::create_dir_all(app.join("public/img")).unwrap();
    std::fs::write(app.join("public/img/a.svg"), "<svg/>").unwrap();
    std::fs::write(app.join("app.yaml"), "static: public\n").unwrap();
    std::fs::write(
        app.join("main.ys"),
        r#"!ys-0
routes =::
- [GET, /,          home]
- [GET, /old,       old]
- [GET, /new/,      fresh]
- [GET, /feed.xml,  feed]
- [GET, /parts,     parts]
- [GET, /away,      away]
- [GET, /ask,       ask]

defn home(req):
  html: '<a href="old">o</a> <img src="/img/a.svg"> <a href="/feed.xml#x">f</a> <a href="parts">p</a> <a href="/gone">g</a> <a href="/s?q=1">s</a> <a href="https://x.org/">x</a> <a href="away">a</a> <a href="ask">k</a>'
defn old(req): redirect('/new/')
defn fresh(req): html('<a href="../">home</a>')
defn feed(req): text(200 '<rss/>' hash-map('content-type' 'application/rss+xml'))
defn away(req): redirect('https://x.org/elsewhere')
defn ask(req): redirect('/s?q=2')
defn parts(req): stream(200 hash-map('content-type' 'text/html') \(chunk('a' \(chunk('b')))))
"#,
    )
    .unwrap();
    let out = tmp("app-out");
    let r = export(&app, &out, &opts()).unwrap();
    let pages: Vec<(&str, &str)> = r.pages.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    assert_eq!(pages, [("/", "index.html"), ("/ask", "ask.html"), ("/away", "away.html"), ("/feed.xml", "feed.xml"), ("/new/", "new/index.html"), ("/old", "old.html"), ("/parts", "parts.html")]);
    assert!(read(&out.join("old.html")).contains("url=/new/"));
    assert_eq!(read(&out.join("parts.html")), "ab");
    assert_eq!(read(&out.join("feed.xml")), "<rss/>");
    assert_eq!(read(&out.join("img/a.svg")), "<svg/>");
    assert_eq!(r.broken.len(), 1, "{:?}", r.broken);
    assert_eq!((r.broken[0].0.as_str(), r.broken[0].1.as_str()), ("/", "/gone"));
    assert!(r.skipped.contains("/s?q=1") && r.skipped.contains("/s?q=2"));
    assert!(read(&out.join("away.html")).contains("url=https://x.org/elsewhere"));

    // Without crawling, only the seed.
    let out2 = tmp("app-out2");
    let r = export(&app, &out2, &Options { crawl: false, db: None }).unwrap();
    assert_eq!(r.pages.len(), 1);

    // An export that fails part way leaves its marker, so the next one may clear it.
    std::fs::write(app.join("main.ys"), std::fs::read_to_string(app.join("main.ys")).unwrap() + "defn export-paths(): vector('/?x=1')\n").unwrap();
    let e = export(&app, &out, &opts()).unwrap_err();
    assert!(e.contains("query"), "{e}");
    assert!(out.join(".gay-export").is_file());

    // A folder export didn't write is never cleared.
    let mine = tmp("mine");
    std::fs::create_dir_all(&mine).unwrap();
    std::fs::write(mine.join("keep.txt"), "mine").unwrap();
    let e = export(&app, &mine, &opts()).unwrap_err();
    assert!(e.contains("didn't write"), "{e}");
    assert_eq!(read(&mine.join("keep.txt")), "mine");
    for d in [app, out, out2, mine] {
        let _ = std::fs::remove_dir_all(d);
    }
}

#[test]
fn anchors() {
    let app = tmp("anchors");
    std::fs::create_dir_all(app.join("public")).unwrap();
    std::fs::write(app.join("public/play.html"), "<p>reads its #</p>").unwrap();
    std::fs::write(app.join("app.yaml"), "static: public\n").unwrap();
    std::fs::write(
        app.join("main.ys"),
        r##"!ys-0
routes =::
- [GET, /,       home]
- [GET, /b,      b]

defn home(req):
  html: '<h1 id="top">t</h1> <a href="#top">1</a> <a href="#gone">2</a> <a href="b#setup">3</a> <a href="b#nope">4</a> <a href="/b#%E5%AE%89">5</a> <a href="play.html#pong">6</a> <a href="#room=1&amp;seat=2">7</a> <a href="b?x=1#y">8</a>'
defn b(req): html('<h2 id="setup">s</h2><h2 id="安">c</h2>')
"##,
    )
    .unwrap();
    let out = tmp("anchors-out");
    let r = export(&app, &out, &opts()).unwrap();
    assert!(r.broken.is_empty(), "{:?}", r.broken);
    let missing: Vec<(&str, &str, &str)> = r.missing_anchors.iter().map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str())).collect();
    assert_eq!(missing, [("/", "/", "gone"), ("/", "/b", "nope")]);
    for d in [app, out] {
        let _ = std::fs::remove_dir_all(d);
    }
}
