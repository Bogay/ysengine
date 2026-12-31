//! Actors over real WebSockets: the app in tests/actors-app served on a
//! free port, clients with tungstenite.

use gay_server::server::{start, Options, Running};
use std::net::TcpStream;
use std::path::Path;
use std::time::Duration;
use tungstenite::{Message, WebSocket};

#[global_allocator]
static GLOBAL: gay_ys::mem::Counting<std::alloc::System> = gay_ys::mem::Counting(std::alloc::System);

fn serve() -> Running {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/actors-app");
    start(&dir, Options { port: Some(0), isolates: Some(2), quiet: true, ..Options::default() }).unwrap()
}

type Ws = WebSocket<TcpStream>;

fn connect(s: &Running, path: &str) -> Result<Ws, tungstenite::Error> {
    let tcp = TcpStream::connect(s.addr).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    tungstenite::client(format!("ws://{}{path}", s.addr), tcp).map(|(ws, _)| ws).map_err(|e| match e {
        tungstenite::HandshakeError::Failure(e) => e,
        tungstenite::HandshakeError::Interrupted(_) => panic!("interrupted"),
    })
}

/// The next text frame (pings are answered by tungstenite).
fn next(ws: &mut Ws) -> String {
    loop {
        match ws.read().unwrap() {
            Message::Text(t) => return t.to_string(),
            Message::Close(f) => return format!("close {}", f.map(|f| format!("{} {}", u16::from(f.code), f.reason)).unwrap_or_default()),
            _ => {}
        }
    }
}

#[allow(clippy::disallowed_methods, reason = "the server's own replies, in a test")]
fn json(text: &str) -> serde_json::Value {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("{text}: {e}"))
}

fn say(ws: &mut Ws, text: &str) {
    ws.send(Message::text(text)).unwrap();
}

