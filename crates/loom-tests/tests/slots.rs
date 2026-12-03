//! The relay's connection count (src/slots.rs): the accept loop takes a
//! slot per connection while connection threads drop theirs. In every
//! interleaving loom tries, the limits hold, a refusal is only ever given
//! when the limit was really reached, and once every slot is dropped the
//! count is back to zero with no address left over.

use gay_loom_tests::slots::{Open, Slot};
use std::net::{IpAddr, Ipv4Addr};

#[cfg(loom)]
use loom::{sync::Arc, sync::Mutex, thread};
#[cfg(not(loom))]
use std::{sync::Arc, sync::Mutex, thread};

fn model(f: impl Fn() + Sync + Send + 'static) {
    #[cfg(loom)]
    loom::model(f);
    #[cfg(not(loom))]
    f();
}

const A: IpAddr = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1));
const B: IpAddr = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 2));

#[test]
fn slots_taken_while_others_drop_keep_the_count() {
    model(|| {
        let open = Arc::new(Mutex::new(Open::default()));
        // Two connections already open, from A and B (limit 2 in all, 1 per
        // address): their threads end while the accept loop takes more.
        let a = Slot::take(&open, A, 2, 1).unwrap();
        let b = Slot::take(&open, B, 2, 1).unwrap();
        assert!(Slot::take(&open, A, 2, 1).is_err());
        let ta = thread::spawn(move || drop(a));
        let tb = thread::spawn(move || drop(b));
        // The accept loop: a new connection from A, then one from B.
        let mut held = Vec::new();
        for ip in [A, B] {
            let before = {
                let o = open.lock().unwrap();
                (o.all, o.by_ip.get(&ip).copied().unwrap_or(0))
            };
            match Slot::take(&open, ip, 2, 1) {
                Ok(s) => held.push(s),
                // Refused only if it was full when it looked (nothing else
                // takes slots, so the count can only have gone down since).
                Err(_) => assert!(before.0 >= 2 || before.1 >= 1, "refused with {before:?}"),
            }
            let o = open.lock().unwrap();
            assert!(
                o.all <= 2 && o.by_ip.values().all(|&n| n <= 1),
                "over a limit: {} {:?}",
                o.all,
                o.by_ip
            );
            assert_eq!(o.all, o.by_ip.values().sum::<usize>());
        }
        ta.join().unwrap();
        tb.join().unwrap();
        drop(held);
        let o = open.lock().unwrap();
        assert_eq!(o.all, 0);
        assert!(o.by_ip.is_empty());
    });
}

#[test]
fn slots_dropped_on_many_threads_at_once_all_come_back() {
    model(|| {
        let open = Arc::new(Mutex::new(Open::default()));
        let slots: Vec<Slot> = [A, A, B]
            .into_iter()
            .map(|ip| Slot::take(&open, ip, 0, 0).unwrap())
            .collect();
        let threads: Vec<_> = slots
            .into_iter()
            .map(|s| thread::spawn(move || drop(s)))
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        let o = open.lock().unwrap();
        assert_eq!(o.all, 0);
        assert!(o.by_ip.is_empty());
    });
}
