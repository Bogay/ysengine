//! WebTransport for online play: inputs as QUIC datagrams, so one lost
//! packet stalls nobody.
//!
//! The WebSocket stays the main connection. It carries `hello`, `welcome`,
//! `start`, `leave`, `error`, the desync check, and a copy of every input,
//! so a client or a relay without WebTransport works exactly as before. On
//! top of that, a relay started with WebTransport (the default for `serve`)
//! offers it in `welcome`:
//!
//! ```yaml
//! type: welcome
//! player: 1
//! players: 2
//! room: pong-1
//! webtransport:
//!   port: 7878           # UDP, usually the same number as the WebSocket's TCP port
//!   hashes: [9f3a...]    # SHA-256 of a self-signed certificate (none with --cert)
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
use crate::relay::{decode, encode};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::hash::{BuildHasher, Hasher};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use wtransport::endpoint::IncomingSession;
use wtransport::tls::Sha256Digest;
use wtransport::{ClientConfig, Connection, Endpoint, Identity, ServerConfig};

/// At most this many inputs go in one datagram (fewer when they do not fit).
pub const REPEAT: usize = 8;
/// The datagram size to assume when the connection does not say.
pub const DATAGRAM_BYTES: usize = 1150;
/// How long opening a session and attaching may take.
const ATTACH_TIMEOUT: Duration = Duration::from_secs(5);
/// A self-signed certificate is valid for 14 days (the most browsers take
/// with `serverCertificateHashes`); the relay makes a new one this often.
const RENEW_EVERY: Duration = Duration::from_secs(12 * 24 * 3600);

//------------------------------------------------------------------ datagrams

/// The `inputs` datagram for `entries` (tick and input, newest first),
/// holding as many of them as fit in `max` bytes. None when not even the
/// newest fits (that input then goes over the WebSocket only).
///
/// Inputs change little from one tick to the next, so only the newest is
/// sent whole; each older one holds just the top-level fields in which it
/// differs from the one after it (`changed`), and nothing when it is the
/// same. An input with other fields altogether is sent whole again.
pub fn pack(entries: &[(u64, Value)], player: Option<usize>, max: usize) -> Option<String> {
    let mut list: Vec<Value> = vec![];
    for (i, (tick, input)) in entries.iter().take(REPEAT).enumerate() {
        let newer = i.checked_sub(1).map(|j| &entries[j].1);
        list.push(match (input.as_object(), newer.and_then(Value::as_object)) {
            (Some(old), Some(new)) if old.keys().eq(new.keys()) => {
                let changed: serde_json::Map<String, Value> =
                    old.iter().filter(|(k, v)| new.get(*k) != Some(v)).map(|(k, v)| (k.clone(), v.clone())).collect();
                if changed.is_empty() {
                    json!({"tick": tick})
                } else {
                    json!({"tick": tick, "changed": changed})
                }
            }
            _ => json!({"tick": tick, "input": input}),
        });
    }
    while !list.is_empty() {
        let mut msg = json!({"type": "inputs", "inputs": list});
        if let Some(p) = player {
            msg["player"] = json!(p);
        }
        let text = encode(&msg);
        if text.len() <= max {
            return Some(text);
        }
        list.pop();
    }
    None
}

/// The entries of an `inputs` datagram, each input whole again: (tick,
/// input), newest first. Stops at an entry it cannot read.
pub fn entries(msg: &Value) -> Vec<(u64, Value)> {
    let Some(list) = msg.get("inputs").and_then(Value::as_array) else { return vec![] };
    let mut out: Vec<(u64, Value)> = vec![];
    for e in list {
        let Some(tick) = e.get("tick").and_then(Value::as_u64) else { break };
        let input = match (e.get("input"), out.last()) {
            (Some(i), _) => i.clone(),
            (None, Some((_, newer))) => {
                let mut i = newer.clone();
                if let (Some(i), Some(changed)) = (i.as_object_mut(), e.get("changed").and_then(Value::as_object)) {
                    for (k, v) in changed {
                        i.insert(k.clone(), v.clone());
                    }
                }
                i
            }
            (None, None) => break,
        };
        out.push((tick, input));
    }
    out
}

/// An `inputs` datagram from the relay as the `input` messages a WebSocket
/// would have brought, so the game loop handles both the same way.
pub fn unpack(msg: &Value) -> Vec<Value> {
    let Some(player) = msg.get("player").and_then(Value::as_u64) else { return vec![] };
    if msg.get("type").and_then(Value::as_str) != Some("inputs") {
        return vec![];
    }
    entries(msg)
        .into_iter()
        .map(|(tick, input)| json!({"type": "input", "player": player, "tick": tick, "input": input}))
        .collect()
}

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

