//! Blobs: the `blob` asks on gay-server's folder store, `blob-reply` with
//! ETag, Range and 304, keys, and blobs in `gay-server test --db`.

use base64::Engine;
use gay_server::load::{load, RangeInput, ServerRange};
use gay_server::server::{start, Options, Running};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

#[global_allocator]
static GLOBAL: gay_ys::mem::Counting<std::alloc::System> = gay_ys::mem::Counting(std::alloc::System);

const MAIN: &str = r#"routes =::
- [PUT, /files/*, put-file, {upload: true}]
- [GET, /files/*, get-file]
- [DELETE, /files/*, del-file]
- [GET, /head/*, head-file]
- [GET, /text/*, text-file]
- [GET, /read/*, read-file]
- [GET, /list, list-files]
- [POST, /note, note]
- [POST, /form, form]
- [POST, /peek, peek, {upload: true}]
- [GET, /bad, bad-key]

defn key(req): get(req.params "*")
defn put-file(req): ask(blob-put(key(req) req.upload.handle) json)
defn get-file(req): blob-reply(key(req) hash-map("cache-control" "max-age=60"))
defn del-file(req): ask(blob-delete(key(req)) json)
defn head-file(req): ask(blob-head(key(req)) json)
defn text-file(req): ask(blob-text(key(req)) json)
defn read-file(req): ask(blob-read(key(req) 2 6) json)
defn list-files(req): ask(blob-list(get(req.query "prefix" "") hash-map("limit" 2 "after" get(req.query "after"))) json)
defn note(req): ask(blob-put-text("notes/a.md" req.text) json)
defn form(req): ask(blob-put(str("form/" get(first(req.files) "filename")) get(first(req.files) "handle")) json)
defn peek(req): ask(upload-read(req.upload.handle 0 4) json)
defn bad-key(req): ask(blob-put-text("a/../b" "x") json)
"#;

fn app(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gay-server-blobs-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.ys"), format!("!ys-0\n{MAIN}")).unwrap();
    std::fs::write(dir.join("app.yaml"), "limits: {body-kb: 1}\n").unwrap();
    dir
}

fn serve(dir: &Path) -> Running {
    start(dir, Options { port: Some(0), isolates: Some(2), quiet: true, ..Options::default() }).unwrap()
}

#[allow(clippy::disallowed_methods)]
fn parse(s: &str) -> Value {
    serde_json::from_str(s).unwrap_or_else(|e| panic!("{e}: {s}"))
}

fn sha(b: &[u8]) -> String {
    gay_server::crypto::sha256_hex(b)
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

/// Files under the blobs folder (not counting the folders).
fn files(dir: &Path) -> usize {
    fn walk(p: &Path) -> usize {
        std::fs::read_dir(p).map(|r| r.flatten().map(|e| if e.path().is_dir() { walk(&e.path()) } else { 1 }).sum()).unwrap_or(0)
    }
    walk(&dir.join(".data/blobs"))
}

struct Http {
    agent: ureq::Agent,
    base: String,
}

impl Http {
    fn new(s: &Running) -> Http {
        Http { agent: ureq::Agent::config_builder().http_status_as_error(false).build().into(), base: format!("http://{}", s.addr) }
    }
    fn get(&self, path: &str, headers: &[(&str, &str)]) -> (u16, Vec<(String, String)>, Vec<u8>) {
        let mut r = self.agent.get(format!("{}{path}", self.base));
        for (k, v) in headers {
            r = r.header(*k, *v);
        }
        let mut r = r.call().unwrap();
        let hs = r.headers().iter().map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string())).collect();
        (r.status().as_u16(), hs, r.body_mut().read_to_vec().unwrap())
    }
    fn json(&self, path: &str) -> Value {
        parse(&String::from_utf8(self.get(path, &[]).2).unwrap())
    }
    fn send(&self, method: &str, path: &str, ct: &str, body: &[u8]) -> Value {
        let url = format!("{}{path}", self.base);
        let mut r = match method {
            "PUT" => self.agent.put(url).header("content-type", ct).send(body).unwrap(),
            "POST" => self.agent.post(url).header("content-type", ct).send(body).unwrap(),
            _ => self.agent.delete(url).call().unwrap(),
        };
        parse(&r.body_mut().read_to_string().unwrap())
    }
}

fn header<'a>(hs: &'a [(String, String)], k: &str) -> Option<&'a str> {
    hs.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
}

#[test]
fn keep_and_send_files() {
    let dir = app("http");
    let s = serve(&dir);
    let h = Http::new(&s);
    let put = h.send("PUT", "/files/pics/cat.png", "image/png", PNG);
    assert_eq!(put, json!({"ok": true, "key": "pics/cat.png", "size": PNG.len(), "sha256": sha(PNG)}));

    // Sent whole, with its tag and the app's cache-control.
    let (st, hs, body) = h.get("/files/pics/cat.png", &[]);
    assert_eq!((st, body.as_slice()), (200, PNG));
    let etag = format!("\"{}\"", sha(PNG));
    assert_eq!(header(&hs, "etag"), Some(etag.as_str()));
    assert_eq!(header(&hs, "content-type"), Some("image/png"));
    assert_eq!(header(&hs, "cache-control"), Some("max-age=60"));
    // An uploaded file never runs script on the app's origin.
    assert_eq!(header(&hs, "x-content-type-options"), Some("nosniff"));
    assert_eq!(header(&hs, "content-security-policy"), Some("sandbox"));
    assert_eq!(header(&hs, "accept-ranges"), Some("bytes"));
    // Not changed: a 304 with no body.
    let (st, _, body) = h.get("/files/pics/cat.png", &[("if-none-match", &etag)]);
    assert_eq!((st, body.len()), (304, 0));
    // A range, and one past the end.
    let (st, hs, body) = h.get("/files/pics/cat.png", &[("range", "bytes=2-5")]);
    assert_eq!((st, body.as_slice()), (206, &PNG[2..6]));
    assert_eq!(header(&hs, "content-range"), Some(format!("bytes 2-5/{}", PNG.len()).as_str()));
    let (st, _, body) = h.get("/files/pics/cat.png", &[("range", "bytes=-3")]);
    assert_eq!((st, body.as_slice()), (206, &PNG[PNG.len() - 3..]));
    let (st, hs, _) = h.get("/files/pics/cat.png", &[("range", "bytes=100-")]);
    assert_eq!(st, 416);
    assert_eq!(header(&hs, "content-range"), Some(format!("bytes */{}", PNG.len()).as_str()));
    // An If-Range for another version: the whole file.
    let (st, _, body) = h.get("/files/pics/cat.png", &[("range", "bytes=2-5"), ("if-range", "\"old\"")]);
    assert_eq!((st, body.len()), (200, PNG.len()));
    assert_eq!(h.get("/files/pics/none.png", &[]).0, 404);

    let head = h.json("/head/pics/cat.png");
    assert_eq!((head["ok"].clone(), head["size"].clone(), head["type"].clone(), head["sha256"].clone()), (json!(true), json!(PNG.len()), json!("image/png"), json!(sha(PNG))));
    assert!(head["updated"].as_u64().unwrap() > 1_700_000_000_000);
    assert_eq!(h.json("/head/pics/none.png")["missing"], true);
    let read = h.json("/read/pics/cat.png");
    assert_eq!(read, json!({"ok": true, "bytes": base64::engine::general_purpose::STANDARD.encode(&PNG[2..6]), "start": 2, "end": 6, "size": PNG.len()}));

    // Two keys, one file; it goes with the last of them.
    h.send("PUT", "/files/pics/dup.png", "image/png", PNG);
    assert_eq!(files(&dir), 1);
    assert_eq!(h.send("DELETE", "/files/pics/cat.png", "", b""), json!({"ok": true, "deleted": true}));
    assert_eq!(h.get("/files/pics/dup.png", &[]).2, PNG);
    // A put over a key replaces it, and its old file goes.
    h.send("PUT", "/files/pics/dup.png", "image/png", b"other");
    assert_eq!(files(&dir), 1);
    assert_eq!(h.get("/files/pics/dup.png", &[]).2, b"other");
    h.send("DELETE", "/files/pics/dup.png", "", b"");
    assert_eq!(files(&dir), 0);
    assert_eq!(h.send("DELETE", "/files/pics/dup.png", "", b""), json!({"ok": true, "deleted": false}));

    // Lists in pages.
    for k in ["list/c", "list/a", "list/b", "other"] {
        h.send("PUT", &format!("/files/{k}"), "application/octet-stream", k.as_bytes());
    }
    assert_eq!(h.json("/list?prefix=list/"), json!({"ok": true, "keys": ["list/a", "list/b"], "next": "list/b"}));
    assert_eq!(h.json("/list?prefix=list/&after=list/b"), json!({"ok": true, "keys": ["list/c"], "next": null}));

    // Text in and out; a picture isn't text; more than body-kb isn't either.
    assert_eq!(h.send("POST", "/note", "text/plain", "héllo".as_bytes())["ok"], true);
    assert_eq!(h.json("/text/notes/a.md"), json!({"ok": true, "text": "héllo"}));
    let (_, hs, _) = h.get("/files/notes/a.md", &[]);
    assert_eq!(header(&hs, "content-type"), Some("text/plain; charset=utf-8"));
    h.send("PUT", "/files/pics/cat.png", "image/png", PNG);
    assert!(h.json("/text/pics/cat.png")["error"].as_str().unwrap().contains("not UTF-8"));
    h.send("PUT", "/files/big.txt", "text/plain", &[b'x'; 2000]);
    assert!(h.json("/text/big.txt")["error"].as_str().unwrap().contains("read it in parts"));
    // A read is capped at body-kb.
    assert_eq!(h.json("/read/big.txt")["end"], 6);

    // A form's file, and a peek at an upload.
    let body = b"--b\r\nContent-Disposition: form-data; name=\"pic\"; filename=\"a.png\"\r\nContent-Type: image/png\r\n\r\n\x89PNG\r\n--b--";
    assert_eq!(h.send("POST", "/form", "multipart/form-data; boundary=b", body)["key"], "form/a.png");
    assert_eq!(h.get("/files/form/a.png", &[]).2, b"\x89PNG");
    let peek = h.send("POST", "/peek", "application/octet-stream", PNG);
    assert_eq!(peek, json!({"ok": true, "bytes": base64::engine::general_purpose::STANDARD.encode(&PNG[..4]), "start": 0, "end": 4, "size": PNG.len()}));
    assert!(h.json("/bad")["error"].as_str().unwrap().contains("can't be empty, . or .."));
}

