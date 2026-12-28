#[test]
fn undocumented_names_are_a_warning() {
    assert_eq!(undocumented_warning("t", "d", &[]), None);
    let one = vec![("d/10-t.ys".to_string(), 3, "t-a".to_string())];
    assert_eq!(
        undocumented_warning("t", "d", &one).unwrap(),
        "warning: t: 1 public definition has no docs (t-a): `gay doc d --no-prelude --missing` lists them (docs/doc-comments.md)"
    );
    let many: Vec<_> = ["t-a", "t-b", "t-c", "t-d", "t-e"].iter().map(|n| ("f".to_string(), 1, n.to_string())).collect();
    assert!(undocumented_warning("t", "d", &many).unwrap().contains("5 public definitions have no docs (t-a, t-b, t-c and 2 more)"));
    assert!(undocumented_warning("t", "my plugins/t", &one).unwrap().contains("`gay doc \"my plugins/t\" --no-prelude"));
}

#[test]
fn adding_a_plugin_names_it_in_requires() {
    assert_eq!(add_to_requires("defn config()::\n  requires: [hex]\n", "trail").as_deref(), Some("defn config()::\n  requires: [hex, trail]\n"));
    assert_eq!(add_to_requires("defn config():: {title: X, requires: []}\n", "trail").as_deref(), Some("defn config():: {title: X, requires: [trail]}\n"));
    assert_eq!(add_to_requires("# requires a lot\ndefn config():: {title: X}\n", "trail"), None);
}

use super::checks::add_to_requires;
use super::fetch::TempDir;
use super::pack::undocumented_warning;
use super::*;
use gay_formats::load::load;
use gay_formats::load_archive::Files as ArchiveFiles;
use std::process::Command;
use std::io::Write;

/// The doc-comment check, which lives in the binary (`gay doc`): finds nothing here.
pub(crate) fn no_check(_: &Path) -> Result<Vec<(String, usize, String)>> {
    Ok(Vec::new())
}

/// `gay pkg` with no doc-comment check.
pub(crate) fn run(args: impl Iterator<Item = String>) -> Result<()> {
    super::run(args, no_check)
}

/// A game folder with a main.ys, removed at the end.
fn game() -> TempDir {
    let t = TempDir::new().unwrap();
    fs::write(t.0.join("main.ys"), "!ys-0\n").unwrap();
    t
}

#[test]
fn upload_sends_a_game_file_with_a_token() {
    use std::io::{Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut c, _) = l.accept().unwrap();
        let mut got = Vec::new();
        let mut buf = [0u8; 4096];
        // Headers, then the 5-byte body.
        while !String::from_utf8_lossy(&got).contains("hello") {
            let n = c.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            got.extend_from_slice(&buf[..n]);
        }
        let body = br#"{"ok":true,"id":7}"#;
        write!(c, "HTTP/1.1 201 Created\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len()).unwrap();
        c.write_all(body).unwrap();
        String::from_utf8_lossy(&got).into_owned()
    });
    let (status, body) = crate::registry::upload(&format!("http://127.0.0.1:{port}/api/carts?shelf=new"), "tok", b"hello").unwrap();
    let req = server.join().unwrap();
    assert_eq!((status, body), (201, serde_json::json!({"ok": true, "id": 7})));
    assert!(req.starts_with("POST /api/carts?shelf=new HTTP/1.1"), "{req}");
    assert!(req.to_ascii_lowercase().contains("authorization: bearer tok"), "{req}");
    // What the editor may ask for, checked before anything is sent.
    let g = game();
    let bad = |r: Value| answer(&g.0, &r).unwrap_err();
    let up = |extra: Value| {
        let mut r = serde_json::json!({"fs": "pkg", "op": "upload", "file": "carts/a.gay", "server": "https://carts.example.org", "path": "/api/carts"});
        r.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        r
    };
    assert!(bad(up(serde_json::json!({"file": "../x"}))).contains("isn't a path"));
    assert!(bad(up(serde_json::json!({"server": "http://carts.example.org"}))).contains("https"));
    assert!(bad(up(serde_json::json!({"path": "//evil.example/x"}))).contains("should start with one /"));
    assert!(bad(up(serde_json::json!({}))).contains("reading carts/a.gay"));
}

#[test]
fn pack_makes_an_asset_pack_of_chosen_files() {
    let g = game();
    fs::create_dir_all(g.0.join("scenes")).unwrap();
    fs::create_dir_all(g.0.join("assets")).unwrap();
    fs::write(g.0.join("scenes/letter.yaml"), "entities: []\n").unwrap();
    fs::write(g.0.join("assets/hero.png"), b"\x89PNG").unwrap();
    let req = serde_json::json!({"fs": "pkg", "op": "pack", "name": "letter", "description": "For Ann", "out": "carts/letter.gay",
        "files": ["scenes/letter.yaml", "assets/hero.png", "assets/hero.png"], "add": {"cart.yaml": "format: 1\nscene: letter\n"}});
    let a = answer(&g.0, &req).unwrap();
    assert_eq!(a["packed"]["files"], 3);
    assert_eq!(a["packed"]["version"], "1.0.0");
    let bytes = fs::read(g.0.join("carts/letter.gay")).unwrap();
    let files = load::<ArchiveFiles>(bytes.as_slice()).unwrap().0;
    let names: Vec<&str> = files.iter().map(|(p, _)| p.as_str()).collect();
    assert!(names.contains(&"letter-1.0.0/cart.yaml") && names.contains(&"letter-1.0.0/assets/hero.png"), "{names:?}");
    let m = files.iter().find(|(p, _)| p.ends_with("/plugin.yaml")).unwrap();
    assert!(String::from_utf8_lossy(&m.1).contains("kind: assets"));
    // The same files pack to the same bytes.
    answer(&g.0, &req).unwrap();
    assert_eq!(fs::read(g.0.join("carts/letter.gay")).unwrap(), bytes);
    let bad = |k: &str, v: Value| {
        let mut r = req.clone();
        r[k] = v;
        answer(&g.0, &r).unwrap_err()
    };
    assert!(bad("files", serde_json::json!(["main.ys"])).contains("can't have code"));
    assert!(bad("files", serde_json::json!(["../x"])).contains("can't be packed"));
    assert!(bad("files", serde_json::json!(["nope.png"])).contains("reading nope.png"));
    assert!(bad("out", serde_json::json!("/tmp/x.gay")).contains("out must be"));
    assert!(bad("name", serde_json::json!("-x")).contains("not a package name"));
    assert!(bad("add", serde_json::json!({"plugin.yaml": "x"})).contains("can't add"));
}