/// A random key for a seat (OS-seeded SipHash, so no extra dependency).
fn random_key() -> String {
    let word = || std::collections::hash_map::RandomState::new().build_hasher().finish();
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(word());
    format!("{:016x}{:016x}", word(), h.finish())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn digest(hex: &str) -> Option<Sha256Digest> {
    let bytes: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|i| hex.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok()))
        .collect::<Option<_>>()?;
    Some(Sha256Digest::new(bytes.try_into().ok()?))
}

//---------------------------------------------------------------------- relay

/// Seats with a WebTransport offer, by room and player number.
struct Seat {
    key: String,
    /// The seat's WebSocket connection, by the relay's count.
    ws: u64,
    conn: Option<Connection>,
}

type Seats = Arc<Mutex<HashMap<String, HashMap<usize, Seat>>>>;

/// What the relay does with the inputs of a datagram: room, player, their
/// WebSocket connection, and the inputs (tick and input, newest first).
type OnInputs = Arc<Mutex<Option<Arc<dyn Fn(&str, usize, u64, &[(u64, Value)]) + Send + Sync>>>>;

/// The relay's WebTransport side, next to its WebSockets (see `net::serve`).
/// It knows each seat's key, and forwards `inputs` datagrams between the
/// seats of a room that attached a session.
#[derive(Clone)]
pub struct WtRelay {
    seats: Seats,
    on_inputs: OnInputs,
    /// The UDP port, as offered in `welcome`.
    port: u16,
    /// The self-signed certificate's hash (empty with a real certificate).
    hashes: Arc<Mutex<Vec<String>>>,
    /// Listening on IPv6 and IPv4 together.
    dual: bool,
    /// Test lag on forwarded datagrams (`serve --lag`; off by default).
    lag: Lag,
}

type Lag = Arc<Mutex<crate::relay::Lag>>;

/// Where the relay's certificate comes from.
pub enum Cert {
    /// Make a self-signed one (and a new one every 12 days); clients trust
    /// it by its hash, which `welcome` carries.
    SelfSigned,
    /// PEM files, for a certificate clients trust by its name.
    Files(String, String),
}

impl WtRelay {
    /// Listen for WebTransport on UDP `host:port`. Returns once the socket is
    /// bound; the sessions run on a thread of their own.
    pub fn start(host: &str, port: u16, cert: Cert) -> Result<WtRelay> {
        let (ready_tx, ready) = std::sync::mpsc::channel::<Result<WtRelay>>();
        let host = host.to_string();
        std::thread::Builder::new().name("webtransport".into()).spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Ok(rt) => rt,
                Err(e) => {
                    let _ = ready_tx.send(Err(e.into()));
                    return;
                }
            };
            rt.block_on(async move {
                let (endpoint, relay) = match listen(&host, port, &cert).await {
                    Ok(v) => v,
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                let _ = ready_tx.send(Ok(relay.clone()));
                let mut renew = tokio::time::interval(RENEW_EVERY);
                renew.tick().await;
                loop {
                    tokio::select! {
                        incoming = endpoint.accept() => {
                            let (seats, on_inputs, lag) = (relay.seats.clone(), relay.on_inputs.clone(), *relay.lag.lock().unwrap());
                            tokio::spawn(async move {
                                if let Err(e) = session(incoming, seats, on_inputs, lag).await {
                                    eprintln!("[relay] WebTransport: {e:#}");
                                }
                            });
                        }
                        _ = renew.tick(), if matches!(cert, Cert::SelfSigned) => {
                            match self_signed(&host).and_then(|id| Ok((server_config(&host, relay.port, id.clone_identity(), relay.dual)?, id))) {
                                Ok((config, id)) => match endpoint.reload_config(config, false) {
                                    Ok(()) => *relay.hashes.lock().unwrap() = vec![hex(id.certificate_chain().as_slice()[0].hash().as_ref())],
                                    Err(e) => eprintln!("[relay] could not renew the certificate: {e}"),
                                },
                                Err(e) => eprintln!("[relay] could not renew the certificate: {e:#}"),
                            }
                        }
                    }
                }
            });
        })?;
        ready.recv().context("the WebTransport thread stopped")?
    }

    /// The UDP port sessions open on.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Hold each forwarded datagram for `lag` (each on its own, so jitter
    /// may reorder them, as on a real network).
    pub fn set_lag(&self, lag: crate::relay::Lag) {
        *self.lag.lock().unwrap() = lag;
    }

    /// Hand the inputs of every datagram to `f` too (the relay passes them
    /// on over the WebSockets when they came by datagram first).
    pub fn on_inputs(&self, f: impl Fn(&str, usize, u64, &[(u64, Value)]) + Send + Sync + 'static) {
        *self.on_inputs.lock().unwrap() = Some(Arc::new(f));
    }

    /// A player sat down (over WebSocket connection `ws`): the
    /// `webtransport` offer for their `welcome`.
    pub fn seat(&self, room: &str, me: usize, ws: u64) -> Value {
        let key = random_key();
        let mut seats = self.seats.lock().unwrap();
        let old = seats.entry(room.into()).or_default().insert(me, Seat { key: key.clone(), ws, conn: None });
        if let Some(Seat { conn: Some(c), .. }) = old {
            c.close(0u32.into(), b"seat taken");
        }
        let hashes = self.hashes.lock().unwrap().clone();
        let mut offer = json!({"port": self.port, "key": key});
        if !hashes.is_empty() {
            offer["hashes"] = json!(hashes);
        }
        offer
    }

    /// A player left: close their session, if they had one.
    pub fn unseat(&self, room: &str, me: usize) {
        let mut seats = self.seats.lock().unwrap();
        if let Some(r) = seats.get_mut(room) {
            if let Some(Seat { conn: Some(c), .. }) = r.remove(&me) {
                c.close(0u32.into(), b"left");
            }
            if r.is_empty() {
                seats.remove(room);
            }
        }
    }

    /// The same relay, offering another port (for tests: one nobody answers on).
    #[cfg(test)]
    pub fn offering(&self, port: u16) -> WtRelay {
        WtRelay { port, ..self.clone() }
    }

    /// How many seats of a room have a session (for tests).
    #[cfg(test)]
    pub fn attached(&self, room: &str) -> usize {
        let seats = self.seats.lock().unwrap();
        seats.get(room).map_or(0, |r| r.values().filter(|s| s.conn.is_some()).count())
    }
}

