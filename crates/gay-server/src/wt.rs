//! WebTransport for actors (app.yaml `actors.<kind>.webtransport: true`,
//! docs/server.md "WebTransport"): a session to an actor's path, on UDP,
//! joins that actor as one more socket, beside its WebSockets.
//!
//! ```text
//!   session ──datagrams──▶ message events with "datagram": true
//!           ──streams────▶ message events (each bidirectional stream the
//!                          client opens and finishes is one message)
//!   ◀── send {datagram: true}: a datagram (dropped if it doesn't fit)
//!   ◀── send: on the stream of the last message, then on new streams
//! ```
//!
//! Frames go through the same `check_frame` (size, rate, `messages:`) as
//! a WebSocket's, and the session counts against the same `limits`. The
//! events of kinds with WebTransport carry `webtransport: {port, hashes}`,
//! which the app hands to its clients (a self-signed certificate is trusted
//! by its hash; a real one, from `--tls` or app.yaml `tls`, by its name).
//! Native only: Cloudflare Workers have no WebTransport.

use crate::actors::{Ev, Held, Inbox, Joined, Out, Refused, Registry, Sock};
use gay_server_core::actors::{check_frame, error_frame, CloseCode as Code, Frame, Rate};
use gay_server_core::config::ActorConfig;
use serde_json::{json, Value as Json};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::Utf8Bytes;
use wtransport::config::QuicTransportConfig;
use wtransport::endpoint::endpoint_side::Server;
use wtransport::endpoint::{IncomingSession, SessionRequest};
use wtransport::error::ConnectionError;
use wtransport::{Connection, Endpoint, Identity, SendStream, ServerConfig};

/// A self-signed certificate lasts 14 days (the most browsers take with
/// `serverCertificateHashes`); a new one is made this often.
const RENEW_EVERY: Duration = Duration::from_secs(12 * 24 * 3600);
/// How long a client may take to send one stream's message.
const STREAM_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a connection has to become a session.
const JOIN_TIMEOUT: Duration = Duration::from_secs(10);
/// Connections that aren't sessions yet, at once: all of them, and from one address.
const JOINING: usize = 512;
const JOINING_PER_IP: usize = 32;
/// Streams a client may have open at once: a message each, and a few uni ones for HTTP/3 itself.
const STREAMS: u32 = 32;
const UNI_STREAMS: u32 = 8;
/// Bytes that a connection may have on their way: unread on one stream, on all of them, and
/// written but not taken by the client yet.
const STREAM_WINDOW: u32 = 128 << 10;
const RECEIVE_WINDOW: u32 = 1 << 20;
const SEND_WINDOW: u64 = 1 << 20;

/// Where a session at `path` from `ip` goes: its actor, let in within its
/// limits; None: no kind with WebTransport there.
pub type Join = Arc<dyn Fn(&str, IpAddr) -> Option<Result<(Joined, ActorConfig), Refused>> + Send + Sync>;

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn self_signed(host: &str) -> Result<Identity, String> {
    let mut names = vec!["localhost".to_string(), "127.0.0.1".into(), "::1".into()];
    if !host.is_empty() && host != "0.0.0.0" && host != "::" {
        names.push(host.into());
    }
    // From an hour ago, so a client whose clock is a little behind takes it.
    let now = time::OffsetDateTime::now_utc();
    Identity::self_signed_builder()
        .subject_alt_names(&names)
        .validity_period(now - time::Duration::hours(1), now + time::Duration::days(14) - time::Duration::hours(1))
        .build()
        .map_err(|e| format!("making a self-signed certificate: {e}"))
}

/// `dual`: IPv6 and IPv4 together (for 0.0.0.0: browsers may reach
/// `localhost` on ::1).
fn server_config(host: &str, port: u16, identity: Identity, dual: bool) -> Result<ServerConfig, String> {
    let builder = ServerConfig::builder();
    let builder = if dual {
        builder.with_bind_default(port)
    } else {
        let ip: IpAddr = host.parse().map_err(|_| format!("webtransport: {host} is not an IP address"))?;
        builder.with_bind_address(SocketAddr::new(ip, port))
    };
    let mut transport = QuicTransportConfig::default();
    transport
        .max_concurrent_bidi_streams(STREAMS.into())
        .max_concurrent_uni_streams(UNI_STREAMS.into())
        .stream_receive_window(STREAM_WINDOW.into())
        .receive_window(RECEIVE_WINDOW.into())
        .send_window(SEND_WINDOW);
    Ok(builder
        .with_custom_transport(identity, transport)
        .keep_alive_interval(Some(Duration::from_secs(5)))
        .max_idle_timeout(Some(Duration::from_secs(60)))
        .map_err(|e| e.to_string())?
        .build())
}

