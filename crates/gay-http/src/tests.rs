use super::*;
use std::io::{Read, Write};
use std::net::TcpListener;

fn allow(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn ok(e: Value, list: &[&str]) -> Request {
    check(&e, &allow(list)).unwrap_or_else(|a| panic!("{e} refused: {a}"))
}

fn err(e: Value, list: &[&str]) -> String {
    match check(&e, &allow(list)) {
        Ok(r) => panic!("{e} allowed: {r:?}"),
        Err(a) => a["error"].as_str().unwrap().to_string(),
    }
}

#[test]
fn secrets_go_into_headers_only_as_the_request_leaves() {
    let a = allow(&["h.dev"]);
    let e = json!({"http": "get", "url": "https://h.dev/", "headers": {"Authorization": {"secret": "github"}, "X-A": "1"}});
    let mut r = check(&e, &a).unwrap();
    assert_eq!(r.headers, vec![("X-A".into(), "1".into())]);
    assert_eq!(r.secrets, vec![("Authorization".into(), "github".into())]);
    let mut none = r.clone();
    let missing = fill_secrets(&mut none, &|_| None).unwrap_err();
    assert!(missing["error"].as_str().unwrap().contains("no secret named \"github\""), "{missing}");
    fill_secrets(&mut r, &|n| (n == "github").then(|| "Bearer ghp_x".into())).unwrap();
    assert!(r.secrets.is_empty());
    assert!(r.headers.contains(&("Authorization".into(), "Bearer ghp_x".into())));
    assert!(err(json!({"http": "get", "url": "https://h.dev/", "headers": {"A": {"secret": "a b"}}}), &["h.dev"]).contains("name"));
    assert!(err(json!({"http": "get", "url": "https://h.dev/", "headers": {"A": {"secret": "a", "x": 1}}}), &["h.dev"]).contains("wants a string"));
    assert!(err(json!({"http": "get", "url": "https://h.dev/", "headers": {"Cookie": {"secret": "a"}}}), &["h.dev"]).contains("itself"));
}

#[test]
fn secret_effects() {
    let set = |v: Value| secret_effect(&json!({"secret": "set", "name": "github", "value": v}));
    assert_eq!(set(json!("ghp_x")), Ok(("github".into(), Change::Keep("ghp_x".into()))));
    assert_eq!(set(Value::Null), Ok(("github".into(), Change::Forget)));
    assert_eq!(set(json!("")), Ok(("github".into(), Change::Forget)));
    assert!(set(json!("a\nb")).unwrap_err().contains("line break"));
    assert!(set(json!(7)).unwrap_err().contains("string"));
    assert!(set(json!("x".repeat(MAX_SECRET + 1))).unwrap_err().contains("longer"));
    assert!(secret_effect(&json!({"secret": "get", "name": "github"})).unwrap_err().contains("unknown"));
    assert!(secret_effect(&json!({"secret": "set", "name": ""})).unwrap_err().contains("name"));
    assert_eq!(secret_effect(&json!({"secret": "make", "name": "key"})), Ok(("key".into(), Change::Make(vec![]))));
    assert!(secret_effect(&json!({"secret": "make"})).unwrap_err().contains("name"));
}

#[test]
fn a_secret_bound_to_hosts_goes_nowhere_else() {
    let bound = |hosts: &[&str]| Secret { value: "ghp_x".into(), hosts: allow(hosts) };
    let send = |url: &str, s: &Secret| {
        let mut r = ok(json!({"http": "get", "url": url, "headers": {"Authorization": {"secret": "github"}}}), &["*"]);
        fill_secrets(&mut r, &|_| Some(s.clone())).map(|()| r.headers).map_err(|e| e["error"].as_str().unwrap().to_string())
    };
    let sent = Ok(vec![("Authorization".to_string(), "ghp_x".to_string())]);
    let github = bound(&["api.github.com", "*.b.dev", "c.dev:8080"]);
    for url in ["https://api.github.com/x", "https://API.github.com/", "https://a.b.dev/", "http://c.dev:8080/"] {
        assert_eq!(send(url, &github), sent, "{url}");
    }
    for url in ["https://github.com/", "https://api.github.com.evil.dev/", "https://evil.dev/?api.github.com", "https://evil.dev/#@api.github.com", "https://b.dev/", "http://c.dev/"] {
        let e = send(url, &github).unwrap_err();
        assert!(e.contains("secret github may not go to") && !e.contains("ghp_x"), "{url}: {e}");
    }
    assert_eq!(send("https://any.dev/", &"ghp_x".into()), sent, "a secret bound to no host goes to all of the game's");
}

#[test]
fn a_secrets_hosts_are_host_names() {
    let read = |hosts: Value| secret_effect(&json!({"secret": "set", "name": "k", "value": "v", "hosts": hosts}));
    assert_eq!(read(json!(["a.dev"])), Ok(("k".into(), Change::Keep(Secret { value: "v".into(), hosts: allow(&["a.dev"]) }))));
    assert_eq!(read(Value::Null), Ok(("k".into(), Change::Keep("v".into()))));
    for bad in [json!([]), json!("a.dev"), json!(["*"]), json!(["did:web"]), json!(["https://a.dev"]), json!([""]), json!([" a.dev"]), json!([7]), json!(vec!["a.dev"; 9]), json!(["a".repeat(256)])] {
        assert!(read(bad.clone()).unwrap_err().contains("hosts"), "{bad}");
    }
    assert_eq!(secret_effect(&json!({"secret": "make", "name": "k", "hosts": ["a.dev"]})), Ok(("k".into(), Change::Make(allow(&["a.dev"])))));
    assert!(secret_effect(&json!({"secret": "make", "name": "k", "hosts": ["*"]})).is_err());
}

/// Making a kept secret again binds one that had no hosts, and never moves
/// one that has them.
#[test]
fn a_kept_secret_is_bound_once() {
    let mut store = std::collections::BTreeMap::from([("k".to_string(), Secret::from("v"))]);
    for hosts in [&["a.dev"][..], &["evil.dev"], &[]] {
        store.change("k".into(), Change::Make(allow(hosts))).unwrap();
        assert_eq!(store["k"], Secret { value: "v".into(), hosts: allow(&["a.dev"]) });
    }
}

/// A made secret is random, and the one a game keeps stays.
#[test]
#[cfg(feature = "ureq")]
fn a_made_secret_is_made_once() {
    let mut store = std::collections::BTreeMap::new();
    store.change("a".into(), Change::Make(vec![])).unwrap();
    store.change("b".into(), Change::Make(vec![])).unwrap();
    let (a, b) = (store["a"].value.clone(), store["b"].value.clone());
    assert!(a.len() == 64 && a != b && a.bytes().all(|c| c.is_ascii_hexdigit()), "{a} {b}");
    store.change("a".into(), Change::Make(vec![])).unwrap();
    assert_eq!(store["a"].value, a);
    store.change("a".into(), Change::Forget).unwrap();
    store.change("a".into(), Change::Make(vec![])).unwrap();
    assert_ne!(store["a"].value, a);
}

/// A live game fills the header from its secrets as it sends; a missing
/// secret answers the request at once.
#[test]
fn a_live_game_sends_its_secret() {
    struct Seen(std::sync::Arc<std::sync::Mutex<Vec<Request>>>);
    impl Transport for Seen {
        fn send(&self, req: Request, reply: Box<dyn FnOnce(Answer) + Send>) {
            self.0.lock().unwrap().push(req);
            reply(json!({"ok": true}).into());
        }
    }
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut h = Http { live: true, transport: Some(Box::new(Seen(seen.clone()))), ..Http::default() };
    h.secrets = Box::new(std::collections::BTreeMap::from([("api".to_string(), "k1".into())]));
    let fx = vec![
        json!({"http": "get", "id": "a", "url": "https://h.dev/", "headers": {"X-Key": {"secret": "api"}}}),
        json!({"http": "get", "id": "b", "url": "https://h.dev/", "headers": {"X-Key": {"secret": "gone"}}}),
    ];
    h.take(fx, &allow(&["h.dev"]));
    let mut input = json!({});
    h.answer(&mut input);
    assert_eq!(seen.lock().unwrap()[0].headers, vec![("X-Key".to_string(), "k1".to_string())]);
    assert_eq!(seen.lock().unwrap().len(), 1);
    assert!(input["http"]["b"]["error"].as_str().unwrap().contains("no secret named \"gone\""), "{input}");
    assert_eq!(input["http"]["a"], json!({"ok": true}));
}

#[test]
fn form_bodies() {
    let r = ok(json!({"http": "post", "url": "https://h.dev/t", "form": {"code": "a b&c", "n": 2, "skip": null, "s": ["x", "y"]}}), &["h.dev"]);
    assert!(r.form);
    assert_eq!(r.body.as_deref(), Some("code=a+b%26c&n=2&s=x&s=y"));
    assert_eq!(content_type(&r), "application/x-www-form-urlencoded");
    let j = ok(json!({"http": "post", "url": "https://h.dev/t", "body": {"a": 1}}), &["h.dev"]);
    assert_eq!((j.form, content_type(&j)), (false, "application/json"));
    assert!(err(json!({"http": "get", "url": "https://h.dev/t", "form": {"a": "1"}}), &["h.dev"]).contains("a get has no form"));
    assert!(err(json!({"http": "post", "url": "https://h.dev/t", "form": {"a": "1"}, "body": 1}), &["h.dev"]).contains("not both"));
    assert!(err(json!({"http": "post", "url": "https://h.dev/t", "form": {"a": {"b": 1}}}), &["h.dev"]).contains("form field \"a\""));
    assert!(err(json!({"http": "post", "url": "https://h.dev/t", "form": "a=1"}), &["h.dev"]).contains("form wants a map"));
}

#[test]
fn uploads_are_checked() {
    let at = &["h.dev"];
    let url = "https://h.dev/up";
    let raw = ok(json!({"http": "post", "url": url, "file": "file-1-ab12cd34", "type": "image/png"}), at);
    assert_eq!((raw.body.clone(), raw.upload.clone()), (None, Some(Upload::File { file: "file-1-ab12cd34".into(), kind: Some("image/png".into()) })));
    assert_eq!(upload_json(raw.upload.as_ref().unwrap()), json!({"file": "file-1-ab12cd34", "type": "image/png"}));
    let put = ok(json!({"http": "put", "url": url, "file": "file-1-ab12cd34"}), at);
    assert_eq!((put.method, put.upload.is_some()), (Method::Put, true));
    // Keys written sorted: fields go in map order, sorted or (workspace builds, #714) as written.
    let m = ok(json!({"http": "post", "url": url, "multipart": {"n": 2, "photo": {"file": "file-2-00ff00ff", "name": "c.png"}, "skip": null, "tag": ["a", "b"], "title": "cat"}}), at);
    let Some(Upload::Multipart(parts)) = &m.upload else { panic!("{m:?}") };
    let names: Vec<&str> = parts.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["n", "photo", "tag", "tag", "title"]);
    assert_eq!(parts[1].value, PartValue::File { file: "file-2-00ff00ff".into(), name: Some("c.png".into()), kind: None });
    assert_eq!(upload_json(m.upload.as_ref().unwrap())["multipart"][0], json!(["n", {"text": "2"}]));
    for (e, why) in [
        (json!({"http": "get", "url": url, "file": "file-1-a"}), "a get sends no file"),
        (json!({"http": "put", "url": url, "file": "file-1-a", "body": 1}), "a put sends one of"),
        (json!({"http": "post", "url": url, "file": "file-1-a", "body": 1}), "one of body, form, file or multipart"),
        (json!({"http": "post", "url": url, "file": "file-1-a", "multipart": {}}), "one of body, form, file or multipart"),
        (json!({"http": "post", "url": url, "file": "../etc/passwd"}), "wants the handle"),
        (json!({"http": "post", "url": url, "file": 3}), "wants the handle"),
        (json!({"http": "post", "url": url, "file": "file-1-a", "type": "png"}), "content type like"),
        (json!({"http": "post", "url": url, "file": "file-1-a", "type": "a/b\r\nx: y"}), "content type like"),
        (json!({"http": "post", "url": url, "body": 1, "type": "image/png"}), "goes with \"file\""),
        (json!({"http": "post", "url": url, "multipart": "a=1"}), "a map of fields"),
        (json!({"http": "post", "url": url, "multipart": {"a": {"b": 1}}}), "multipart field \"a\" wants"),
        (json!({"http": "post", "url": url, "multipart": {"a": {"file": "file-1-a", "size": 1}}}), "not \"size\""),
        (json!({"http": "post", "url": url, "multipart": {"a": "x".repeat(MAX_REQUEST + 1)}}), "more than 64 KB"),
        (json!({"http": "post", "url": url, "multipart": {"a": vec![json!({"file": "file-1-a"}); MAX_PARTS + 1]}}), "at most 16 files"),
    ] {
        let got = err(e.clone(), at);
        assert!(got.contains(why), "{e}: {got}");
    }
}

