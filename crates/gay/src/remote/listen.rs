//! The editor's end of a remote link: it listens for a game on another
//! device (src/remote/mod.rs) and hands each link it takes to its hosts
//! (src/host.rs), as a hosted game's process would be.

use super::{sync::Watch, web::Web, wire};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::io::{Cursor, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tungstenite::handshake::server::{ErrorResponse, Request, Response};

/// A link the listener took: requests go out on the sender, replies (None
/// when it ends) come in on the receiver.
type Link = (Sender<String>, Receiver<Option<String>>);

/// What the listening thread and the links' threads share.
#[derive(Default)]
struct Shared {
    /// A link is up (or being made): another game is turned away.
    linked: AtomicBool,
    /// Where the last link came from, and the last game turned away and why.
    from: Mutex<Option<SocketAddr>>,
    refused: Mutex<Option<String>>,
    stop: AtomicBool,
    /// This machine's Tailscale addresses that take links from its network too: none without `--address`.
    tailscale: Vec<IpAddr>,
    /// The game's browser build, for a phone (`web`).
    web: Option<Web>,
}

/// Listening for a remote game. Dropping it stops listening (the port is
/// free again when the drop returns) and ends its link.
pub(crate) struct Listener {
    port: u16,
    token: String,
    /// The address other devices are told, in place of the one on the local network.
    address: Option<String>,
    links: Receiver<Link>,
    shared: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// The game's folder here, whose changes go to a linked game (src/remote/sync.rs).
    watch: Option<Watch>,
    /// When `addresses` was last looked up, and what it was.
    addresses: Mutex<(Option<Instant>, Value)>,
}

/// How often the machine's LAN address is looked up again (it changes when it moves networks).
const ADDRESSES_EVERY: Duration = Duration::from_secs(3);

impl Listener {
    /// Listen on `port` (0: any free port) on every network the machine is
    /// on, with a new token. `dir` is the game's folder here, if it has one:
    /// its changed text files go to a linked game; with `web`, a browser on
    /// the network can play it, linked (src/remote/web.rs).
    pub(crate) fn start(port: u16, dir: Option<PathBuf>, web: bool) -> Result<Listener> {
        Listener::start_at(Ipv4Addr::UNSPECIFIED, port, dir, web, None)
    }

    /// The same with `web`, telling other devices `address` (an IPv4 address or a name of this
    /// machine) instead of the one on the local network. When that is one of Tailscale's, its
    /// machines may link too.
    pub(crate) fn start_as(address: &str, port: u16, dir: Option<PathBuf>) -> Result<Listener> {
        Listener::start_at(Ipv4Addr::UNSPECIFIED, port, dir, true, Some(address.to_string()))
    }

    /// Listen on any free port for a game on this machine only.
    pub(crate) fn start_here() -> Result<Listener> {
        Listener::start_at(Ipv4Addr::LOCALHOST, 0, None, false, None)
    }

    fn start_at(at: Ipv4Addr, port: u16, dir: Option<PathBuf>, web: bool, address: Option<String>) -> Result<Listener> {
        let tailscale = address.as_deref().map(on_tailscale).transpose()?.unwrap_or_default();
        let web = dir.clone().filter(|_| web);
        let socket = TcpListener::bind((at, port)).with_context(|| format!("game listen: port {port}"))?;
        socket.set_nonblocking(true)?;
        let port = socket.local_addr()?.port();
        let token = wire::token();
        let (to_hosts, links) = mpsc::channel();
        let shared = Arc::new(Shared { web: web.map(Web::new), tailscale, ..Default::default() });
        let (sh, tok) = (shared.clone(), token.clone());
        let thread = std::thread::Builder::new().name("remote-listen".into()).spawn(move || {
            while !sh.stop.load(Ordering::Relaxed) {
                match socket.accept() {
                    // Each handshake on its own thread, so a slow one holds up nothing.
                    Ok((stream, peer)) => {
                        let (sh, tok, to_hosts) = (sh.clone(), tok.clone(), to_hosts.clone());
                        std::thread::spawn(move || link(stream, peer, &tok, &sh, &to_hosts));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(50)),
                    Err(e) => {
                        eprintln!("[remote] listening: {e}");
                        std::thread::sleep(Duration::from_millis(200));
                    }
                }
            }
        })?;
        let watch = dir.as_deref().map(Watch::new);
        Ok(Listener { port, token, address, links, shared, thread: Some(thread), watch, addresses: Mutex::new((None, Value::Null)) })
    }

    /// What it takes to link from this machine: its port and token.
    pub(crate) fn key(&self) -> (u16, &str) {
        (self.port, &self.token)
    }

    /// The link a game made since the last look, if one did. The folder's
    /// changes from then on go to it.
    pub(crate) fn take(&mut self) -> Option<Link> {
        let link = self.links.try_recv().ok()?;
        if let Some(w) = &mut self.watch {
            w.resend();
        }
        Some(link)
    }

    /// The game's text files changed since it started listening, when one
    /// changed since the last look (or a game just linked): `{"path" "text"}`, for a `files` request.
    pub(crate) fn changed_files(&mut self) -> Option<Value> {
        self.watch.as_mut()?.poll()
    }

    /// What `input.games` says about it: `{"port" p "token" t "urls" [..]
    /// "linked" b "from" ip "refused" why}`. The first url is the one for
    /// another device; the last is this machine's own.
    pub(crate) fn status(&self) -> Value {
        let mut s = {
            // The addresses and QR code, looked up again every few seconds (the editor asks every frame).
            let mut a = self.addresses.lock().unwrap_or_else(|e| e.into_inner());
            if a.0.is_none_or(|t| t.elapsed() >= ADDRESSES_EVERY) {
                *a = (Some(Instant::now()), self.addresses());
            }
            a.1.clone()
        };
        s["linked"] = json!(self.shared.linked.load(Ordering::Relaxed));
        if let Some(a) = *self.shared.from.lock().unwrap_or_else(|e| e.into_inner()) {
            s["from"] = json!(a.ip().to_string());
        }
        if let Some(r) = &*self.shared.refused.lock().unwrap_or_else(|e| e.into_inner()) {
            s["refused"] = json!(r);
        }
        s
    }

    fn addresses(&self) -> Value {
        let host = self.address.clone().or_else(|| lan_ip().map(|ip| ip.to_string()));
        let mut urls: Vec<String> = host.iter().map(|h| self.url(h)).collect();
        urls.push(self.url("127.0.0.1"));
        let mut s = json!({"port": self.port, "token": self.token, "urls": urls});
        if self.shared.web.is_some() {
            let host = host.unwrap_or_else(|| "127.0.0.1".into());
            let play = format!("http://{host}:{}/{}/?remote={}", self.port, self.token, encode(&self.url(&host)));
            s["qr"] = json!(super::qr::rows(&play));
            s["play"] = json!(play);
        }
        s
    }

    #[cfg(test)]
    pub(super) fn takes(&self, peer: &str, at: &str) -> bool {
        may_link(peer.parse().unwrap(), Some(at.parse().unwrap()), &self.shared.tailscale)
    }

    fn url(&self, host: &str) -> String {
        format!("ws://{host}:{}/?token={}", self.port, self.token)
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        // It looks every 50 ms: then the port is free for the next listen.
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// A connection's first bytes (its request's head), then the connection:
/// what tungstenite reads when the request is a WebSocket's.
pub(super) struct Replay {
    head: Cursor<Vec<u8>>,
    pub(super) stream: TcpStream,
}

impl Read for Replay {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self.head.read(buf)? {
            0 => self.stream.read(buf),
            n => Ok(n),
        }
    }
}

impl Write for Replay {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.stream.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.stream.flush()
    }
}

/// The most bytes of a request's head.
const MAX_HEAD: usize = 16 << 10;

/// Read a request's head (up to its blank line).
fn head(stream: &mut TcpStream) -> Result<Vec<u8>> {
    let mut head = Vec::new();
    let mut buf = [0u8; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        if head.len() > MAX_HEAD {
            bail!("a request head too long");
        }
        match stream.read(&mut buf)? {
            0 => bail!("it closed before asking anything"),
            n => head.extend_from_slice(&buf[..n]),
        }
    }
    Ok(head)
}

/// May `peer`, which reached this machine at its address `at`, link? One on the local network may;
/// one of Tailscale's only at a Tailscale address that was asked for. Carriers and providers number
/// their customers from the same range, and one of those comes in at another address.
fn may_link(peer: IpAddr, at: Option<IpAddr>, tailscale: &[IpAddr]) -> bool {
    wire::lan(peer) || (wire::tailscale(peer) && at.is_some_and(|a| tailscale.contains(&a)))
}

/// Answer a connection: a page's GET (src/remote/web.rs) or a game's link.
fn link(mut stream: TcpStream, peer: SocketAddr, token: &str, sh: &Shared, to_hosts: &Sender<Link>) {
    let refuse = |why: String| {
        eprintln!("[remote] turned away {}: {why}", peer.ip());
        *sh.refused.lock().unwrap_or_else(|e| e.into_inner()) = Some(format!("{}: {why}", peer.ip()));
    };
    if !may_link(peer.ip(), stream.local_addr().ok().map(|a| a.ip()), &sh.tailscale) {
        let hint = if wire::tailscale(peer.ip()) { " (over Tailscale, start with `gay mcp --listen --address` and this machine's address from `tailscale ip -4`)" } else { "" };
        return refuse(format!("not on the local network{hint}"));
    }
    // A device that connects and says nothing gives up its thread; a slow network is given time.
    if let Err(e) = stream.set_nonblocking(false).and_then(|()| stream.set_read_timeout(Some(Duration::from_secs(20)))) {
        return refuse(e.to_string());
    }
    // A browser may open a connection and close it unused: no news.
    let Ok(head) = head(&mut stream) else { return };
    let text = String::from_utf8_lossy(&head);
    let upgrade = text.lines().any(|l| l.to_ascii_lowercase().starts_with("upgrade:") && l.to_ascii_lowercase().contains("websocket"));
    if !upgrade {
        let target = text.lines().next().and_then(|l| l.strip_prefix("GET ")).and_then(|l| l.split(' ').next());
        match (&sh.web, target) {
            (Some(web), Some(t)) => {
                let gzip = text.lines().map(str::to_ascii_lowercase).any(|l| l.starts_with("accept-encoding:") && l.contains("gzip"));
                web.answer(&mut stream, t, token, gzip);
            }
            _ => {
                let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            }
        }
        return;
    }
    let ws = match accept(Replay { head: Cursor::new(head), stream }, token, sh) {
        Ok(ws) => ws,
        Err(why) => return refuse(why),
    };
    *sh.from.lock().unwrap_or_else(|e| e.into_inner()) = Some(peer);
    let (requests, outgoing) = mpsc::channel::<String>();
    let (incoming, replies) = mpsc::channel();
    // The listener is gone (its host closed) unless the hosts take it.
    if !sh.stop.load(Ordering::Relaxed) && to_hosts.send((requests, replies)).is_ok() {
        wire::pump(ws, &outgoing, Some, |m| incoming.send(m).is_ok());
    }
    sh.linked.store(false, Ordering::Relaxed);
}

/// Take a game's link: with the token, while no other game is linked
/// (`linked` is set when it is taken). The WebSocket comes back with its
/// read timeout set for `wire::pump`.
#[allow(clippy::result_large_err, reason = "the error is tungstenite's callback type")]
fn accept(stream: Replay, token: &str, sh: &Shared) -> Result<tungstenite::WebSocket<Replay>, String> {
    let why = std::cell::Cell::new(None);
    let took = std::cell::Cell::new(false);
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
        if sh.linked.swap(true, Ordering::Relaxed) {
            why.set(Some("another game is linked"));
            return Err(refuse(409, "another game is linked to this editor"));
        }
        took.set(true);
        Ok(res)
    };
    let taken = tungstenite::accept_hdr(stream, check).map_err(|e| why.get().map_or_else(|| format!("no WebSocket handshake ({e})"), str::to_string));
    let ws = taken.and_then(|ws| ws.get_ref().stream.set_read_timeout(Some(wire::TICK)).map(|()| ws).map_err(|e| e.to_string()));
    if ws.is_err() && took.get() {
        sh.linked.store(false, Ordering::Relaxed);
    }
    ws
}

/// `text` for a query's value: what is not a letter, digit or `-._~` as %XX.
fn encode(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Check an address to tell other devices, an IPv4 address or a machine's name, and give those
/// of its addresses that are Tailscale's.
fn on_tailscale(address: &str) -> Result<Vec<IpAddr>> {
    if address.is_empty() || !address.bytes().all(|b| b.is_ascii_alphanumeric() || b"-.".contains(&b)) {
        bail!("an address is this machine's IPv4 address or name, without a port, not {address:?}");
    }
    let found = (address, 0).to_socket_addrs().with_context(|| format!("finding the address {address}"))?;
    Ok(found.map(|a| a.ip()).filter(|ip| wire::tailscale(*ip)).collect())
}

/// This machine's address on its local network (the one it would reach the
/// network through), if it has one. No packet is sent.
fn lan_ip() -> Option<std::net::IpAddr> {
    let s = UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    s.connect(("192.168.0.1", 9)).ok()?;
    Some(s.local_addr().ok()?.ip()).filter(|ip| wire::lan(*ip) && !ip.is_loopback())
}