#[test]
fn game_packs_the_whole_game_unsigned() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let g = game();
    fs::write(g.0.join("main.ys"), "!ys-0\ndefn config()::\n  title: Hop\n  package: {id: example.org/hop, version: \"2.0.0\"}\n").unwrap();
    fs::create_dir_all(g.0.join("saves")).unwrap();
    fs::write(g.0.join("saves/1.yaml"), "a: 1\n").unwrap();
    let req = serde_json::json!({"fs": "pkg", "op": "game", "out": "carts/hop.gay"});
    let a = answer(&g.0, &req).unwrap();
    assert_eq!((a["packed"]["name"].as_str(), a["packed"]["version"].as_str()), (Some("hop"), Some("2.0.0")));
    let bytes = fs::read(g.0.join("carts/hop.gay")).unwrap();
    let names: Vec<String> = load::<ArchiveFiles>(bytes.as_slice()).unwrap().0.into_iter().map(|(p, _)| p).collect();
    assert!(names.contains(&"hop-2.0.0/main.ys".to_string()), "{names:?}");
    assert!(!names.iter().any(|p| p.contains("saves/") || p.ends_with(".gay") || p.ends_with("signature.json")), "{names:?}");
    // Packing again leaves the last package out of the new one.
    answer(&g.0, &req).unwrap();
    assert_eq!(fs::read(g.0.join("carts/hop.gay")).unwrap(), bytes);
    let mut r = req.clone();
    r["out"] = serde_json::json!("../hop.gay");
    assert!(answer(&g.0, &r).unwrap_err().contains("out must be"));
}

fn pkg_dir(root: &Path, name: &str, version: &str) -> PathBuf {
    let d = root.join(name);
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("plugin.yaml"), format!("name: {name}\nversion: \"{version}\"\n")).unwrap();
    fs::write(d.join(format!("05-{name}.ys")), format!("!ys-0\ndefn {name}-v(): \"{version}\"\n")).unwrap();
    d
}

fn sh(dir: &Path, args: &[&str]) {
    let ok = Command::new("git").arg("-C").arg(dir).args(args).env("GIT_AUTHOR_NAME", "t").env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t").env("GIT_COMMITTER_EMAIL", "t@t").status().unwrap().success();
    assert!(ok, "git {args:?}");
}

fn args(v: &[&str]) -> impl Iterator<Item = String> {
    v.iter().map(|s| s.to_string()).collect::<Vec<_>>().into_iter()
}

#[test]
fn the_editor_lists_adds_updates_and_removes_packages() {
    let g = game();
    let src = TempDir::new().unwrap();
    let d = pkg_dir(&src.0, "trail", "1.0");
    fs::create_dir_all(g.0.join("plugins/mine")).unwrap();
    let list = answer(&g.0, &serde_json::json!({"fs": "pkg", "op": "list"})).unwrap();
    assert_eq!(list["packages"][0]["name"], "mine");
    assert_eq!(list["packages"][0]["state"], "local");
    let added = answer(&g.0, &serde_json::json!({"fs": "pkg", "op": "add", "source": d.to_str().unwrap()})).unwrap();
    let trail = &added["packages"][1];
    assert_eq!((trail["name"].as_str(), trail["version"].as_str(), trail["state"].as_str()), (Some("trail"), Some("1.0"), Some("ok")), "{added}");
    // An edit shows, and update won't overwrite it without force.
    fs::write(g.0.join("plugins/trail/05-trail.ys"), "!ys-0\n# mine\n").unwrap();
    let list = answer(&g.0, &serde_json::json!({"fs": "pkg"})).unwrap();
    assert_eq!(list["packages"][1]["state"], "changed");
    pkg_dir(&src.0, "trail", "1.1");
    let e = answer(&g.0, &serde_json::json!({"fs": "pkg", "op": "update", "name": "trail"})).unwrap_err();
    assert!(e.contains("--force"), "{e}");
    let up = answer(&g.0, &serde_json::json!({"fs": "pkg", "op": "update", "name": "trail", "force": true})).unwrap();
    assert_eq!((up["packages"][1]["version"].as_str(), up["packages"][1]["state"].as_str()), (Some("1.1"), Some("ok")));
    let gone = answer(&g.0, &serde_json::json!({"fs": "pkg", "op": "remove", "name": "trail"})).unwrap();
    assert_eq!(gone["packages"].as_array().unwrap().len(), 1);
    assert!(answer(&g.0, &serde_json::json!({"fs": "pkg", "op": "fly"})).unwrap_err().contains("unknown op"));
}

#[test]
fn a_folder_package_adds_verifies_and_removes() {
    let g = game();
    let src = TempDir::new().unwrap();
    let d = pkg_dir(&src.0, "trail", "1.0");
    let gs = g.0.to_str().unwrap();
    run(args(&["pkg", "add", gs, d.to_str().unwrap()]).skip(1)).unwrap();
    assert!(g.0.join("plugins/trail/05-trail.ys").is_file());
    let lock = read_lock(&g.0).unwrap();
    let e = &lock.packages["trail"];
    assert_eq!(e.version.as_deref(), Some("1.0"));
    assert!(e.source.starts_with("path:../"), "{}", e.source);
    run(args(&["verify", gs])).unwrap();
    // A local change shows, and blocks a re-add without --force.
    fs::write(g.0.join("plugins/trail/05-trail.ys"), "!ys-0\n").unwrap();
    assert!(run(args(&["verify", gs])).unwrap_err().to_string().contains("changed"));
    assert!(run(args(&["add", gs, d.to_str().unwrap()])).unwrap_err().to_string().contains("--force"));
    run(args(&["add", gs, d.to_str().unwrap(), "--force"])).unwrap();
    run(args(&["verify", gs])).unwrap();
    // install brings back a missing folder, checked against the hash.
    fs::remove_dir_all(g.0.join("plugins/trail")).unwrap();
    run(args(&["install", gs])).unwrap();
    run(args(&["verify", gs])).unwrap();
    run(args(&["remove", gs, "trail"])).unwrap();
    assert!(!g.0.join("plugins/trail").exists());
    assert!(!g.0.join(LOCK_FILE).exists());
}

#[test]
fn a_folder_package_brings_what_it_requires_from_beside_it() {
    let g = game();
    fs::write(g.0.join("main.ys"), "!ys-0\ndefn config():: {requires: []}\n").unwrap();
    let src = TempDir::new().unwrap();
    let trail = pkg_dir(&src.0, "trail", "1.0");
    pkg_dir(&src.0, "geom", "1.0");
    pkg_dir(&src.0, "vec", "2.0");
    fs::write(trail.join("plugin.yaml"), "name: trail\nversion: \"1.0\"\nrequires: [geom, hex]\n").unwrap();
    fs::write(src.0.join("geom/plugin.yaml"), "name: geom\nversion: \"1.0\"\nrequires: [vec]\n").unwrap();
    let gs = g.0.to_str().unwrap();
    run(args(&["add", gs, trail.to_str().unwrap()])).unwrap();
    // geom from beside trail, vec from beside geom; hex is built in.
    let lock = read_lock(&g.0).unwrap();
    assert_eq!(lock.packages.keys().collect::<Vec<_>>(), ["geom", "trail", "vec"]);
    assert!(lock.packages["vec"].source.ends_with("/vec"), "{}", lock.packages["vec"].source);
    assert!(!g.0.join("plugins/hex").exists());
    // Only trail is named in requires:; the rest come with it.
    assert!(fs::read_to_string(g.0.join("main.ys")).unwrap().contains("requires: [trail]"));
    let r = gay_core::game::resolved_plugins(&gay_core::platform::Native, &g.0);
    assert_eq!(r.local, ["geom", "trail", "vec"]);
    assert_eq!(r.by.iter().find(|(n, _)| n == "vec").unwrap().1, ["geom"]);
}