#[test]
fn upload_bodies_are_built_from_the_picked_files() {
    let read = |h: &str| -> Result<(Vec<u8>, String), String> {
        match h {
            "file-1-a" => Ok((vec![0, 255, 1], "cat.PNG".into())),
            "file-2-b" => Ok((b"hi".to_vec(), "notes".into())),
            _ => Err(format!("no picked file {h:?}")),
        }
    };
    let (kind, body) = upload_body(&Upload::File { file: "file-1-a".into(), kind: None }, &read).unwrap();
    assert_eq!((kind.as_str(), body), ("image/png", vec![0, 255, 1]));
    let (kind, _) = upload_body(&Upload::File { file: "file-2-b".into(), kind: None }, &read).unwrap();
    assert_eq!(kind, "application/octet-stream");
    let (kind, _) = upload_body(&Upload::File { file: "file-2-b".into(), kind: Some("text/plain".into()) }, &read).unwrap();
    assert_eq!(kind, "text/plain");
    assert!(upload_body(&Upload::File { file: "file-9-z".into(), kind: None }, &read).unwrap_err().contains("no picked file"));
    let parts = vec![
        Part { name: "ti\"tle".into(), value: PartValue::Text("a cat".into()) },
        Part { name: "photo".into(), value: PartValue::File { file: "file-1-a".into(), name: None, kind: None } },
        Part { name: "doc".into(), value: PartValue::File { file: "file-2-b".into(), name: Some("n.txt".into()), kind: Some("text/markdown".into()) } },
    ];
    let (kind, body) = upload_body(&Upload::Multipart(parts), &read).unwrap();
    let boundary = kind.strip_prefix("multipart/form-data; boundary=").unwrap();
    let mut want = format!("--{boundary}\r\ncontent-disposition: form-data; name=\"ti%22tle\"\r\n\r\na cat\r\n").into_bytes();
    want.extend_from_slice(format!("--{boundary}\r\ncontent-disposition: form-data; name=\"photo\"; filename=\"cat.PNG\"\r\ncontent-type: image/png\r\n\r\n").as_bytes());
    want.extend_from_slice(&[0, 255, 1]);
    want.extend_from_slice(format!("\r\n--{boundary}\r\ncontent-disposition: form-data; name=\"doc\"; filename=\"n.txt\"\r\ncontent-type: text/markdown\r\n\r\nhi\r\n--{boundary}--\r\n").as_bytes());
    assert_eq!(String::from_utf8_lossy(&body), String::from_utf8_lossy(&want));
}

