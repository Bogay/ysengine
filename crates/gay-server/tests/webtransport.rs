//! WebTransport sessions joining actors (app.yaml
//! `actors.<kind>.webtransport`, src/wt.rs): the app in tests/wt-app,
//! a WebSocket for the offer, then a wtransport client.
#![cfg(feature = "webtransport")]

use gay_server::server::{start, Options, Running};
use std::net::TcpStream;
use std::path::Path;
use std::time::Duration;
use tungstenite::Message;
use wtransport::tls::Sha256Digest;
use wtransport::{ClientConfig, Connection, Endpoint};

#[global_allocator]
static GLOBAL: gay_ys::mem::Counting<std::alloc::System> = gay_ys::mem::Counting(std::alloc::System);

fn serve() -> Running {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/wt-app");
    start(&dir, Options { port: Some(0), isolates: Some(2), quiet: true, ..Options::default() }).unwrap()
}

#[allow(clippy::disallowed_methods, reason = "the server's own replies, in a test")]
fn json(text: &str) -> serde_json::Value {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("{text}: {e}"))
}

/// The `hi` a WebSocket to `path` gets.
fn hi_over_websocket(s: &Running, path: &str) -> serde_json::Value {
    let tcp = TcpStream::connect(s.addr).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let (mut ws, _) = tungstenite::client(format!("ws://{}{path}", s.addr), tcp).unwrap();
    loop {
        if let Message::Text(t) = ws.read().unwrap() {
            return json(t.as_str());
        }
    }
}

async fn connect(port: u16, path: &str, hashes: &[String]) -> Result<Connection, String> {
    let digests: Vec<Sha256Digest> = hashes
        .iter()
        .map(|h| {
            let bytes: Vec<u8> = (0..h.len()).step_by(2).map(|i| u8::from_str_radix(&h[i..i + 2], 16).unwrap()).collect();
            Sha256Digest::new(bytes.try_into().unwrap())
        })
        .collect();
    let config = ClientConfig::builder().with_bind_address("0.0.0.0:0".parse().unwrap()).with_server_certificate_hashes(digests).build();
    let endpoint = Endpoint::client(config).map_err(|e| e.to_string())?;
    endpoint.connect(format!("https://127.0.0.1:{port}{path}")).await.map_err(|e| e.to_string())
}

async fn read_all(mut recv: wtransport::RecvStream) -> String {
    let mut out = Vec::new();
    let mut buf = [0u8; 1024];
    while let Some(n) = recv.read(&mut buf).await.unwrap() {
        out.extend_from_slice(&buf[..n]);
    }
    String::from_utf8(out).unwrap()
}

#[test]
fn sessions_join_actors_with_streams_and_datagrams() {
    let s = serve();
    let port = s.webtransport.expect("webtransport is on");
    // A WebSocket to the same kind sees the offer.
    let hi = hi_over_websocket(&s, "/w/room");
    assert_eq!(hi["transport"], "websocket");
    assert_eq!(hi["offer"]["port"], port);
    let hashes: Vec<String> = hi["offer"]["hashes"].as_array().unwrap().iter().map(|h| h.as_str().unwrap().to_string()).collect();
    // ... and a kind without WebTransport doesn't.
    assert!(hi_over_websocket(&s, "/p/room")["offer"].is_null());
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(async {
        let t = Duration::from_secs(5);
        let conn = tokio::time::timeout(t, connect(port, "/w/room", &hashes)).await.unwrap().unwrap();
        // The open's reply comes on a stream of the server's.
        let hi = json(&read_all(tokio::time::timeout(t, conn.accept_uni()).await.unwrap().unwrap()).await);
        assert_eq!((hi["type"].as_str(), hi["transport"].as_str()), (Some("hi"), Some("webtransport")));
        // A stream the client opens and finishes is one message; the answer
        // comes back on it.
        let (mut send, recv) = conn.open_bi().await.unwrap().await.unwrap();
        send.write_all(b"hello").await.unwrap();
        send.finish().await.unwrap();
        assert_eq!(tokio::time::timeout(t, read_all(recv)).await.unwrap(), "got hello");
        // Datagrams both ways (resent: one may be lost, even here).
        let mut echoed = None;
        for _ in 0..20 {
            conn.send_datagram(b"ping").unwrap();
            if let Ok(Ok(d)) = tokio::time::timeout(Duration::from_millis(250), conn.receive_datagram()).await {
                echoed = Some(String::from_utf8(d.to_vec()).unwrap());
                break;
            }
        }
        assert_eq!(echoed.as_deref(), Some("echo ping"));
        // A message over the kind's message-bytes: an error on its stream,
        // and the session is closed (too-big, 1009), as a WebSocket would be.
        let (mut send, recv) = conn.open_bi().await.unwrap().await.unwrap();
        send.write_all(&[b'x'; 1500]).await.unwrap();
        send.finish().await.unwrap();
        let e = json(&tokio::time::timeout(t, read_all(recv)).await.unwrap());
        assert_eq!(e["type"], "error", "{e}");
        match tokio::time::timeout(t, conn.closed()).await.unwrap() {
            wtransport::error::ConnectionError::ApplicationClosed(c) => assert_eq!(c.code().into_inner(), 1009),
            e => panic!("{e}"),
        }
        // A path with no kind that takes WebTransport is refused.
        assert!(tokio::time::timeout(t, connect(port, "/p/room", &hashes)).await.unwrap().is_err());
        assert!(tokio::time::timeout(t, connect(port, "/nowhere", &hashes)).await.unwrap().is_err());
    });
}