#[test]
fn a_hand_made_plugin_is_not_replaced() {
    let g = game();
    let src = TempDir::new().unwrap();
    let d = pkg_dir(&src.0, "trail", "1.0");
    fs::create_dir_all(g.0.join("plugins/trail")).unwrap();
    let e = run(args(&["add", g.0.to_str().unwrap(), d.to_str().unwrap()])).unwrap_err();
    assert!(e.to_string().contains("not from `pkg`"), "{e}");
}

#[test]
fn a_wrong_hash_or_a_bad_manifest_installs_nothing() {
    let g = game();
    let src = TempDir::new().unwrap();
    let d = pkg_dir(&src.0, "trail", "1.0");
    let gs = g.0.to_str().unwrap();
    let e = run(args(&["add", gs, d.to_str().unwrap(), "--hash", "sha256-AAAA"])).unwrap_err();
    assert!(e.to_string().contains("hash"), "{e}");
    fs::write(d.join("plugin.yaml"), "name: other\n").unwrap();
    let e = run(args(&["add", gs, d.to_str().unwrap(), "--name", "trail"])).unwrap_err();
    assert!(e.to_string().contains("calls itself other"), "{e}");
    fs::write(d.join("plugin.yaml"), "kind: component\n").unwrap();
    assert!(run(args(&["add", gs, d.to_str().unwrap()])).is_err());
    assert!(!g.0.join("plugins/trail").exists());
    assert!(!g.0.join(LOCK_FILE).exists());
}

#[test]
fn a_git_package_pins_the_commit_and_updates_along_its_branch() {
    let g = game();
    let repo = TempDir::new().unwrap();
    let r = &repo.0;
    sh(r, &["init", "-q", "-b", "main"]);
    fs::create_dir_all(r.join("pkgs")).unwrap();
    pkg_dir(&r.join("pkgs"), "trail", "1.0");
    sh(r, &["add", "."]);
    sh(r, &["commit", "-q", "-m", "one"]);
    sh(r, &["tag", "v1"]);
    let gs = g.0.to_str().unwrap();
    let url = format!("git+file://{}#main", r.display());
    run(args(&["add", gs, &url, "--subdir", "pkgs/trail"])).unwrap();
    let first = read_lock(&g.0).unwrap().packages["trail"].clone();
    assert_eq!(first.subdir, "pkgs/trail");
    let commit = first.resolved.rsplit('#').next().unwrap();
    assert_eq!(first.purl, Some(format!("pkg:generic/trail@1.0?vcs_url=git%2Bfile://{}%40{commit}", r.display())));
    assert!(first.resolved.len() > url.len(), "{}", first.resolved);
    // A new commit on the branch: update moves to it.
    pkg_dir(&r.join("pkgs"), "trail", "1.1");
    sh(r, &["commit", "-q", "-am", "two"]);
    run(args(&["update", gs])).unwrap();
    let second = read_lock(&g.0).unwrap().packages["trail"].clone();
    assert_eq!(second.version.as_deref(), Some("1.1"));
    assert_ne!(second.resolved, first.resolved);
    assert!(fs::read_to_string(g.0.join("plugins/trail/05-trail.ys")).unwrap().contains("1.1"));
    // A tag works too, and install fetches the locked commit.
    run(args(&["add", gs, &format!("git+file://{}#v1", r.display()), "--subdir", "pkgs/trail", "--force"])).unwrap();
    let tagged = read_lock(&g.0).unwrap().packages["trail"].clone();
    assert_eq!(tagged.version.as_deref(), Some("1.0"));
    assert!(tagged.purl.as_deref().is_some_and(|p| p.starts_with("pkg:generic/trail@v1?")), "{:?}", tagged.purl);
    assert!(fs::read_to_string(g.0.join(LOCK_FILE)).unwrap().contains("    purl: \"pkg:generic/trail@v1?"));
    fs::remove_dir_all(g.0.join("plugins/trail")).unwrap();
    run(args(&["install", gs])).unwrap();
    run(args(&["verify", gs])).unwrap();
    assert!(run(args(&["add", gs, &format!("git+file://{}#nope", r.display())])).is_err());
}

#[test]
#[cfg(unix)]
fn a_subdir_is_read_alone_and_may_not_be_a_link() {
    let g = game();
    let repo = TempDir::new().unwrap();
    let r = &repo.0;
    sh(r, &["init", "-q", "-b", "main"]);
    fs::create_dir_all(r.join("pkgs")).unwrap();
    pkg_dir(&r.join("pkgs"), "trail", "1.0");
    // A link elsewhere in the repository doesn't stop --subdir...
    std::os::unix::fs::symlink("pkgs", r.join("elsewhere")).unwrap();
    // ...but a subdir that is a link out of it is refused.
    std::os::unix::fs::symlink("/etc", r.join("out")).unwrap();
    sh(r, &["add", "."]);
    sh(r, &["commit", "-q", "-m", "one"]);
    let gs = g.0.to_str().unwrap();
    let url = format!("git+file://{}", r.display());
    run(args(&["add", gs, &url, "--subdir", "pkgs/trail"])).unwrap();
    run(args(&["verify", gs])).unwrap();
    let e = run(args(&["add", gs, &url, "--subdir", "out", "--name", "x"])).unwrap_err();
    assert!(e.to_string().contains("link"), "{e}");
    let e = run(args(&["add", gs, &url, "--subdir", "../x", "--name", "x"])).unwrap_err();
    assert!(e.to_string().contains("inside the source"), "{e}");
    let e = run(args(&["add", gs, "git+http://example.org/r#main"])).unwrap_err();
    assert!(e.to_string().contains("https"), "{e}");
}

#[test]
fn pack_refuses_a_version_that_is_not_a_file_name() {
    let src = TempDir::new().unwrap();
    let d = pkg_dir(&src.0, "trail", "../../x");
    let e = run(args(&["pack", d.to_str().unwrap()])).unwrap_err();
    assert!(e.to_string().contains("file name"), "{e}");
}

#[test]
fn pack_needs_the_license_file_it_names() {
    let src = TempDir::new().unwrap();
    let d = src.0.join("trail");
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("plugin.yaml"), "name: trail\nversion: \"1.0\"\nlicense: MIT\nlicense_file: LICENSE\n").unwrap();
    fs::write(d.join("05-trail.ys"), "!ys-0\n").unwrap();
    let out = src.0.join("trail.gay");
    let e = run(args(&["pack", d.to_str().unwrap(), "--out", out.to_str().unwrap()])).unwrap_err();
    assert!(e.to_string().contains("license_file: LICENSE"), "{e}");
    fs::write(d.join("LICENSE"), "MIT License\n").unwrap();
    run(args(&["pack", d.to_str().unwrap(), "--out", out.to_str().unwrap()])).unwrap();
    assert!(out.is_file());
}

