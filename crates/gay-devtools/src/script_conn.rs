//! The connections a `gay script` keeps open (docs/scripts.md, "Sockets and streams"):
//! a WebSocket (`open-socket`), or an answer read as it comes (`open-stream`). Both are
//! asked for what came next, with `conn-next`.
//!
//!   {"conn" {"op" "socket" "url" u}}             {"ok" "status" "id"}
//!   {"conn" {"op" "stream" "url" u ..}}          {"ok" "status" "headers" "id"}
//!   {"conn" {"op" "next" "id" n "ms" m}}         {"text" t}, {"closed" true "code" c "reason" r} or nil
//!   {"conn" {"op" "send" "id" n "text" t}}       nil
//!   {"conn" {"op" "close" "id" n}}               nil

use gay_http::Pieces;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tungstenite::protocol::CloseFrame;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Error, Message, WebSocket};

type Socket = WebSocket<MaybeTlsStream<TcpStream>>;

enum Conn {
    Socket(Box<Socket>),
    Stream(Pieces),
    /// Over: what `conn-next` answered then, and answers from now on.
    Closed(Value),
}

/// By id, each with the run that opened it.
type Conns = BTreeMap<u64, (super::RunId, Arc<Mutex<Conn>>)>;
static CONNS: Mutex<Conns> = Mutex::new(BTreeMap::new());
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// How long a server may take to accept a WebSocket or a message.
const PATIENCE: Duration = Duration::from_secs(30);
/// How long a closing waits for the server's side of it.
const GOODBYE: Duration = Duration::from_secs(1);

/// Do one `conn` ask. Err stops the script; a server that refuses is an answer.
pub(super) fn perform(body: &Value) -> Result<Value, String> {
    match body.get("op").and_then(Value::as_str).unwrap_or("") {
        "socket" => {
            let url = body.get("url").and_then(Value::as_str).ok_or("open-socket: wants a ws:// or wss:// address")?;
            Ok(match dial(url) {
                Ok(s) => {
                    let id = keep(Conn::Socket(Box::new(s)))?;
                    json!({"ok": true, "status": 101, "id": id})
                }
                Err(Error::Http(r)) => json!({"ok": false, "status": r.status().as_u16(), "error": "the server refused the WebSocket"}),
                Err(e) => super::failed(e),
            })
        }
        "stream" => {
            let mut e = body.clone();
            if let Some(m) = e.as_object_mut() {
                m.remove("op");
            }
            let (req, raw) = match super::script_request("open-stream", &e)? {
                Ok((s, _)) if s.to.is_some() => return Ok(super::failed("open-stream gives the answer's text piece by piece; to keep it in a file, use fetch")),
                Ok((s, raw)) => (s.req, raw),
                Err(a) => return Ok(a),
            };
            let (mut answer, pieces) = gay_http::open_stream(&req, raw);
            if let Some(p) = pieces {
                answer["id"] = json!(keep(Conn::Stream(p))?);
            }
            Ok(gay_server_core::asks::reword(answer))
        }
        "next" => {
            let ms = body.get("ms").and_then(Value::as_f64).filter(|n| (0.0..=86_400_000.0).contains(n)).ok_or("conn-next: wants milliseconds, up to a day")?;
            let conn = find("conn-next", body)?;
            let mut conn = conn.lock().map_err(|e| e.to_string())?;
            let got = next(&mut conn, Duration::from_secs_f64(ms / 1000.0));
            if got.get("closed").is_some() {
                *conn = Conn::Closed(got.clone());
            }
            Ok(got)
        }
        "send" => {
            let text = body.get("text").and_then(Value::as_str).ok_or("conn-send: wants text (json/dump gives a map's)")?;
            let conn = find("conn-send", body)?;
            let mut conn = conn.lock().map_err(|e| e.to_string())?;
            match &mut *conn {
                Conn::Socket(s) => match s.send(Message::text(text)) {
                    // What the server said before it closed is still to be read.
                    Ok(()) | Err(Error::ConnectionClosed | Error::AlreadyClosed | Error::Io(_) | Error::Protocol(_)) => Ok(Value::Null),
                    Err(e) => Err(format!("conn-send: {e}")),
                },
                Conn::Stream(_) => Err("conn-send: a stream only answers (open-socket for a WebSocket)".into()),
                Conn::Closed(_) => Ok(Value::Null),
            }
        }
        "close" => {
            let conn = find("conn-close", body)?;
            if let (Some(id), Ok(mut all)) = (body.get("id").and_then(Value::as_u64), CONNS.lock()) {
                all.remove(&id);
            }
            let mut conn = conn.lock().map_err(|e| e.to_string())?;
            if let Conn::Socket(s) = &mut *conn
                && s.close(None).is_ok()
            {
                let until = Instant::now() + GOODBYE;
                while Instant::now() < until && next_message(s, until).get("text").is_some() {}
            }
            *conn = Conn::Closed(Value::Null);
            Ok(Value::Null)
        }
        op => Err(format!("conn: unknown op {op:?}")),
    }
}

