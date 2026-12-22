//! app.yaml `error-headers`: on every error gay-server answers itself, once,
//! and on none of the app's own replies.
use gay_server::server::{start, Options, Running};
use std::io::{Read, Write};
use std::time::Duration;

// As gay-server's main.rs: counts allocations for limits.memory-mb.
#[global_allocator]
static GLOBAL: gay_ys::mem::Counting<std::alloc::System> = gay_ys::mem::Counting(std::alloc::System);

const MAIN: &str = r#"!ys-0
routes =::
- [GET, /ok, ok]
- [GET, /mine, mine]
- [GET, /die, broken]
- [GET, /late, late]
- [GET, /unsendable, unsendable]
- [GET, /blob, no-blob]
- [POST, /echo, echo]
defn ok(req): text('ok')
defn mine(req): json(500 {'error' 'mine'})
defn broken(req): die('no')
defn late(req): ask(sleep(5000) \(text('late')))
defn unsendable(req): text(200 'x' {'x-bad' "a\nb"})
defn no-blob(req): blob-reply('nope')
defn echo(req): text(req.text)
defn room(state event now):: {state: 1}
"#;

const YAML: &str = r#"
limits: {deadline-ms: 300, body-kb: 1, connections: 4}
actors: {room: {path: /room/:name, handler: room, limits: {sockets: 1}}}
error-headers:
  Content-Security-Policy: "default-src 'none'; sandbox"
"#;

fn serve(name: &str, yaml: &str) -> Running {
    serve_main(name, MAIN, yaml)
}

fn serve_main(name: &str, main: &str, yaml: &str) -> Running {
    let dir = std::env::temp_dir().join(format!("gay-error-headers-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.ys"), main).unwrap();
    std::fs::write(dir.join("app.yaml"), yaml).unwrap();
    start(&dir, Options { port: Some(0), isolates: Some(1), quiet: true, ..Options::default() }).unwrap()
}

/// What the server answers to this request, as text in lower case.
fn raw(s: &Running, request: &str) -> String {
    let mut c = std::net::TcpStream::connect(s.addr).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    c.write_all(request.as_bytes()).unwrap();
    let mut out = String::new();
    let _ = c.read_to_string(&mut out);
    out.to_lowercase()
}

fn send(s: &Running, line: &str, more: &str) -> String {
    raw(s, &format!("{line} HTTP/1.1\r\nhost: x\r\nconnection: close\r\n{more}"))
}

const CSP: &str = "\r\ncontent-security-policy: default-src 'none'; sandbox\r\n";

#[test]
fn on_the_servers_own_errors_only() {
    let s = serve("all", YAML);
    let big = format!("content-type: text/plain\r\ncontent-length: 2000\r\n\r\n{}", "x".repeat(2000));
    let bad_form = "content-type: multipart/form-data\r\ncontent-length: 1\r\n\r\nx";
    let socket = "GET /room/a HTTP/1.1\r\nhost: x\r\nupgrade: websocket\r\nconnection: upgrade\r\nsec-websocket-version: 13\r\nsec-websocket-key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n";
    let mut held = std::net::TcpStream::connect(s.addr).unwrap();
    held.write_all(socket.as_bytes()).unwrap();
    let _ = held.read(&mut [0; 512]).unwrap();
    for (what, status, got) in [
        ("an error in the app", 500, send(&s, "GET /die", "\r\n")),
        ("a HEAD", 500, send(&s, "HEAD /die", "\r\n")),
        ("past the deadline", 504, send(&s, "GET /late", "\r\n")),
        ("a reply that can't be sent", 500, send(&s, "GET /unsendable", "\r\n")),
        ("no route", 404, send(&s, "GET /nope", "\r\n")),
        ("the wrong method", 405, send(&s, "POST /ok", "\r\n")),
        ("no such blob", 404, send(&s, "GET /blob", "\r\n")),
        ("too big a body", 413, send(&s, "POST /echo", &big)),
        ("a form that can't be read", 400, send(&s, "POST /echo", bad_form)),
        ("a body that never comes", 408, send(&s, "POST /echo", "content-length: 5\r\n\r\n")),
        ("a socket past its limit", 503, raw(&s, socket)),
    ] {
        assert!(got.starts_with(&format!("http/1.1 {status}")), "{what}: {got}");
        assert_eq!(got.matches(CSP).count(), 1, "{what}: {got}");
        assert_eq!(got.matches("\r\ncontent-type: application/json\r\n").count(), 1, "{what}: {got}");
    }
    for (path, status) in [("/ok", 200), ("/mine", 500)] {
        let got = send(&s, &format!("GET {path}"), "\r\n");
        assert!(got.starts_with(&format!("http/1.1 {status}")) && !got.contains("content-security-policy"), "{path}: {got}");
    }
    // The socket and three more connections kept open: the next is turned away.
    let open: Vec<_> = (0..3)
        .map(|_| {
            let mut c = std::net::TcpStream::connect(s.addr).unwrap();
            c.write_all(b"GET /ok HTTP/1.1\r\nhost: x\r\n\r\n").unwrap();
            let _ = c.read(&mut [0; 512]).unwrap();
            c
        })
        .collect();
    let got = send(&s, "GET /ok", "\r\n");
    assert!(got.starts_with("http/1.1 503") && got.contains(CSP) && got.contains("retry-after: 1"), "{got}");
    drop((held, open));
}

/// `not-found` of the app's own is its reply, and middleware's header on the
/// server's 404 stays.
#[test]
fn the_apps_own_not_found_and_middleware() {
    let own = format!("{MAIN}defn not-found(req): json(404 {{'error' 'mine'}})\n");
    let got = send(&serve_main("own", &own, YAML), "GET /nope", "\r\n");
    assert!(got.starts_with("http/1.1 404") && !got.contains("content-security-policy"), "{got}");
    let wrapped = format!("{MAIN}middleware =:: [own-csp]\ndefn own-csp(next):\n  fn(req): after(next(req) \\(add-headers(_ {{'content-security-policy' 'mine'}})))\n");
    let s = serve_main("wrapped", &wrapped, YAML);
    let got = send(&s, "POST /ok", "\r\n");
    assert!(got.starts_with("http/1.1 405") && got.matches("content-security-policy").count() == 1, "{got}");
}

#[test]
fn none_by_default() {
    let s = serve("none", "limits: {deadline-ms: 300}\n");
    for path in ["/die", "/unsendable"] {
        let got = send(&s, &format!("GET {path}"), "\r\n");
        assert!(got.starts_with("http/1.1 500") && !got.contains("content-security-policy"), "{got}");
    }
}