fn offer(port: u16, hashes: &[String]) -> Json {
    if hashes.is_empty() { json!({"port": port}) } else { json!({"port": port, "hashes": hashes}) }
}

/// Listen for WebTransport on UDP `host:port` (on the server's runtime);
/// the port it took. `cert`: PEM files, or none for a self-signed one.
pub async fn start(host: &str, port: u16, cert: Option<(PathBuf, PathBuf)>, reg: Arc<Registry>, join: Join) -> Result<u16, String> {
    let identity = match &cert {
        None => self_signed(host)?,
        Some((c, k)) => Identity::load_pemfiles(c, k).await.map_err(|e| format!("webtransport: loading {} and {}: {e}", c.display(), k.display()))?,
    };
    let hashes = match cert {
        None => vec![hex(identity.certificate_chain().as_slice()[0].hash().as_ref())],
        Some(_) => vec![],
    };
    let wildcard = host == "0.0.0.0" || host == "::";
    let dual = match wildcard {
        true => Endpoint::server(server_config(host, port, identity.clone_identity(), true)?).ok(),
        false => None,
    };
    let endpoint: Endpoint<Server> = match dual {
        Some(e) => e,
        None => Endpoint::server(server_config(host, port, identity, false)?).map_err(|e| format!("webtransport: listening on UDP {host}:{port}: {e}"))?,
    };
    let dual = wildcard && endpoint.local_addr().map_err(|e| e.to_string())?.is_ipv6();
    let port = endpoint.local_addr().map_err(|e| e.to_string())?.port();
    reg.set_offer(Some(offer(port, &hashes)));
    let self_signing = !hashes.is_empty();
    let host = host.to_string();
    tokio::spawn(async move {
        let mut renew = tokio::time::interval(RENEW_EVERY);
        renew.tick().await;
        let joining = Joining::default();
        loop {
            tokio::select! {
                incoming = endpoint.accept() => {
                    let Some(place) = joining.place(incoming.remote_address().ip().to_canonical()) else {
                        incoming.refuse();
                        continue;
                    };
                    let join = join.clone();
                    tokio::spawn(async move {
                        if let Err(e) = session(incoming, join, place).await {
                            crate::log::server(&format!("webtransport: {e}"));
                        }
                    });
                }
                _ = renew.tick(), if self_signing => {
                    match self_signed(&host).and_then(|id| Ok((server_config(&host, port, id.clone_identity(), dual)?, id))) {
                        Ok((config, id)) => match endpoint.reload_config(config, false) {
                            Ok(()) => reg.set_offer(Some(offer(port, &[hex(id.certificate_chain().as_slice()[0].hash().as_ref())]))),
                            Err(e) => crate::log::server(&format!("webtransport: could not renew the certificate: {e}")),
                        },
                        Err(e) => crate::log::server(&format!("webtransport: could not renew the certificate: {e}")),
                    }
                }
            }
        }
    });
    Ok(port)
}

/// The connections that aren't sessions yet, by address.
#[derive(Clone, Default)]
struct Joining(Arc<Mutex<HashMap<IpAddr, usize>>>);

/// One of them, until it is dropped.
struct Place(Joining, IpAddr);

impl Joining {
    /// A place for a connection from `ip`; None when there are too many.
    fn place(&self, ip: IpAddr) -> Option<Place> {
        let mut by_ip = self.0.lock().unwrap();
        if by_ip.values().sum::<usize>() >= JOINING || by_ip.get(&ip).is_some_and(|n| *n >= JOINING_PER_IP) {
            return None;
        }
        *by_ip.entry(ip).or_default() += 1;
        Some(Place(self.clone(), ip))
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut by_ip = self.0.0.lock().unwrap();
        if let Some(n) = by_ip.get_mut(&self.1) {
            *n -= 1;
            if *n == 0 {
                by_ip.remove(&self.1);
            }
        }
    }
}

