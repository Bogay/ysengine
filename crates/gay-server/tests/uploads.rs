//! Uploads: binary bodies as `req.upload`, `multipart/form-data` as
//! `req.body` fields and `req.files`, `limits.upload-mb`, routes marked
//! `upload: true`, and uploads in `gay-server test` files.

use gay_server::config::AppConfig;
use gay_server::load::{load, MultipartInput, ServerMultipart};
use gay_server::request::{build, Incoming, Upload};
use gay_server::router::UploadRule;
use gay_server::server::{start, Options, Running};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::path::PathBuf;

#[global_allocator]
static GLOBAL: gay_ys::mem::Counting<std::alloc::System> = gay_ys::mem::Counting(std::alloc::System);

fn app(name: &str, main: &str, yaml: &str) -> PathBuf {
    let dir = gay_test_tmp::dir().join(format!("gay-server-uploads-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.ys"), format!("!ys-0\n{main}")).unwrap();
    std::fs::write(dir.join("app.yaml"), yaml).unwrap();
    dir
}

fn serve(dir: &std::path::Path) -> Running {
    start(dir, Options { port: Some(0), isolates: Some(1), quiet: true, ..Options::default() }).unwrap()
}

/// A reply's JSON (the test's own server wrote it).
#[allow(clippy::disallowed_methods, reason = "the server's own replies, in a test")]
fn parse(s: &str) -> Value {
    serde_json::from_str(s).unwrap()
}

