//! gay-server over real HTTP: a server on a free port, an app written to a
//! temporary folder, requests with ureq.

use gay_server::server::{start, Options, Running};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

// As gay-server's main.rs: counts allocations for limits.memory-mb.
#[global_allocator]
static GLOBAL: gay_ys::mem::Counting<std::alloc::System> = gay_ys::mem::Counting(std::alloc::System);

fn app(name: &str, main: &str, yaml: &str) -> PathBuf {
    let dir = gay_test_tmp::dir().join(format!("gay-server-test-{name}-{}", std::process::id()));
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
fn an_ask_without_a_function_is_an_error_not_data() {
    let main = "routes =::\n- [GET, /one, one]\n- [GET, /all, all]\n\
         defn one(req): ask(kv-get('private') nil)\n\
         defn all(req): ask-all([kv-get('private')] 5)\n";
    let s = serve(&app("then", main, ""), 1);
    for path in ["/one", "/all"] {
        let (status, body) = get(&s, path);
        assert_eq!(status, 500, "{body}");
        assert!(!body.contains("private"), "{body}");
    }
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
fn memory_limit() {
    let main = "routes =::\n- [GET, /grow, grow]\n- [GET, /ok, ok]\n\
                defn grow(req): reduce(\\(conj(_1 vector(_2 _2 _2))) vector() take(50000000 range()))\n\
                defn ok(req): text(count(range(100000)))\n";
    let dir = app("memory", main, "limits: {cpu-ms: 20000, memory-mb: 16}\n");
    let s = start(&dir, Options { port: Some(0), isolates: Some(1), quiet: true, dev: true, ..Options::default() }).unwrap();
    let t = Instant::now();
    let (status, body) = get(&s, "/grow");
    assert_eq!(status, 500, "{body}");
    assert!(body.contains("allocated more than its 16 MB"), "{body}");
    assert!(t.elapsed() < Duration::from_secs(10), "{:?}", t.elapsed());
    // The same isolate goes on, and what it built was freed.
    assert_eq!(get(&s, "/ok"), (200, "100000".into()));
    let before = gay_ys::mem::live();
    for _ in 0..3 {
        assert_eq!(get(&s, "/grow").0, 500);
    }
    assert!(gay_ys::mem::live() < before + (8 << 20), "{} MB more", (gay_ys::mem::live() - before) >> 20);
}

#[test]
fn drains_on_shutdown() {
    let main = "routes =::\n- [GET, /slow, slow]\n- [GET, /ok, ok]\n\
                defn slow(req): ask(sleep(600) \\(text('done')))\n\
                defn ok(req): text('ok')\n";
    let dir = app("drain", main, "limits: {drain-ms: 5000}\n");
    let s = serve(&dir, 1);
    let addr = s.addr;
    let slow = std::thread::spawn(move || {
        let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
        let mut r = agent.get(format!("http://{addr}/slow")).call().unwrap();
        (r.status().as_u16(), r.body_mut().read_to_string().unwrap())
    });
    std::thread::sleep(Duration::from_millis(150));
    let t = Instant::now();
    assert!(s.shutdown(), "every request finished");
    assert!(t.elapsed() >= Duration::from_millis(300), "it waited for /slow: {:?}", t.elapsed());
    assert_eq!(slow.join().unwrap(), (200, "done".into()));
    assert!(std::net::TcpStream::connect(addr).is_err(), "no new connections");
}

#[test]
fn metrics() {
    let main = "routes =::\n- [GET, /ok, ok]\n- [GET, /nap, nap]\n\
                defn ok(req): text('ok')\n\
                defn nap(req): ask(sleep(1) \\(text('ok')))\n";
    let dir = app("metrics", main, "metrics: 127.0.0.1:0\n");
    let s = serve(&dir, 1);
    get(&s, "/ok");
    get(&s, "/nap");
    get(&s, "/nope");
    let m = s.metrics_addr.expect("metrics are on");
    let agent: ureq::Agent = ureq::Agent::config_builder().build().into();
    let text = agent.get(format!("http://{m}/metrics")).call().unwrap().body_mut().read_to_string().unwrap();
    for line in ["gay_server_requests_total{class=\"2xx\"} 2", "gay_server_requests_total{class=\"4xx\"} 1", "gay_server_asks_total{kind=\"sleep\"} 1", "gay_server_request_seconds_count 3"] {
        assert!(text.lines().any(|l| l == line), "{line} in:\n{text}");
    }
}

#[test]
fn connection_limit() {
    let dir = app("connections", "routes =::\n- [GET, /, home]\ndefn home(req): text('ok')\n", "limits: {connections: 2}\n");
    let s = start(&dir, Options { port: Some(0), isolates: Some(1), quiet: true, metrics: Some("127.0.0.1:0".into()), ..Options::default() }).unwrap();
    // One connection, asked and kept open.
    let ask = |c: &mut std::net::TcpStream| {
        c.write_all(b"GET / HTTP/1.1\r\nhost: x\r\n\r\n").unwrap();
        let mut buf = [0; 1024];
        let n = c.read(&mut buf).unwrap();
        String::from_utf8_lossy(&buf[..n]).into_owned()
    };
    let open = || {
        let c = std::net::TcpStream::connect(s.addr).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        c
    };
    let (mut a, mut b) = (open(), open());
    assert!(ask(&mut a).starts_with("HTTP/1.1 200"));
    assert!(ask(&mut b).starts_with("HTTP/1.1 200"));
    let mut c = open();
    let r = ask(&mut c).to_lowercase();
    assert!(r.starts_with("http/1.1 503") && r.contains("retry-after: 1") && r.contains("connection: close"), "{r}");
    // The open ones go on, and a place that frees up is taken.
    assert!(ask(&mut a).starts_with("HTTP/1.1 200"));
    drop(b);
    let t0 = Instant::now();
    loop {
        let r = ask(&mut open());
        if r.starts_with("HTTP/1.1 200") {
            break;
        }
        assert!(t0.elapsed() < Duration::from_secs(5), "{r}");
        std::thread::sleep(Duration::from_millis(20));
    }
    let agent: ureq::Agent = ureq::Agent::config_builder().build().into();
    let m = agent.get(format!("http://{}/metrics", s.metrics_addr.unwrap())).call().unwrap().body_mut().read_to_string().unwrap();
    assert!(m.contains("\ngay_server_connections ") && !m.contains("\ngay_server_connections_refused_total 0\n"), "{m}");
}

#[test]
fn a_websocket_holds_its_connection() {
    let main = "routes =::\n- [GET, /, home]\ndefn home(req): text('ok')\ndefn room(state event now):: {state: 1}\n";
    let dir = app("connections-ws", main, "limits: {connections: 1}\nactors: {room: {path: /room/:name, handler: room}}\n");
    let s = serve(&dir, 1);
    let mut ws = std::net::TcpStream::connect(s.addr).unwrap();
    ws.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    ws.write_all(b"GET /room/a HTTP/1.1\r\nhost: x\r\nupgrade: websocket\r\nconnection: upgrade\r\nsec-websocket-version: 13\r\nsec-websocket-key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n").unwrap();
    let mut buf = [0; 512];
    let n = ws.read(&mut buf).unwrap();
    assert!(buf[..n].starts_with(b"HTTP/1.1 101"), "{}", String::from_utf8_lossy(&buf[..n]));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(get(&s, "/").0, 503);
    drop(ws);
    let t0 = Instant::now();
    while get(&s, "/").0 != 200 {
        assert!(t0.elapsed() < Duration::from_secs(5), "the socket's place never freed up");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A client that trusts the test certificates' CA; a 503 is a reply, not an error.
fn tls_agent(tls: &Path) -> ureq::Agent {
    use gay_server::load::{load, Pem};
    let pem = std::fs::read(tls.join("ca.pem")).unwrap();
    let der = load::<Pem>(&pem[..]).unwrap().0.remove(0).1;
    let roots = ureq::tls::RootCerts::Specific(std::sync::Arc::new(vec![ureq::tls::Certificate::from_der(&der).to_owned()]));
    ureq::Agent::config_builder().http_status_as_error(false).tls_config(ureq::tls::TlsConfig::builder().root_certs(roots).build()).build().into()
}

#[test]
fn connection_limit_https() {
    let tls = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/tls");
    let dir = app("connections-tls", "routes =::\n- [GET, /, home]\ndefn home(req): text('ok')\n", "limits: {connections: 1}\n");
    let s = start(&dir, Options { port: Some(0), quiet: true, tls: Some((tls.join("cert.pem"), tls.join("key.pem"))), ..Options::default() }).unwrap();
    // A client holds its place before the TLS handshake too.
    let held = std::net::TcpStream::connect(s.addr).unwrap();
    let r = tls_agent(&tls).get(format!("https://localhost:{}/", s.addr.port())).call().unwrap();
    assert_eq!((r.status().as_u16(), &r.headers()["retry-after"]), (503, &"1".parse().unwrap()));
    drop(held);
}

#[test]
fn https() {
    let tls = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/tls");
    let dir = app("tls", "routes =::\n- [GET, /, home]\ndefn home(req): text('secure')\n", "");
    let s = start(&dir, Options { port: Some(0), quiet: true, tls: Some((tls.join("cert.pem"), tls.join("key.pem"))), ..Options::default() }).unwrap();
    assert!(s.https);
    let agent = tls_agent(&tls);
    let url = format!("https://localhost:{}/", s.addr.port());
    assert_eq!(agent.get(&url).call().unwrap().body_mut().read_to_string().unwrap(), "secure");
    // Plain HTTP to the TLS port gets nowhere.
    let plain: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(5))).build().into();
    assert!(plain.get(format!("http://{}/", s.addr)).call().is_err());
    // A key that isn't one says so.
    let e = start(&dir, Options { port: Some(0), tls: Some((tls.join("cert.pem"), tls.join("cert.pem"))), ..Options::default() }).err().unwrap();
    assert!(e.contains("no PRIVATE KEY"), "{e}");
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

#[test]
fn scheduled_runs() {
    let main = "routes =::\n- [GET, /last, last]\n\
                defn scheduled(event):\n  ask kv-put('last' hash-map('cron' event.cron 'time' number?(event.time))): \\(nil)\n\
                defn last(req): ask(kv-get('last') \\(json(_.value)))\n";
    let dir = app("cron", main, "cron: ['*/5 * * * *', '0 3 * * mon']\ndb: .data/cron.sqlite\n");
    let s = start(&dir, Options { port: Some(0), isolates: Some(1), quiet: true, test_scheduled: true, ..Options::default() }).unwrap();
    // The first of app.yaml's, then a given one.
    let (status, body) = get(&s, "/__scheduled");
    assert_eq!((status, body.as_str()), (200, r#"{"cron":"*/5 * * * *","ran":{"status":204,"headers":{}}}"#));
    assert_eq!(get(&s, "/last"), (200, r#"{"cron":"*/5 * * * *","time":true}"#.to_string()));
    assert_eq!(get(&s, "/__scheduled?cron=0+3+*+*+mon").0, 200);
    assert_eq!(get(&s, "/last"), (200, r#"{"cron":"0 3 * * mon","time":true}"#.to_string()));
    assert_eq!(get(&s, "/__scheduled?cron=nope").0, 400);
    drop(s);

    // Not without --test-scheduled (or dev).
    let s = serve(&dir, 1);
    assert_eq!(get(&s, "/__scheduled").0, 404);
    drop(s);

    // A run that fails is a 500 here and in the log.
    let dir = app("cron-boom", "routes =:: []\ndefn scheduled(event): die('boom')\n", "");
    let s = start(&dir, Options { port: Some(0), isolates: Some(1), quiet: true, test_scheduled: true, ..Options::default() }).unwrap();
    assert_eq!(get(&s, "/__scheduled").0, 500);
    drop(s);

    // cron without scheduled(event) doesn't load.
    let dir = app("cron-none", "routes =:: []\n", "cron: '* * * * *'\n");
    let e = start(&dir, Options { port: Some(0), ..Options::default() }).err().expect("refused");
    assert!(e.contains("no scheduled(event)"), "{e}");
}

#[test]
fn later_runs_after_the_reply_and_a_stop_waits_for_it() {
    let main = "routes =::\n- [GET, /, home]\n\
                defn home(req): later(text('sent') sleep(500))\n";
    let dir = app("later", main, "limits: {drain-ms: 5000}\n");
    let s = serve(&dir, 1);
    let t = Instant::now();
    assert_eq!(get(&s, "/"), (200, "sent".into()));
    assert!(t.elapsed() < Duration::from_millis(400), "the reply didn't wait: {:?}", t.elapsed());
    let t = Instant::now();
    assert!(s.shutdown(), "the later work finished");
    assert!(t.elapsed() >= Duration::from_millis(250), "the stop waited for it: {:?}", t.elapsed());
}

#[test]
fn test_db_does_later_work() {
    let main = "routes =::\n- [GET, /put, put]\n- [GET, /seen, seen]\n\
                defn put(req): later(text('sent') kv-put('k' 1))\n\
                defn seen(req): ask(kv-get('k') \\(json(_.value)))\n";
    let dir = app("later-test", main, "");
    std::fs::create_dir_all(dir.join("test")).unwrap();
    std::fs::write(
        dir.join("test/later.yaml"),
        "- name: put\n  request: {path: /put}\n  reply: {text: sent, later: [{kv: {put: k}}]}\n\
         - name: seen\n  request: {path: /seen}\n  reply: {json: 1}\n",
    )
    .unwrap();
    let out = gay_server::testrun::run(&dir, None, true).unwrap();
    assert_eq!((out.passed, out.failed.len()), (2, 0), "{:?}", out.failed);
}

#[test]
fn request_cookies() {
    use gay_server::request::{build, Incoming};
    use serde_json::json;
    let req = |headers: &[(&str, &str)]| {
        let headers: Vec<(String, String)> = headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let env = serde_json::Map::new();
        let config = gay_server::config::AppConfig::default();
        build(&Incoming { method: "get", target: "/", headers: &headers, body: &[], ip: "1.2.3.4".into(), id: "t".into(), now: 0, env: &env, secrets: &env, upload: Default::default(), config: &config }).unwrap().req
    };
    let r = req(&[("cookie", "sid=abc; theme=\"dark\"; sid=late; bad name=1; empty=; noeq")]);
    assert_eq!(r["cookies"], json!({"sid": "abc", "theme": "dark", "empty": ""}));
    // Several Cookie fields (HTTP/2) are one list.
    assert_eq!(req(&[("cookie", "a=1"), ("cookie", "b=2")])["cookies"], json!({"a": "1", "b": "2"}));
    assert_eq!(req(&[])["cookies"], json!({}));
    // A value with a space or comma is not a cookie-octet string.
    assert_eq!(req(&[("cookie", "a=x y; b=1,2; c=ok")])["cookies"], json!({"c": "ok"}));
}

#[test]
fn passwords() {
    use gay_server::load::{load, PasswordAlg, PasswordHash};
    use serde_json::json;
    use gay_server_core::password::{self, pbkdf2, Own, TEST_COST};
    let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
    // RFC 7914 section 11's PBKDF2-HMAC-SHA256 vectors.
    assert_eq!(hex(&pbkdf2(b"passwd", b"salt", 1)), "55ac046e56e3089fec1691c22544b605f94185216dde0465e68b9d57c20dacbc");
    assert_eq!(hex(&pbkdf2(b"Password", b"NaCl", 80000)), "4ddcd8f60b98be21830cee5ef22701f9641a4418d04c0414aeff08876b34ab56");
    let fill = |b: &mut [u8]| {
        b.fill(7);
        Ok(())
    };
    let ask = |e: serde_json::Value, own: Own| password::perform(&e, own, TEST_COST, fill).unwrap();
    for own in [Own::Argon2id, Own::Pbkdf2] {
        let h = ask(json!({"password-hash": {"password": "correct horse"}}), own);
        let phc = h["hash"].as_str().unwrap().to_string();
        let parsed = load::<PasswordHash>(phc.as_str()).unwrap();
        assert_eq!(parsed.to_phc(), phc);
        assert_eq!(matches!(parsed.alg, PasswordAlg::Argon2id { .. }), own == Own::Argon2id, "{phc}");
        let check = |pw: &str, hash: serde_json::Value, own| ask(json!({"password-check": {"password": pw, "hash": hash}}), own);
        assert_eq!(check("correct horse", json!(phc), own), json!({"ok": true, "match": true, "rehash": false}));
        assert_eq!(check("wrong horse", json!(phc), own), json!({"ok": true, "match": false, "rehash": false}));
        assert_eq!(check("correct horse", json!(null), own), json!({"ok": true, "match": false, "rehash": false}));
        // The other target checks it too, and asks for its own format.
        let other = if own == Own::Argon2id { Own::Pbkdf2 } else { Own::Argon2id };
        assert_eq!(check("correct horse", json!(phc), other), json!({"ok": true, "match": true, "rehash": true}));
    }
    // NFC: the same text either way it was typed.
    let h = ask(json!({"password-hash": {"password": "caf\u{e9} au lait"}}), Own::Pbkdf2);
    let c = ask(json!({"password-check": {"password": "cafe\u{301} au lait", "hash": h["hash"]}}), Own::Pbkdf2);
    assert_eq!(c["match"], json!(true));
    // Lengths, and hashes that aren't.
    assert!(ask(json!({"password-hash": {"password": "short"}}), Own::Pbkdf2)["error"].as_str().unwrap().contains("at least 8"));
    assert!(ask(json!({"password-check": {"password": "x".repeat(257), "hash": null}}), Own::Pbkdf2)["error"].as_str().unwrap().contains("256 bytes"));
    for bad in ["$md5$x", "$argon2id$v=19$m=1,t=2,p=1$c2FsdHNhbHQ$AAAAAAAAAAAAAAAAAAAAAA", "$pbkdf2-sha256$i=99999999$c2FsdHNhbHQ$AAAAAAAAAAAAAAAAAAAAAA", "$pbkdf2-sha256$i=010$c2FsdHNhbHQ$AAAAAAAAAAAAAAAAAAAAAA"] {
        assert_eq!(ask(json!({"password-check": {"password": "pw", "hash": bad}}), Own::Pbkdf2)["ok"], json!(false), "{bad}");
    }
    // Rehash when cheaper than the target's cost.
    let cheap = load::<PasswordHash>("$pbkdf2-sha256$i=1000$c2FsdHNhbHRzYWx0$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA").unwrap();
    assert!(password::rehash(&cheap, Own::Pbkdf2, password::COST) && !password::rehash(&cheap, Own::Pbkdf2, TEST_COST));
}

#[test]
fn package_migrations_come_first() {
    use gay_server_core::packages::{migrations_in, Package};
    let table = [
        Package { name: "auth", requires: &["session"], files: &[], migrations: &[("001-accounts.sql", "CREATE TABLE accounts (id INTEGER);")] },
        Package { name: "session", requires: &[], files: &[], migrations: &[("001.sql", "SELECT 1;")] },
    ];
    let m = migrations_in(&table, &["auth".into()]).unwrap();
    assert_eq!(m.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["auth/001-accounts.sql", "session/001.sql"]);
    // In a store: package ones run once each, before the app's.
    let dir = app("pkg-migrations", "routes =:: [[GET, /, home]]\ndefn home(req): 1\n", "");
    std::fs::create_dir_all(dir.join("migrations")).unwrap();
    std::fs::write(dir.join("migrations/001-levels.sql"), "CREATE TABLE levels (account INTEGER REFERENCES accounts(id));").unwrap();
    let mut all = m.clone();
    all.extend(gay_server::storage::migrations(&dir, &[]).unwrap());
    let slot = gay_server::storage::Slot::new(dir.join("db.sqlite"), all.clone()).unwrap();
    let r = slot.perform(&serde_json::json!({"sql": {"query": "SELECT name FROM _migrations ORDER BY rowid", "args": []}}), 0, None).unwrap();
    assert_eq!(r["rows"].as_array().unwrap().len(), 3, "{r}");
    drop(slot);
    gay_server::storage::Slot::new(dir.join("db.sqlite"), all).unwrap();
}

/// The id-token ask: every claim OpenID Connect says to check.
#[test]
fn id_tokens() {
    use serde_json::{json, Value};
    use gay_server_core::auth::{issue, Key};
    let key = Key::parse("hs256:0123456789abcdef0123456789abcdef").unwrap();
    let now = 1_800_000_000u64;
    let good = json!({"iss": "https://id.example", "sub": "u1", "aud": "cid", "iat": now, "exp": now + 300, "nonce": "n1"});
    let with = |change: Value| {
        let mut c = good.clone();
        for (k, v) in change.as_object().unwrap() {
            if v.is_null() { c.as_object_mut().unwrap().remove(k); } else { c[k] = v.clone(); }
        }
        issue(&key, &c).unwrap()
    };
    let ask = |token: &str| {
        let a = gay_server_core::crypto::perform(&json!({"id-token": {"token": token, "issuer": "https://id.example", "audience": "cid", "nonce": "n1", "now": now}}), 0).unwrap();
        a["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("ok {}", a["claims"]["sub"]))
    };
    assert_eq!(ask(&with(json!({}))), "ok \"u1\"");
    assert_eq!(ask(&with(json!({"aud": ["cid"]}))), "ok \"u1\"");
    assert_eq!(ask(&with(json!({"aud": ["cid", "other"], "azp": "cid"}))), "ok \"u1\"");
    assert_eq!(ask(&with(json!({"aud": ["cid", "other"]}))), "the ID token is for another client");
    assert_eq!(ask(&with(json!({"aud": "other"}))), "the ID token is for another client");
    assert_eq!(ask(&with(json!({"azp": "other"}))), "the ID token is for another client");
    assert_eq!(ask(&with(json!({"iss": "https://evil.example"}))), "the ID token's issuer is not https://id.example");
    assert_eq!(ask(&with(json!({"exp": now - 61}))), "the ID token has expired");
    assert_eq!(ask(&with(json!({"exp": null}))), "the ID token has no expiry");
    assert_eq!(ask(&with(json!({"iat": null}))), "the ID token has no issue time");
    assert_eq!(ask(&with(json!({"nbf": now + 3600}))), "the ID token is not valid yet");
    assert_eq!(ask(&with(json!({"nonce": "n2"}))), "the ID token's nonce is not this sign-in's");
    assert_eq!(ask(&with(json!({"nonce": null}))), "the ID token's nonce is not this sign-in's");
    assert_eq!(ask(&with(json!({"sub": ""}))), "the ID token names no user");
    assert_eq!(ask(&with(json!({"sub": "x".repeat(256)}))), "the ID token names no user");
    // alg none, and things that aren't JWTs.
    let claims = with(json!({})).split('.').nth(1).unwrap().to_string();
    // {"alg":"none"}
    assert_eq!(ask(&format!("eyJhbGciOiJub25lIn0.{claims}.")), "the ID token is not signed");
    assert_eq!(ask("a.b"), "the ID token is not a JWT");
    // {"alg":"HS256"} with claims [1]
    assert_eq!(ask("eyJhbGciOiJIUzI1NiJ9.WzFd.x"), "the ID token is not a JWT");
    assert_eq!(ask(""), "no ID token");
}

/// id-token with the provider's keys: RS256, ES256 and EdDSA signatures
/// (tests/oidc/tokens.json, made with Python's cryptography package).
#[test]
fn id_token_signatures() {
    use serde_json::{json, Value};
    let f: Value = serde_json::from_str(include_str!("oidc/tokens.json")).unwrap();
    let ask = |name: &str, jwks: &Value| {
        let token = f["tokens"][name].as_str().unwrap();
        let a = gay_server_core::crypto::perform(
            &json!({"id-token": {"token": token, "issuer": "https://id.example", "audience": "cid", "nonce": "n1", "now": 1_800_000_100u64, "jwks": jwks}}),
            0,
        )
        .unwrap();
        a["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("ok signed {}", a["signed"]))
    };
    let keys = &f["jwks"];
    for name in ["rs256", "es256", "eddsa", "eddsa-no-kid"] {
        assert_eq!(ask(name, keys), "ok signed true", "{name}");
    }
    assert_eq!(ask("rs256", &Value::Null), "ok signed false");
    assert_eq!(ask("rs256-other-key", keys), "the ID token's signature is not the provider's");
    assert_eq!(ask("rs256-unknown-kid", keys), "the provider has no key \"r9\"");
    assert_eq!(ask("es256-as-rs256", keys), "the ID token's signature is not the provider's");
    assert_eq!(ask("hs256", keys), "the ID token is signed with HS256; RS256, ES256 and EdDSA are checked");
    assert_eq!(ask("rs256", &json!({"keys": []})), "the provider has no key \"r1\"");
    assert_eq!(ask("rs256", &json!([])), "the provider's keys: a JWK Set is {\"keys\": [..]}");
}

#[test]
fn apps_check_bodies_with_a_schema() {
    let main = "BODY =:: {type: map, extra: false, keys: {name: {type: string, max: 4}}}\n\
                routes =::\n- [POST, /hi, hi]\n\
                defn hi(req): json(schema/check(BODY req.body))\n";
    let dir = app("schema", main, "");
    let s = serve(&dir, 1);
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let mut r = agent.post(format!("http://{}/hi", s.addr)).header("content-type", "application/json").send(r#"{"name":"Bartholomew","x":1}"#).unwrap();
    let body = r.body_mut().read_to_string().unwrap();
    assert!(body.contains(r#""path":["name"],"message":"wants at most 4 characters, not 11 characters""#), "{body}");
    assert!(body.contains(r#""path":["x"],"message":"isn't a key here (known: name)""#), "{body}");
}