/// One session: find its actor, then serve it as a socket. Until then it holds `place`.
async fn session(incoming: IncomingSession, join: Join, place: Place) -> Result<(), String> {
    let in_time = tokio::time::timeout(JOIN_TIMEOUT, incoming.into_future());
    let request = in_time.await.map_err(|_| "a connection that never asked for a session")?.map_err(|e| e.to_string())?;
    let (path, query) = request.path().split_once('?').unwrap_or((request.path(), ""));
    let (path, query) = (path.to_string(), query.to_string());
    let ip = request.remote_address().ip().to_canonical();
    let (joined, cfg) = match join(&path, ip) {
        None => return refuse(request, 404).await,
        Some(Err((status, _))) => return refuse(request, status).await,
        Some(Ok(j)) => j,
    };
    let accepted = tokio::time::timeout(JOIN_TIMEOUT, request.accept()).await;
    drop(place);
    match accepted.map_err(|_| "a session that was never taken up".to_string()).and_then(|r| r.map_err(|e| e.to_string())) {
        Ok(conn) => {
            serve(conn, joined, gay_server_core::actors::query_map(&query), cfg).await;
            Ok(())
        }
        Err(e) => {
            joined.abandon();
            Err(e)
        }
    }
}

async fn refuse(request: SessionRequest, status: u16) -> Result<(), String> {
    let answer = async {
        match status {
            404 => request.not_found().await,
            429 => request.too_many_requests().await,
            _ => request.forbidden().await,
        }
    };
    let _ = tokio::time::timeout(JOIN_TIMEOUT, answer).await;
    Ok(())
}

/// The close code a session ended with, as the `close` event gives it.
fn code_of(e: &ConnectionError) -> Code {
    match e {
        ConnectionError::ApplicationClosed(c) => match c.code().into_inner() {
            0 => Code::Normal,
            n if n <= u16::MAX as u64 => Code::from_number(n as u16),
            _ => Code::Abnormal,
        },
        // Only `Reply` closes a session that `serve` still runs: the client didn't read.
        ConnectionError::LocallyClosed => Code::Policy,
        _ => Code::Abnormal,
    }
}

/// Read one stream to its end, at most `max` bytes and [`STREAM_TIMEOUT`]; or why not, and the
/// bytes that came.
async fn read_stream(mut recv: wtransport::RecvStream, max: usize) -> Result<String, (String, usize)> {
    let mut text = Vec::new();
    let mut buf = [0u8; 4096];
    let until = tokio::time::Instant::now() + STREAM_TIMEOUT;
    loop {
        match tokio::time::timeout_at(until, recv.read(&mut buf)).await {
            Ok(Ok(Some(n))) => {
                text.extend_from_slice(&buf[..n]);
                if text.len() > max {
                    return Err((format!("a message over {max} bytes"), text.len()));
                }
            }
            Ok(Ok(None)) => break,
            Ok(Err(e)) => return Err((e.to_string(), text.len())),
            Err(_) => return Err(("a stream that never ended".into(), text.len())),
        }
    }
    let n = text.len();
    String::from_utf8(text).map_err(|_| ("a message that isn't UTF-8".into(), n))
}

/// A text on its way to the client. Its bytes count in `queued` until it is written, and a client
/// that doesn't take it in [`STREAM_TIMEOUT`] loses the session.
struct Reply {
    conn: Connection,
    text: Utf8Bytes,
    queued: Option<Arc<AtomicUsize>>,
}

impl Reply {
    /// Write it on `on`, or on a new stream, in the background.
    fn send(self, on: Option<SendStream>) {
        tokio::spawn(async move {
            let write = async {
                let mut s = match on {
                    Some(s) => s,
                    None => self.conn.open_uni().await.ok()?.await.ok()?,
                };
                s.write_all(self.text.as_bytes()).await.ok()?;
                s.finish().await.ok()
            };
            let written = tokio::time::timeout(STREAM_TIMEOUT, write).await;
            if let Some(q) = &self.queued {
                q.fetch_sub(self.text.len(), Ordering::Relaxed);
            }
            if written.is_err() {
                self.conn.close(u32::from(Code::Policy.number()).into(), b"too slow: a message wasn't taken");
            }
        });
    }
}

