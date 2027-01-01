//! `gay-server static <folder>`: files read from disk as they are asked for.
use gay_server::folder::{start, Serving};
use std::fs::{create_dir_all, write, File};
use std::path::PathBuf;

// As gay-server's main.rs: counts allocations for limits.memory-mb.
#[global_allocator]
static GLOBAL: gay_ys::mem::Counting<std::alloc::System> = gay_ys::mem::Counting(std::alloc::System);

fn site(name: &str) -> (PathBuf, Serving) {
    let d = gay_test_tmp::dir().join(format!("gay-static-folder-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    create_dir_all(d.join("site/docs")).unwrap();
    create_dir_all(d.join("site/.git")).unwrap();
    write(d.join("secret.txt"), "outside").unwrap();
    let site = d.join("site");
    write(site.join("index.html"), "home").unwrap();
    write(site.join("about.html"), "about").unwrap();
    write(site.join("docs/index.html"), "docs").unwrap();
    write(site.join(".git/config"), "hidden").unwrap();
    let s = start(&site, "127.0.0.1", 0, true).unwrap();
    (site, s)
}

fn call(s: &Serving, method: &str, path: &str, headers: &[(&str, &str)]) -> ureq::http::Response<ureq::Body> {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).build().into();
    let mut b = ureq::http::Request::builder().method(method).uri(format!("http://{}{path}", s.addr));
    for (k, v) in headers {
        b = b.header(*k, *v);
    }
    agent.run(b.body(()).unwrap()).unwrap()
}

fn get(s: &Serving, path: &str) -> (u16, String) {
    let mut r = call(s, "GET", path, &[]);
    (r.status().as_u16(), r.body_mut().read_to_string().unwrap())
}

fn header(r: &ureq::http::Response<ureq::Body>, name: &str) -> String {
    r.headers().get(name).map(|v| v.to_str().unwrap().to_string()).unwrap_or_default()
}

#[test]
fn paths_name_files_as_in_an_apps_static_folder() {
    let (site, s) = site("paths");
    for (path, body) in [("/", "home"), ("/about", "about"), ("/about.html?x=1", "about"), ("/docs/", "docs")] {
        assert_eq!(get(&s, path), (200, body.into()), "{path}");
    }
    let r = call(&s, "GET", "/docs?a=1", &[]);
    assert_eq!((r.status().as_u16(), header(&r, "location")), (301, "/docs/?a=1".into()));
    for path in ["/none", "/.git/config", "/%2e%2e/secret.txt", "/..%2fsecret.txt", "/docs/%2e%2e/%2e%2e/secret.txt", "//etc/passwd", "/%00"] {
        assert_eq!(get(&s, path).0, 404, "{path}");
    }
    assert_eq!(call(&s, "DELETE", "/about", &[]).status(), 405);
    // Written while the server runs.
    write(site.join("new.txt"), "new").unwrap();
    assert_eq!(get(&s, "/new.txt"), (200, "new".into()));
}

/// A generated site may link its parts in from elsewhere (docs/server.md says so).
#[cfg(unix)]
#[test]
fn a_symbolic_link_is_followed() {
    let (site, s) = site("link");
    std::os::unix::fs::symlink("../secret.txt", site.join("linked.txt")).unwrap();
    assert_eq!(get(&s, "/linked.txt"), (200, "outside".into()));
}

#[test]
fn a_file_that_did_not_change_is_not_sent_again() {
    let (site, s) = site("etag");
    let r = call(&s, "GET", "/about", &[]);
    assert_eq!(header(&r, "content-type"), "text/html; charset=utf-8");
    assert_eq!(header(&r, "content-security-policy"), "", "a page may run its scripts");
    let tag = header(&r, "etag");
    assert_eq!(call(&s, "GET", "/about", &[("if-none-match", &tag)]).status(), 304);
    write(site.join("about.html"), "about us").unwrap();
    let mut r = call(&s, "GET", "/about", &[("if-none-match", &tag)]);
    assert_eq!((r.status().as_u16(), r.body_mut().read_to_string().unwrap()), (200, "about us".into()));
}

/// Over the 16 MB a file, and the 512 MB in all, that an app's `static:` folder may hold.
#[test]
fn big_files_and_parts_of_them() {
    let (site, s) = site("big");
    let size = 600 << 20;
    File::create(site.join("big.bin")).unwrap().set_len(size).unwrap();
    let r = call(&s, "HEAD", "/big.bin", &[]);
    assert_eq!((r.status().as_u16(), header(&r, "content-length")), (200, size.to_string()));
    let mut r = call(&s, "GET", "/about", &[("range", "bytes=1-3")]);
    assert_eq!((r.status().as_u16(), r.body_mut().read_to_string().unwrap()), (206, "bou".into()));
    let mut r = call(&s, "GET", "/big.bin", &[("range", "bytes=0-20971519")]);
    assert_eq!(r.body_mut().with_config().limit(size).read_to_vec().unwrap().len(), 20 << 20);
}

#[test]
fn a_missing_folder_is_an_error() {
    let (site, _s) = site("missing");
    assert!(start(&site.join("none"), "127.0.0.1", 0, true).is_err());
    assert!(start(&site.join("about.html"), "127.0.0.1", 0, true).err().unwrap().contains("not a folder"));
}
