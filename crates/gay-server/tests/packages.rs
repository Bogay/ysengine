//! The session and rate-limit packages over real HTTP, with cookies kept
//! from one request to the next (plugins/session/test-app; its
//! test/*.yaml checks what needs no cookie jar).

use gay_server::server::{start, Options, Running};
use std::path::PathBuf;

#[global_allocator]
static GLOBAL: gay_ys::mem::Counting<std::alloc::System> = gay_ys::mem::Counting(std::alloc::System);

fn serve() -> Running {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../plugins/session/test-app");
    let db = std::env::temp_dir().join(format!("gay-session-test-{}.sqlite", std::process::id()));
    for ext in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{ext}", db.display()));
    }
    start(&dir, Options { port: Some(0), isolates: Some(2), quiet: true, db: Some(db), ..Options::default() }).unwrap()
}

struct Got {
    status: u16,
    cookies: Vec<String>,
    body: String,
}

/// A request: `sid` as the session cookie, a same-origin browser's
/// Sec-Fetch-Site, `body` as JSON or (starting with `form:`) form fields.
fn call(s: &Running, method: &str, path: &str, sid: Option<&str>, headers: &[(&str, &str)], body: Option<&str>) -> Got {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).build().into();
    let url = format!("http://{}{path}", s.addr);
    let mut req = ureq::http::Request::builder().method(method).uri(&url).header("sec-fetch-site", "same-origin");
    if let Some(sid) = sid {
        req = req.header("cookie", format!("sid={sid}"));
    }
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let mut r = match body {
        Some(b) if b.starts_with("form:") => {
            agent.run(req.header("content-type", "application/x-www-form-urlencoded").body(b[5..].to_string()).unwrap()).unwrap()
        }
        Some(b) => agent.run(req.header("content-type", "application/json").body(b.to_string()).unwrap()).unwrap(),
        None => agent.run(req.body(()).unwrap()).unwrap(),
    };
    let cookies = r.headers().get_all("set-cookie").iter().map(|v| v.to_str().unwrap().to_string()).collect();
    Got { status: r.status().as_u16(), cookies, body: r.body_mut().read_to_string().unwrap() }
}

/// The new session id a sign-in set.
fn sid_of(g: &Got) -> String {
    assert_eq!(g.status, 303, "{}", g.body);
    assert_eq!(g.cookies.len(), 1, "{:?}", g.cookies);
    let c = &g.cookies[0];
    assert!(c.ends_with("; Path=/; Max-Age=2592000; HttpOnly; SameSite=Lax"), "{c}");
    let sid = c.strip_prefix("sid=").unwrap().split(';').next().unwrap().to_string();
    assert_eq!(sid.len(), 64);
    sid
}

fn me(s: &Running, sid: &str) -> String {
    call(s, "GET", "/", Some(sid), &[], None).body
}

