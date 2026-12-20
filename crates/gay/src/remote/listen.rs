//! The editor's end of a remote link: it listens for a game on another
//! device (src/remote/mod.rs) and hands each link it takes to its hosts
//! (src/host.rs), as a hosted game's process would be.

use super::wire;
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tungstenite::handshake::server::{ErrorResponse, Request, Response};

/// A link the listener took: requests go out on the sender, replies (None
/// when it ends) come in on the receiver.
type Link = (Sender<String>, Receiver<Option<String>>);

/// Listening for a remote game. Dropping it stops listening and ends its link.
pub(crate) struct Listener {
    port: u16,
    token: String,
    links: Receiver<Link>,
    /// A link is up: another game is turned away.
    linked: Arc<AtomicBool>,
    /// Where the last link came from, and the last game turned away and why.
    from: Arc<Mutex<Option<SocketAddr>>>,
    refused: Arc<Mutex<Option<String>>>,
    stop: Arc<AtomicBool>,
}

impl Listener {
    /// Listen on `port` (0: any free port) on every network the machine is on.
    pub(crate) fn start(port: u16) -> Result<Listener> {
        let socket = TcpListener::bind(("0.0.0.0", port)).with_context(|| format!("game listen: port {port}"))?;
        socket.set_nonblocking(true)?;
        let port = socket.local_addr()?.port();
        let token = wire::token();
        let (to_hosts, links) = mpsc::channel();
        let (linked, from, refused, stop) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(None)), Arc::new(Mutex::new(None)), Arc::new(AtomicBool::new(false)));
        let l = Listener { port, token: token.clone(), links, linked: linked.clone(), from: from.clone(), refused: refused.clone(), stop: stop.clone() };
        std::thread::Builder::new().name("remote-listen".into()).spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                match socket.accept() {
                    Ok((stream, peer)) => match accept(stream, peer, &token, &linked) {
                        Ok(ws) => {
                            linked.store(true, Ordering::Relaxed);
                            *from.lock().unwrap_or_else(|e| e.into_inner()) = Some(peer);
                            let (requests, outgoing) = mpsc::channel::<String>();
                            let (incoming, replies) = mpsc::channel();
                            if to_hosts.send((requests, replies)).is_err() {
                                break;
                            }
                            let linked = linked.clone();
                            std::thread::spawn(move || {
                                wire::pump(ws, &outgoing, &incoming);
                                linked.store(false, Ordering::Relaxed);
                            });
                        }
                        Err(why) => {
                            eprintln!("[remote] turned away {}: {why}", peer.ip());
                            *refused.lock().unwrap_or_else(|e| e.into_inner()) = Some(format!("{}: {why}", peer.ip()));
                        }
                    },
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(50)),
                    Err(e) => {
                        eprintln!("[remote] listening: {e}");
                        std::thread::sleep(Duration::from_millis(200));
                    }
                }
            }
        })?;
        Ok(l)
    }

    /// The link a game made since the last look, if one did.
    pub(crate) fn take(&mut self) -> Option<Link> {
        self.links.try_recv().ok()
    }

    /// What `input.games` says about it: `{"port" p "token" t "urls" [..]
    /// "linked" b "from" ip "refused" why}`. The first url is the one for
    /// another device; the last is this machine's own.
    pub(crate) fn status(&self) -> Value {
        let mut urls: Vec<String> = lan_ip().into_iter().map(|ip| self.url(&ip.to_string())).collect();
        urls.push(self.url("127.0.0.1"));
        let mut s = json!({"port": self.port, "token": self.token, "urls": urls, "linked": self.linked.load(Ordering::Relaxed)});
        if let Some(a) = *self.from.lock().unwrap_or_else(|e| e.into_inner()) {
            s["from"] = json!(a.ip().to_string());
        }
        if let Some(r) = &*self.refused.lock().unwrap_or_else(|e| e.into_inner()) {
            s["refused"] = json!(r);
        }
        s
    }

    fn url(&self, host: &str) -> String {
        format!("ws://{host}:{}/?token={}", self.port, self.token)
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Take a game's link: from the local network, with the token, while no
/// other game is linked. The WebSocket comes back with its read timeout set
/// for `wire::pump`.
#[allow(clippy::result_large_err)] // the error is tungstenite's callback type
fn accept(stream: TcpStream, peer: SocketAddr, token: &str, linked: &AtomicBool) -> Result<tungstenite::WebSocket<TcpStream>, String> {
    if !wire::lan(peer.ip()) {
        return Err("not on the local network".into());
    }
    stream.set_nonblocking(false).map_err(|e| e.to_string())?;
    // A device that connects and says nothing can't hold the listener up.
    stream.set_read_timeout(Some(Duration::from_secs(5))).map_err(|e| e.to_string())?;
    let why = std::cell::Cell::new(None);
    let check = |req: &Request, res: Response| -> Result<Response, ErrorResponse> {
        let refuse = |code: u16, text: &str| {
            let mut r = ErrorResponse::new(Some(text.to_string()));
            *r.status_mut() = tungstenite::http::StatusCode::from_u16(code).unwrap_or_default();
            r
        };
        if !wire::token_of(req.uri().query()).is_some_and(|t| wire::same(t, token)) {
            why.set(Some("a wrong or old token"));
            return Err(refuse(403, "a wrong or old token: use the address the editor shows now"));
        }
        if linked.load(Ordering::Relaxed) {
            why.set(Some("another game is linked"));
            return Err(refuse(409, "another game is linked to this editor"));
        }
        Ok(res)
    };
    let ws = tungstenite::accept_hdr(stream, check).map_err(|e| why.get().map_or_else(|| format!("no WebSocket handshake ({e})"), str::to_string))?;
    ws.get_ref().set_read_timeout(Some(wire::TICK)).map_err(|e| e.to_string())?;
    Ok(ws)
}

/// This machine's address on its local network (the one it would reach the
/// network through), if it has one. No packet is sent.
fn lan_ip() -> Option<std::net::IpAddr> {
    let s = UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    s.connect(("192.168.0.1", 9)).ok()?;
    Some(s.local_addr().ok()?.ip()).filter(|ip| wire::lan(*ip) && !ip.is_loopback())
}
