//! md-page: the HTML of a web page and what a site needs around it.
use gay_markdown::page::{Opts, page};
use serde_json::json;

const DOC: &str = "---\ntitle: Setup\ntags: [a, b]\n---\n\n# Getting started\n\nFirst **steps**, then more.\n\n## Install\n\n## Install\n\n### Run it {#run}\n\n- a list para\n\nSee [the guide](guide.md#setup), [home](/index.md), [site](https://x.org/a.md) and [[Wiki]].\n";

#[test]
fn ids_title_summary_and_meta() {
    let p = page(DOC, &Opts::default());
    assert_eq!(p["meta"], "title: Setup\ntags: [a, b]\n");
    assert_eq!(p["title"], "Getting started");
    assert_eq!(p["summary"], "First steps, then more.");
    let ids: Vec<_> = p["outline"].as_array().unwrap().iter().map(|h| h["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["getting-started", "install", "install-1", "run"]);
    assert_eq!(p["outline"][1], json!({"level": 2, "text": "Install", "id": "install", "line": 10}));
    let h = p["html"].as_str().unwrap();
    assert!(h.contains("<h1 id=\"getting-started\">Getting started</h1>"), "{h}");
    assert!(h.contains("<h2 id=\"install-1\">Install</h2>"), "{h}");
    assert!(h.contains("<h3 id=\"run\">Run it</h3>"), "{h}");
    // The front matter is not in the HTML.
    assert!(!h.contains("tags"), "{h}");
    // Links stay as written without md-links.
    assert!(h.contains("href=\"guide.md#setup\""), "{h}");
}

#[test]
fn md_links() {
    let o = Opts { md_links: Some(".html".into()), ..Opts::default() };
    let h = page(DOC, &o)["html"].as_str().unwrap().to_string();
    assert!(h.contains("href=\"guide.html#setup\""), "{h}");
    assert!(h.contains("href=\"/index.html\""), "{h}");
    assert!(h.contains("href=\"https://x.org/a.md\""), "{h}");
    assert!(h.contains("href=\"Wiki\""), "{h}");
}

#[test]
fn raw_html_off_by_default() {
    let t = "<script>alert(1)</script>\n\nHi <b onclick=\"x()\">there</b> [x](javascript:alert(1)) ![i](data:image/png;base64,AA) [ok](mailto:a@b.c)\n";
    let h = page(t, &Opts::default())["html"].as_str().unwrap().to_string();
    assert!(!h.contains("<script"), "{h}");
    assert!(h.contains("&lt;script&gt;alert(1)&lt;/script&gt;"), "{h}");
    assert!(h.contains("&lt;b onclick=\"x()\"&gt;there&lt;/b&gt;"), "{h}");
    assert!(!h.contains("javascript:") && !h.contains("data:"), "{h}");
    assert!(h.contains("href=\"mailto:a@b.c\""), "{h}");
    // Heading attributes are HTML attributes: only id and classes stay.
    let a = "# Hi {#top .big onclick=alert(1) style=x}\n";
    let h = page(a, &Opts::default())["html"].as_str().unwrap().to_string();
    assert_eq!(h, "<h1 id=\"top\" class=\"big\">Hi</h1>\n");
    let h = page(a, &Opts { raw_html: true, ..Opts::default() })["html"].as_str().unwrap().to_string();
    assert!(h.contains("onclick=\"alert(1)\""), "{h}");

    let o = Opts { raw_html: true, ..Opts::default() };
    let h = page(t, &o)["html"].as_str().unwrap().to_string();
    assert!(h.contains("<script>alert(1)</script>"), "{h}");
    assert!(h.contains("<b onclick=\"x()\">there</b>"), "{h}");
    assert!(h.contains("href=\"javascript:alert(1)\""), "{h}");
}

#[test]
fn empty_and_odd() {
    let p = page("", &Opts::default());
    assert_eq!(p, json!({"html": "", "meta": null, "title": null, "summary": null, "outline": []}));
    // A summary skips lists and quotes; no h1 means no title.
    let p = page("## Two\n\n> quoted\n\n- item\n\nreal one\n", &Opts::default());
    assert_eq!(p["title"], json!(null));
    assert_eq!(p["summary"], "real one");
    // CJK headings keep their letters in the id.
    let p = page("# 庭の茶\n\n# 庭の茶\n", &Opts::default());
    assert_eq!(p["outline"][1]["id"], "庭の茶-1");
    for t in ["#", "---\n", "---\na: [\n---\n", "[[]]", "<", "# {#}\n", "[a](<javascript:x>)"] {
        page(t, &Opts::default());
    }
}