#[test]
fn cors_lets_a_page_on_another_origin_read_ranges() {
    use gay_server_core::blobs::{reply_head, Meta};
    // The test runner: the reply of an app with the `cors` middleware (a preflight and a blob).
    let dir = std::env::temp_dir().join(format!("gay-server-blobs-cors-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("test")).unwrap();
    std::fs::write(dir.join("main.ys"), "!ys-0\nroutes =::\n- [GET, /files/*, get-file]\n- [PUT, /files/*, put-file, {upload: true}]\nmiddleware =:: [cors]\ndefn key(req): get(req.params \"*\")\ndefn get-file(req): blob-reply(key(req))\ndefn put-file(req): ask(blob-put(key(req) req.upload.handle) json)\n").unwrap();
    std::fs::write(
        dir.join("test/cors.yaml"),
        "- name: put\n  request: {method: PUT, path: /files/x.bin, upload: {base64: AAEC}}\n  reply: {status: 200}\n\
         - name: a preflight allows Range and If-Range\n  request: {method: OPTIONS, path: /files/x.bin}\n  reply: {status: 204, headers: {access-control-allow-headers: 'content-type, authorization, range, if-range', access-control-allow-origin: '*'}}\n\
         - name: a blob reply exposes what a part is read by\n  request: {path: /files/x.bin}\n  reply: {status: 200, blob: x.bin, headers: {access-control-expose-headers: 'content-range, content-length, accept-ranges, etag', access-control-allow-origin: '*'}}\n",
    )
    .unwrap();
    let out = gay_server::testrun::run(&dir, None, true).unwrap();
    assert_eq!((out.passed, out.failed.len()), (3, 0), "{:?}", out.failed);
    // The server's own head for a ranged blob keeps the app's CORS headers beside Content-Range.
    let own = vec![
        ("access-control-allow-origin".to_string(), "*".to_string()),
        ("access-control-expose-headers".to_string(), "content-range, content-length, accept-ranges, etag".to_string()),
    ];
    let meta = Meta { size: 10, content_type: "application/zip".into(), sha256: "ab".into() };
    let head = reply_head(&meta, &[("range".into(), "bytes=-4".into())], 200, &own);
    assert_eq!(head.status, 206);
    for (k, v) in &own {
        assert_eq!(header(&head.headers, k), Some(v.as_str()), "{k}");
    }
    assert_eq!(header(&head.headers, "content-range"), Some("bytes 6-9/10"));
}

#[test]
fn keys() {
    use gay_server::isolate::Reply;
    use gay_server_core::blobs::check_key;
    for ok in ["a", "pics/cat.png", "日本/語", "a b/c"] {
        assert!(check_key(ok).is_ok(), "{ok}");
    }
    for bad in ["", "/a", "a/", "a//b", "a/../b", "./a", "a\\b", "a\nb", &"x".repeat(513)] {
        assert!(check_key(bad).is_err(), "{bad:?}");
    }
    assert!(Reply::from_data(json!({"status": 200, "blob": "../x"})).is_err());
}

#[test]
fn ranges() {
    let r = |h: Option<&str>, size: u64| load::<ServerRange>(RangeInput { header: h, size }).unwrap();
    use ServerRange::*;
    assert_eq!(r(None, 10), Whole);
    assert_eq!(r(Some("bytes=0-0"), 10), Part { start: 0, end: 1 });
    assert_eq!(r(Some("bytes=5-"), 10), Part { start: 5, end: 10 });
    assert_eq!(r(Some("bytes=5-100"), 10), Part { start: 5, end: 10 });
    assert_eq!(r(Some("bytes=-4"), 10), Part { start: 6, end: 10 });
    assert_eq!(r(Some("bytes=-40"), 10), Part { start: 0, end: 10 });
    assert_eq!(r(Some("bytes=10-"), 10), Unsatisfiable);
    assert_eq!(r(Some("bytes=-0"), 10), Unsatisfiable);
    assert_eq!(r(Some("bytes=0-1,4-5"), 10), Whole);
    assert_eq!(r(Some("bytes=5-2"), 10), Whole);
    assert_eq!(r(Some("items=0-1"), 10), Whole);
    assert_eq!(r(Some("bytes=x-1"), 10), Whole);
    assert_eq!(r(Some("bytes=0-"), 0), Unsatisfiable);
}

#[test]
fn blobs_in_test_files() {
    let dir = app("testfile");
    std::fs::create_dir_all(dir.join("test")).unwrap();
    std::fs::write(
        dir.join("test/files.yaml"),
        format!(
            "- name: keep\n  request: {{method: PUT, path: /files/x.bin, upload: {{base64: AAEC}}}}\n  reply: {{json: {{ok: true, key: x.bin, size: 3, sha256: {}}}}}\n\
             - name: still there\n  request: {{path: /head/x.bin}}\n  reply: {{json: {{ok: true, size: 3, type: application/octet-stream, sha256: {}, updated: 0}}}}\n\
             - name: a reply names it\n  request: {{path: /files/x.bin}}\n  reply: {{status: 200, blob: x.bin}}\n",
            sha(&[0, 1, 2]),
            sha(&[0, 1, 2])
        ),
    )
    .unwrap();
    let out = gay_server::testrun::run(&dir, None, true).unwrap();
    assert_eq!((out.passed, out.failed.len()), (3, 0), "{:?}", out.failed);
}