#[test]
fn sockets_join_an_actor_by_key_and_talk() {
    let s = serve();
    let mut a = connect(&s, "/c/r1?name=bo").unwrap();
    let hi = json(&next(&mut a));
    assert_eq!((hi["type"].as_str(), hi["you"].as_u64(), hi["key"].as_str(), hi["q"]["name"].as_str(), hi["joined"].as_u64()), (Some("hi"), Some(1), Some("r1"), Some("bo"), Some(1)));
    let mut b = connect(&s, "/c/r1").unwrap();
    let hi = json(&next(&mut b));
    // Same actor: its state counted the first socket.
    assert_eq!((hi["you"].as_u64(), hi["joined"].as_u64()), (Some(2), Some(2)));
    say(&mut a, r#"{type: "say", text: "hello"}"#);
    assert_eq!(next(&mut b), r#"{type: "say", text: "hello"}"#);
    // Another key is another actor.
    let mut c = connect(&s, "/c/r2").unwrap();
    assert_eq!(json(&next(&mut c))["joined"].as_u64(), Some(1));
    // The path itself is the index key.
    let mut l = connect(&s, "/c/").unwrap();
    assert_eq!(json(&next(&mut l))["key"].as_str(), Some("lobby"));
    // tell: r1's socket has r2's actor send to its sockets.
    say(&mut a, r#"{"type": "tell", "key": "r2", "text": "psst"}"#);
    let told = json(&next(&mut c));
    assert_eq!((told["told"].as_str(), told["from"].as_str()), (Some("psst"), Some("r1")));
}

#[test]
fn messages_are_checked_before_the_actor() {
    let s = serve();
    let mut a = connect(&s, "/c/check").unwrap();
    next(&mut a);
    say(&mut a, r#"{"type": "say", "text": "this text is far longer than the fifty characters the schema allows"}"#);
    let e = json(&next(&mut a));
    assert_eq!(e["type"].as_str(), Some("error"));
    assert!(e["message"].as_str().unwrap().contains("say: text: wants at most 50 characters"), "{e}");
    say(&mut a, r#"{"type": "shout"}"#);
    assert!(json(&next(&mut a))["message"].as_str().unwrap().contains("no message type \"shout\""));
    say(&mut a, "not: [a map");
    assert_eq!(json(&next(&mut a))["type"].as_str(), Some("error"));
    // Still open: a refused message doesn't close the socket.
    say(&mut a, r#"{"type": "replay", "from": 2}"#);
    assert_eq!((next(&mut a), next(&mut a)), ("two".to_string(), "note".to_string()));
    // Over limits.message-bytes: closed with 1009.
    say(&mut a, &format!(r#"{{"type": "say", "text": "{}"}}"#, "x".repeat(300)));
    assert_eq!(json(&next(&mut a))["type"].as_str(), Some("error"));
    assert!(next(&mut a).starts_with("close 1009"));
}

#[test]
fn a_fast_sender_loses_nothing() {
    let s = serve();
    let mut a = connect(&s, "/fast/room").unwrap();
    let mut b = connect(&s, "/fast/room").unwrap();
    next(&mut a);
    next(&mut b);
    // More than the actor's queue holds of one socket.
    for i in 0..1000 {
        say(&mut a, &format!(r#"{{"type": "say", "text": "{i}"}}"#));
    }
    for i in 0..1000 {
        assert_eq!(json(&next(&mut b))["text"], i.to_string());
    }
}

#[test]
fn alarms_closes_and_limits() {
    let s = serve();
    let mut a = connect(&s, "/c/lim").unwrap();
    next(&mut a);
    say(&mut a, r#"{"type": "alarm"}"#);
    assert_eq!(next(&mut a), "ding");
    let mut b = connect(&s, "/c/lim").unwrap();
    let mut c = connect(&s, "/c/lim").unwrap();
    next(&mut b);
    next(&mut c);
    // limits.sockets is 3: the fourth is refused before it is a WebSocket.
    match connect(&s, "/c/lim") {
        Err(tungstenite::Error::Http(r)) => assert_eq!(r.status().as_u16(), 503),
        other => panic!("{:?}", other.map(|_| ())),
    }
    // The actor closes a socket: its code and reason arrive.
    say(&mut c, r#"{"type": "kick"}"#);
    assert_eq!(next(&mut c), "close 4000 bye");
    drop(c);
    // Its seat frees up once its close has run.
    let mut d = None;
    for _ in 0..50 {
        if let Ok(ws) = connect(&s, "/c/lim") {
            d = Some(ws);
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut d = d.expect("a socket fits again");
    assert_eq!(json(&next(&mut d))["you"].as_u64(), Some(4));
    // A failing reducer keeps the actor and its sockets.
    say(&mut d, r#"{"type": "boom"}"#);
    say(&mut d, r#"{"type": "alarm"}"#);
    assert_eq!(next(&mut d), "ding");
}

#[test]
fn not_an_actor_path_is_plain_http() {
    let s = serve();
    match connect(&s, "/elsewhere") {
        Err(tungstenite::Error::Http(r)) => assert_eq!(r.status().as_u16(), 404),
        other => panic!("{:?}", other.map(|_| ())),
    }
}

#[test]
fn an_actor_ends_when_its_state_is_nil_and_its_sockets_are_gone() {
    let s = serve();
    let mut a = connect(&s, "/c/end").unwrap();
    assert_eq!(json(&next(&mut a))["joined"].as_u64(), Some(1));
    a.close(None).unwrap();
    while a.read().is_ok() {}
    std::thread::sleep(Duration::from_millis(100));
    // A new actor: its state starts again.
    let mut b = connect(&s, "/c/end").unwrap();
    assert_eq!(json(&next(&mut b))["joined"].as_u64(), Some(1));
}

#[test]
fn the_chat_example() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/server/chat-actors");
    let s = start(&dir, Options { port: Some(0), isolates: Some(2), quiet: true, ..Options::default() }).unwrap();
    let mut a = connect(&s, "/room/tea?name=ann").unwrap();
    assert_eq!(json(&next(&mut a)), serde_json::json!({"type": "line", "from": "ann", "text": "joined"}));
    say(&mut a, r#"{type: "say", text: "hi"}"#);
    assert_eq!(json(&next(&mut a))["text"].as_str(), Some("hi"));
    say(&mut a, r#"{"type": "say", "text": ""}"#);
    assert!(json(&next(&mut a))["message"].as_str().unwrap().contains("wants at least 1 characters"));
    // Whoever comes in gets what was said, then everyone hears them join.
    let mut b = connect(&s, "/room/tea").unwrap();
    assert_eq!(json(&next(&mut b))["text"].as_str(), Some("hi"));
    assert_eq!(json(&next(&mut b)), serde_json::json!({"type": "line", "from": "guest-2", "text": "joined"}));
    assert_eq!(json(&next(&mut a))["from"].as_str(), Some("guest-2"));
    say(&mut b, r#"{"type": "nick", "name": "bo"}"#);
    assert_eq!(json(&next(&mut a))["text"].as_str(), Some("is now bo"));
    b.close(None).unwrap();
    assert_eq!(json(&next(&mut a)), serde_json::json!({"type": "line", "from": "bo", "text": "left"}));
}

#[test]
fn test_lag_holds_what_sockets_are_sent() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/actors-app");
    let lag = gay_server_core::lag::Lag { ms: 150, jitter: 0, seed: 1 };
    let s = start(&dir, Options { port: Some(0), isolates: Some(2), quiet: true, lag, ..Options::default() }).unwrap();
    let t = std::time::Instant::now();
    let mut a = connect(&s, "/c/lagged").unwrap();
    assert_eq!(json(&next(&mut a))["type"].as_str(), Some("hi"));
    assert!(t.elapsed() >= Duration::from_millis(150), "hi after {:?}", t.elapsed());
    let mut b = connect(&s, "/c/lagged").unwrap();
    next(&mut b);
    // In order, each held.
    let t = std::time::Instant::now();
    for i in 0..5 {
        say(&mut a, &format!(r#"{{"type": "say", "text": "m{i}"}}"#));
    }
    for i in 0..5 {
        assert!(next(&mut b).contains(&format!("m{i}")));
    }
    assert!(t.elapsed() >= Duration::from_millis(150), "said after {:?}", t.elapsed());
}