fn self_signed(host: &str) -> Result<Identity> {
    let mut names = vec!["localhost".to_string(), "127.0.0.1".into(), "::1".into()];
    if !host.is_empty() && host != "0.0.0.0" && host != "::" {
        names.push(host.into());
    }
    // Valid from an hour ago, so a client whose clock is a little behind
    // still takes it; 14 days in all, the most browsers allow.
    let now = time::OffsetDateTime::now_utc();
    Identity::self_signed_builder()
        .subject_alt_names(&names)
        .validity_period(now - time::Duration::hours(1), now + time::Duration::days(14) - time::Duration::hours(1))
        .build()
        .context("making a self-signed certificate")
}

/// `dual`: listen on IPv6 and IPv4 together (for host 0.0.0.0, as browsers
/// may reach `localhost` on ::1).
fn server_config(host: &str, port: u16, identity: Identity, dual: bool) -> Result<ServerConfig> {
    let builder = ServerConfig::builder();
    let builder = if dual {
        builder.with_bind_default(port)
    } else {
        let ip: IpAddr = host.parse().with_context(|| format!("{host} is not an IP address"))?;
        builder.with_bind_address(SocketAddr::new(ip, port))
    };
    Ok(builder
        .with_identity(identity)
        .keep_alive_interval(Some(Duration::from_secs(5)))
        .max_idle_timeout(Some(Duration::from_secs(60)))?
        .build())
}

async fn listen(host: &str, port: u16, cert: &Cert) -> Result<(Endpoint<wtransport::endpoint::endpoint_side::Server>, WtRelay)> {
    let identity = match cert {
        Cert::SelfSigned => self_signed(host)?,
        Cert::Files(c, k) => Identity::load_pemfiles(c, k).await.with_context(|| format!("loading {c} and {k}"))?,
    };
    let hashes = match cert {
        Cert::SelfSigned => vec![hex(identity.certificate_chain().as_slice()[0].hash().as_ref())],
        Cert::Files(..) => vec![],
    };
    // On 0.0.0.0, take IPv6 too where the machine has it.
    let wildcard = host == "0.0.0.0" || host == "::";
    let dual = match wildcard {
        true => Endpoint::server(server_config(host, port, identity.clone_identity(), true)?).ok(),
        false => None,
    };
    let endpoint = match dual {
        Some(e) => e,
        None => Endpoint::server(server_config(host, port, identity, false)?)
            .with_context(|| format!("listening on UDP {host}:{port}"))?,
    };
    let dual = wildcard && endpoint.local_addr()?.is_ipv6();
    let port = endpoint.local_addr()?.port();
    Ok((endpoint, WtRelay { seats: Arc::default(), on_inputs: Arc::default(), port, hashes: Arc::new(Mutex::new(hashes)), dual, lag: Arc::default() }))
}

