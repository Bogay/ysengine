//! WebTransport for online play: inputs as QUIC datagrams, so one lost
//! packet stalls nobody.
//!
//! The WebSocket stays the main connection. It carries `hello`, `welcome`,
//! `start`, `leave`, `error`, the desync check, and a copy of every input,
//! so a client or a relay without WebTransport works exactly as before. On
//! top of that, a relay with WebTransport (examples/server/relay run by
//! `gay-server run`; a Worker has none) offers it in `welcome`:
//!
//! ```yaml
//! type: welcome
//! player: 1
//! players: 2
//! room: pong-1
//! webtransport:
//!   port: 7878           # UDP, usually the same number as the WebSocket's TCP port
//!   hashes: [9f3a...]    # SHA-256 of a self-signed certificate (none with --tls)
//!   key: 5c1d...         # proves the session belongs to this seat
//! ```
//!
//! The client then opens a WebTransport session to `https://host:port/room`
//! (the host it reached the WebSocket on), and sends one `attach` on a
//! bidirectional stream; the relay answers `attached`:
//!
//! ```yaml
//! type: attach
//! room: pong-1
//! player: 1
//! key: 5c1d...
//! ```
//!
//! From then on, every input also goes out as a datagram that repeats the
//! last few inputs, newest first, as many as fit in one datagram:
//!
//! ```yaml
//! type: inputs
//! player: 1              # stamped by the relay, as it does for `input`
//! inputs:
//! - {tick: 120, input: {...}}
//! - {tick: 119, input: {...}}
//! ```
//!
//! A lost datagram is covered by the next one, and the WebSocket copy covers
//! a longer loss, so the game never waits on a TCP resend while datagrams
//! get through. Inputs arrive more than once; `Lockstep::receive` stores the
//! same input again, which changes nothing.
//! The relay also passes each input on over
//! the WebSockets (and into its log for rejoining players) the first time
//! it hears it by either path, so an input that only went out as a datagram
//! (from a connection that died just after) reaches everyone all the same. If WebTransport cannot be opened
//! (no UDP, an old relay, a browser without it), the client just keeps
//! using the WebSocket. One room can mix both kinds of client.

use crate::net::Event;
use crate::wire::{decode, encode};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use wtransport::tls::Sha256Digest;
use wtransport::{ClientConfig, Connection, Endpoint};

// The datagrams themselves (packing inputs, reading them back) are
// crates/gay-formats/src/netcode.rs's, which the browser shares.
pub use crate::netcode::{pack, unpack, DATAGRAM_BYTES, REPEAT};

/// How long opening a session and attaching may take.
const ATTACH_TIMEOUT: Duration = Duration::from_secs(5);
/// The inputs a client sent last, newest first: each datagram repeats them.
#[derive(Default)]
pub struct Recent(VecDeque<(u64, Value)>);

impl Recent {
    /// Add the input just sent and return the datagram to send now.
    pub fn push(&mut self, tick: u64, input: Value, max: usize) -> Option<String> {
        self.0.push_front((tick, input));
        self.0.truncate(REPEAT);
        pack(self.0.make_contiguous(), None, max)
    }
}

fn digest(hex: &str) -> Option<Sha256Digest> {
    let bytes: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|i| hex.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok()))
        .collect::<Option<_>>()?;
    Some(Sha256Digest::new(bytes.try_into().ok()?))
}

//--------------------------------------------------------------------- client

/// The client's WebTransport side, opened when `welcome` offers it. Inputs
/// sent through `send` also go out as datagrams; inputs from the others
/// arrive in the client's inbox as `input` messages.
pub struct WtClient {
    tx: UnboundedSender<(u64, Value)>,
}

