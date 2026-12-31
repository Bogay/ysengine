//! Blobs: the `blob` asks on gay-server's folder store, `blob-reply` with
//! ETag, Range and 304, keys, and blobs in `gay-server test --db`.

use base64::Engine;
use gay_server::load::{load, RangeInput, ServerRange};
use gay_server::server::{start, Options, Running};
use serde_json::{json, Value};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[global_allocator]
static GLOBAL: gay_ys::mem::Counting<std::alloc::System> = gay_ys::mem::Counting(std::alloc::System);

const MAIN: &str = r#"routes =::
- [PUT, /files/*, put-file, {upload: true}]
- [GET, /files/*, get-file]
- [DELETE, /files/*, del-file]
- [GET, /head/*, head-file]
- [GET, /hash/*, hash-file]
- [GET, /text/*, text-file]
- [GET, /read/*, read-file]
- [GET, /list, list-files]
- [POST, /note, note]
- [POST, /form, form]
- [POST, /peek, peek, {upload: true}]
- [GET, /bad, bad-key]
- [POST, /bytes, bytes]
- [GET, /own/*, own]
- [GET, /takes, takes]

defn key(req): get(req.params "*")
defn put-file(req): ask(blob-put(key(req) req.upload.handle) json)
defn get-file(req): blob-reply(key(req) hash-map("cache-control" "max-age=60"))
defn del-file(req): ask(blob-delete(key(req)) json)
defn head-file(req): ask(blob-head(key(req)) json)
defn hash-file(req): ask(blob-hash(key(req)) json)
defn text-file(req): ask(blob-text(key(req)) json)
defn read-file(req): ask(blob-read(key(req) 2 6) json)
defn list-files(req): ask(blob-list(get(req.query "prefix" "") hash-map("limit" 2 "after" get(req.query "after"))) json)
defn note(req): ask(blob-put-text("notes/a.md" req.text) json)
defn form(req): ask(blob-put(str("form/" get(first(req.files) "filename")) get(first(req.files) "handle")) json)
defn peek(req): ask(upload-read(req.upload.handle 0 4) json)
defn own(req): blob-reply(key(req) hash-map("etag" "\"v1\"" "content-type" "text/javascript" "content-encoding" "br"))
defn takes(req): json(map(\(accepts-encoding?(req _)) ["br" "GZIP" "zstd"]))
defn bytes(req): ask(blob-put-bytes("pics/b64.png" (if req.body.twice str(req.body.b64 req.body.b64) req.body.b64) req.body.type) json)
defn bad-key(req): ask(blob-put-text("a/../b" "x") json)
"#;

fn app(name: &str) -> PathBuf {
    let dir = gay_test_tmp::dir().join(format!("gay-server-blobs-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.ys"), format!("!ys-0\n{MAIN}")).unwrap();
    std::fs::write(dir.join("app.yaml"), "limits: {body-kb: 1}\n").unwrap();
    dir
}

fn serve(dir: &Path) -> Running {
    start(dir, Options { port: Some(0), isolates: Some(2), quiet: true, ..Options::default() }).unwrap()
}

#[allow(clippy::disallowed_methods, reason = "the server's own replies, in a test")]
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
fn a_large_file_is_sent_in_parts() {
    let dir = app("large");
    let s = serve(&dir);
    let h = Http::new(&s);
    let big: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    h.send("PUT", "/files/big.bin", "application/octet-stream", &big);
    let (st, hs, body) = h.get("/files/big.bin", &[]);
    assert_eq!((st, header(&hs, "content-length")), (200, Some("300000")));
    assert!(body == big);
    let (st, hs, body) = h.get("/files/big.bin", &[("range", "bytes=60000-200000")]);
    assert_eq!((st, header(&hs, "content-length")), (206, Some("140001")));
    assert!(body == big[60_000..=200_000]);
    // A HEAD has the length and reads nothing: it answers with the file gone too, and a GET can't.
    let hash = sha(&big);
    std::fs::remove_file(dir.join(".data/blobs").join(&hash[..2]).join(&hash[2..])).unwrap();
    let r = h.agent.head(format!("{}/files/big.bin", h.base)).call().unwrap();
    assert_eq!((r.status().as_u16(), r.headers().get("content-length").unwrap().to_str().unwrap()), (200, "300000"));
    assert_eq!(h.get("/files/big.bin", &[]).0, 500);
}

#[test]
fn a_connection_that_reads_nothing_holds_few_files() {
    let dir = app("unread");
    let s = serve(&dir);
    Http::new(&s).send("PUT", "/files/big.bin", "application/octet-stream", &[7; 200_000]);
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(async {
        let tcp = tokio::net::TcpStream::connect(s.addr).await.unwrap();
        let (client, conn) = h2::client::Builder::new().initial_window_size(0).handshake::<_, bytes::Bytes>(tcp).await.unwrap();
        tokio::spawn(conn);
        let mut client = client.ready().await.unwrap();
        let mut asked: Vec<_> = (0..40)
            .map(|_| client.send_request(hyper::Request::get(format!("http://{}/files/big.bin", s.addr)).body(()).unwrap(), true).unwrap().0)
            .collect();
        let mut begun = Vec::new();
        while let Some(i) = tokio::time::timeout(Duration::from_millis(500), first_ready(&mut asked)).await.ok() {
            begun.push(i);
        }
        assert_eq!(begun.len(), 16, "the others wait for a place");
        // Two that are given up leave their places to two that wait.
        begun.truncate(14);
        for _ in 0..2 {
            begun.push(tokio::time::timeout(Duration::from_secs(5), first_ready(&mut asked)).await.unwrap());
        }
        assert!(tokio::time::timeout(Duration::from_millis(300), first_ready(&mut asked)).await.is_err());
    });
}

/// The first of these replies to begin, taken out of the list.
async fn first_ready(asked: &mut Vec<h2::client::ResponseFuture>) -> hyper::Response<h2::RecvStream> {
    std::future::poll_fn(|cx| {
        for i in 0..asked.len() {
            if let std::task::Poll::Ready(r) = std::pin::Pin::new(&mut asked[i]).poll(cx) {
                drop(asked.remove(i));
                return std::task::Poll::Ready(r.unwrap());
            }
        }
        std::task::Poll::Pending
    })
    .await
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
    assert_eq!(h.json("/hash/pics/cat.png"), json!({"ok": true, "sha256": sha(PNG), "size": PNG.len()}));
    assert_eq!(h.json("/hash/pics/none.png")["missing"], true);
    let read = h.json("/read/pics/cat.png");
    assert_eq!(read, json!({"ok": true, "bytes": base64::engine::general_purpose::STANDARD.encode(&PNG[2..6]), "start": 2, "end": 6, "size": PNG.len()}));

    // The same bytes as base64: the same file.
    let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
    let put = |body: Value| h.send("POST", "/bytes", "application/json", body.to_string().as_bytes());
    assert_eq!(put(json!({"b64": b64(PNG), "type": "image/png"})), json!({"ok": true, "key": "pics/b64.png", "size": PNG.len(), "sha256": sha(PNG)}));
    assert_eq!(h.get("/files/pics/b64.png", &[]).2, PNG);
    assert_eq!(h.json("/head/pics/b64.png")["type"], "image/png");
    assert_eq!(put(json!({"b64": "not base64!"}))["ok"], false);
    assert_eq!(put(json!({"b64": b64(&[7; 700])}))["ok"], true);
    assert_eq!(h.json("/head/pics/b64.png")["type"], "application/octet-stream");
    // Past limits.body-kb (1 KB here), which the request's own body must stay under: `twice` doubles it.
    assert!(put(json!({"b64": b64(&[7; 600]), "twice": true}))["error"].as_str().unwrap().contains("limits.body-kb"));
    h.send("DELETE", "/files/pics/b64.png", "", b"");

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
    let dir = gay_test_tmp::dir().join(format!("gay-server-blobs-cors-{}", std::process::id()));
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
fn an_apps_own_tag_type_and_encoding() {
    use gay_server_core::blobs::{reply_head, Head, Meta};
    let meta = |sha256: &str| Meta { size: 10, content_type: "application/zip".into(), sha256: sha256.into() };
    let pairs = |hs: &[(&str, &str)]| -> Vec<(String, String)> { hs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() };
    let head = |sha: &str, req: &[(&str, &str)], own: &[(&str, &str)]| -> Head { reply_head(&meta(sha), &pairs(req), 200, &pairs(own)) };
    let own = [("etag", "\"v1\""), ("content-type", "text/html"), ("content-encoding", "br")];
    let h = head("ab", &[], &own);
    assert_eq!(h.headers.iter().filter(|(k, _)| k == "etag" || k == "content-type").count(), 2);
    assert_eq!((header(&h.headers, "etag"), header(&h.headers, "content-type")), (Some("\"v1\""), Some("text/html")));
    // Both conditions go by the app's tag, not the file's.
    let h = head("ab", &[("if-none-match", "W/\"v1\"")], &own);
    assert_eq!((h.status, h.range, header(&h.headers, "content-encoding")), (304, None, None));
    assert_eq!(head("ab", &[("if-none-match", "\"ab\"")], &own).status, 200);
    assert_eq!(head("ab", &[("range", "bytes=0-1"), ("if-range", "\"v1\"")], &own).status, 206);
    assert_eq!(head("ab", &[("range", "bytes=0-1"), ("if-range", "\"ab\"")], &own).status, 200);
    let h = head("ab", &[("range", "bytes=99-")], &own);
    assert_eq!((h.status, header(&h.headers, "content-encoding"), header(&h.headers, "content-type")), (416, None, None));
    // A weak tag matches If-None-Match, never If-Range.
    let weak = [("etag", "W/\"v1\"")];
    assert_eq!(head("ab", &[("if-none-match", "\"v1\"")], &weak).status, 304);
    // A comma in a tag, a list of tags, and what a 304 keeps.
    let comma = [("etag", "\"a,b\""), ("vary", "accept-encoding"), ("content-encoding", "br")];
    let h = head("ab", &[("if-none-match", "\"x\", W/\"a,b\"")], &comma);
    assert_eq!((h.status, header(&h.headers, "vary"), header(&h.headers, "content-encoding")), (304, Some("accept-encoding"), None));
    assert_eq!(head("ab", &[("if-none-match", "\"a\", \"b\"")], &comma).status, 200);
    // An app's own type alone leaves the sandbox on.
    assert_eq!(header(&head("ab", &[], &[("content-type", "text/html")]).headers, "content-security-policy"), Some("sandbox"));
    assert_eq!(head("ab", &[("range", "bytes=0-1"), ("if-range", "W/\"v1\"")], &weak).status, 200);
    // A bare tag gets its quotes; one that can't be a tag is left for the file's.
    assert_eq!(header(&head("ab", &[], &[("etag", "v1")]).headers, "etag"), Some("\"v1\""));
    for bad in ["", "\"\"", "a\"b", "a b", "W/"] {
        let h = head("ab", &[], &[("etag", bad)]);
        assert_eq!(header(&h.headers, "etag"), Some(if bad == "W/" { "\"W/\"" } else { "\"ab\"" }), "{bad:?}");
    }
    // A file with no hash kept has no tag, so an empty one can't match.
    let h = head("", &[("if-none-match", "\"\"")], &[]);
    assert_eq!((h.status, header(&h.headers, "etag")), (200, None));
    assert_eq!(head("", &[("range", "bytes=0-1"), ("if-range", "\"\"")], &[]).status, 200);
}

#[test]
fn a_compressed_file_and_the_encodings_a_client_takes() {
    let dir = app("encodings");
    let s = serve(&dir);
    let h = Http::new(&s);
    h.send("PUT", "/files/a.js.br", "application/octet-stream", b"packed");
    let (st, hs, body) = h.get("/own/a.js.br", &[]);
    assert_eq!((st, body.as_slice()), (200, b"packed".as_slice()));
    assert_eq!((header(&hs, "content-encoding"), header(&hs, "content-type"), header(&hs, "etag")), (Some("br"), Some("text/javascript"), Some("\"v1\"")));
    let takes = |v: &str| parse(&String::from_utf8(h.get("/takes", &[("accept-encoding", v)]).2).unwrap());
    assert_eq!(takes("gzip, deflate, br"), json!([true, true, false]));
    assert_eq!(takes("br;q=0, *"), json!([false, true, true]));
    assert_eq!(takes("br; q=0.5,gzip;q=0.000"), json!([true, false, false]));
    assert_eq!(takes("*;q=0"), json!([false, false, false]));
    assert_eq!(parse(&String::from_utf8(h.get("/takes", &[]).2).unwrap()), json!([false, false, false]));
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