/// One WebTransport session: check its `attach`, then forward its datagrams
/// to the room's other sessions.
async fn session(incoming: IncomingSession, seats: Seats, on_inputs: OnInputs, lag: crate::relay::Lag) -> Result<()> {
    let request = incoming.await?;
    let conn = request.accept().await?;
    let (room, me) = match tokio::time::timeout(ATTACH_TIMEOUT, attach_seat(&conn, &seats)).await {
        Ok(Ok(seat)) => seat,
        Ok(Err(e)) => {
            conn.close(1u32.into(), e.to_string().as_bytes());
            return Ok(());
        }
        Err(_) => {
            conn.close(1u32.into(), b"attach first");
            return Ok(());
        }
    };
    let id = conn.stable_id();
    let mut jitter = (!lag.is_off()).then(|| lag.rng(id as u64 ^ 0x5741_4954));
    let mut rate = crate::relay::Rate::default();
    loop {
        let datagram = match conn.receive_datagram().await {
            Ok(d) => d,
            Err(_) => break,
        };
        // The same flood limit as the WebSocket's (datagrams are small).
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
        if !rate.allow(now, datagram.len()) {
            eprintln!("[relay] WebTransport: room {room}: player {} sent too many datagrams", me + 1);
            conn.close(1u32.into(), b"too many datagrams");
            break;
        }
        let Some(msg) = std::str::from_utf8(&datagram).ok().and_then(|t| decode(t).ok()) else { continue };
        if msg.get("type").and_then(Value::as_str) != Some("inputs") {
            continue;
        }
        let inputs = entries(&msg);
        let ws = {
            let seats = seats.lock().unwrap();
            let Some(r) = seats.get(&room) else { break };
            // Only while this session still holds the seat.
            let Some(seat) = r.get(&me).filter(|s| s.conn.as_ref().is_some_and(|c| c.stable_id() == id)) else { break };
            let others: Vec<&Connection> = r.iter().filter(|&(&p, _)| p != me).filter_map(|(_, s)| s.conn.as_ref()).collect();
            let max = others.iter().filter_map(|c| c.max_datagram_size()).min().unwrap_or(DATAGRAM_BYTES);
            if let Some(out) = pack(&inputs, Some(me), max) {
                match &mut jitter {
                    Some(rng) => {
                        let (wait, others) = (rng.delay(), others.into_iter().cloned().collect::<Vec<Connection>>());
                        tokio::spawn(async move {
                            tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
                            for c in others {
                                let _ = c.send_datagram(out.as_bytes());
                            }
                        });
                    }
                    None => {
                        for c in others {
                            let _ = c.send_datagram(out.as_bytes());
                        }
                    }
                }
            }
            seat.ws
        };
        // Not under the seats' lock: the relay takes its rooms' lock first.
        let f = on_inputs.lock().unwrap().clone();
        if let Some(f) = f {
            f(&room, me, ws, &inputs);
        }
    }
    Ok(())
}

/// Read the session's `attach` and give it its seat.
async fn attach_seat(conn: &Connection, seats: &Seats) -> Result<(String, usize)> {
    let (mut send, mut recv) = conn.accept_bi().await?;
    let mut text = Vec::new();
    let mut buf = [0u8; 1024];
    while let Some(n) = recv.read(&mut buf).await? {
        text.extend_from_slice(&buf[..n]);
        if text.len() > 4096 {
            bail!("attach is too long");
        }
    }
    let msg = decode(std::str::from_utf8(&text)?)?;
    let s = |k: &str| msg.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let me = msg.get("player").and_then(Value::as_u64).unwrap_or(u64::MAX) as usize;
    let room = s("room");
    let answer = {
        let mut seats = seats.lock().unwrap();
        match seats.get_mut(&room).and_then(|r| r.get_mut(&me)) {
            Some(seat) if s("type") == "attach" && !seat.key.is_empty() && seat.key == s("key") => {
                if let Some(old) = seat.conn.replace(conn.clone()) {
                    old.close(0u32.into(), b"attached again");
                }
                json!({"type": "attached"})
            }
            _ => crate::relay::error("no such seat, or the wrong key"),
        }
    };
    send.write_all(encode(&answer).as_bytes()).await?;
    send.finish().await?;
    if answer["type"] != "attached" {
        bail!("refused an attach for room {room:?}");
    }
    Ok((room, me))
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

/// The certificates a relay's own certificate (`serve --cert`) may chain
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
                let relayed = pack(&entries(&decode(&d).unwrap()), Some(0), DATAGRAM_BYTES).unwrap();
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
        let got = super::entries(&decode(&d).unwrap());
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
        assert_eq!(super::entries(&decode(&d).unwrap()).len(), REPEAT, "{} bytes", d.len());
    }

    #[test]
    fn keys_and_digests() {
        let (a, b) = (random_key(), random_key());
        assert_eq!(a.len(), 32);
        assert_ne!(a, b);
        let h = hex(&[0xab; 32]);
        assert_eq!(digest(&h).unwrap().as_ref(), &[0xab; 32]);
        assert!(digest("abc").is_none());
    }
}