#[test]
fn an_archive_package_downloads_from_a_local_server() {
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (p, b) in [("trail-1.2/plugin.yaml", "name: trail\nversion: \"1.2\"\n"), ("trail-1.2/05-trail.ys", "!ys-0\n")] {
        w.start_file(p, zip::write::SimpleFileOptions::default()).unwrap();
        w.write_all(b.as_bytes()).unwrap();
    }
    let body = w.finish().unwrap().into_inner();
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    let t = std::thread::spawn(move || {
        for _ in 0..1 {
            let (mut s, _) = server.accept().unwrap();
            let mut buf = [0u8; 2048];
            let _ = std::io::Read::read(&mut s, &mut buf);
            write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
            s.write_all(&body).unwrap();
        }
    });
    let g = game();
    let gs = g.0.to_str().unwrap();
    run(args(&["add", gs, &format!("http://127.0.0.1:{port}/dl/trail-1.2.zip")])).unwrap();
    t.join().unwrap();
    assert!(g.0.join("plugins/trail/05-trail.ys").is_file());
    assert_eq!(read_lock(&g.0).unwrap().packages["trail"].version.as_deref(), Some("1.2"));
    assert!(check_https("http://example.org/x.zip").is_err());
}

#[test]
fn check_https_compares_the_whole_host() {
    for bad in ["http://localhost.evil.com/x", "http://127.0.0.1.evil.com/x", "http://user@localhost/x", "ftp://example.org/x", "http://localhost@evil.com/x", "http://[::1].evil.com/x", "http://localhost:80@evil.com/x", "http://127.0.0.1:1@evil.com/x", "http://[::1]:1@evil.com/x"] {
        assert!(check_https(bad).is_err(), "{bad}");
    }
    for ok in ["https://example.org/x", "http://localhost:8080/x", "http://127.0.0.1/x", "http://[::1]:9/x", "http://localhost"] {
        assert!(check_https(ok).is_ok(), "{ok}");
    }
}

