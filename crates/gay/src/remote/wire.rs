//! What both ends of a remote link share: the token, the local-network
//! check and the thread that moves messages between a WebSocket and the
//! engine's channels.

use std::io::{ErrorKind, Read, Write};
use std::net::IpAddr;
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::time::Duration;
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

fn would_block(e: &tungstenite::Error) -> bool {
    matches!(e, tungstenite::Error::Io(io) if matches!(io.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut))
}

/// Move messages until the link ends: text from `ws` goes to `incoming`,
/// lines from `outgoing` go out. When either end goes, `incoming` gets
/// None. The socket must have a read timeout (`TICK`), so the thread looks
/// at `outgoing` between reads.
pub(super) fn pump<S: Read + Write>(mut ws: WebSocket<S>, outgoing: &Receiver<String>, incoming: &Sender<Option<String>>) {
    'link: loop {
        match ws.read() {
            Ok(Message::Text(t)) => {
                if incoming.send(Some(t.as_str().to_string())).is_err() {
                    let _ = ws.close(None);
                    let _ = ws.flush();
                    break;
                }
            }
            Ok(Message::Close(_)) => break,
            Ok(_) => {}
            Err(e) if would_block(&e) => {}
            Err(_) => break,
        }
        loop {
            match outgoing.try_recv() {
                Ok(line) => {
                    if ws.send(Message::text(line)).is_err() {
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
    }
    let _ = incoming.send(None);
}
