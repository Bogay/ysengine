//! Property tests: a game can't reach past what it was given. Any path a
//! game sends to `fs` (plain or `user://`) stays in its folder, symlinks and
//! all, and any url an `http` effect gets past the allow-list goes to a host
//! on the list, as the HTTP client itself reads the url.

use gay_core::files::{Access, Files};
use gay_core::fs_check::parse_path;
use proptest::prelude::*;
use serde_json::{json, Value};
use std::path::{Component, Path, PathBuf};

/// Path pieces that have broken path checks elsewhere: dots, separators of
/// every OS, drive letters, NULs, encodings, unicode and long names.
fn piece() -> impl Strategy<Value = String> {
    prop_oneof![
        Just("..".to_string()),
        Just(".".to_string()),
        Just("".to_string()),
        Just("/".to_string()),
        Just("\\".to_string()),
        Just("C:".to_string()),
        Just("c:x".to_string()),
        Just("\0".to_string()),
        Just("%2e%2e".to_string()),
        Just("~".to_string()),
        Just("user://".to_string()),
        Just("out".to_string()),
        Just("link".to_string()),
        Just("gone".to_string()),
        Just("gonedir".to_string()),
        Just("up".to_string()),
        Just("file".to_string()),
        Just("secret.txt".to_string()),
        Just("a".to_string()),
        Just("ü".to_string()),
        Just("\u{2025}".to_string()), // two-dot leader
        Just(".. ".to_string()),
        Just("...".to_string()),
        "[a-z.]{1,4}",
    ]
}

fn path() -> impl Strategy<Value = String> {
    prop::collection::vec((piece(), prop::bool::weighted(0.6)), 0..7)
        .prop_map(|v| v.into_iter().map(|(p, slash)| if slash { p + "/" } else { p }).collect())
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("gay-engine-sandbox-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Every file under `dir` with its bytes, sorted (not following symlinks).
fn snapshot(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let t = e.file_type().unwrap();
            if t.is_dir() {
                todo.push(e.path());
            } else if t.is_file() {
                out.push((e.path(), std::fs::read(e.path()).unwrap()));
            }
        }
    }
    out.sort();
    out
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(3000))]

    /// parse_path keeps only plain names: joined to a root, the result is
    /// inside it, by std's own reading of the path, on this OS and as text.
    #[test]
    fn a_checked_path_stays_under_its_root(p in path()) {
        if let Ok(parts) = parse_path(&p) {
            let root = Path::new("/game/root");
            let full = parts.iter().fold(root.to_path_buf(), |acc, s| acc.join(s));
            prop_assert!(full.starts_with(root));
            prop_assert!(full.components().skip(root.components().count()).all(|c| matches!(c, Component::Normal(_))), "{p:?}");
            prop_assert!(parts.iter().all(|s| !s.is_empty() && *s != "." && *s != ".." && !s.contains(['/', '\\', '\0'])), "{p:?}");
        }
    }
}

proptest! {
    // Each case runs real file operations in a temp folder.
    #![proptest_config(ProptestConfig::with_cases(400))]

    /// Any run of fs requests, with any paths, under a game folder that has
    /// a symlink leading out: nothing outside the game and user folders
    /// changes, and the secret beside them never shows in an answer.
    #[test]
    fn fs_requests_stay_in_their_folders(reqs in prop::collection::vec((0..8usize, path(), path()), 1..8)) {
        let base = tmp("fs");
        let (game, user, outside) = (base.join("game"), base.join("user"), base.join("outside"));
        for d in [&game, &user, &outside] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(outside.join("secret.txt"), "SECRET-BYTES").unwrap();
        std::fs::write(base.join("secret.txt"), "SECRET-BYTES").unwrap();
        std::fs::write(game.join("a"), "game file").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, game.join("link")).unwrap();
            std::os::unix::fs::symlink(&outside, game.join("out")).unwrap();
            // A link to the folder above, to a file outside, and dangling
            // links whose target outside doesn't exist yet: a write through
            // one would create it.
            std::os::unix::fs::symlink(&base, game.join("up")).unwrap();
            std::os::unix::fs::symlink(outside.join("secret.txt"), game.join("file")).unwrap();
            std::os::unix::fs::symlink(outside.join("new.txt"), game.join("gone")).unwrap();
            std::os::unix::fs::symlink(outside.join("newdir"), game.join("gonedir")).unwrap();
        }
        let before = snapshot(&outside);
        let mut files = Files::new(&game, Access::Write).with_user(user.clone());
        // Op 7 writes bytes; the reads take turns to ask for text and bytes.
        let ops = ["read", "list", "write", "rename", "delete", "mkdir", "copy", "write"];
        let secret = gay_core::fs_check::base64(b"SECRET-BYTES");
        let requests: Vec<Value> = reqs
            .iter()
            .enumerate()
            .map(|(i, (op, p, to))| {
                let (key, content) = if *op == 7 { ("bytes", json!([0, 255])) } else { ("text", json!("x")) };
                json!({"fs": ops[*op], "id": i.to_string(), "path": p, "to": to, key: content, "as": (["text", "bytes"][i % 2])})
            })
            .collect();
        let answer = files.answer(&requests);
        let shown = answer.to_string();
        prop_assert!(!shown.contains("SECRET-BYTES") && !shown.contains(&secret), "{answer}");
        prop_assert_eq!(snapshot(&outside), before);
        prop_assert_eq!(std::fs::read(base.join("secret.txt")).unwrap(), b"SECRET-BYTES".to_vec());
        // Nothing new appears beside the two folders either.
        let mut top: Vec<String> = std::fs::read_dir(&base).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        top.sort();
        prop_assert_eq!(top, vec!["game", "outside", "secret.txt", "user"]);
        let _ = std::fs::remove_dir_all(&base);
    }
}