#[test]
fn a_github_release_gives_its_gay_file() {
    let src = TempDir::new().unwrap();
    let d = pkg_dir(&src.0, "trail", "1.2");
    let out = src.0.join("trail-1.2.gay");
    run(args(&["pack", d.to_str().unwrap(), "--out", out.to_str().unwrap()])).unwrap();
    let gay = fs::read(&out).unwrap();
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", server.local_addr().unwrap().port());
    let release = serde_json::json!({"tag_name": "v1.2", "assets": [
        {"name": "notes.txt", "browser_download_url": format!("{base}/dl/notes.txt")},
        {"name": "trail-1.2.gay", "browser_download_url": format!("{base}/dl/trail-1.2.gay")}]})
    .to_string();
    let t = std::thread::spawn(move || {
        for _ in 0..3 {
            let (mut s, _) = server.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = std::io::Read::read(&mut s, &mut buf).unwrap();
            let head = String::from_utf8_lossy(&buf[..n]).to_string();
            let (status, body) = if head.starts_with("GET /repos/someone/trail/releases/tags/v1.2 ") {
                ("200 OK", release.clone().into_bytes())
            } else if head.starts_with("GET /dl/trail-1.2.gay ") {
                ("200 OK", gay.clone())
            } else {
                ("404 Not Found", b"{}".to_vec())
            };
            write!(s, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
            s.write_all(&body).unwrap();
        }
    });
    crate::did::set_test_github_api(Some(base.clone()));
    let g = game();
    let gs = g.0.to_str().unwrap();
    run(args(&["add", gs, "github:someone/trail@v1.2"])).unwrap();
    let e = read_lock(&g.0).unwrap().packages["trail"].clone();
    assert_eq!((e.source.as_str(), e.version.as_deref()), ("github:someone/trail@v1.2", Some("1.2")));
    assert_eq!(e.resolved, format!("{base}/dl/trail-1.2.gay"));
    let e = run(args(&["add", gs, "github:someone/trail@v9", "--force"])).unwrap_err();
    assert!(e.to_string().contains("has no release v9"), "{e}");
    crate::did::set_test_github_api(None);
    t.join().unwrap();
    assert!(g.0.join("plugins/trail/05-trail.ys").is_file());
}

#[test]
fn a_packed_gay_file_installs_with_the_same_hash() {
    let src = TempDir::new().unwrap();
    let d = pkg_dir(&src.0, "trail", "1.0");
    let out = src.0.join("trail-1.0.gay");
    run(args(&["pack", d.to_str().unwrap(), "--out", out.to_str().unwrap()])).unwrap();
    let g = game();
    let gs = g.0.to_str().unwrap();
    run(args(&["add", gs, out.to_str().unwrap()])).unwrap();
    let lock = read_lock(&g.0).unwrap();
    let e = &lock.packages["trail"];
    assert_eq!(e.hash, package::tree_hash(&read_tree(&d).unwrap()));
    assert!(e.source.ends_with("trail-1.0.gay"), "{}", e.source);
    // Packing twice gives the same bytes.
    let first = fs::read(&out).unwrap();
    run(args(&["pack", d.to_str().unwrap(), "--out", out.to_str().unwrap()])).unwrap();
    assert_eq!(fs::read(&out).unwrap(), first);
}

/// The entries of a zip: path, compression and bytes.
fn zip_entries(bytes: &[u8]) -> Vec<(String, zip::CompressionMethod, Vec<u8>)> {
    use std::io::Read;
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    (0..z.len())
        .map(|i| {
            let mut f = z.by_index(i).unwrap();
            let mut b = Vec::new();
            f.read_to_end(&mut b).unwrap();
            (f.name().unwrap().to_string(), f.compression(), b)
        })
        .collect()
}

/// A zip of `entries` under the comment `comment`.
fn zip_with(entries: &[(String, zip::CompressionMethod, Vec<u8>)], comment: &str) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    z.set_comment(comment).unwrap();
    for (p, _, b) in entries {
        z.start_file(p.as_str(), zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(b).unwrap();
    }
    z.finish().unwrap().into_inner()
}

#[test]
fn a_gay_file_has_an_index_a_comment_and_stored_media() {
    let src = TempDir::new().unwrap();
    let d = pkg_dir(&src.0, "trail", "1.0");
    fs::create_dir_all(d.join("assets")).unwrap();
    fs::write(d.join("assets/dot.png"), b"\x89PNG not really").unwrap();
    // A stale index in the folder is replaced, not packed.
    fs::create_dir_all(d.join(".gay")).unwrap();
    fs::write(d.join(".gay/index.yaml"), "format: 1\nhash: sha256-old\n").unwrap();
    let out = src.0.join("trail-1.0.gay");
    run(args(&["pack", d.to_str().unwrap(), "--out", out.to_str().unwrap()])).unwrap();
    let bytes = fs::read(&out).unwrap();
    assert_eq!(gay_formats::load_archive::zip_comment(&bytes).as_deref(), Some(package::GAY_COMMENT));
    let entries = zip_entries(&bytes);
    let names: Vec<&str> = entries.iter().map(|e| e.0.as_str()).collect();
    assert_eq!(names, ["trail-1.0/.gay/index.yaml", "trail-1.0/05-trail.ys", "trail-1.0/assets/dot.png", "trail-1.0/plugin.yaml"]);
    assert_eq!(entries[2].1, zip::CompressionMethod::Stored);
    assert_eq!(entries[1].1, zip::CompressionMethod::Deflated);
    let index = String::from_utf8(entries[0].2.clone()).unwrap();
    let (files, _) = package::split_meta(read_tree(&d).unwrap());
    let hash = package::tree_hash(&files);
    assert!(index.contains("\nformat: 1\n") && index.contains(&hash) && index.contains("path: assets/dot.png"), "{index}");
    assert!(index.contains(&package::sha256_hex(b"\x89PNG not really")), "{index}");
    // Installed without the .gay folder, with the same hash as the folder.
    let g = game();
    let gs = g.0.to_str().unwrap();
    run(args(&["add", gs, out.to_str().unwrap()])).unwrap();
    assert!(!g.0.join("plugins/trail/.gay").exists());
    assert_eq!(read_lock(&g.0).unwrap().packages["trail"].hash, hash);
    run(args(&["verify", gs])).unwrap();
    run(args(&["show", out.to_str().unwrap()])).unwrap();
    run(args(&["show", d.to_str().unwrap()])).unwrap();
    // A file changed after packing is caught and named.
    let mut bad = entries.clone();
    bad[1].2 = b"!ys-0\ndefn evil(): 1\n".to_vec();
    let tampered = src.0.join("tampered.gay");
    fs::write(&tampered, zip_with(&bad, package::GAY_COMMENT)).unwrap();
    let e = run(args(&["add", gs, tampered.to_str().unwrap(), "--force"])).unwrap_err().to_string();
    assert!(e.contains("05-trail.ys changed") && e.contains("damaged or edited"), "{e}");
    // A .gay from a newer engine says so.
    let newer = src.0.join("newer.gay");
    fs::write(&newer, zip_with(&entries, "gay-package 2")).unwrap();
    let e = run(args(&["show", newer.to_str().unwrap()])).unwrap_err().to_string();
    assert!(e.contains("format 2") && e.contains("newer GAY Engine"), "{e}");
}

#[test]
fn the_index_yaml_puts_the_hash_before_the_files() {
    let files: Files = vec![("b.png".into(), b"bb".to_vec()), ("a.ys".into(), b"a".to_vec())];
    let text = index_yaml(&package::index("t", Some("1.0"), Some("ys"), &files));
    assert!(text.starts_with("name: t\nformat: 1\nhash: ") && text.contains("\nfiles:\n- "), "{text}");
    package::check_index(text.as_bytes(), &files).unwrap();
    let empty = index_yaml(&package::index("e", None, None, &[]));
    assert!(empty.ends_with("files: []\n"), "{empty}");
    package::check_index(empty.as_bytes(), &[]).unwrap();
}

/// A `kind: wasm` package needs its module; with it, it installs as
/// any other, the .wasm file and all.
#[test]
fn a_wasm_package_ships_its_module() {
    let src = TempDir::new().unwrap();
    let d = pkg_dir(&src.0, "calc", "1.0");
    fs::write(d.join("plugin.yaml"), "name: calc\nversion: \"1.0\"\nkind: wasm\nfunctions: [add]\n").unwrap();
    let g = game();
    let gs = g.0.to_str().unwrap();
    let e = run(args(&["add", gs, d.to_str().unwrap()])).unwrap_err().to_string();
    assert!(e.contains("no calc.wasm"), "{e}");
    fs::write(d.join("calc.wasm"), b"\0asm\x01\0\0\0").unwrap();
    run(args(&["add", gs, d.to_str().unwrap()])).unwrap();
    assert_eq!(fs::read(g.0.join("plugins/calc/calc.wasm")).unwrap(), b"\0asm\x01\0\0\0");
}

#[test]
fn an_asset_pack_with_code_is_refused() {
    let src = TempDir::new().unwrap();
    let d = pkg_dir(&src.0, "ui", "1.0");
    fs::write(d.join("plugin.yaml"), "name: ui\nversion: \"1.0\"\nkind: assets\n").unwrap();
    let g = game();
    let gs = g.0.to_str().unwrap();
    for cmd in [vec!["add", gs, d.to_str().unwrap()], vec!["pack", d.to_str().unwrap()], vec!["show", d.to_str().unwrap()]] {
        let e = run(args(&cmd)).unwrap_err().to_string();
        assert!(e.contains("kind: assets") && e.contains("05-ui.ys"), "{e}");
    }
    assert!(!g.0.join("plugins/ui").exists());
    fs::remove_file(d.join("05-ui.ys")).unwrap();
    fs::create_dir_all(d.join("assets")).unwrap();
    fs::write(d.join("assets/b.png"), b"x").unwrap();
    run(args(&["add", gs, d.to_str().unwrap()])).unwrap();
    assert_eq!(read_lock(&g.0).unwrap().packages["ui"].version.as_deref(), Some("1.0"));
}

#[test]
fn verify_warns_about_internal_files_the_game_uses() {
    let g = game();
    fs::create_dir_all(g.0.join("plugins/ui")).unwrap();
    fs::create_dir_all(g.0.join("prefabs")).unwrap();
    fs::write(g.0.join("plugins/ui/plugin.yaml"), "kind: assets\nexports: [buttons/**]\nrenamed: {blue: buttons/blue}\n").unwrap();
    fs::write(g.0.join("prefabs/a.yaml"), "sprite: pack://ui/secret\nicon: pack://ui/buttons/blue\nold: pack://ui/blue\n").unwrap();
    let w = internal_uses(&g.0);
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(w[0].starts_with("prefabs/a.yaml: pack://ui/secret is internal"), "{w:?}");
}

#[test]
fn update_fix_addresses_rewrites_moved_files() {
    let src = TempDir::new().unwrap();
    let d = src.0.join("ui");
    fs::create_dir_all(d.join("assets/buttons")).unwrap();
    fs::write(d.join("plugin.yaml"), "name: ui\nversion: \"1.0\"\nkind: assets\n").unwrap();
    fs::write(d.join("assets/buttons/blue.png"), b"x").unwrap();
    let g = game();
    let gs = g.0.to_str().unwrap();
    run(args(&["add", gs, d.to_str().unwrap()])).unwrap();
    fs::create_dir_all(g.0.join("prefabs")).unwrap();
    fs::write(g.0.join("prefabs/a.yaml"), "sprite: pack://ui/blue\nicon: pack://ui/bluer\n").unwrap();
    let main = "!ys-0\ndefn config()::\n  assets:\n    override:\n      pack://ui/blue.png: mine\n";
    fs::write(g.0.join("main.ys"), main).unwrap();
    // 1.1 moves blue under buttons/.
    fs::write(d.join("plugin.yaml"), "name: ui\nversion: \"1.1\"\nkind: assets\nrenamed: {blue: buttons/blue}\n").unwrap();
    run(args(&["update", gs])).unwrap();
    assert!(fs::read_to_string(g.0.join("prefabs/a.yaml")).unwrap().contains("pack://ui/blue\n"), "plain update leaves the game alone");
    run(args(&["update", gs, "ui", "--fix-addresses"])).unwrap();
    assert_eq!(fs::read_to_string(g.0.join("prefabs/a.yaml")).unwrap(), "sprite: pack://ui/buttons/blue\nicon: pack://ui/bluer\n");
    assert_eq!(fs::read_to_string(g.0.join("main.ys")).unwrap(), main.replace("ui/blue.png", "ui/buttons/blue.png"));
    // Nothing left to move: the files stay as they are.
    run(args(&["update", gs, "--fix-addresses"])).unwrap();
    assert!(fs::read_to_string(g.0.join("prefabs/a.yaml")).unwrap().contains("pack://ui/buttons/blue"));
    // A link to a file outside the game is left alone.
    #[cfg(unix)]
    {
        let outside = src.0.join("shared.yaml");
        fs::write(&outside, "sprite: pack://ui/blue\n").unwrap();
        std::os::unix::fs::symlink(&outside, g.0.join("prefabs/b.yaml")).unwrap();
        run(args(&["update", gs, "--fix-addresses"])).unwrap();
        assert_eq!(fs::read_to_string(&outside).unwrap(), "sprite: pack://ui/blue\n");
    }
}

#[test]
fn the_browser_hashes_the_same_text_for_the_lock_id() {
    let lock = package::parse_lock("packages: {ui: {source: a, hash: sha256-u}, sfx: {source: b, hash: sha256-s}}").unwrap();
    let text = gay_formats::netcode::packs_text(lock.packages.iter().map(|(n, e)| (n.as_str(), e.hash.as_str())));
    assert_eq!(text, "sfx sha256-s\nui sha256-u\n");
    assert_eq!(lock.id().unwrap(), package::sha256_hex(text.as_bytes())[..16]);
    assert_eq!(lock.id().unwrap(), "3e684cd5f77a5727", "web/net.test.mjs checks the same id");
}

#[test]
fn relative_paths() {
    assert_eq!(relative(Path::new("/a/b/game"), Path::new("/a/shared/t")), "../../shared/t");
    assert_eq!(relative(Path::new("/a/game"), Path::new("/a/game/x")), "x");
}

/// A plugin folder with a plugin.yaml carrying `more` (requires, ...).
pub(super) fn pkg_with(root: &Path, name: &str, version: &str, more: &str) -> PathBuf {
    let d = root.join(format!("{name}-{version}"));
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("plugin.yaml"), format!("name: {name}\nid: example.org/{name}\nversion: \"{version}\"\ndescription: {name} things\n{more}")).unwrap();
    fs::write(d.join(format!("05-{name}.ys")), format!("!ys-0\ndefn {name}-v(): \"{version}\"\n")).unwrap();
    d
}