impl WtClient {
    /// Start opening a session for the offer in `welcome` (in the
    /// background); `up` turns true once the relay took our `attach`.
    /// `relay_ip` is the address the WebSocket reached, and
    /// `host` the relay URL's host name (used with a real certificate).
    /// None when the welcome offers no WebTransport.
    pub fn open(welcome: &Value, relay_ip: Option<IpAddr>, host: &str, inbox: Sender<Event>, up: Arc<AtomicBool>) -> Option<WtClient> {
        let offer = welcome.get("webtransport")?;
        let port = offer.get("port")?.as_u64()? as u16;
        let key = offer.get("key")?.as_str()?.to_string();
        let room = welcome.get("room")?.as_str()?.to_string();
        let player = welcome.get("player")?.as_u64()?;
        let hashes: Vec<Sha256Digest> = offer
            .get("hashes")
            .and_then(Value::as_array)
            .map(|h| h.iter().filter_map(|h| h.as_str().and_then(digest)).collect())
            .unwrap_or_default();
        // With a pinned hash, go to the very address the WebSocket reached
        // (the certificate's names are not checked). With a real
        // certificate, go by name, which the certificate must match.
        let authority = match (hashes.is_empty(), relay_ip) {
            (false, Some(IpAddr::V6(ip))) => format!("[{ip}]"),
            (false, Some(ip)) => ip.to_string(),
            _ => host.to_string(),
        };
        let url = format!("https://{authority}:{port}/{room}");
        let v6 = relay_ip.is_some_and(|ip| ip.is_ipv6());
        let attach = json!({"type": "attach", "room": room, "player": player, "key": key});
        let (tx, mut rx) = unbounded_channel::<(u64, Value)>();
        let flag = up.clone();
        std::thread::Builder::new()
            .name("webtransport".into())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                    Ok(rt) => rt,
                    Err(_) => return,
                };
                rt.block_on(async move {
                    let conn = match tokio::time::timeout(ATTACH_TIMEOUT, connect(&url, v6, hashes, &attach)).await {
                        Ok(Ok(c)) => c,
                        Ok(Err(e)) => {
                            println!("[net] no WebTransport ({e:#}); inputs go over the WebSocket only");
                            return;
                        }
                        Err(_) => {
                            println!("[net] no WebTransport ({url} did not answer); inputs go over the WebSocket only");
                            return;
                        }
                    };
                    println!("[net] inputs also go as WebTransport datagrams ({url})");
                    flag.store(true, Ordering::Relaxed);
                    let mut recent = Recent::default();
                    loop {
                        tokio::select! {
                            sent = rx.recv() => {
                                let Some((tick, input)) = sent else { break };
                                let max = conn.max_datagram_size().unwrap_or(DATAGRAM_BYTES);
                                if let Some(d) = recent.push(tick, input, max) {
                                    let _ = conn.send_datagram(d.as_bytes());
                                }
                            }
                            got = conn.receive_datagram() => {
                                let Ok(d) = got else { break };
                                let Some(msg) = std::str::from_utf8(&d).ok().and_then(|t| decode(t).ok()) else { continue };
                                for m in unpack(&msg) {
                                    if inbox.send(Event::Message(m)).is_err() {
                                        return;
                                    }
                                }
                            }
                        }
                    }
                    flag.store(false, Ordering::Relaxed);
                    conn.close(0u32.into(), b"bye");
                });
            })
            .ok()?;
        Some(WtClient { tx })
    }

    /// Our input for a tick, to send as a datagram (with the last few).
    /// False once the session is gone.
    pub fn send(&self, tick: u64, input: Value) -> bool {
        self.tx.send((tick, input)).is_ok()
    }
}

/// The certificates a relay's own certificate (`gay-server run --tls`) may chain
/// to: the system's (SSL_CERT_FILE and SSL_CERT_DIR count, as for `wss://`)
/// and the Mozilla roots. Loaded here rather than with wtransport's
/// `with_native_certs`, which ignores those variables by unsetting them for
/// a moment, a race with the game thread reading the environment.
fn roots() -> wtransport::tls::rustls::RootCertStore {
    let mut store = wtransport::tls::rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    for c in rustls_native_certs::load_native_certs().certs {
        let _ = store.add(c);
    }
    store
}