/// Url pieces that have fooled allow-lists: userinfo, look-alike hosts,
/// fragments and queries holding a host, backslashes, encoded and unicode
/// dots, ports, IPv6 and trailing dots.
fn url() -> impl Strategy<Value = String> {
    let scheme = prop_oneof![Just("http://"), Just("https://"), Just("HTTP://"), Just("http:"), Just("http:/"), Just("ftp://")];
    let part = prop_oneof![
        Just("api.example.com"),
        Just("API.Example.COM"),
        Just("evil.com"),
        Just("api.example.com.evil.com"),
        Just("evilapi.example.com"),
        Just("x.api.example.com"),
        Just("example.com"),
        Just("@"),
        Just(":"),
        Just(":443"),
        Just(":8080"),
        Just("#"),
        Just("?"),
        Just("/"),
        Just("\\"),
        Just("%2e"),
        Just("%40"),
        Just("。"),
        Just("."),
        Just("[::1]"),
        Just("127.0.0.1"),
        Just("0x7f.1"),
        Just("user:pw@"),
        Just(" "),
        Just("\t"),
    ];
    // Mostly a listed host first, so about half the urls get through and
    // the rest of the pieces try to lead them elsewhere.
    let host = prop_oneof![Just("api.example.com"), Just("a.cdn.example.com"), Just("localhost:8080"), Just("evil.com")];
    (scheme, host, prop::collection::vec(part, 0..5)).prop_map(|(s, h, v)| format!("{s}{h}{}", v.concat()))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(5000))]

    /// A url the http check lets through goes to a listed host: the host
    /// the HTTP client itself parses from the url it is handed (`ureq`'s
    /// `http::Uri`) is that host or a subdomain the list names, with an
    /// allowed port, and has no userinfo.
    #[test]
    fn an_allowed_url_goes_to_an_allowed_host(u in url()) {
        let allow = vec!["api.example.com".to_string(), "*.cdn.example.com".to_string(), "localhost:8080".to_string()];
        let e = json!({"http": "get", "id": "q", "url": u});
        if let Ok(req) = gay_http::check(&e, &allow) {
            let uri: ureq::http::Uri = req.url.parse().map_err(|e| TestCaseError::fail(format!("{u:?} -> {}: {e}", req.url)))?;
            let auth = uri.authority().map(|a| a.as_str().to_string()).unwrap_or_default();
            prop_assert!(!auth.contains('@'), "{u:?} -> {}", req.url);
            let host = uri.host().unwrap_or("").to_ascii_lowercase();
            let port = uri.port_u16().unwrap_or(if uri.scheme_str() == Some("https") { 443 } else { 80 });
            let ok = host == "api.example.com"
                || (host.ends_with(".cdn.example.com") && host.len() > ".cdn.example.com".len())
                || (host == "localhost" && port == 8080);
            prop_assert!(ok, "{u:?} -> {} reaches {host}:{port}", req.url);
        }
    }
}

#[test]
fn the_url_check_refuses_known_tricks() {
    // Known tricks, fixed: each must land on the side shown.
    let allow = vec!["api.example.com".to_string()];
    let check = |u: &str| gay_http::check(&json!({"http": "get", "url": u}), &allow).is_ok();
    assert!(check("http://api.example.com/x"));
    assert!(check("HTTP://API.Example.COM:443/#@evil.com"));
    assert!(!check("http://api.example.com@evil.com/"));
    assert!(!check("http://evil.com#@api.example.com"));
    assert!(!check("http://api.example.com.evil.com/"));
    assert!(!check("http://evil.com\\@api.example.com"));
}

#[test]
fn the_generators_reach_both_sides() {
    use proptest::strategy::ValueTree;
    let mut runner = proptest::test_runner::TestRunner::deterministic();
    let allow = vec!["api.example.com".to_string(), "*.cdn.example.com".to_string(), "localhost:8080".to_string()];
    let (mut urls_ok, mut paths_ok) = (0, 0);
    for _ in 0..2000 {
        let u = url().new_tree(&mut runner).unwrap().current();
        urls_ok += gay_http::check(&json!({"http": "get", "url": u}), &allow).is_ok() as usize;
        let p = path().new_tree(&mut runner).unwrap().current();
        paths_ok += parse_path(p.strip_prefix("user://").unwrap_or(&p)).is_ok() as usize;
    }
    // Both kinds of answer, often enough to matter.
    assert!((100..1900).contains(&urls_ok), "{urls_ok} of 2000 urls allowed");
    assert!((100..1900).contains(&paths_ok), "{paths_ok} of 2000 paths accepted");
}