pub(super) fn publish(reg: &Path, dir: &Path) -> Result<()> {
    run(args(&["publish", dir.to_str().unwrap(), "--registry", reg.to_str().unwrap()]))
}

#[test]
fn a_folder_registry_publishes_adds_by_range_and_updates() {
    signing();
    let src = TempDir::new().unwrap();
    let reg = TempDir::new().unwrap();
    for (n, v, more) in [("geom", "1.0.0", ""), ("geom", "1.3.0", ""), ("trail", "1.0.0", ""), ("trail", "1.2.0", "requires: [{name: example.org/geom, version: \"1.1\"}]\n"), ("trail", "2.0.0", "")] {
        publish(&reg.0, &pkg_with(&src.0, n, v, more)).unwrap();
    }
    // A version is published once, and only a whole one.
    let e = publish(&reg.0, &src.0.join("trail-1.2.0")).unwrap_err().to_string();
    assert!(e.contains("already"), "{e}");
    let e = publish(&reg.0, &pkg_with(&src.0, "ruler", "1.2", "")).unwrap_err().to_string();
    assert!(e.contains("major.minor.patch"), "{e}");
    // Only by its full id, and so signed.
    let anon = pkg_with(&src.0, "anon", "1.0.0", "");
    fs::write(anon.join("plugin.yaml"), "name: anon\nversion: \"1.0.0\"\n").unwrap();
    let e = publish(&reg.0, &anon).unwrap_err().to_string();
    assert!(e.contains("needs id:"), "{e}");
    // Its public names take its prefix.
    let loose = pkg_with(&src.0, "loose", "1.0.0", "");
    fs::write(loose.join("06-more.ys"), "!ys-0\ndefn loose/ok(): 1\ndefn- helper(): 2\ndefn stray(): 3\n").unwrap();
    let e = publish(&reg.0, &loose).unwrap_err().to_string();
    assert!(e.contains("06-more.ys:4: stray is public") && e.contains("loose/"), "{e}");
    let found = crate::registry::search(&crate::registry::Reg::parse(reg.0.to_str().unwrap()).unwrap(), "TRAIL").unwrap();
    assert_eq!(found, vec![("example.org/trail".to_string(), "2.0.0".to_string(), "trail things".to_string())]);
    assert_eq!(list_of(&reg.0).iter().map(|p| (p.name.as_str(), p.version.to_string())).collect::<Vec<_>>(), [("example.org/geom", "1.3.0".into()), ("example.org/trail", "2.0.0".into())]);

    // ^1 takes the newest 1.x, and what it requires comes along.
    let g = game();
    let gs = g.0.to_str().unwrap();
    fs::write(g.0.join("plugins.yaml"), format!("registry: {}\n", reg.0.display())).unwrap();
    assert!(run(args(&["add", gs, "reg:trail@^1"])).unwrap_err().to_string().contains("reg:<owner>/<name>"));
    run(args(&["add", gs, "reg:example.org/trail@^1"])).unwrap();
    let lock = read_lock(&g.0).unwrap();
    let (t, geom) = (&lock.packages["trail"], &lock.packages["geom"]);
    assert_eq!((t.source.as_str(), t.version.as_deref()), ("reg:example.org/trail@^1", Some("1.2.0")));
    assert!(t.resolved.ends_with("files/example.org/trail/1.2.0.gay"), "{}", t.resolved);
    assert_eq!(t.extra["registry"], reg.0.to_str().unwrap());
    assert_eq!(t.extra["owner"], "did:web:example.org");
    assert!(t.purl.as_deref().unwrap().starts_with("pkg:gay/example.org/trail@1.2.0?did=did:web:example.org&repository_url="), "{:?}", t.purl);
    assert_eq!((geom.source.as_str(), geom.version.as_deref()), ("reg:example.org/geom@>=1.1", Some("1.3.0")));
    run(args(&["verify", gs])).unwrap();
    // install needs only the lock's resolved files.
    fs::remove_dir_all(g.0.join("plugins")).unwrap();
    run(args(&["install", gs])).unwrap();
    run(args(&["verify", gs])).unwrap();

    // update takes a newer version in the range, and skips a yanked one.
    publish(&reg.0, &pkg_with(&src.0, "trail", "1.4.0", "")).unwrap();
    publish(&reg.0, &pkg_with(&src.0, "trail", "1.5.0", "")).unwrap();
    let r = reg.0.to_str().unwrap();
    run(args(&["yank", "example.org/trail@1.4.0", "--registry", r])).unwrap();
    run(args(&["yank", "example.org/trail@1.4.0", "--undo", "--registry", r])).unwrap();
    run(args(&["yank", "example.org/trail@1.5.0", "--registry", r])).unwrap();
    assert!(run(args(&["yank", "example.org/trail@9.9.9", "--registry", r])).is_err());
    run(args(&["update", gs, "trail"])).unwrap();
    assert_eq!(read_lock(&g.0).unwrap().packages["trail"].version.as_deref(), Some("1.4.0"));
    run(args(&["update", gs])).unwrap();

    // A file that isn't what the index lists is refused.
    fs::copy(reg.0.join("files/example.org/trail/1.0.0.gay"), reg.0.join("files/example.org/trail/1.4.0.gay")).unwrap();
    let g2 = game();
    let e = run(args(&["add", g2.0.to_str().unwrap(), "reg:example.org/trail@~1.4", "--registry", reg.0.to_str().unwrap()])).unwrap_err().to_string();
    assert!(e.contains("changed after it was published"), "{e}");
    assert!(!g2.0.join("plugins/trail").exists());
    let e = run(args(&["add", g2.0.to_str().unwrap(), "reg:example.org/trail@^3", "--registry", reg.0.to_str().unwrap()])).unwrap_err().to_string();
    assert!(e.contains("no version of example.org/trail fits") && e.contains("1.4.0") && !e.contains("1.5.0"), "{e}");
    let e = run(args(&["add", g2.0.to_str().unwrap(), "reg:example.org/nope"])).unwrap_err().to_string();
    assert!(e.contains("which registry") || e.contains("no such package"), "{e}");
}