fn hex(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

/// The request map for a body, as the server builds it.
type Built = (Map<String, Value>, Vec<Upload>);

fn req(content_type: Option<&str>, body: &[u8], upload: bool, config: &AppConfig) -> Result<Built, (u16, String)> {
    let headers: Vec<(String, String)> = content_type.map(|t| ("content-type".to_string(), t.to_string())).into_iter().collect();
    let env = Map::new();
    let b = build(&Incoming { method: "POST", target: "/up", headers: &headers, body, ip: "1.2.3.4".into(), id: "t".into(), now: 0, env: &env, secrets: &env, upload: UploadRule { any_body: upload, max_mb: None }, config })?;
    Ok((b.req, b.uploads))
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

fn multipart(boundary: &str, parts: &[(&str, Option<&str>, &str, &[u8])]) -> Vec<u8> {
    let mut out = b"a preamble that is ignored\r\n".to_vec();
    for (name, filename, ctype, bytes) in parts {
        let file = filename.map(|f| format!("; filename=\"{f}\"")).unwrap_or_default();
        let ct = if ctype.is_empty() { String::new() } else { format!("\r\nContent-Type: {ctype}") };
        out.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"{file}{ct}\r\n\r\n").as_bytes());
        out.extend_from_slice(bytes);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(format!("--{boundary}--\r\nan epilogue").as_bytes());
    out
}

/// The body as sent is there for JSON and forms too: a webhook's signature
/// is over those bytes.
#[test]
fn text_bodies_are_kept_as_sent() {
    let c = AppConfig::default();
    for (kind, body, read) in [
        ("application/json", r#"{ "b": 1.50, "a": 2 }"#, json!({"b": 1.5, "a": 2})),
        ("application/json", "{oops", Value::Null),
        ("application/x-www-form-urlencoded", "a=1+2&b=%26", json!({"a": "1 2", "b": "&"})),
    ] {
        let (r, _) = req(Some(kind), body.as_bytes(), false, &c).unwrap();
        assert_eq!((&r["text"], &r["body"]), (&json!(body), &read));
    }
    // No body is no body, whatever its type says: not bad JSON, no empty form.
    for kind in ["application/json", "application/x-www-form-urlencoded", "text/plain"] {
        let (r, _) = req(Some(kind), b"", false, &c).unwrap();
        assert_eq!((r.get("text"), &r["body"], r.get("body-error")), (None, &Value::Null, None), "{kind}");
    }
}

#[test]
fn binary_bodies_are_uploads() {
    let c = AppConfig::default();
    let (r, ups) = req(Some("image/png"), PNG, false, &c).unwrap();
    assert_eq!(r["body"], Value::Null);
    assert!(r.get("text").is_none());
    assert_eq!(r["upload"], json!({"size": PNG.len(), "type": "image/png", "sha256": hex(PNG), "handle": "upload-0"}));
    assert_eq!((ups[0].start, ups[0].end), (0, PNG.len()));
    // No content type: text, as before. Text types stay text.
    let (r, _) = req(None, b"hi", false, &c).unwrap();
    assert_eq!(r["text"], "hi");
    let (r, _) = req(Some("application/xml"), b"<a/>", false, &c).unwrap();
    assert_eq!(r["text"], "<a/>");
    // On an upload route, JSON is an upload too.
    let (r, _) = req(Some("application/json"), b"{\"a\":1}", true, &c).unwrap();
    assert_eq!(r["upload"]["type"], "application/json");
    assert_eq!(r["body"], Value::Null);
    // An empty body is no upload.
    let (r, _) = req(Some("image/png"), b"", true, &c).unwrap();
    assert!(r.get("upload").is_none());
}

#[test]
fn limits_by_kind_of_body() {
    let c = AppConfig { body_kb: 1, upload_mb: 1, ..AppConfig::default() };
    let text = vec![b'x'; 2000];
    assert_eq!(req(Some("text/plain"), &text, false, &c).unwrap_err().0, 413);
    // The same bytes as an upload are within upload-mb.
    assert!(req(Some("application/octet-stream"), &text, false, &c).is_ok());
    assert!(req(Some("text/plain"), &text, true, &c).is_ok());
    let big = vec![0u8; (1 << 20) + 1];
    let (status, why) = req(Some("application/octet-stream"), &big, false, &c).unwrap_err();
    assert_eq!(status, 413);
    assert!(why.contains("upload-mb"), "{why}");
    // A form's text fields count against body-kb.
    let body = multipart("B", &[("note", None, "", &text)]);
    let (status, why) = req(Some("multipart/form-data; boundary=B"), &body, false, &c).unwrap_err();
    assert_eq!(status, 413, "{why}");
}

#[test]
fn multipart_fields_and_files() {
    let c = AppConfig::default();
    let body = multipart(
        "----WebKitFormBoundary7MA4YWxk",
        &[
            ("title", None, "", "A cat".as_bytes()),
            ("tag", None, "", b"pet"),
            ("tag", None, "", b"cute"),
            ("photo", Some("C:\\Users\\me\\cat.png"), "image/png", PNG),
            ("notes", Some("n.txt"), "", b"line\r\n--not the boundary\r\n"),
            ("empty", Some(""), "application/octet-stream", b""),
        ],
    );
    let ct = "multipart/form-data; boundary=\"----WebKitFormBoundary7MA4YWxk\"";
    let (r, ups) = req(Some(ct), &body, false, &c).unwrap();
    assert_eq!(r["body"], json!({"title": "A cat", "tag": ["pet", "cute"]}));
    let notes = b"line\r\n--not the boundary\r\n";
    assert_eq!(
        r["files"],
        json!([
            {"name": "photo", "filename": "cat.png", "type": "image/png", "size": PNG.len(), "sha256": hex(PNG), "handle": "upload-0"},
            {"name": "notes", "filename": "n.txt", "type": "application/octet-stream", "size": notes.len(), "sha256": hex(notes), "handle": "upload-1"},
        ])
    );
    assert_eq!(&body[ups[0].start..ups[0].end], PNG);
    assert_eq!(&body[ups[1].start..ups[1].end], notes);
}

#[test]
fn bad_multipart_is_a_400() {
    let c = AppConfig::default();
    let bad = |ct: &str, body: &[u8]| req(Some(ct), body, false, &c).unwrap_err();
    assert_eq!(bad("multipart/form-data", b"--x\r\n\r\n--x--").0, 400);
    let (s, why) = bad("multipart/form-data; boundary=x", b"--x\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\nno end");
    assert_eq!(s, 400);
    assert!(why.contains("closing boundary"), "{why}");
    assert!(bad("multipart/form-data; boundary=x", b"--x\r\nContent-Disposition: form-data\r\n\r\nv\r\n--x--").1.contains("no name"));
    assert!(bad("multipart/form-data; boundary=x", b"--x\r\nContent-Disposition: attachment; name=a\r\n\r\nv\r\n--x--").1.contains("form-data"));
    let many: Vec<u8> = (0..300).flat_map(|i| format!("--x\r\nContent-Disposition: form-data; name=f{i}\r\n\r\nv\r\n").into_bytes()).chain(b"--x--".to_vec()).collect();
    assert!(bad("multipart/form-data; boundary=x", &many).1.contains("more than 256 parts"));
}

#[test]
fn utf8_file_names() {
    let body = b"--b\r\nContent-Disposition: form-data; name=\"f\"; filename=\"x.txt\"; filename*=UTF-8''%E6%97%A5%20%22q%22.txt\r\n\r\nhi\r\n--b--";
    let m = load::<ServerMultipart>(MultipartInput { boundary: "b", body }).unwrap();
    assert_eq!(m.files[0].filename, "日 \"q\".txt");
    let body = b"--b\r\nContent-Disposition: form-data; name=\"f\"; filename=\"say \\\"hi\\\".txt\"\r\n\r\nhi\r\n--b--";
    let m = load::<ServerMultipart>(MultipartInput { boundary: "b", body }).unwrap();
    assert_eq!(m.files[0].filename, "say \"hi\".txt");
}

const MAIN: &str = "routes =::\n\
- [PUT, /raw, raw, {upload: true}]\n\
- [POST, /any, raw]\n\
- [POST, /form, form, [mw], {upload: true}]\n\
- [POST, /text, text-of]\n\
defn mw(h): h\n\
defn raw(req): json(vector(req.body req.upload))\n\
defn form(req): json(vector(req.body req.files))\n\
defn text-of(req): text(count(req.text))\n";

#[test]
fn over_http() {
    let dir = app("http", MAIN, "limits: {body-kb: 1, upload-mb: 1}\n");
    let s = serve(&dir);
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let url = |p: &str| format!("http://{}{p}", s.addr);
    let read = |mut r: ureq::http::Response<ureq::Body>| (r.status().as_u16(), r.body_mut().read_to_string().unwrap());

    // JSON on an upload route: kept whole, as bytes.
    let (st, b) = read(agent.put(url("/raw")).header("content-type", "application/json").send("{\"a\": 1}").unwrap());
    assert_eq!(st, 200, "{b}");
    let v = parse(&b);
    assert_eq!(v[0], Value::Null);
    assert_eq!(v[1]["size"], 8);
    assert_eq!(v[1]["sha256"], hex(b"{\"a\": 1}"));
    // A picture on any route, past body-kb but within upload-mb.
    let pic: Vec<u8> = PNG.iter().copied().cycle().take(5000).collect();
    let (st, b) = read(agent.post(url("/any")).header("content-type", "image/png").send(&pic[..]).unwrap());
    assert_eq!(st, 200, "{b}");
    let v = parse(&b);
    assert_eq!(v[1], json!({"size": 5000, "type": "image/png", "sha256": hex(&pic), "handle": "upload-0"}));
    // Past upload-mb: a 413 before the app sees it.
    let big = vec![7u8; (1 << 20) + 10];
    let (st, b) = read(agent.post(url("/any")).header("content-type", "application/octet-stream").send(&big[..]).unwrap());
    assert_eq!(st, 413, "{b}");
    assert!(b.contains("upload-mb"), "{b}");
    // Text past body-kb is still a 413.
    let (st, _) = read(agent.post(url("/text")).header("content-type", "text/plain").send(&"x".repeat(2000)).unwrap());
    assert_eq!(st, 413);
    // A form with a file, through middleware.
    let body = multipart("zz", &[("title", None, "", b"hi"), ("pic", Some("a.png"), "image/png", PNG)]);
    let (st, b) = read(agent.post(url("/form")).header("content-type", "multipart/form-data; boundary=zz").send(&body[..]).unwrap());
    assert_eq!(st, 200, "{b}");
    let v = parse(&b);
    assert_eq!(v[0], json!({"title": "hi"}));
    assert_eq!(v[1][0]["filename"], "a.png");
    assert_eq!(v[1][0]["size"], PNG.len());
    // A broken one is a 400.
    let (st, _) = read(agent.post(url("/form")).header("content-type", "multipart/form-data; boundary=zz").send("--zz\r\nnope").unwrap());
    assert_eq!(st, 400);
}

#[test]
fn a_route_with_a_smaller_limit() {
    let main = "routes =: vec(concat(routes-at('/small/er' SMALL) [['POST' '/big' 'raw']]))\n\
SMALL =::\n- [POST, /, raw, {upload: true, upload-mb: 1}]\n- [POST, '/:id', raw, {upload-mb: 9}]\n\
defn raw(req): text(str(req.upload.size))\n";
    // SMALL is above routes: a value uses what is above it.
    let (routes, rest) = main.split_once('\n').unwrap();
    let main = format!("{rest}{routes}\n");
    let dir = app("small", &main, "limits: {upload-mb: 2}\n");
    let s = serve(&dir);
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let send = |path: &str, size: usize| {
        let r = agent.post(format!("http://{}{path}", s.addr)).header("content-type", "application/octet-stream").send(&vec![7u8; size]);
        let mut r = r.unwrap();
        (r.status().as_u16(), r.body_mut().read_to_string().unwrap())
    };
    let mb = 1 << 20;
    assert_eq!(send("/small/er", mb), (200, mb.to_string()));
    let (status, body) = send("/small/er", mb + 1);
    assert!(status == 413 && body.contains("more than 1 MB (the route's upload-mb)"), "{status} {body}");
    assert_eq!(send("/big", mb + 1).0, 200);
    // The app's own limit holds where a route allows more.
    let (status, body) = send("/small/er/x", 2 * mb + 1);
    assert!(status == 413 && body.contains("more than 2 MB (app.yaml"), "{status} {body}");
}

#[test]
fn route_options_are_checked() {
    let bad = |rows: &str| {
        let dir = app("bad-route", &format!("routes =::\n{rows}\ndefn h(req): text('ok')\n"), "");
        match start(&dir, Options { port: Some(0), isolates: Some(1), quiet: true, ..Options::default() }) {
            Ok(_) => panic!("{rows} loaded"),
            Err(e) => e,
        }
    };
    assert!(bad("- [POST, /a, h, {uplaod: true}]").contains("no route option"));
    assert!(bad("- [POST, /a, h, {upload-mb: 0}]").contains("from 1 to 4096"));
    assert!(bad("- [POST, /a, h, {upload: yes please}]").contains("true or false"));
    assert!(bad("- [POST, /a, h, {upload: true}, []]").contains("comes last"));
}

#[test]
fn uploads_in_test_files() {
    let dir = app("testfile", MAIN, "limits: {body-kb: 1, upload-mb: 1}\n");
    std::fs::create_dir_all(dir.join("fixtures")).unwrap();
    std::fs::write(dir.join("fixtures/a.png"), PNG).unwrap();
    std::fs::create_dir_all(dir.join("test")).unwrap();
    let sha = hex(PNG);
    std::fs::write(
        dir.join("test/up.yaml"),
        format!(
            "- name: a file\n  request: {{method: PUT, path: /raw, headers: {{content-type: image/png}}, upload: {{file: fixtures/a.png}}}}\n  reply: {{json: [null, {{size: {n}, type: image/png, sha256: {sha}, handle: upload-0}}]}}\n\
             - name: base64\n  request: {{method: POST, path: /any, upload: {{base64: AAEC}}}}\n  reply: {{json: [null, {{size: 3, type: application/octet-stream, sha256: {sha3}, handle: upload-0}}]}}\n\
             - name: form\n  request:\n    method: POST\n    path: /form\n    body: {{title: hi, tag: [a, b]}}\n    files:\n    - {{name: pic, filename: a.png, type: image/png, file: fixtures/a.png}}\n    - {{name: note, text: hello}}\n\
             \x20 reply: {{json: [{{title: hi, tag: [a, b]}}, [{{name: pic, filename: a.png, type: image/png, size: {n}, sha256: {sha}, handle: upload-0}}, {{name: note, filename: file, type: application/octet-stream, size: 5, sha256: {sha5}, handle: upload-1}}]]}}\n\
             - name: too big\n  request: {{method: POST, path: /text, body: \"{big}\"}}\n  reply: {{status: 413}}\n",
            n = PNG.len(),
            sha3 = hex(&[0, 1, 2]),
            sha5 = hex(b"hello"),
            big = "x".repeat(1100),
        ),
    )
    .unwrap();
    let out = gay_server::testrun::run(&dir, None, false).unwrap();
    assert_eq!((out.passed, out.failed.len()), (4, 0), "{:?}", out.failed);
    // A path outside the app folder is refused.
    std::fs::write(dir.join("test/up.yaml"), "- request: {method: PUT, path: /raw, upload: {file: ../x}}\n  reply: {status: 200}\n").unwrap();
    let e = gay_server::testrun::run(&dir, None, false).unwrap_err();
    assert!(e.contains("inside the app folder"), "{e}");
}
