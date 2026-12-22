//! The core's own messages to whoever runs the game: a refused request, a
//! save that failed, a config key it doesn't know.
//!
//! On the desktop they go to stderr. A wasm module has no stderr, so the page
//! asks the core to keep them ([`keep`]) and takes them after each call
//! ([`take`]) for its own log (web/core-game.js). The core writes them with
//! [`note!`](crate::note), in place of `eprintln!`.

use std::cell::RefCell;

/// The most lines kept between two [`take`]s: a game that floods its log
/// loses the oldest, and the first line kept then says how many.
pub const MOST: usize = 500;

#[derive(Default)]
struct Kept {
    lines: std::collections::VecDeque<String>,
    dropped: usize,
}

thread_local! {
    /// None: messages go to stderr.
    static KEPT: RefCell<Option<Kept>> = const { RefCell::new(None) };
}

/// From now on this thread's messages are kept for [`take`], not printed.
pub fn keep() {
    KEPT.with(|k| {
        k.borrow_mut().get_or_insert_with(Kept::default);
    });
}

/// The messages kept since the last call, oldest first.
pub fn take() -> Vec<String> {
    KEPT.with(|k| {
        let mut k = k.borrow_mut();
        let Some(kept) = k.as_mut() else { return Vec::new() };
        let mut out: Vec<String> = Vec::with_capacity(kept.lines.len() + 1);
        if kept.dropped > 0 {
            out.push(format!("({} earlier messages dropped)", std::mem::take(&mut kept.dropped)));
        }
        out.extend(kept.lines.drain(..));
        out
    })
}

/// One message ([`note!`](crate::note) formats it).
pub fn say(line: String) {
    let line = KEPT.with(|k| match k.borrow_mut().as_mut() {
        Some(kept) => {
            if kept.lines.len() >= MOST {
                kept.lines.pop_front();
                kept.dropped += 1;
            }
            kept.lines.push_back(line);
            None
        }
        None => Some(line),
    });
    if let Some(line) = line {
        eprintln!("{line}");
    }
}

/// `eprintln!` for the core: to stderr, or kept for the page ([`keep`]).
#[macro_export]
macro_rules! note {
    ($($arg:tt)*) => {
        $crate::notes::say(format!($($arg)*))
    };
}

#[cfg(test)]
mod tests {
    #[test]
    fn kept_messages_come_out_in_order_and_the_oldest_go_first() {
        // A thread of its own: the others' messages stay on stderr.
        std::thread::spawn(|| {
            assert!(super::take().is_empty());
            super::keep();
            crate::note!("a {}", 1);
            crate::note!("b");
            assert_eq!(super::take(), ["a 1", "b"]);
            assert!(super::take().is_empty());
            for i in 0..super::MOST + 2 {
                crate::note!("{i}");
            }
            let got = super::take();
            assert_eq!(got.len(), super::MOST + 1);
            assert_eq!(got[0], "(2 earlier messages dropped)");
            assert_eq!(got[1], "2");
        })
        .join()
        .unwrap();
    }
}
