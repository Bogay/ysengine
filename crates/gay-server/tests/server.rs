//! gay-server over real HTTP: a server on a free port, an app written to a
//! temporary folder, requests with ureq.

use gay_server::server::{start, Options, Running};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn app(name: &str, main: &str, yaml: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gay-server-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.ys"), format!("!ys-0\n{main}")).unwrap();
    std::fs::write(dir.join("app.yaml"), yaml).unwrap();
    dir
}

fn serve(dir: &std::path::Path, isolates: usize) -> Running {
    start(dir, Options { port: Some(0), isolates: Some(isolates), quiet: true, ..Options::default() }).unwrap()
}

/// (status, body) of a GET.
fn get(s: &Running, path: &str) -> (u16, String) {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let mut r = agent.get(format!("http://{}{path}", s.addr)).call().unwrap();
    (r.status().as_u16(), r.body_mut().read_to_string().unwrap())
}

#[test]
fn asks_dont_block_an_isolate() {
    let dir = app("slow", "routes =::\n- [GET, /slow, slow]\ndefn slow(req): ask(sleep(200) \\(text('ok')))\n", "");
    let s = serve(&dir, 1);
    let t = Instant::now();
    let threads: Vec<_> = (0..20).map(|_| {
        let addr = s.addr;
        std::thread::spawn(move || {
            let agent: ureq::Agent = ureq::Agent::config_builder().build().into();
            agent.get(format!("http://{addr}/slow")).call().unwrap().body_mut().read_to_string().unwrap()
        })
    }).collect();
    for t in threads {
        assert_eq!(t.join().unwrap(), "ok");
    }
    // 20 requests of 200 ms each on one isolate: together, not one by one.
    assert!(t.elapsed() < Duration::from_millis(1500), "{:?}", t.elapsed());
}

#[test]
fn fetch_reaches_allowed_hosts_only() {
    let up = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = up.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for c in up.incoming().flatten() {
            let mut c = c;
            let mut buf = [0u8; 4096];
            let _ = c.read(&mut buf);
            let body = r#"{"sky":"rain"}"#;
            let _ = write!(c, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
        }
    });
    let main = format!(
        "routes =::\n- [GET, /up, up]\n- [GET, /other, other]\n\
         defn up(req): ask(fetch('http://127.0.0.1:{port}/w') \\(json(_.body)))\n\
         defn other(req): ask(fetch('http://example.com/') \\(json(_)))\n"
    );
    let dir = app("fetch", &main, &format!("fetch: ['127.0.0.1:{port}']\n"));
    let s = serve(&dir, 2);
    assert_eq!(get(&s, "/up"), (200, r#"{"sky":"rain"}"#.to_string()));
    let (status, body) = get(&s, "/other");
    assert_eq!(status, 200);
    assert!(body.contains("is not in app.yaml fetch"), "{body}");
}

#[test]
fn limits() {
    let main = "routes =::\n- [GET, /spin, spin]\n- [GET, /late, late]\n- [POST, /in, in]\n- [GET, /ok, ok]\n\
                defn spin(req): reduce(+ range())\n\
                defn late(req): ask(sleep(5000) \\(text('late')))\n\
                defn in(req): text(count(req.text))\n\
                defn ok(req): text('ok')\n";
    let dir = app("limits", main, "limits: {cpu-ms: 50, deadline-ms: 300, body-kb: 1}\n");
    let s = serve(&dir, 1);
    let t = Instant::now();
    let (status, body) = get(&s, "/spin");
    assert_eq!(status, 500, "{body}");
    assert!(body.contains("internal error"), "{body}");
    assert!(t.elapsed() < Duration::from_secs(2));
    // The isolate still answers.
    assert_eq!(get(&s, "/ok"), (200, "ok".into()));
    assert_eq!(get(&s, "/late").0, 504);
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let big = "x".repeat(2000);
    let r = agent.post(format!("http://{}/in", s.addr)).send(&big).unwrap();
    assert_eq!(r.status().as_u16(), 413);
    let mut r = agent.post(format!("http://{}/in", s.addr)).send("hey").unwrap();
    assert_eq!(r.body_mut().read_to_string().unwrap(), "3");
}

#[test]
fn bad_apps_say_why() {
    let dir = app("bad", "defn x(): 1\n", "");
    let e = start(&dir, Options { port: Some(0), ..Options::default() }).err().unwrap();
    assert!(e.contains("defines no routes"), "{e}");
    let dir = app("bad2", "routes =::\n- [GET, /, nope]\n", "");
    let e = start(&dir, Options { port: Some(0), ..Options::default() }).err().unwrap();
    assert!(e.contains("\"nope\" is not a function"), "{e}");
    let dir = app("bad3", "routes =::\n- [GET, /, h]\ndefn h(req): 1\n", "prot: 1\n");
    let e = start(&dir, Options { port: Some(0), ..Options::default() }).err().unwrap();
    assert!(e.contains("unknown key \"prot\""), "{e}");
    // In dev, the server starts anyway and says why in every reply.
    let s = start(&dir, Options { port: Some(0), dev: true, quiet: true, ..Options::default() }).unwrap();
    let (status, body) = get(&s, "/");
    assert_eq!(status, 500);
    assert!(body.contains("prot"), "{body}");
}

/// What a raw HTTP/1.1 exchange on one connection gives back (until the
/// server closes it or `wait` passes).
fn raw(s: &Running, send: &[u8], wait: Duration) -> String {
    let mut c = std::net::TcpStream::connect(s.addr).unwrap();
    c.write_all(send).unwrap();
    c.set_read_timeout(Some(wait)).unwrap();
    let mut out = Vec::new();
    let mut buf = [0u8; 4096];
    while let Ok(n) = c.read(&mut buf) {
        if n == 0 {
            break;
        }
        out.extend_from_slice(&buf[..n]);
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[test]
fn framing_stays_the_servers() {
    let main = "routes =::\n- [GET, /cl, cl]\n- [POST, /in, in]\n\
                defn cl(req): text(200 'hi' hash-map('content-length' '50' 'connection' 'close'))\n\
                defn in(req): text('got')\n";
    let dir = app("framing", main, "limits: {deadline-ms: 300}\n");
    let s = serve(&dir, 1);
    // An app's content-length is dropped, so the next request on the same
    // connection still gets its answer.
    let two = raw(&s, b"GET /cl HTTP/1.1\r\nhost: x\r\n\r\nGET /cl HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n", Duration::from_secs(3));
    assert_eq!(two.matches("content-length: 2\r\n").count(), 2, "{two}");
    // HEAD has the GET's length.
    let head = raw(&s, b"HEAD /cl HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n", Duration::from_secs(3));
    assert!(head.contains("content-length: 2\r\n"), "{head}");
    // A body that never finishes arriving runs into the deadline.
    let t = Instant::now();
    let slow = raw(&s, b"POST /in HTTP/1.1\r\nhost: x\r\ncontent-length: 10\r\n\r\nab", Duration::from_secs(5));
    assert!(slow.starts_with("HTTP/1.1 408"), "{slow}");
    assert!(t.elapsed() < Duration::from_secs(2));
}
