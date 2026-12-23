//! What both ends of a remote link share: the token, the local-network
//! check and the thread that moves messages between a WebSocket and the
//! engine's channels.

use std::io::{ErrorKind, Read, Write};
use std::net::IpAddr;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};
use tungstenite::{Message, WebSocket};

/// How long a link's thread waits for a message before it looks for
/// messages to send.
pub(super) const TICK: Duration = Duration::from_millis(10);

/// A new token: 12 letters and digits (60 bits), easy to type on a device
/// with no camera, from an alphabet with no 0/O or 1/l/I.
pub(super) fn token() -> String {
    const ABC: &[u8] = b"abcdefghijkmnpqrstuvwxyz23456789";
    let mut bytes = [0u8; 12];
    getrandom::fill(&mut bytes).expect("the system's random numbers");
    bytes.iter().map(|b| ABC[(*b as usize) % ABC.len()] as char).collect()
}

/// The `token=` of a request's query, if it has one.
pub(super) fn token_of(query: Option<&str>) -> Option<&str> {
    query?.split('&').find_map(|kv| kv.strip_prefix("token="))
}

/// Whether two tokens are the same, taking as long whatever the first
/// difference is.
pub(super) fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// Is `ip` on this machine or the local network (a private, link-local or
/// unique-local address)? Only such addresses may link to the editor.
pub(super) fn lan(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return lan(IpAddr::V4(v4));
            }
            let first = v6.segments()[0];
            v6.is_loopback() || (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
        }
    }
}

/// Is `ip` one that Tailscale gives a machine (100.64.0.0/10)? Its IPv6 ones are unique-local.
pub(super) fn tailscale(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.octets()[0] == 100 && v4.octets()[1] & 0xc0 == 64,
        IpAddr::V6(v6) => v6.to_ipv4_mapped().is_some_and(|v4| tailscale(IpAddr::V4(v4))),
    }
}

fn would_block(e: &tungstenite::Error) -> bool {
    matches!(e, tungstenite::Error::Io(io) if matches!(io.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut))
}

/// How often each end pings the other, so a link that went quiet (a machine
/// asleep, Wi-Fi gone) is noticed.
const PING_EVERY: Duration = Duration::from_secs(2);

/// A link that brought nothing (not even a pong) for this long has ended.
pub(super) const SILENT: Duration = Duration::from_secs(8);

/// Move messages until the link ends: text from `ws` goes to `incoming`
/// (which says false when nobody listens any more), and what `outgoing` brings
/// goes out when `keep` lets it (a reply for an older link doesn't). When
/// either end goes, or the other side is silent for `SILENT`, `incoming`
/// gets None. The socket must have a read timeout (`TICK`), so the thread
/// looks at `outgoing` between reads.
pub(super) fn pump<S: Read + Write, T>(
    mut ws: WebSocket<S>,
    outgoing: &Receiver<T>,
    keep: impl Fn(T) -> Option<String>,
    incoming: impl Fn(Option<String>) -> bool,
) {
    let (mut heard, mut pinged) = (Instant::now(), Instant::now());
    'link: loop {
        match ws.read() {
            Ok(msg) => {
                heard = Instant::now();
                match msg {
                    Message::Text(t) => {
                        if !incoming(Some(t.as_str().to_string())) {
                            let _ = ws.close(None);
                            let _ = ws.flush();
                            return;
                        }
                    }
                    Message::Close(_) => break,
                    _ => {}
                }
            }
            Err(e) if would_block(&e) => {}
            Err(_) => break,
        }
        if heard.elapsed() >= SILENT {
            break;
        }
        if pinged.elapsed() >= PING_EVERY {
            pinged = Instant::now();
            if ws.send(Message::Ping(Default::default())).is_err() {
                break;
            }
        }
        loop {
            match outgoing.try_recv() {
                Ok(item) => {
                    if let Some(line) = keep(item)
                        && ws.send(Message::text(line)).is_err()
                    {
                        break 'link;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    let _ = ws.close(None);
                    let _ = ws.flush();
                    break 'link;
                }
            }
        }
        // Pongs to the other side's pings go out with this.
        if matches!(ws.flush(), Err(ref e) if !would_block(e)) {
            break;
        }
    }
    incoming(None);
}