/// A session as one socket of its actor: datagrams and streams in
/// (checked, then to the actor), text, datagrams and closes out.
async fn serve(conn: Connection, joined: Joined, query: Json, cfg: ActorConfig) {
    let Joined { id, ip, tx: actor, lag } = joined;
    let (out_tx, mut out_rx) = crate::actors::outbox(lag, id);
    let queued = Arc::new(AtomicUsize::new(0));
    // A session closes at once, whatever is still on its way.
    let sock = Sock { tx: out_tx, queued: queued.clone(), ip, told: watch::channel(None).0 };
    if actor.send(Ev::Open { id, sock, query, transport: "webtransport" }).is_err() {
        conn.close(0u32.into(), b"gone");
        return;
    }
    let max = cfg.limits.message_bytes;
    let mut rate = Rate::new(&cfg.limits, now_ms());
    // Streams are read on tasks of their own, so a slow one holds up nothing.
    let (streams_tx, mut streams) = mpsc::unbounded_channel::<(SendStream, Result<String, (String, usize)>)>();
    // The stream of the last message, which the next text answers on.
    let mut answer: Option<SendStream> = None;
    let inbox = Inbox::new(max);
    let mut held: Option<Held> = None;
    let error = |on: SendStream, why: &str| Reply { conn: conn.clone(), text: error_frame(why).into(), queued: None }.send(Some(on));
    let code = loop {
        tokio::select! {
            d = conn.receive_datagram() => match d {
                Ok(d) => {
                    let Ok(text) = std::str::from_utf8(&d) else { continue };
                    match check_frame(&cfg, &mut rate, now_ms(), text) {
                        // One that finds the actor behind is lost, as datagrams may be.
                        Frame::Pass(data) => {
                            if let Some(room) = inbox.try_room(text.len()) {
                                let _ = actor.send(Ev::Message { id, text: text.to_string(), data, datagram: true, room });
                            }
                        }
                        // A datagram has nobody to tell why.
                        Frame::Refuse(_) => {}
                        Frame::Close(c, why) => {
                            conn.close(u32::from(c.number()).into(), why.as_bytes());
                            break c;
                        }
                    }
                }
                Err(e) => break code_of(&e),
            },
            s = conn.accept_bi() => match s {
                Ok((send, recv)) => {
                    let tx = streams_tx.clone();
                    tokio::spawn(async move {
                        let _ = tx.send((send, read_stream(recv, max + 1024).await));
                    });
                }
                Err(e) => break code_of(&e),
            },
            room = inbox.room(held.as_ref().map_or(0, |h| h.0.len())), if held.is_some() => {
                if let (Some(room), Some((text, data))) = (room, held.take()) {
                    let _ = actor.send(Ev::Message { id, text, data, datagram: false, room });
                }
            }
            Some((send, text)) = streams.recv(), if held.is_none() => {
                let (frame, text) = match text {
                    Ok(t) => (check_frame(&cfg, &mut rate, now_ms(), &t), t),
                    // What came of a message that isn't one counts too.
                    Err((_, n)) if !rate.take(&cfg.limits, now_ms(), n) => (Frame::Close(Code::Policy, "too many messages".into()), String::new()),
                    Err((e, _)) => (Frame::Refuse(e), String::new()),
                };
                match frame {
                    Frame::Pass(data) => {
                        answer = Some(send);
                        held = Some((text, data));
                    }
                    Frame::Refuse(e) => error(send, &e),
                    Frame::Close(c, why) => {
                        error(send, &why);
                        tokio::time::sleep(Duration::from_millis(50)).await;
                        conn.close(u32::from(c.number()).into(), why.as_bytes());
                        break c;
                    }
                }
            }
            o = out_rx.recv() => match o {
                Some(Out::Text(text)) => Reply { conn: conn.clone(), text, queued: Some(queued.clone()) }.send(answer.take()),
                Some(Out::Datagram(t)) => {
                    queued.fetch_sub(t.len(), Ordering::Relaxed);
                    if conn.max_datagram_size().is_some_and(|m| t.len() <= m) {
                        let _ = conn.send_datagram(t.as_bytes());
                    }
                }
                Some(Out::Close(c, why)) => {
                    // Let an answer still on its way go first.
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    conn.close(u32::from(c.number()).into(), why.as_bytes());
                    break c;
                }
                None => break Code::Normal,
            },
        }
    };
    let _ = actor.send(Ev::Close { id, code });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connections_that_are_not_sessions_yet_are_few() {
        let joining = Joining::default();
        let ip = |n: usize| IpAddr::from([10, 0, (n >> 8) as u8, n as u8]);
        let mut one: Vec<_> = (0..JOINING_PER_IP).map(|_| joining.place(ip(0)).unwrap()).collect();
        assert!(joining.place(ip(0)).is_none(), "an address has had its share");
        let others: Vec<_> = (JOINING_PER_IP..JOINING).map(|n| joining.place(ip(n)).unwrap()).collect();
        assert!(joining.place(ip(9999)).is_none(), "and so have all of them together");
        one.pop();
        let again = joining.place(ip(0));
        assert!(again.is_some(), "a place is free once its connection is a session or gone");
        drop((one, others, again));
        assert!(joining.0.lock().unwrap().is_empty());
    }
}