async fn connect(url: &str, v6: bool, hashes: Vec<Sha256Digest>, attach: &Value) -> Result<Connection> {
    // Bind to the family the WebSocket used (a machine may have no IPv6).
    let any: IpAddr = if v6 { "::".parse()? } else { "0.0.0.0".parse()? };
    let builder = ClientConfig::builder().with_bind_address(SocketAddr::new(any, 0));
    let builder = if hashes.is_empty() {
        builder.with_custom_tls(wtransport::tls::client::build_default_tls_config(Arc::new(roots()), None))
    } else {
        builder.with_server_certificate_hashes(hashes)
    };
    let config = builder.keep_alive_interval(Some(Duration::from_secs(5))).build();
    let conn = Endpoint::client(config)?.connect(url).await.with_context(|| format!("connecting to {url}"))?;
    let (mut send, mut recv) = conn.open_bi().await?.await?;
    send.write_all(encode(attach).as_bytes()).await?;
    send.finish().await?;
    let mut text = Vec::new();
    let mut buf = [0u8; 1024];
    while let Some(n) = recv.read(&mut buf).await? {
        text.extend_from_slice(&buf[..n]);
    }
    let answer = decode(std::str::from_utf8(&text)?)?;
    if answer["type"] != "attached" {
        bail!("{}", answer["message"].as_str().unwrap_or("the relay refused the session"));
    }
    if conn.max_datagram_size().is_none() {
        bail!("the relay takes no datagrams");
    }
    Ok(conn)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::Lockstep;

    fn input(n: u64) -> Value {
        json!({"keys": {"up": n % 2 == 0}, "pressed": {}, "mouse": {"x": n, "y": 0}})
    }

    /// Run `ticks` ticks of one player sending to another through datagrams,
    /// `lost(i)` saying which datagrams never arrive, and every datagram
    /// arriving `copies` times. Returns the ticks the receiver could run.
    fn deliver(ticks: u64, lost: impl Fn(u64) -> bool, copies: usize) -> u64 {
        let neutral = json!({});
        let mut them = Lockstep::new(1, 2, 4, &neutral);
        let mut recent = Recent::default();
        for t in 0..ticks {
            let tick = t + 4;
            let d = recent.push(tick, input(tick), DATAGRAM_BYTES).unwrap();
            them.receive(1, tick, neutral.clone()); // the receiver's own input
            if lost(t) {
                continue;
            }
            for _ in 0..copies {
                let relayed = pack(&crate::netcode::entries(&decode(&d).unwrap()), Some(0), DATAGRAM_BYTES).unwrap();
                for m in unpack(&decode(&relayed).unwrap()) {
                    them.receive(0, m["tick"].as_u64().unwrap(), m["input"].clone());
                }
            }
        }
        let mut ran = 0;
        while them.ready() {
            let got = them.take();
            if ran >= 4 {
                assert_eq!(got[0], input(ran), "tick {ran} got the wrong input");
            }
            ran += 1;
        }
        ran
    }

    #[test]
    fn repeated_inputs_cover_lost_datagrams() {
        // Nothing lost: every tick but the last few (not sent yet) runs.
        assert_eq!(deliver(100, |_| false, 1), 104);
        // Every other datagram lost, or runs of up to REPEAT - 1: still all.
        assert_eq!(deliver(100, |t| t % 2 == 0, 1), 104);
        assert_eq!(deliver(100, |t| t % REPEAT as u64 != 0 && t < 90, 1), 104);
        // Datagrams that come twice change nothing.
        assert_eq!(deliver(100, |t| t % 3 == 1, 2), 104);
        // A loss longer than a datagram holds stops at the first gap: the
        // WebSocket copy fills that in (see net's tests).
        assert_eq!(deliver(100, |t| (10..10 + REPEAT as u64 + 1).contains(&t), 1), 14);
    }

    #[test]
    fn datagrams_hold_what_fits() {
        let big = |n: u64| json!({"text": n.to_string().repeat(300)});
        let entries: Vec<(u64, Value)> = (0..8).rev().map(|t| (t, big(t))).collect();
        let d = pack(&entries, Some(1), 1150).unwrap();
        assert!(d.len() <= 1150);
        let got = crate::netcode::entries(&decode(&d).unwrap());
        assert!((2..8).contains(&got.len()), "{} inputs fit", got.len());
        assert_eq!(got[0], (7, big(7)), "the newest input goes first");
        // One that never fits goes over the WebSocket only.
        assert_eq!(pack(&[(1, json!({"text": "x".repeat(2000)}))], None, 1150), None);
        // A plain pong input with the mouse: all REPEAT fit.
        let pong = json!({"keys": {"up": true, "w": true}, "pressed": {}, "released": {}, "repeated": {},
            "mouse": {"x": 123.456789012345, "y": 98.7654321, "down": false, "pressed": false, "released": false,
            "wheel": 0, "wheel-x": 0}, "text": "", "pads": []});
        let entries: Vec<(u64, Value)> = (100..108).rev().map(|t| (t, pong.clone())).collect();
        let d = pack(&entries, Some(15), 1150).unwrap();
        assert_eq!(crate::netcode::entries(&decode(&d).unwrap()).len(), REPEAT, "{} bytes", d.len());
    }

    #[test]
    fn digests() {
        let h = "ab".repeat(32);
        assert_eq!(digest(&h).unwrap().as_ref(), &[0xab; 32]);
        assert!(digest("abc").is_none());
    }
}
