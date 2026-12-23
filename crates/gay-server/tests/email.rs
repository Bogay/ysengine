//! Sign-in links by e-mail over real HTTP (plugins/email-link/test-app),
//! with a stand-in for the provider's API that keeps what it is sent. Each
//! provider's request is checked in the app's test/email.yaml.

use gay_server::server::{start, Options, Running};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

#[global_allocator]
static GLOBAL: gay_ys::mem::Counting<std::alloc::System> = gay_ys::mem::Counting(std::alloc::System);

/// The provider's API: its port, and the body of each message posted to it.
fn provider() -> (u16, Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for c in listener.incoming() {
            let _ = tx.send(take(c.unwrap()));
        }
    });
    (port, rx)
}

/// One request's body, answered with a 200.
fn take(mut c: TcpStream) -> String {
    let mut got = Vec::new();
    let mut buf = [0; 4096];
    loop {
        let n = c.read(&mut buf).unwrap();
        got.extend_from_slice(&buf[..n]);
        let text = String::from_utf8_lossy(&got);
        let Some((head, body)) = text.split_once("\r\n\r\n") else { continue };
        let len: usize = head.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap())).unwrap_or(0);
        if n == 0 || body.len() >= len {
            let _ = c.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}");
            return body.to_string();
        }
    }
}

struct Got {
    status: u16,
    sid: Option<String>,
    body: String,
}

fn call(s: &Running, path: &str, sid: Option<&str>, body: Option<&str>) -> Got {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let mut req = ureq::http::Request::builder().uri(format!("http://{}{path}", s.addr)).header("sec-fetch-site", "same-origin");
    if let Some(sid) = sid {
        req = req.header("cookie", format!("sid={sid}"));
        if body.is_some() {
            req = req.header("x-csrf-token", call(s, "/csrf", Some(sid), None).body.trim_matches('"'));
        }
    }
    let mut r = match body {
        Some(b) => agent.run(req.method("POST").header("content-type", "application/json").body(b.to_string()).unwrap()).unwrap(),
        None => agent.run(req.body(()).unwrap()).unwrap(),
    };
    let sid = r.headers().get("set-cookie").map(|v| v.to_str().unwrap().strip_prefix("sid=").unwrap().split(';').next().unwrap().to_string());
    Got { status: r.status().as_u16(), sid, body: r.body_mut().read_to_string().unwrap() }
}

/// Ask for a link to `email`; the token in the mail that comes.
fn link(s: &Running, mails: &Receiver<String>, email: &str, sid: Option<&str>) -> String {
    let r = call(s, "/email", sid, Some(&format!(r#"{{"email": "{email}", "next": "/after"}}"#)));
    assert_eq!(r.status, 200, "{}", r.body);
    let mail = mails.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(mail.contains(&email.trim().to_lowercase()), "{mail}");
    let token = mail.split("http://app.example/email-link?token=").nth(1).unwrap_or_else(|| panic!("{mail}"));
    token[..64].to_string()
}

fn claim(s: &Running, token: &str, sid: Option<&str>) -> Got {
    call(s, "/email-link", sid, Some(&format!(r#"{{"token": "{token}"}}"#)))
}

#[test]
fn a_link_signs_in_once_and_adds_an_address() {
    let (port, mails) = provider();
    // SAFETY: this test is the only one in the process, and no server runs yet.
    unsafe {
        for (k, v) in [("EMAIL_PROVIDER", "resend"), ("EMAIL_KEY", "a-key-for-the-test"), ("EMAIL_FROM", "no-reply@app.example"), ("PUBLIC_URL", "http://app.example/")] {
            std::env::set_var(k, v);
        }
        std::env::set_var("EMAIL_BASE", format!("http://127.0.0.1:{port}"));
    }
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../plugins/email-link/test-app");
    let db = std::env::temp_dir().join(format!("gay-email-test-{}.sqlite", std::process::id()));
    for ext in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{ext}", db.display()));
    }
    let s = start(&dir, Options { port: Some(0), isolates: Some(2), quiet: true, db: Some(db), fetch_also: vec![format!("127.0.0.1:{port}")], ..Options::default() }).unwrap();

    // Opening the link says whose it is and leaves it good; posting uses it.
    let t = link(&s, &mails, " Ann@Example.com", None);
    for _ in 0..2 {
        assert_eq!(call(&s, &format!("/email-link?token={t}"), None, None).body, r#"{"ok":true,"email":"ann@example.com","linking":false}"#);
    }
    let ann = claim(&s, &t, None);
    assert!(ann.body.contains(r#""name":"ann""#) && ann.body.contains(r#""created":true"#) && ann.body.contains(r#""next":"/after""#), "{}", ann.body);
    let ann_sid = ann.sid.unwrap();
    assert_eq!(claim(&s, &t, None).status, 400);
    assert_eq!(call(&s, &format!("/email-link?token={t}"), None, None).status, 400);

    // The next link signs in to the same account, whatever the case.
    let again = claim(&s, &link(&s, &mails, "ANN@example.com", None), None);
    assert!(again.body.contains(r#""created":false"#) && again.body.contains(r#""id":1"#), "{}", again.body);

    // Signed in, a link adds an address: only in a session of that account.
    let theirs = link(&s, &mails, "bo@example.com", Some(&ann_sid));
    assert!(call(&s, &format!("/email-link?token={theirs}"), None, None).body.contains(r#""linking":true"#));
    let bo = claim(&s, &theirs, None);
    assert_eq!((bo.status, bo.sid), (400, None), "{}", bo.body);
    // Refused there, it still works where it was asked for.
    let added = claim(&s, &theirs, Some(&ann_sid));
    assert!(added.status == 200 && added.body.contains(r#""linked":true"#), "{}", added.body);
    let mine = claim(&s, &link(&s, &mails, "ann@work.example", Some(&ann_sid)), Some(&ann_sid));
    assert!(mine.status == 200 && mine.body.contains(r#""linked":true"#), "{}", mine.body);
    let ways = call(&s, "/ways", Some(&ann_sid), None).body;
    assert!(ways.contains("ann@example.com") && ways.contains("ann@work.example") && ways.contains("bo@example.com"), "{ways}");

    // Three mails to one address in 15 minutes, then none (within three
    // more, even if the window turned during this test).
    let over = (0..4).map(|_| call(&s, "/email", None, Some(r#"{"email": "cy@example.com"}"#))).find(|r| r.status == 400);
    let over = over.or_else(|| (0..3).map(|_| call(&s, "/email", None, Some(r#"{"email": "cy@example.com"}"#))).find(|r| r.status == 400));
    assert!(over.expect("no limit in seven mails").body.contains("too many e-mails; wait "));
}
