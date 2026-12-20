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

use crate::actors::{Ev, Joined, Out, Refused, Registry, Sock};
use gay_server_core::actors::{check_frame, error_frame, CloseCode as Code, Frame, Rate};
use gay_server_core::config::ActorConfig;
use serde_json::{json, Value as Json};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc;
use wtransport::endpoint::endpoint_side::Server;
use wtransport::endpoint::IncomingSession;
use wtransport::error::ConnectionError;
use wtransport::{Connection, Endpoint, Identity, SendStream, ServerConfig};

/// A self-signed certificate lasts 14 days (the most browsers take with
/// `serverCertificateHashes`); a new one is made this often.
const RENEW_EVERY: Duration = Duration::from_secs(12 * 24 * 3600);
/// How long a client may take to send one stream's message.
const STREAM_TIMEOUT: Duration = Duration::from_secs(10);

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
    Ok(builder
        .with_identity(identity)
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
        loop {
            tokio::select! {
                incoming = endpoint.accept() => {
                    let join = join.clone();
                    tokio::spawn(async move {
                        if let Err(e) = session(incoming, join).await {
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

/// One session: find its actor, then serve it as a socket.
async fn session(incoming: IncomingSession, join: Join) -> Result<(), String> {
    let request = incoming.await.map_err(|e| e.to_string())?;
    let (path, query) = request.path().split_once('?').unwrap_or((request.path(), ""));
    let (path, query) = (path.to_string(), query.to_string());
    let ip = request.remote_address().ip().to_canonical();
    let (joined, cfg) = match join(&path, ip) {
        None => {
            request.not_found().await;
            return Ok(());
        }
        Some(Err((429, _))) => {
            request.too_many_requests().await;
            return Ok(());
        }
        Some(Err(_)) => {
            request.forbidden().await;
            return Ok(());
        }
        Some(Ok(j)) => j,
    };
    match request.accept().await {
        Ok(conn) => {
            serve(conn, joined, gay_server_core::actors::query_map(&query), cfg).await;
            Ok(())
        }
        Err(e) => {
            joined.abandon();
            Err(e.to_string())
        }
    }
}

/// The close code a session ended with, as the `close` event gives it.
fn code_of(e: &ConnectionError) -> Code {
    match e {
        ConnectionError::ApplicationClosed(c) => match c.code().into_inner() {
            0 => Code::Normal,
            n if n <= u16::MAX as u64 => Code::from_number(n as u16),
            _ => Code::Abnormal,
        },
        ConnectionError::LocallyClosed => Code::Normal,
        _ => Code::Abnormal,
    }
}

/// Read one stream to its end, at most `max` bytes.
async fn read_stream(mut recv: wtransport::RecvStream, max: usize) -> Result<String, String> {
    let mut text = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        match recv.read(&mut buf).await {
            Ok(Some(n)) => {
                text.extend_from_slice(&buf[..n]);
                if text.len() > max {
                    return Err(format!("a message over {max} bytes"));
                }
            }
            Ok(None) => break,
            Err(e) => return Err(e.to_string()),
        }
    }
    String::from_utf8(text).map_err(|_| "a message that isn't UTF-8".into())
}

/// Write `text` on a stream and finish it, in the background.
fn reply_on(mut s: SendStream, text: String) {
    tokio::spawn(async move {
        let _ = tokio::time::timeout(STREAM_TIMEOUT, async {
            let _ = s.write_all(text.as_bytes()).await;
            let _ = s.finish().await;
        })
        .await;
    });
}

/// A session as one socket of its actor: datagrams and streams in
/// (checked, then to the actor), text, datagrams and closes out.
async fn serve(conn: Connection, joined: Joined, query: Json, cfg: ActorConfig) {
    let Joined { id, ip, tx: actor, lag } = joined;
    let (out_tx, mut out_rx) = crate::actors::outbox(lag, id);
    let queued = Arc::new(AtomicUsize::new(0));
    if actor.send(Ev::Open { id, sock: Sock { tx: out_tx, queued: queued.clone(), ip }, query, transport: "webtransport" }).is_err() {
        conn.close(0u32.into(), b"gone");
        return;
    }
    let max = cfg.limits.message_bytes;
    let mut rate = Rate::new(&cfg.limits, now_ms());
    // Streams are read on tasks of their own, so a slow one holds up nothing.
    let (streams_tx, mut streams) = mpsc::unbounded_channel::<(SendStream, Result<String, String>)>();
    // The stream of the last message, which the next text answers on.
    let mut answer: Option<SendStream> = None;
    let code = loop {
        tokio::select! {
            d = conn.receive_datagram() => match d {
                Ok(d) => {
                    let Ok(text) = std::str::from_utf8(&d) else { continue };
                    match check_frame(&cfg, &mut rate, now_ms(), text) {
                        Frame::Pass(data) => {
                            let _ = actor.send(Ev::Message { id, text: text.to_string(), data, datagram: true });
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
                        let text = tokio::time::timeout(STREAM_TIMEOUT, read_stream(recv, max + 1024)).await.unwrap_or_else(|_| Err("a stream that never ended".into()));
                        let _ = tx.send((send, text));
                    });
                }
                Err(e) => break code_of(&e),
            },
            Some((send, text)) = streams.recv() => {
                let text = match text {
                    Ok(t) => t,
                    Err(e) => {
                        reply_on(send, error_frame(&e));
                        continue;
                    }
                };
                match check_frame(&cfg, &mut rate, now_ms(), &text) {
                    Frame::Pass(data) => {
                        answer = Some(send);
                        let _ = actor.send(Ev::Message { id, text, data, datagram: false });
                    }
                    Frame::Refuse(e) => reply_on(send, error_frame(&e)),
                    Frame::Close(c, why) => {
                        reply_on(send, error_frame(&why));
                        tokio::time::sleep(Duration::from_millis(50)).await;
                        conn.close(u32::from(c.number()).into(), why.as_bytes());
                        break c;
                    }
                }
            }
            o = out_rx.recv() => match o {
                Some(Out::Text(t)) => {
                    queued.fetch_sub(t.len(), Ordering::Relaxed);
                    match answer.take() {
                        Some(s) => reply_on(s, t),
                        None => {
                            let conn = conn.clone();
                            tokio::spawn(async move {
                                if let Ok(Ok(opening)) = tokio::time::timeout(STREAM_TIMEOUT, conn.open_uni()).await
                                    && let Ok(s) = opening.await
                                {
                                    reply_on(s, t);
                                }
                            });
                        }
                    }
                }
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