/// A registry over HTTP on this machine: answers GETs from `files`
/// (path -> body) and keeps each PUT's head and body.
type Puts = std::thread::JoinHandle<Vec<(String, Vec<u8>)>>;

fn http_registry(files: Vec<(String, Vec<u8>)>, n: usize) -> (String, Puts) {
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", server.local_addr().unwrap().port());
    let t = std::thread::spawn(move || {
        let mut puts = Vec::new();
        for _ in 0..n {
            let (mut s, _) = server.accept().unwrap();
            let mut req = Vec::new();
            let mut buf = [0u8; 65536];
            let head_end = loop {
                let k = std::io::Read::read(&mut s, &mut buf).unwrap();
                req.extend_from_slice(&buf[..k]);
                if let Some(i) = req.windows(4).position(|w| w == b"\r\n\r\n") {
                    break i + 4;
                }
            };
            let head = String::from_utf8_lossy(&req[..head_end]).to_string();
            let len: usize = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap())).unwrap_or(0);
            while req.len() < head_end + len {
                let k = std::io::Read::read(&mut s, &mut buf).unwrap();
                req.extend_from_slice(&buf[..k]);
            }
            let path = head.split(' ').nth(1).unwrap_or("").to_string();
            let (status, body) = if head.starts_with("PUT ") {
                puts.push((head.clone(), req[head_end..].to_vec()));
                (201, br#"{"ok":true}"#.to_vec())
            } else {
                match files.iter().find(|(p, _)| *p == path) {
                    Some((_, b)) => (200, b.clone()),
                    None => (404, br#"{"error":"not here"}"#.to_vec()),
                }
            };
            write!(s, "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
            s.write_all(&body).unwrap();
        }
        puts
    });
    (base, t)
}

/// The signing key every test signs with, and a DID server for all of
/// them (set up once: GAY_SIGNING_KEY and GAY_DID_WEB never change
/// after). `<domain>/did.json` gives that key, except for
/// `wrongkey.example`, whose document names another key.
pub fn signing() -> [u8; 32] {
    use base64::Engine as _;
    static SET: std::sync::Once = std::sync::Once::new();
    const SEED: [u8; 32] = [7u8; 32];
    SET.call_once(|| {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}", server.local_addr().unwrap().port());
        std::thread::spawn(move || {
            for s in server.incoming() {
                let Ok(mut s) = s else { continue };
                let mut req = Vec::new();
                let mut buf = [0u8; 4096];
                while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                    match std::io::Read::read(&mut s, &mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(k) => req.extend_from_slice(&buf[..k]),
                    }
                }
                let head = String::from_utf8_lossy(&req).to_string();
                let path = head.split(' ').nth(1).unwrap_or("");
                let domain = path.trim_start_matches('/').strip_suffix("/did.json").unwrap_or("");
                let pk = if domain == "wrongkey.example" { [9u8; 32] } else { ed25519_dalek::SigningKey::from_bytes(&SEED).verifying_key().to_bytes() };
                let body = package::did_document(domain, &pk).to_string();
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        crate::did::set_test_signing(
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(SEED),
            base,
        );
    });
    ed25519_dalek::SigningKey::from_bytes(&SEED).verifying_key().to_bytes()
}

#[test]
fn a_signed_package_names_its_owner_and_a_bad_signature_is_refused() {
    let pk = signing();
    let src = TempDir::new().unwrap();
    let d = src.0.join("trail");
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("05-trail.ys"), "!ys-0\ndefn trail-v(): 1\n").unwrap();
    fs::write(d.join("plugin.yaml"), "name: trail\nversion: \"1.0\"\n").unwrap();
    let out = src.0.join("trail.gay");
    let pack = |sign: bool| {
        let mut a = vec!["pack", d.to_str().unwrap(), "--out", out.to_str().unwrap()];
        if sign {
            a.push("--sign");
        }
        run(args(&a))
    };
    // Signing needs an id: that names the owner.
    assert!(pack(true).unwrap_err().to_string().contains("id: <domain>/trail"));
    fs::write(d.join("plugin.yaml"), "name: trail\nid: example.org/trail\nversion: \"1.0\"\n").unwrap();
    pack(true).unwrap();
    let signed = fs::read(&out).unwrap();
    assert!(zip_entries(&signed).iter().any(|(p, _, _)| p == &format!("trail-1.0/{}", package::SIGNATURE)));
    // Added: the lock names the owner and the key.
    let g = game();
    let gs = g.0.to_str().unwrap().to_string();
    run(args(&["add", &gs, out.to_str().unwrap()])).unwrap();
    let e = &read_lock(&g.0).unwrap().packages["trail"];
    assert_eq!(e.extra.get("owner").and_then(Value::as_str), Some("did:web:example.org"));
    assert_eq!(e.extra.get("key").and_then(Value::as_str), Some(package::multibase_key(&pk).as_str()));
    // The owner's domain serving another key: refused.
    let g2 = game();
    fs::write(d.join("plugin.yaml"), "name: trail\nid: wrongkey.example/trail\nversion: \"1.0\"\n").unwrap();
    pack(true).unwrap();
    let err = run(args(&["add", g2.0.to_str().unwrap(), out.to_str().unwrap()])).unwrap_err().to_string();
    assert!(err.contains("signature"), "{err}");
    assert!(!g2.0.join("plugins/trail").exists());
    fs::write(d.join("plugin.yaml"), "name: trail\nid: example.org/trail\nversion: \"1.0\"\n").unwrap();
    // A file changed after signing (the old signature in a new pack): refused.
    fs::write(d.join("05-trail.ys"), "!ys-0\ndefn trail-v(): 2\n").unwrap();
    pack(false).unwrap();
    fs::write(d.join("05-trail.ys"), "!ys-0\ndefn trail-v(): 1\n").unwrap();
    let mut entries = zip_entries(&fs::read(&out).unwrap());
    entries.extend(zip_entries(&signed).into_iter().filter(|(p, _, _)| p.ends_with(package::SIGNATURE)));
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let bad = src.0.join("bad.gay");
    fs::write(&bad, zip_with(&entries, package::GAY_COMMENT)).unwrap();
    let err = run(args(&["add", g2.0.to_str().unwrap(), bad.to_str().unwrap()])).unwrap_err().to_string();
    assert!(err.contains("signature"), "{err}");
    // A next version that isn't signed doesn't replace the signed one.
    fs::write(d.join("plugin.yaml"), "name: trail\nid: example.org/trail\nversion: \"1.1\"\n").unwrap();
    pack(false).unwrap();
    let err = run(args(&["update", &gs])).unwrap_err().to_string();
    assert!(err.contains("isn't signed"), "{err}");
    assert_eq!(read_lock(&g.0).unwrap().packages["trail"].version.as_deref(), Some("1.0"));
    // Signed again by the same owner: it updates.
    pack(true).unwrap();
    run(args(&["update", &gs])).unwrap();
    let e = &read_lock(&g.0).unwrap().packages["trail"];
    assert_eq!((e.version.as_deref(), e.extra.get("owner").and_then(Value::as_str)), (Some("1.1"), Some("did:web:example.org")));
}

fn list_of(reg: &Path) -> Vec<package::Listed> {
    let gay_formats::load::Json(v) = load::<gay_formats::load::Json>(&fs::read(reg.join("index.json")).unwrap()).unwrap();
    package::reg_list_from(&v).unwrap()
}

#[test]
fn a_static_registry_lists_what_its_plugins_open_and_is_searched_by_it() {
    signing();
    let src = TempDir::new().unwrap();
    let reg = TempDir::new().unwrap();
    let r = reg.0.to_str().unwrap();
    publish(&reg.0, &pkg_with(&src.0, "maps", "1.0.0", "opens: [.ldtk]\n")).unwrap();
    publish(&reg.0, &pkg_with(&src.0, "maps", "1.1.0", "opens: [.ldtk, .ldtkl]\n")).unwrap();
    publish(&reg.0, &pkg_with(&src.0, "geom", "1.0.0", "")).unwrap();
    let opens = |reg: &Path| list_of(reg).into_iter().map(|p| (p.name, p.version.to_string(), p.opens)).collect::<Vec<_>>();
    let geom = ("example.org/geom".to_string(), "1.0.0".to_string(), vec![]);
    assert_eq!(opens(&reg.0), [geom.clone(), ("example.org/maps".into(), "1.1.0".into(), vec![".ldtk".into(), ".ldtkl".into()])]);
    // A yanked version leaves the list, and a lost list is written again.
    run(args(&["yank", "example.org/maps@1.1.0", "--registry", r])).unwrap();
    let after = [geom, ("example.org/maps".into(), "1.0.0".into(), vec![".ldtk".into()])];
    assert_eq!(opens(&reg.0), after);
    fs::remove_file(reg.0.join("index.json")).unwrap();
    run(args(&["index", r])).unwrap();
    assert_eq!(opens(&reg.0), after);
    assert!(run(args(&["index", src.0.to_str().unwrap()])).unwrap_err().to_string().contains("not a registry"));
    // A host with files only has no search.
    let (base, t) = http_registry(vec![("/index.json".to_string(), fs::read(reg.0.join("index.json")).unwrap())], 2);
    let found = crate::registry::search(&crate::registry::Reg::parse(&base).unwrap(), "MAPS").unwrap();
    assert_eq!(found, [("example.org/maps".to_string(), "1.0.0".to_string(), "maps things".to_string())]);
    t.join().unwrap();
    // The ends of names only.
    let e = format!("{:#}", publish(&reg.0, &pkg_with(&src.0, "bad", "1.0.0", "opens: [ldtk]\n")).unwrap_err());
    assert!(e.contains("opens should list"), "{e}");
}

#[test]
fn an_http_registry_serves_index_files_and_search_and_takes_publishes() {
    signing();
    let src = TempDir::new().unwrap();
    let p = pack_bytes_for_registry(&pkg_with(&src.0, "trail", "1.0.0", ""), no_check).unwrap();
    let index = serde_json::json!({"name": "example.org/trail", "versions": [{"version": "1.0.0", "file": "files/example.org/trail/1.0.0.gay", "hash": p.hash}]});
    let search = serde_json::json!({"packages": [{"name": "example.org/trail", "version": "1.0.0", "description": "trail things"}]});
    let files = vec![
        ("/index/example.org/trail.json".to_string(), index.to_string().into_bytes()),
        ("/files/example.org/trail/1.0.0.gay".to_string(), p.bytes.clone()),
        ("/search?q=trail%20things".to_string(), search.to_string().into_bytes()),
    ];
    let (base, t) = http_registry(files, 5);
    let reg = crate::registry::Reg::parse(&base).unwrap();
    let g = game();
    run(args(&["add", g.0.to_str().unwrap(), "reg:example.org/trail", "--registry", &base])).unwrap();
    let e = &read_lock(&g.0).unwrap().packages["trail"];
    assert_eq!((e.resolved.clone(), e.hash.clone()), (format!("{base}/files/example.org/trail/1.0.0.gay"), p.hash.clone()));
    assert_eq!(crate::registry::search(&reg, "trail things").unwrap()[0].0, "example.org/trail");
    let e = crate::registry::index(&reg, "example.org/nope").unwrap_err().to_string();
    assert!(e.contains("no such package"), "{e}");
    let said = crate::registry::publish(&reg, &p, Some("tok-123")).unwrap();
    assert!(said.contains("published example.org/trail 1.0.0"), "{said}");
    let puts = t.join().unwrap();
    let (head, body) = &puts[0];
    assert!(head.starts_with("PUT /packages/example.org/trail "), "{head}");
    let h = head.to_ascii_lowercase();
    assert!(h.contains("authorization: bearer tok-123") && h.contains("x-gay-version: 1.0.0") && h.contains(&format!("x-gay-hash: {}", p.hash.to_ascii_lowercase())), "{head}");
    assert_eq!(*body, p.bytes);
    assert!(crate::registry::Reg::parse("http://example.org").is_err(), "http only to this machine");
}