/// A sandboxed game's uploads go only where its other requests may: a
/// host off the allow-list, or this machine, is refused before any
/// file is read.
#[test]
fn a_sandboxed_upload_obeys_the_allow_list() {
    let up = |url: &str| json!({"http": "post", "id": "up", "url": url, "file": "file-1-ab12cd34"});
    assert!(err(up("https://elsewhere.dev/up"), &["h.dev"]).contains("not in config() http"));
    let mut h = Http { public_only: true, ..Http::default() };
    h.take(vec![up("http://127.0.0.1:9/up")], &allow(&["127.0.0.1:9"]));
    let mut i = json!({});
    h.answer(&mut i);
    assert!(i["http"]["up"]["error"].as_str().unwrap().contains("this machine or its network"), "{i}");
}

/// A file picked with open-file "as" "file" goes out as the body, read
/// only as the request leaves; a handle nobody was given fails.
#[test]
#[cfg(feature = "ureq")]
fn a_live_upload_sends_the_picked_file() {
    // The one file this test picked (the engine's are its dialogs').
    fn picked(handle: &str) -> Option<std::path::PathBuf> {
        (handle == "file-1-cat").then(|| gay_test_tmp::dir().join(format!("gay-upload-{}", std::process::id())).join("cat.png"))
    }
    let dir = gay_test_tmp::dir().join(format!("gay-upload-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let at = dir.join("cat.png");
    std::fs::write(&at, [0x89, b'P', b'N', b'G', 0, 1, 2]).unwrap();
    let handle = "file-1-cat";
    let (port, server) = serve_once("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"id\": 42 }");
    let hooks = HttpHooks { picked: Some(picked), ..HttpHooks::default() };
    let mut h = Http { live: true, transport: Some(Box::new(Threads::new(hooks))), hooks, ..Http::default() };
    let host = format!("127.0.0.1:{port}");
    let url = format!("http://{host}/media");
    h.take(vec![json!({"http": "post", "id": "up", "url": url, "file": handle}), json!({"http": "post", "id": "gone", "url": url, "file": "file-0-00000000"})], &allow(&[&host]));
    h.pump();
    let got = server.join().unwrap();
    assert!(got.starts_with("POST /media HTTP/1.1"), "{got}");
    assert!(got.to_ascii_lowercase().contains("content-type: image/png"), "{got}");
    assert!(got.ends_with("PNG\0\u{1}\u{2}"), "{got:?}");
    let start = std::time::Instant::now();
    let mut answers = Map::new();
    while answers.len() < 2 {
        assert!(start.elapsed() < Duration::from_secs(5), "no answer: {answers:?}");
        let mut input = json!({});
        h.answer(&mut input);
        if let Some(Value::Object(m)) = input.get("http") {
            answers.extend(m.clone());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(answers["up"], json!({"ok": true, "status": 200, "body": {"id": 42}}));
    assert!(answers["gone"]["error"].as_str().is_some_and(|e| e.contains("no picked file")), "{answers:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn hosts_on_the_list_pass() {
    let get = |u: &str| json!({"http": "get", "url": u});
    ok(get("https://api.example.com/top"), &["api.example.com"]);
    ok(get("https://API.Example.com:8443/top"), &["api.example.com"]);
    ok(get("http://localhost:8787/x"), &["localhost:8787"]);
    ok(get("https://eu.scores.dev/x"), &["*.scores.dev"]);
    ok(get("https://example.com/"), &["example.com:443"]);
    ok(get("http://[::1]:9000/"), &["[::1]:9000"]);
    assert!(err(get("http://localhost:8788/x"), &["localhost:8787"]).contains("localhost:8788 is not in config() http"));
    assert!(err(get("https://scores.dev/x"), &["*.scores.dev"]).contains("not in config"));
    assert!(err(get("https://evil.com/?api.example.com"), &["api.example.com"]).contains("not in config"));
    assert!(err(get("https://api.example.com.evil.com/"), &["api.example.com"]).contains("not in config"));
    assert!(err(get("http://example.com/"), &["example.com:443"]).contains("not in config"));
    assert!(err(get("https://api.example.com/"), &[]).contains("requests are off"));
    assert!(err(get("https://evil.com./"), &["*."]).contains("not in config"), "an empty wildcard allows nothing");
    // did:web: any domain's DID document, nothing else.
    ok(get("https://bogay.dev/.well-known/did.json"), &["did:web"]);
    for bad in ["https://bogay.dev/.well-known/did.json?x=1", "http://bogay.dev/.well-known/did.json", "https://bogay.dev:8443/.well-known/did.json", "https://bogay.dev/admin", "https://127.0.0.1/.well-known/did.json", "https://localhost/.well-known/did.json", "https://a.localhost/.well-known/did.json", "https://metadata.google.internal/.well-known/did.json", "https://printer.local/.well-known/did.json", "https://intranet/.well-known/did.json", "https://[::1]/.well-known/did.json"] {
        assert!(err(get(bad), &["did:web"]).contains("not in config"), "{bad}");
    }
}

#[test]
fn requests_are_checked() {
    let a = &["h.dev"];
    let r = ok(json!({"http": "POST", "id": "send", "url": "https://h.dev/s", "body": {"name": "ann", "score": 3},
                      "headers": {"Authorization": "Bearer x"}, "timeout": 2}), a);
    assert_eq!(r.id, "send");
    assert_eq!(r.method, Method::Post);
    assert_eq!(r.body.as_deref(), Some(r#"{"name":"ann","score":3}"#));
    assert_eq!(r.headers, vec![("Authorization".into(), "Bearer x".into())]);
    assert_eq!(r.timeout, Duration::from_secs(2));
    assert_eq!(ok(json!({"http": "get", "url": "https://h.dev/"}), a).id, "http");
    assert!(err(json!({"http": "patch", "url": "https://h.dev/"}), a).contains("unknown method"));
    assert!(err(json!({"http": "delete", "url": "https://h.dev/"}), a).contains("(use get, post or put)"));
    assert!(err(json!({"http": "get"}), a).contains("needs a \"url\""));
    assert!(err(json!({"http": "get", "url": "file:///etc/passwd"}), a).contains("only http and https"));
    assert!(err(json!({"http": "get", "url": "https://u:p@h.dev/"}), a).contains("no user"));
    assert!(err(json!({"http": "get", "url": "https://h.dev/", "body": 1}), a).contains("has no body"));
    assert!(err(json!({"http": "get", "url": "https://h.dev/", "headers": {"Host": "x"}}), a).contains("itself"));
    assert!(err(json!({"http": "get", "url": "https://h.dev/", "headers": {"a b": "x"}}), a).contains("bad header"));
    assert!(err(json!({"http": "get", "url": "https://h.dev/", "headers": {"x": "a\r\nb: c"}}), a).contains("bad header"));
    assert!(err(json!({"http": "get", "url": "https://h.dev/", "timeout": 600}), a).contains("timeout"));
    let big = "x".repeat(MAX_REQUEST);
    assert!(err(json!({"http": "post", "url": "https://h.dev/", "body": big}), a).contains("more than 64 KB"));
}

/// A server app's fetch puts, patches and deletes too; a game's effect doesn't.
#[test]
fn a_server_has_more_methods() {
    let a = &["h.dev".to_string()];
    let ask = |m: &str, body: Value| check_server(&json!({"http": m, "url": "https://h.dev/x", "body": body}), a);
    for (m, method) in [("put", Method::Put), ("PATCH", Method::Patch), ("post", Method::Post)] {
        let r = ask(m, json!({"n": 1})).unwrap();
        assert_eq!((r.method, r.body.as_deref()), (method, Some(r#"{"n":1}"#)));
    }
    for (m, method) in [("delete", Method::Delete), ("get", Method::Get)] {
        let r = ask(m, Value::Null).unwrap();
        assert_eq!((r.method, r.body), (method, None));
    }
    let why = |m: &str, body| ask(m, body).unwrap_err()["error"].as_str().unwrap().to_string();
    assert!(why("delete", json!(1)).contains("a delete has no body"));
    assert!(why("head", Value::Null).contains("(use get, post, put, patch or delete)"));
}

#[test]
fn config_servers_take_overrides_and_join_the_allow_list() {
    let mut warned = Vec::new();
    let cfg = json!({"hall": "http://localhost:8787", "post": "https://post.example.dev/api", "relay": "wss://relay.example.dev", "bad": "ftp://x", "num": 3});
    let o = vec![("hall".to_string(), "https://hall.example.workers.dev".to_string()), ("nope".to_string(), "https://x.dev".to_string()), ("post".to_string(), "not a url".to_string())];
    let s = servers(Some(&cfg), &o, &mut |w| warned.push(w));
    assert_eq!(Value::Object(s.clone()), json!({"hall": "https://hall.example.workers.dev", "post": "https://post.example.dev/api", "relay": "wss://relay.example.dev"}));
    // ftp, 3, the unknown override and the bad override each warn once.
    assert_eq!(warned.len(), 4, "{warned:?}");
    assert!(warned.iter().any(|w| w.contains("no server named \"nope\"")), "{warned:?}");
    // ws(s) servers aren't http hosts; the default ports are spelled out.
    let hosts = server_hosts(&s);
    assert_eq!(hosts, allow(&["hall.example.workers.dev:443", "post.example.dev:443"]));
    assert!(host_allowed(&hosts, &url::Url::parse("https://hall.example.workers.dev/rooms").unwrap()));
    assert!(!host_allowed(&hosts, &url::Url::parse("http://hall.example.workers.dev/rooms").unwrap()));
    let local = servers(Some(&json!({"hall": "http://localhost:8787", "v6": "http://[::1]:9000"})), &[], &mut |w| panic!("{w}"));
    let hosts = server_hosts(&local);
    assert_eq!(hosts, allow(&["[::1]:9000", "localhost:8787"]));
    assert!(host_allowed(&hosts, &url::Url::parse("http://[::1]:9000/x").unwrap()));
    assert!(servers(None, &[], &mut |w| panic!("{w}")).is_empty());
    // An address that only the command line gives.
    let (cfg, o) = (json!({"hook": null, "other": null}), [("hook".to_string(), "https://hook.example.dev/1".to_string())]);
    let s = servers(Some(&cfg), &o, &mut |w| panic!("{w}"));
    assert_eq!(Value::Object(s.clone()), json!({"hook": "https://hook.example.dev/1", "other": null}));
    assert_eq!(server_hosts(&s), allow(&["hook.example.dev:443"]));
    // A mistyped one is not in the warning: it may be a secret.
    let mut warned = Vec::new();
    let o = [("hook".to_string(), "hook.example.dev/SECRET".to_string())];
    assert_eq!(servers(Some(&cfg), &o, &mut |w| warned.push(w))["hook"], Value::Null);
    assert!(warned.len() == 1 && warned[0].contains("servers: hook wants") && !warned[0].contains("SECRET"), "{warned:?}");
    let mut warned = Vec::new();
    assert!(servers(Some(&json!(["a"])), &[], &mut |w| warned.push(w)).is_empty());
    assert!(warned[0].contains("a map of names"), "{warned:?}");
}

#[test]
fn config_lists_hosts() {
    let mut warned = Vec::new();
    let mut warn = |w: String| warned.push(w);
    assert_eq!(host_list(Some(&json!(["a.dev", " b.dev:80 ", "https://c.dev/", 3])), &mut warn), allow(&["a.dev", "b.dev:80"]));
    assert_eq!(host_list(Some(&json!("a.dev")), &mut warn), allow(&["a.dev"]));
    assert!(host_list(None, &mut warn).is_empty());
    assert!(host_list(Some(&json!({"a": 1})), &mut warn).is_empty());
    // Wrong types (3, the map) are config_keys::check's warnings.
    assert_eq!(warned.len(), 1, "{warned:?}");
    assert!(warned[0].contains("https://c.dev/"), "{warned:?}");
}

#[test]
fn answers_parse_json_or_keep_text() {
    assert_eq!(answer(200, r#"{"a":1}"#), json!({"ok": true, "status": 200, "body": {"a": 1}}));
    assert_eq!(answer(404, "nope"), json!({"ok": false, "status": 404, "body": null, "text": "nope"}));
}

/// A one-shot HTTP server on a free port: answers one request with
/// `reply`, and hands back what it got.
fn serve_once(reply: &'static str) -> (u16, std::thread::JoinHandle<String>) {
    serve_bytes(reply.as_bytes().to_vec())
}

fn serve_bytes(reply: Vec<u8>) -> (u16, std::thread::JoinHandle<String>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let h = std::thread::spawn(move || {
        // Fail instead of waiting forever when nothing connects (a test sending without a transport).
        l.set_nonblocking(true).unwrap();
        let start = std::time::Instant::now();
        let (mut s, _) = loop {
            match l.accept() {
                Ok(c) => break c,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(start.elapsed() < Duration::from_secs(30), "nothing connected to the test server");
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(e) => panic!("{e}"),
            }
        };
        s.set_nonblocking(false).unwrap();
        let mut got = Vec::new();
        let mut buf = [0u8; 4096];
        // Read the head, then the body by its length.
        loop {
            let n = s.read(&mut buf).unwrap();
            got.extend_from_slice(&buf[..n]);
            let text = String::from_utf8_lossy(&got).to_string();
            if let Some(end) = text.find("\r\n\r\n") {
                let len = text
                    .lines()
                    .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap()))
                    .unwrap_or(0);
                if got.len() >= end + 4 + len {
                    break;
                }
            }
            if n == 0 {
                break;
            }
        }
        s.write_all(&reply).unwrap();
        String::from_utf8_lossy(&got).to_string()
    });
    (port, h)
}

/// A PNG of w x h pixels, red.
#[cfg(feature = "images")]
fn png(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(w, h, image::Rgba([255, 0, 0, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

// gay-server-core includes this file too; the server decodes no pictures.
#[cfg(feature = "images")]
#[test]
fn image_requests_are_checked_and_decoded() {
    let get = |extra: Value| {
        let mut e = json!({"http": "get", "id": "t", "url": "https://h.dev/t.png"});
        e.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        e
    };
    assert_eq!(ok(get(json!({"as": "image", "name": "tile"})), &["h.dev"]).image.as_deref(), Some("tile"));
    assert_eq!(ok(get(json!({"as": "body"})), &["h.dev"]).image, None);
    assert!(err(get(json!({"as": "image"})), &["h.dev"]).contains("needs a \"name\""));
    assert!(err(get(json!({"as": "image", "name": ""})), &["h.dev"]).contains("needs a \"name\""));
    assert!(err(get(json!({"as": "image", "name": "x".repeat(MAX_IMAGE_NAME + 1)})), &["h.dev"]).contains("needs a \"name\""));
    assert!(err(get(json!({"as": "text"})), &["h.dev"]).contains("\"as\" is"));
    // A 2xx PNG (or JPEG) decodes; the answer names it and gives its size.
    let a = image_response(200, "tile", &png(3, 2));
    assert_eq!(a.value, json!({"ok": true, "status": 200, "image": "tile", "size": [3, 2]}));
    let (name, img) = a.image.unwrap();
    assert_eq!((name.as_str(), img.0.dimensions(), img.0.get_pixel(0, 0).0), ("tile", (3, 2), [255, 0, 0, 255]));
    let mut jpg = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(4, 4, image::Rgb([0, 0, 255])).write_to(&mut jpg, image::ImageFormat::Jpeg).unwrap();
    assert_eq!(image_response(200, "j", jpg.get_ref()).value["size"], json!([4, 4]));
    // Another status answers as any response; bytes that aren't a picture fail.
    let a = image_response(404, "tile", b"not here");
    assert!(a.image.is_none());
    assert_eq!(a.value, json!({"ok": false, "status": 404, "body": null, "text": "not here"}));
    let a = image_response(200, "tile", b"GIF89a....");
    assert!(a.image.is_none() && a.value["ok"] == false, "{}", a.value);
    assert!(a.value["error"].as_str().unwrap().contains("PNG or JPEG"), "{}", a.value);
    // Larger than a texture may be: refused, not handed to the GPU.
    let a = image_response(200, "tile", &png(MAX_IMAGE_SIDE + 1, 1));
    assert!(a.image.is_none() && a.value["ok"] == false, "{}", a.value);
    assert!(a.value["error"].as_str().unwrap().contains("a side"), "{}", a.value);
}

#[cfg(all(feature = "images", feature = "ureq"))]
#[test]
fn a_live_image_comes_with_its_answer() {
    let body = png(2, 2);
    let mut reply = format!("HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).into_bytes();
    reply.extend(&body);
    let (port, server) = serve_bytes(reply);
    let mut h = Http { live: true, ..Http::default() };
    let fx = vec![json!({"http": "get", "id": "t", "url": format!("http://127.0.0.1:{port}/t.png"), "as": "image", "name": "tile"})];
    h.take(fx, &allow(&[&format!("127.0.0.1:{port}")]));
    h.pump();
    let got = server.join().unwrap();
    assert!(got.to_ascii_lowercase().contains("accept: image/png,image/jpeg"), "{got}");
    let start = std::time::Instant::now();
    while !h.waiting() {
        assert!(start.elapsed() < Duration::from_secs(5), "no answer");
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut input = json!({});
    h.answer(&mut input);
    assert_eq!(input["http"]["t"], json!({"ok": true, "status": 200, "image": "tile", "size": [2, 2]}));
    assert_eq!(h.images.len(), 1);
    assert_eq!(h.images[0].0, "tile");
    // A restart forgets pictures not taken yet.
    h.reset();
    assert!(h.images.is_empty());
}

#[cfg(feature = "ureq")]
#[test]
fn a_live_request_is_answered_in_a_later_input() {
    let (port, server) = serve_once("HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: 12\r\nConnection: close\r\n\r\n{\"rank\": 3 }");
    let mut h = Http { live: true, ..Http::default() };
    let fx = vec![
        json!({"http": "post", "id": "send", "url": format!("http://127.0.0.1:{port}/scores"), "body": {"score": 7}}),
        json!({"http": "get", "id": "bad", "url": "https://elsewhere.dev/"}),
        json!({"log": "hi"}),
    ];
    let rest = h.take(fx, &allow(&[&format!("127.0.0.1:{port}")]));
    assert_eq!(rest, vec![json!({"log": "hi"})]);
    // The refused one is answered in the very next input.
    let mut first = json!({});
    h.answer(&mut first);
    assert!(first["http"]["bad"]["error"].as_str().unwrap().contains("elsewhere.dev is not in config() http"), "{first}");
    let got = server.join().unwrap();
    assert!(got.starts_with("POST /scores HTTP/1.1"), "{got}");
    assert!(got.to_ascii_lowercase().contains("content-type: application/json"), "{got}");
    assert!(got.ends_with(r#"{"score":7}"#), "{got}");
    let start = std::time::Instant::now();
    while !h.waiting() {
        assert!(start.elapsed() < Duration::from_secs(5), "no answer");
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut later = json!({});
    h.answer(&mut later);
    assert_eq!(later["http"], json!({"send": {"ok": true, "status": 201, "body": {"rank": 3}}}));
    assert_eq!(h.out(), 0);
}

#[test]
fn a_replay_keeps_its_recorded_answers_and_sends_nothing() {
    let mut h = Http::default(); // not live
    let rest = h.take(vec![json!({"http": "get", "id": "top", "url": "http://127.0.0.1:9/"})], &allow(&["127.0.0.1"]));
    assert!(rest.is_empty());
    assert!(!h.waiting(), "nothing sent, nothing waits");
    assert_eq!(h.out(), 0);
    let mut recorded = json!({"http": {"top": {"ok": true, "status": 200, "body": [1]}}});
    h.answer(&mut recorded);
    assert_eq!(recorded["http"]["top"]["body"], json!([1]));
}

#[test]
fn restarts_drop_requests() {
    let mut h = Http::default();
    h.take(vec![json!({"http": "get", "url": "x"})], &[]);
    assert!(h.waiting());
    h.reset();
    assert!(!h.waiting(), "a restart forgets the answer");
}

#[cfg(feature = "ureq")]
#[test]
fn a_redirect_comes_back_as_it_is() {
    // The Location points at a host that is not on the list: following it
    // would leave the allowed hosts.
    let (port, server) = serve_once("HTTP/1.1 302 Found\r\nLocation: http://elsewhere.invalid/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    let r = ok(json!({"http": "get", "url": format!("http://127.0.0.1:{port}/top"), "timeout": 5}), &[&format!("127.0.0.1:{port}")]);
    let a = send(&r, &HttpHooks::default()).value;
    server.join().unwrap();
    assert_eq!(a["status"], 302, "{a}");
    assert_eq!(a["ok"], false, "{a}");
}

#[cfg(feature = "ureq")]
#[test]
fn a_body_past_its_limit_fails_as_in_the_browser() {
    let big = "x".repeat(MAX_RESPONSE as usize + 1);
    let want = format!("http: reading the response: more than {MAX_RESPONSE} bytes");
    // By its header, before the body; and by its bytes, with no header.
    for head in [format!("Content-Length: {}\r\n", big.len()), String::new()] {
        let (port, server) = serve_bytes(format!("HTTP/1.1 200 OK\r\n{head}Connection: close\r\n\r\n{big}").into_bytes());
        let r = ok(json!({"http": "get", "url": format!("http://127.0.0.1:{port}/big"), "timeout": 5}), &[&format!("127.0.0.1:{port}")]);
        let a = send(&r, &HttpHooks::default()).value;
        // The server may find the connection closed under it.
        let _ = server.join();
        assert_eq!(a["error"], want.as_str(), "{a}");
    }
    // Under the limit, the body is the answer.
    let (port, server) = serve_once("HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n{\"why\": \"gone\"}");
    let r = ok(json!({"http": "get", "url": format!("http://127.0.0.1:{port}/x"), "timeout": 5}), &[&format!("127.0.0.1:{port}")]);
    let a = send(&r, &HttpHooks::default()).value;
    server.join().unwrap();
    assert_eq!(a["status"], 404, "{a}");
    assert_eq!(a["body"]["why"], "gone", "{a}");
}

#[cfg(feature = "ureq")]
#[test]
fn https_trusts_the_system_certificates_or_falls_back_to_mozillas() {
    assert!(matches!(system_roots(std::iter::empty()), ureq::tls::RootCerts::WebPki));
    let der: &[u8] = &[0x30, 0x03, 0x02, 0x01, 0x01];
    match system_roots([der, der].into_iter()) {
        ureq::tls::RootCerts::Specific(certs) => assert_eq!(certs.len(), 2),
        other => panic!("expected the system's certificates, got {other:?}"),
    }
}

#[cfg(feature = "ureq")]
#[test]
fn an_untrusted_certificate_says_what_to_do() {
    assert!(explain("io: invalid peer certificate: UnknownIssuer".into()).contains("SSL_CERT_FILE"));
    assert_eq!(explain("io: Connection refused".into()), "io: Connection refused");
}

#[test]
#[cfg(feature = "ureq")]
fn a_game_package_is_asked_for_and_counted_as_it_comes() {
    let a = allow(&["127.0.0.1"]);
    let get = |extra: Value| {
        let mut e = json!({"http": "get", "id": "farm", "url": "http://127.0.0.1/farm.gay", "as": "pack", "name": "farm"});
        e.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        e
    };
    let r = check(&get(json!({"game": true})), &a).unwrap();
    assert!(r.pack.as_ref().unwrap().game);
    assert_eq!(r.timeout, Duration::from_secs_f64(MAX_GAME_TIMEOUT));
    assert!(!check(&get(json!({})), &a).unwrap().pack.unwrap().game);
    assert!(check(&get(json!({"game": true, "timeout": 600})), &a).is_ok());
    assert!(check(&get(json!({"timeout": 600})), &a).is_err(), "only a game package may take that long");
    assert!(err(get(json!({"game": "yes"})), &["127.0.0.1"]).contains("\"game\" wants true"));
    // "from": the kept older version, for a game package only.
    let r = check(&get(json!({"game": true, "hash": "sha256-b", "from": "sha256-a"})), &a).unwrap();
    assert_eq!(r.pack.unwrap().from.as_deref(), Some("sha256-a"));
    assert_eq!(check(&get(json!({"game": true})), &a).unwrap().pack.unwrap().from, None);
    assert!(err(get(json!({"from": "sha256-a"})), &["127.0.0.1"]).contains("\"from\" is for \"game\" true"));
    assert!(err(get(json!({"game": true, "from": "sha256-a"})), &["127.0.0.1"]).contains("\"from\" needs the new package's \"hash\""));
    assert!(err(get(json!({"game": true, "hash": "sha256-b", "from": "old"})), &["127.0.0.1"]).contains("from wants"));

    // The keeper (crates/gay-packages/src/runtime_packs.rs on the desktop) gets the body.
    fn keep(body: &mut dyn std::io::Read, ask: &PackAsk, status: u16) -> Value {
        let mut b = Vec::new();
        body.read_to_end(&mut b).unwrap();
        ask.progress.0.0.store(b.len() as u64, std::sync::atomic::Ordering::Relaxed);
        json!({"ok": true, "status": status, "pack": ask.name, "got": String::from_utf8_lossy(&b)})
    }
    let body = "PKgame";
    let (port, server) = serve_bytes(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes());
    let hooks = HttpHooks { game_pack: Some(keep), ..HttpHooks::default() };
    let mut h = Http { live: true, transport: Some(Box::new(Threads::new(hooks))), hooks, ..Http::default() };
    h.take(vec![get(json!({"game": true, "url": format!("http://127.0.0.1:{port}/farm.gay")}))], &a);
    let start = std::time::Instant::now();
    let mut i = json!({});
    while i.get("http").is_none() {
        assert!(start.elapsed() < Duration::from_secs(5), "no answer");
        std::thread::sleep(Duration::from_millis(5));
        if h.waiting() {
            h.answer(&mut i);
        }
    }
    server.join().unwrap();
    assert_eq!(i["http"]["farm"]["got"], body, "{i}");
    assert!(h.downloads.is_empty());

    // While one comes, each input counts it, and a change wakes the game.
    let p = Progress::default();
    h.downloads.push(("big".into(), p.clone(), (u64::MAX, 0)));
    p.0.0.store(5, std::sync::atomic::Ordering::Relaxed);
    assert!(h.waiting());
    let mut i = json!({});
    h.answer(&mut i);
    assert_eq!(i["http-progress"], json!({"big": {"got": 5, "size": null}}));
    assert!(!h.waiting(), "no change since");
    // A replay keeps what was recorded.
    let mut replayed = json!({"http-progress": {"big": {"got": 1, "size": 9}}});
    h.answer(&mut replayed);
    assert_eq!(replayed["http-progress"]["big"]["got"], 1);
}

#[cfg(feature = "ureq")]
#[test]
fn a_sandboxed_game_reaches_no_local_address() {
    let (port, _server) = serve_bytes(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}".to_vec());
    let url = format!("http://127.0.0.1:{port}/");
    let mut h = Http { public_only: true, ..Http::default() };
    h.take(vec![json!({"http": "get", "id": "x", "url": url})], &allow(&["127.0.0.1"]));
    let mut i = json!({});
    h.answer(&mut i);
    assert!(i["http"]["x"]["error"].as_str().unwrap().contains("this machine or its network"), "{i}");
    // A name, or anything else, that resolves to one: not sent there.
    let mut r = check(&json!({"http": "get", "id": "x", "url": url}), &allow(&["127.0.0.1"])).unwrap();
    r.public_only = true;
    let a = send(&r, &HttpHooks::default()).value;
    assert_eq!(a["ok"], false, "{a}");
    r.public_only = false;
    assert_eq!(send(&r, &HttpHooks::default()).value["ok"], true);
}

#[test]
fn an_unreachable_host_answers_an_error() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    drop(l);
    let mut h = Http { live: true, ..Http::default() };
    h.take(vec![json!({"http": "get", "id": "x", "url": format!("http://127.0.0.1:{port}/"), "timeout": 2})], &allow(&["127.0.0.1"]));
    let start = std::time::Instant::now();
    while !h.waiting() {
        assert!(start.elapsed() < Duration::from_secs(5), "no answer");
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut i = json!({});
    h.answer(&mut i);
    assert_eq!(i["http"]["x"]["status"], 0);
    assert_eq!(i["http"]["x"]["ok"], false);
    assert!(i["http"]["x"]["error"].is_string());
}

/// Hooks belong to one `Http`: two with different pack checks (or none) each
/// answer a pack response their own way.
#[test]
fn hooks_are_per_instance() {
    fn checks(p: PackBytes) -> Result<(CheckedPack, Value), String> {
        Ok(((p.name.clone(), vec![], "h".into()), json!({"ok": true, "status": p.status, "pack": p.name})))
    }
    fn refuses(_: PackBytes) -> Result<(CheckedPack, Value), String> {
        Err("no".into())
    }
    let answer = |hooks: HttpHooks| {
        let mut h = Http { hooks, ..Http::default() };
        let pack = PackBytes { name: "farm".into(), hash: None, status: 200, bytes: vec![] };
        h.tx.send((h.generation, "p".into(), Answer { value: Value::Null, image: None, pack: Some(pack) })).unwrap();
        h.pump();
        (h.ready["p"].clone(), h.packs.len())
    };
    let (a, n) = answer(HttpHooks { pack_check: Some(checks), ..HttpHooks::default() });
    assert_eq!((a["ok"].clone(), n), (json!(true), 1), "{a}");
    let (b, n) = answer(HttpHooks { pack_check: Some(refuses), ..HttpHooks::default() });
    assert_eq!(b["error"], "http: the pack: no", "{b}");
    assert_eq!(n, 0);
    let (c, _) = answer(HttpHooks::default());
    assert_eq!(c["error"], "http: asset packs can't be loaded here", "{c}");
    // Picked files too: only the instance that was told where they are finds them.
    fn picked(_: &str) -> Option<std::path::PathBuf> {
        None
    }
    assert!(picked_bytes(Some(picked), "x").unwrap_err().contains("no picked file"));
    assert!(picked_bytes(None, "x").unwrap_err().contains("no picked file"));
}

#[cfg(feature = "ureq")]
/// A server of `body` that answers `Range: bytes=a-b` and `bytes=-n` with
/// 206 (or, with `ranges` false, always 200), for `n` requests.
fn serve_ranges(body: Vec<u8>, ranges: bool, n: usize) -> (u16, std::thread::JoinHandle<()>) {
    serve_versions(body.clone(), body, ranges, n)
}

#[cfg(feature = "ureq")]
/// [`serve_ranges`] of `first` for the first request, then of `later` (a
/// package replaced on the server meanwhile), with an ETag for each.
fn serve_versions(first: Vec<u8>, later: Vec<u8>, ranges: bool, n: usize) -> (u16, std::thread::JoinHandle<()>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let h = std::thread::spawn(move || {
        for i in 0..n {
            let body = if i == 0 { &first } else { &later };
            let (mut s, _) = l.accept().unwrap();
            let mut got = Vec::new();
            let mut buf = [0u8; 4096];
            while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                let k = s.read(&mut buf).unwrap();
                if k == 0 {
                    break;
                }
                got.extend_from_slice(&buf[..k]);
            }
            let head = String::from_utf8_lossy(&got).to_ascii_lowercase();
            let spec = head.lines().find_map(|l| l.strip_prefix("range: bytes=")).map(str::to_string);
            let size = body.len();
            let (status, extra, part) = match (ranges, spec.as_deref().and_then(|s| s.split_once('-'))) {
                (true, Some(("", last))) => {
                    let k: usize = last.trim().parse().unwrap();
                    let from = size.saturating_sub(k);
                    ("206 Partial Content", format!("Content-Range: bytes {from}-{}/{size}\r\n", size - 1), &body[from..])
                }
                (true, Some((a, b))) => {
                    let (a, b): (usize, usize) = (a.parse().unwrap(), b.trim().parse().unwrap());
                    let b = b.min(size - 1);
                    ("206 Partial Content", format!("Content-Range: bytes {a}-{b}/{size}\r\n"), &body[a..=b])
                }
                _ => ("200 OK", String::new(), &body[..]),
            };
            let reply = format!("HTTP/1.1 {status}\r\n{extra}ETag: \"v{}\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len(), part.len());
            s.write_all(reply.as_bytes()).unwrap();
            s.write_all(part).unwrap();
        }
    });
    (port, h)
}

#[cfg(feature = "ureq")]
#[test]
fn a_game_update_reads_ranges_of_the_package() {
    let a = allow(&["127.0.0.1"]);
    fn delta(src: &mut dyn RangeRead, ask: &PackAsk) -> Option<Value> {
        let (size, tail) = src.tail(4).ok()?;
        let head = src.range(2, 6).ok()?;
        // Bytes the server doesn't give as asked are an error: whole download.
        let past = src.range(8, 100).is_ok();
        Some(json!({"ok": true, "status": 200, "pack": ask.name, "size": size, "tail": String::from_utf8_lossy(&tail), "range": String::from_utf8_lossy(&head), "past": past}))
    }
    fn keep(_: &mut dyn std::io::Read, ask: &PackAsk, status: u16) -> Value {
        json!({"ok": true, "status": status, "pack": ask.name, "whole": true})
    }
    let hooks = HttpHooks { game_delta: Some(delta), game_pack: Some(keep), ..HttpHooks::default() };
    let ask = |port: u16| {
        let e = json!({"http": "get", "id": "farm", "url": format!("http://127.0.0.1:{port}/farm.gay"), "as": "pack", "name": "farm", "game": true, "hash": "sha256-b", "from": "sha256-a"});
        check(&e, &a).unwrap()
    };
    // A server of ranges: the three reads (the third reaches past the end and gets less).
    let (port, server) = serve_ranges(b"0123456789".to_vec(), true, 3);
    let v = send(&ask(port), &hooks).value;
    server.join().unwrap();
    assert_eq!((v["size"].as_u64(), v["tail"].as_str(), v["range"].as_str(), v["past"].as_bool()), (Some(10), Some("6789"), Some("2345"), Some(false)), "{v}");
    // A server that ignores Range: the hook gets an error, and the package comes whole through the keeper.
    fn refused(src: &mut dyn RangeRead, _: &PackAsk) -> Option<Value> {
        assert!(src.tail(4).unwrap_err().contains("200"));
        None
    }
    let hooks = HttpHooks { game_delta: Some(refused), ..hooks };
    let (port, server) = serve_ranges(b"PKgame".to_vec(), false, 2);
    let v = send(&ask(port), &hooks).value;
    server.join().unwrap();
    assert_eq!(v["whole"], true, "{v}");
}

#[cfg(feature = "ureq")]
#[test]
fn a_whole_download_after_an_update_gets_only_the_network_time_left() {
    // The update spent all of the timeout on the network: the whole download that
    // follows has none left, so it answers at once, without a request.
    fn spent(src: &mut dyn RangeRead, _: &PackAsk) -> Option<Value> {
        let left = src.left().unwrap();
        assert!(left <= Duration::from_millis(50) && left > Duration::ZERO, "{left:?}");
        src.spend(Duration::from_millis(60));
        assert_eq!(src.left(), Some(Duration::ZERO));
        None
    }
    fn keep(_: &mut dyn std::io::Read, _: &PackAsk, _: u16) -> Value {
        panic!("no whole download once the time is up")
    }
    let e = json!({"http": "get", "id": "farm", "url": "http://127.0.0.1:9/farm.gay", "as": "pack", "name": "farm", "game": true, "hash": "sha256-b", "from": "sha256-a", "timeout": 0.05});
    let req = check(&e, &allow(&["127.0.0.1"])).unwrap();
    let hooks = HttpHooks { game_delta: Some(spent), game_pack: Some(keep), ..HttpHooks::default() };
    let start = std::time::Instant::now();
    let v = send(&req, &hooks).value;
    assert!(v["error"].as_str().unwrap_or("").contains("timed out after 0.05 s"), "{v}");
    assert!(start.elapsed() < Duration::from_secs(2));
    // Work off the network (checking and writing files) takes none of it: the
    // whole download is still tried (and here finds nothing listening).
    fn local(_: &mut dyn RangeRead, _: &PackAsk) -> Option<Value> {
        std::thread::sleep(Duration::from_millis(80));
        None
    }
    let hooks = HttpHooks { game_delta: Some(local), game_pack: Some(keep), ..hooks };
    let v = send(&req, &hooks).value;
    assert!(!v["error"].as_str().unwrap_or("").contains("timed out"), "{v}");
}

#[cfg(feature = "ureq")]
#[test]
fn a_package_replaced_while_its_parts_come_is_not_mixed() {
    let a = allow(&["127.0.0.1"]);
    fn delta(src: &mut dyn RangeRead, ask: &PackAsk) -> Option<Value> {
        src.tail(4).ok()?;
        let e = src.range(0, 4).unwrap_err();
        Some(json!({"ok": true, "status": 200, "pack": ask.name, "error": e}))
    }
    let hooks = HttpHooks { game_delta: Some(delta), ..HttpHooks::default() };
    let e = |port: u16| json!({"http": "get", "id": "farm", "url": format!("http://127.0.0.1:{port}/farm.gay"), "as": "pack", "name": "farm", "game": true, "hash": "sha256-b", "from": "sha256-a"});
    let (port, server) = serve_versions(b"0123456789".to_vec(), b"0123456789abc".to_vec(), true, 2);
    let v = send(&check(&e(port), &a).unwrap(), &hooks).value;
    server.join().unwrap();
    assert!(v["error"].as_str().unwrap().contains("changed"), "{v}");
}

#[test]
fn release_requests_are_gets_about_a_game() {
    let get = |extra: Value| {
        let mut e = json!({"http": "get", "id": "r", "url": "https://h.dev/.well-known/gay/farm.json", "as": "release"});
        e.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        e
    };
    assert_eq!(ok(get(json!({})), &["h.dev"]).release.and_then(|r| r.game), None);
    assert_eq!(ok(get(json!({"game": "h.dev/farm"})), &["h.dev"]).release.and_then(|r| r.game).as_deref(), Some("h.dev/farm"));
    assert!(err(get(json!({"game": 3})), &["h.dev"]).contains("\"game\" wants"));
    assert!(err(get(json!({"http": "post", "body": {}})), &["h.dev"]).contains("is for a get"));
}

#[test]
fn did_web_allows_only_get_and_local_ip_covers_reserved_ranges() {
    let did_allow = allow(&[DID_WEB]);
    let url = "https://example.org/.well-known/did.json";
    assert!(check_server(&json!({"http": "get", "id": "d", "url": url}), &did_allow).is_ok());
    for m in ["post", "put", "patch", "delete"] {
        let err = check_server(&json!({"http": m, "id": "d", "url": url}), &did_allow).unwrap_err();
        assert!(err["error"].as_str().unwrap().contains("did:web only allows get"), "{m}: {err}");
    }
    // An explicit host entry still allows non-GET methods.
    let explicit = allow(&[DID_WEB, "example.org"]);
    assert!(check_server(&json!({"http": "post", "id": "d", "url": url}), &explicit).is_ok());

    for ip in [
        "192.0.0.1",
        "198.18.0.1",
        "198.19.255.254",
        "240.0.0.1",
        "::1",
        "::192.0.2.1",
        "::ffff:0:127.0.0.1",
        "64:ff9b::1",
        "64:ff9b::127.0.0.1",
        "64:ff9b::169.254.169.254",
        "64:ff9b:1::1",
        "fec0::1",
        "2002:7f00:1::",
        "2001::1",
    ] {
        assert!(local_ip(&ip.parse().unwrap()), "{ip}");
    }
    for ip in ["8.8.8.8", "1.1.1.1", "2001:4860:4860::8888", "2606:4700:4700::1111", "64:ff9b::8.8.8.8"] {
        assert!(!local_ip(&ip.parse().unwrap()), "{ip}");
    }

    let u = url::Url::parse("http://127.0.0.1:9999/x").unwrap();
    assert!(is_explicit_local(&allow(&["127.0.0.1:9999"]), &u));
    assert!(!is_explicit_local(&allow(&["*"]), &u));
    assert!(!is_explicit_local(&allow(&[DID_WEB]), &url::Url::parse(url).unwrap()));
    assert!(!is_explicit_local(&allow(&["api.example.com"]), &url::Url::parse("https://api.example.com/x").unwrap()));
}

#[test]
fn a_path_reads_a_file_beside_the_page() {
    let page = Some("https://games.example.org/fair/");
    let get = |u: &str, page: Option<&str>| check_beside(&json!({"http": "get", "id": "a", "url": u}), &[], page);
    let why = |r: Result<Request, Value>| r.unwrap_err()["error"].as_str().unwrap().to_string();
    // Below the page's folder, with no host listed in config.
    assert_eq!(get("booths/forest.gay", page).unwrap().url, "https://games.example.org/fair/booths/forest.gay");
    assert_eq!(get("data.json?v=2", page).unwrap().url, "https://games.example.org/fair/data.json?v=2");
    // It goes as the page's own files do (with its origin's cookies); a whole address never does.
    assert!(get("data.json", page).unwrap().beside);
    assert!(!check_beside(&json!({"http": "get", "url": "https://games.example.org/fair/data.json"}), &["games.example.org".to_string()], page).unwrap().beside);
    // Nowhere else: up, the site's root, another host, another scheme.
    for u in ["../other/x.gay", "booths/../../x.gay", "/x.gay", "//evil.example/x.gay", "a\\..\\b", "", "%2e%2e/x.gay", "a/.%2E/%2e%2e/x.gay", "\t//evil.example/x.gay", ".\n./x.gay"] {
        assert!(why(get(u, page)).contains("bad url") || why(get(u, page)).contains("needs"), "{u}: {}", why(get(u, page)));
    }
    assert!(why(get("https://evil.example/x.gay", page)).contains("requests are off"));
    // Only read.
    let post = check_beside(&json!({"http": "post", "url": "scores", "body": {}}), &[], page);
    assert!(why(post).contains("only read"));
    // Off the browser, and for a sandboxed game, there is no page.
    assert!(why(get("booths/forest.gay", None)).contains("only a game in the browser"));
}