/// Close what this run left open when the script ends.
pub(super) fn close_all() {
    if let Ok(mut all) = CONNS.lock() {
        all.retain(|_, (run, _)| *run != super::RUN.get());
    }
}

fn keep(c: Conn) -> Result<u64, String> {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    CONNS.lock().map_err(|e| e.to_string())?.insert(id, (super::RUN.get(), Arc::new(Mutex::new(c))));
    Ok(id)
}

/// Its own lock, so a wait on one connection doesn't hold the others.
fn find(ask: &str, body: &Value) -> Result<Arc<Mutex<Conn>>, String> {
    let id = body.get("id").and_then(Value::as_u64).ok_or_else(|| format!("{ask}: wants what open-socket or open-stream answered, one that is ok"))?;
    CONNS.lock().map_err(|e| e.to_string())?.get(&id).map(|(_, c)| c.clone()).ok_or_else(|| format!("{ask}: connection {id} was closed with conn-close"))
}

fn dial(url: &str) -> Result<Socket, Error> {
    use tungstenite::client::{IntoClientRequest, uri_mode};
    let request = url.into_client_request()?;
    let tls = matches!(uri_mode(request.uri())?, tungstenite::stream::Mode::Tls);
    let host = request.uri().host().unwrap_or("").trim_matches(['[', ']']).to_string();
    let port = request.uri().port_u16().unwrap_or(if tls { 443 } else { 80 });
    let mut tcp = Err(std::io::Error::other(format!("no address for {host}")));
    for addr in (host.as_str(), port).to_socket_addrs()? {
        tcp = TcpStream::connect_timeout(&addr, PATIENCE);
        if tcp.is_ok() {
            break;
        }
    }
    let tcp = tcp?;
    tcp.set_nodelay(true)?;
    tcp.set_read_timeout(Some(PATIENCE))?;
    tcp.set_write_timeout(Some(PATIENCE))?;
    match tungstenite::client_tls(request, tcp) {
        Ok((s, _)) => Ok(s),
        Err(tungstenite::HandshakeError::Failure(e)) => Err(e),
        Err(tungstenite::HandshakeError::Interrupted(_)) => Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "the server didn't answer the WebSocket request").into()),
    }
}

fn next(conn: &mut Conn, wait: Duration) -> Value {
    match conn {
        Conn::Socket(s) => next_message(s, Instant::now() + wait),
        Conn::Stream(p) => match p.next(wait) {
            Ok(Some(t)) => json!({"text": t}),
            Ok(None) => Value::Null,
            Err(why) => closed(None, &why),
        },
        Conn::Closed(how) => how.clone(),
    }
}

/// The next text (or bytes, read as text) by `until`. Pings are answered on the way.
fn next_message(s: &mut Socket, until: Instant) -> Value {
    loop {
        // A timeout of zero would mean none.
        let left = until.saturating_duration_since(Instant::now()).max(Duration::from_millis(1));
        let tcp = match s.get_ref() {
            MaybeTlsStream::Plain(t) => Some(t),
            MaybeTlsStream::Rustls(t) => Some(t.get_ref()),
            _ => None,
        };
        if let Some(Err(e)) = tcp.map(|t| t.set_read_timeout(Some(left))) {
            return closed(Some(1006), &e.to_string());
        }
        match s.read() {
            Ok(Message::Text(t)) => return json!({"text": t.as_str()}),
            Ok(Message::Binary(b)) => return json!({"text": String::from_utf8_lossy(&b)}),
            Ok(Message::Close(frame)) => {
                let _ = s.flush();
                return match frame {
                    Some(CloseFrame { code, reason }) => closed(Some(code.into()), reason.as_str()),
                    None => closed(Some(1005), ""),
                };
            }
            Ok(_) if Instant::now() < until => {}
            Ok(_) => return Value::Null,
            Err(Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => return Value::Null,
            // As a browser says it: 1006 for a connection that ended without a word.
            Err(Error::ConnectionClosed | Error::AlreadyClosed) => return closed(Some(1006), ""),
            Err(e) => return closed(Some(1006), &e.to_string()),
        }
    }
}

fn closed(code: Option<u16>, reason: &str) -> Value {
    match code {
        Some(c) => json!({"closed": true, "code": c, "reason": reason}),
        None => json!({"closed": true, "reason": reason}),
    }
}

#[cfg(test)]
#[path = "script_conn_tests.rs"]
mod tests;