#[test]
fn sessions_and_csrf() {
    let s = serve();
    let a = sid_of(&call(&s, "POST", "/sign-in", None, &[], Some(r#"{"name": "ann"}"#)));
    assert_eq!(me(&s, &a), r#"{"account":{"id":"ann","name":"ann"}}"#);
    assert_eq!(call(&s, "GET", "/private", Some(&a), &[], None).body, "secret");

    // The CSRF token: from the form, then as a field or a header.
    let form = call(&s, "GET", "/form", Some(&a), &[], None).body;
    let token = form.split("value=\"").nth(1).unwrap().split('"').next().unwrap().to_string();
    assert_eq!(token.len(), 32, "{form}");
    let no = call(&s, "POST", "/note", Some(&a), &[], Some("{}"));
    assert_eq!((no.status, no.body.as_str()), (403, r#"{"error":"refused (no csrf token)"}"#));
    assert_eq!(call(&s, "POST", "/note", Some(&a), &[("x-csrf-token", &"0".repeat(32))], Some("{}")).status, 403);
    let ok = call(&s, "POST", "/note", Some(&a), &[], Some(&format!("form:csrf={token}")));
    assert_eq!((ok.status, ok.body.as_str()), (200, r#"{"saved":true,"by":{"id":"ann","name":"ann"}}"#));
    assert_eq!(call(&s, "POST", "/note", Some(&a), &[("x-csrf-token", &token)], Some("{}")).status, 200);
    // From another site, even with the token.
    assert_eq!(call(&s, "POST", "/note", Some(&a), &[("x-csrf-token", &token), ("sec-fetch-site", "cross-site")], Some("{}")).status, 403);

    // Signing in again makes a new session; the old id is worth nothing.
    let a2 = sid_of(&call(&s, "POST", "/sign-in", Some(&a), &[("x-csrf-token", &token)], Some(r#"{"name": "ann"}"#)));
    assert_ne!(a, a2);
    assert_eq!(me(&s, &a), r#"{"account":null}"#);
    assert_eq!(me(&s, &a2), r#"{"account":{"id":"ann","name":"ann"}}"#);

    // Sign out: the cookie expires, the session is gone.
    let t2 = call(&s, "GET", "/form", Some(&a2), &[], None).body.split("value=\"").nth(1).unwrap().split('"').next().unwrap().to_string();
    let out = call(&s, "POST", "/sign-out", Some(&a2), &[("x-csrf-token", &t2)], None);
    assert_eq!((out.status, out.cookies.clone()), (303, vec!["sid=; Path=/; Max-Age=0; HttpOnly; SameSite=Lax".to_string()]));
    assert_eq!(me(&s, &a2), r#"{"account":null}"#);

    // Sign out everywhere: two sessions of bo, ended from one of them.
    let b1 = sid_of(&call(&s, "POST", "/sign-in", None, &[], Some(r#"{"name": "bo"}"#)));
    let b2 = sid_of(&call(&s, "POST", "/sign-in", None, &[], Some(r#"{"name": "bo"}"#)));
    let t = call(&s, "GET", "/form", Some(&b1), &[], None).body.split("value=\"").nth(1).unwrap().split('"').next().unwrap().to_string();
    assert_eq!(call(&s, "POST", "/everywhere", Some(&b1), &[("x-csrf-token", &t)], None).status, 303);
    assert_eq!((me(&s, &b1), me(&s, &b2)), (r#"{"account":null}"#.to_string(), r#"{"account":null}"#.to_string()));

    // Five sign-ins a minute from one address; the sixth waits (within six
    // more tries, even if the minute turned during this test).
    let tries = (1..=6).position(|_| call(&s, "POST", "/sign-in", None, &[], Some(r#"{"name": "cy"}"#)).status == 429);
    assert!(tries.is_some(), "no 429 in six more sign-ins");
    let over = call(&s, "POST", "/sign-in", None, &[], Some(r#"{"name": "cy"}"#));
    assert_eq!((over.status, over.body.as_str()), (429, r#"{"error":"too many requests; try again later"}"#));
}

#[test]
fn signing_out_a_stale_session_does_not_resurrect_it() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../plugins/session/test-app");
    let db = std::env::temp_dir().join(format!("gay-session-stale-{}.sqlite", std::process::id()));
    for ext in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{ext}", db.display()));
    }
    let s = start(&dir, Options { port: Some(0), isolates: Some(2), quiet: true, db: Some(db.clone()), ..Options::default() }).unwrap();
    // Signed in, with `seen` 2 days back, so the next request finds it stale.
    let stale = |name: &str| {
        let sid = sid_of(&call(&s, "POST", "/sign-in", None, &[], Some(&format!(r#"{{"name": "{name}"}}"#))));
        let token = call(&s, "GET", "/form", Some(&sid), &[], None).body.split("value=\"").nth(1).unwrap().split('"').next().unwrap().to_string();
        let conn = rusqlite::Connection::open(&db).unwrap();
        let (k, raw): (String, String) =
            conn.query_row("SELECT key, value FROM _kv WHERE key LIKE 'session:%'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        let mut v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        v["seen"] = serde_json::json!(v["seen"].as_u64().unwrap() - 2 * 86_400_000);
        conn.execute("UPDATE _kv SET value = ?1 WHERE key = ?2", rusqlite::params![v.to_string(), k]).unwrap();
        (sid, token)
    };

    // Sign out the stale session; give any `later` writes a moment to settle.
    let (sid, token) = stale("stale");
    assert_eq!(call(&s, "POST", "/sign-out", Some(&sid), &[("x-csrf-token", &token)], None).status, 303);
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert_eq!(me(&s, &sid), r#"{"account":null}"#);

    // Signed out by one request while another of the session still runs.
    let (sid, token) = stale("slow");
    std::thread::scope(|t| {
        let slow = t.spawn(|| call(&s, "GET", "/slow", Some(&sid), &[], None).body);
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert_eq!(call(&s, "POST", "/sign-out", Some(&sid), &[("x-csrf-token", &token)], None).status, 303);
        assert!(slow.join().unwrap().contains("slow"));
    });
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert_eq!(me(&s, &sid), r#"{"account":null}"#);

    // A stale session that isn't ended slides on.
    let (sid, _) = stale("kept");
    assert!(me(&s, &sid).contains("kept"));
    let conn = rusqlite::Connection::open(&db).unwrap();
    let raw: String = conn.query_row("SELECT value FROM _kv WHERE key LIKE 'session:%'", [], |r| r.get(0)).unwrap();
    let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert!(v["seen"].as_u64().unwrap() >= v["at"].as_u64().unwrap(), "{v}");
}

/// An IPv6 address is limited by its network, an IPv4 one whole.
#[test]
fn rate_by_ip_keys() {
    let dir = std::env::temp_dir().join(format!("gay-rate-key-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("app.yaml"), "requires: [rate-limit]\ntrust-proxy: true\n").unwrap();
    std::fs::write(dir.join("main.ys"), "!ys-0\nroutes =::\n- [GET, /, key]\n\ndefn key(req): text(rate-by-ip(req))\n").unwrap();
    let s = start(&dir, Options { port: Some(0), isolates: Some(1), quiet: true, ..Options::default() }).unwrap();
    for (ip, key) in [
        ("203.0.113.7", "203.0.113.7"),
        ("2001:db8:1:2:3:4:5:6", "2001:db8:1:2"),
        ("2001:db8::7", "2001:db8:0:0"),
        ("2001:db8:1:2::", "2001:db8:1:2"),
        ("::1", "0:0:0:0"),
        ("::ffff:203.0.113.7", "::ffff:203.0.113.7"),
    ] {
        assert_eq!(call(&s, "GET", "/", None, &[("x-forwarded-for", ip)], None).body, key, "{ip}");
    }
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}
