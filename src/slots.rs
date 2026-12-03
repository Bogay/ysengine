//! The relay's count of open connections, in all and by IP address
//! (`serve --max-connections`, `--max-per-ip`). The accept loop takes a
//! `Slot` for each connection and the connection's own thread drops it.
//!
//! Its own file so `crates/loom-tests` can include it with `#[path]` and
//! check it under loom, with loom's `Arc` and `Mutex` (see that crate).

#[cfg(loom)]
use loom::sync::{Arc, Mutex};
use std::collections::HashMap;
use std::net::IpAddr;
#[cfg(not(loom))]
use std::sync::{Arc, Mutex};

/// The open connections. A `Slot` holds one place and gives it back when
/// it is dropped.
#[derive(Default)]
pub struct Open {
    pub all: usize,
    pub by_ip: HashMap<IpAddr, usize>,
}

pub struct Slot {
    open: Arc<Mutex<Open>>,
    ip: IpAddr,
}

impl Slot {
    /// Take a place for a connection from `ip`, or say why there is none
    /// (as the HTTP status line and body to answer with). A limit of 0 is
    /// no limit.
    pub fn take(
        open: &Arc<Mutex<Open>>,
        ip: IpAddr,
        connections: usize,
        per_ip: usize,
    ) -> Result<Slot, &'static str> {
        let mut o = open.lock().unwrap();
        if connections > 0 && o.all >= connections {
            return Err(
                "503 Service Unavailable\r\nConnection: close\r\n\r\nthe relay has too many connections; try again later",
            );
        }
        let mine = o.by_ip.get(&ip).copied().unwrap_or(0);
        if per_ip > 0 && mine >= per_ip {
            return Err(
                "429 Too Many Requests\r\nConnection: close\r\n\r\nthe relay has too many connections from your address",
            );
        }
        o.all += 1;
        *o.by_ip.entry(ip).or_default() += 1;
        Ok(Slot {
            open: open.clone(),
            ip,
        })
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut o = self.open.lock().unwrap();
        o.all -= 1;
        if let Some(n) = o.by_ip.get_mut(&self.ip) {
            *n -= 1;
            if *n == 0 {
                o.by_ip.remove(&self.ip);
            }
        }
    }
}
