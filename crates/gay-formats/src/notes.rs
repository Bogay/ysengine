//! The engine's own messages to whoever runs the game: a refused request, a
//! save that failed, a config key it doesn't know, a sound that can't play.
//!
//! On the desktop they go to stderr. A wasm module has no stderr, so the page
//! asks the core to keep them ([`keep`]) and takes them after each call
//! ([`take`]) for its own log (web/core-game.js). The core, the renderer and
//! the desktop engine write them with [`note!`](crate::note), in place of
//! `eprintln!`, and what isn't trouble with [`note_out!`](crate::note_out).
//!
//! Each also goes in the log a game reads as `engine://log.txt` and may send
//! with a bug report. So a message that can hold an address with a token, a
//! player's or a device's name, or another program's output stays a plain
//! `eprintln!`: it is for the terminal only.

use std::cell::{Cell, RefCell};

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
    static HUSHED: Cell<bool> = const { Cell::new(false) };
}

/// From now on this thread's messages go nowhere: a run played again in the
/// background (a take's movie) said it all the first time.
pub fn hush() {
    HUSHED.with(|h| h.set(true));
}

pub fn hushed() -> bool {
    HUSHED.with(Cell::get)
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

/// The lines the log keeps (`engine://log.txt`, system.rs), and the most
/// characters of one.
pub const LOG_LINES: usize = 2000;
pub const LOG_WIDTH: usize = 2000;

/// This process's log: every message here and every `log` effect.
static LOG: std::sync::Mutex<std::collections::VecDeque<String>> = std::sync::Mutex::new(std::collections::VecDeque::new());

/// Keep a message in the log. (The page keeps its own: web/report.js.)
pub fn record(text: &str) {
    if cfg!(target_arch = "wasm32") {
        return;
    }
    let mut log = LOG.lock().unwrap_or_else(|e| e.into_inner());
    for line in text.lines() {
        if log.len() >= LOG_LINES {
            log.pop_front();
        }
        // The home folder goes before the cut, which could leave half its name.
        log.push_back(hide_home(line).chars().take(LOG_WIDTH).collect());
    }
}

/// The log as text, oldest line first, the player's home folder as `~`.
pub fn log_text() -> String {
    LOG.lock().unwrap_or_else(|e| e.into_inner()).iter().flat_map(|l| [l.as_str(), "\n"]).collect()
}

/// `text` with the player's home folder written `~`.
pub fn hide_home(text: &str) -> String {
    static HOME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    without_home(text, HOME.get_or_init(|| std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_default()))
}

/// `text` with the folder `home` written `~`, as it is, with `/` and as an
/// escaped string has it (`C:\\Users`). A longer name that starts the same
/// (`/home/ann2` for `/home/ann`) stays.
fn without_home(text: &str, home: &str) -> String {
    let home = home.trim_end_matches(['/', '\\']);
    let mut out = text.to_string();
    if home.is_empty() {
        return out;
    }
    for h in [home.replace('\\', "\\\\"), home.to_string(), home.replace('\\', "/")] {
        let mut at = 0;
        while let Some(i) = out.get(at..).and_then(|t| t.find(&h)).map(|i| at + i) {
            let end = i + h.len();
            if out.get(end..).is_some_and(|t| t.starts_with(|c: char| c.is_alphanumeric() || c == '_' || c == '-')) {
                at = end;
            } else {
                out.replace_range(i..end, "~");
                at = i + 1;
            }
        }
    }
    out
}

/// One message ([`note!`](crate::note) formats it).
pub fn say(line: String) {
    if hushed() {
        return;
    }
    record(&line);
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

/// One message for stdout ([`note_out!`](crate::note_out) formats it).
pub fn say_out(line: String) {
    if hushed() {
        return;
    }
    record(&line);
    println!("{line}");
}

/// `println!` for the desktop engine's news (a reload, a player who dropped
/// out): to stdout and the log.
#[macro_export]
macro_rules! note_out {
    ($($arg:tt)*) => {
        $crate::notes::say_out(format!($($arg)*))
    };
}

/// `eprintln!` for the engine: to stderr, or kept for the page ([`keep`]), and the log.
#[macro_export]
macro_rules! note {
    ($($arg:tt)*) => {
        $crate::notes::say(format!($($arg)*))
    };
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_hushed_thread_says_nothing() {
        std::thread::spawn(|| {
            super::keep();
            super::hush();
            crate::note!("hushed line");
            crate::note_out!("hushed line");
            assert!(super::take().is_empty() && !super::log_text().contains("hushed line"));
        })
        .join()
        .unwrap();
    }

    #[test]
    fn the_log_keeps_the_last_lines_without_the_home_folder() {
        for i in 0..super::LOG_LINES + 5 {
            super::record(&format!("log test {i}"));
        }
        super::record(&format!("two\nlines {}", "x".repeat(super::LOG_WIDTH * 2)));
        let text = super::log_text();
        assert!(text.lines().count() <= super::LOG_LINES);
        assert!(text.contains("\ntwo\nlines x") && !text.contains("log test 0\n"));
        assert!(text.lines().all(|l| l.chars().count() <= super::LOG_WIDTH));
        let hide = |t: &str, home: &str| super::without_home(t, home);
        assert_eq!(hide("saved /home/ann/g/a.png", "/home/ann/"), "saved ~/g/a.png");
        assert_eq!(hide(r"C:\Users\ann\g C:/Users/ann/g C:\\Users\\ann", r"C:\Users\ann"), r"~\g ~/g ~");
        assert_eq!(hide("/home/ann2/a /home/ann: /home/ann", "/home/ann"), "/home/ann2/a ~: ~");
        assert_eq!((hide("a/b", "/"), hide("a/b", "")), ("a/b".into(), "a/b".into()));
    }

    #[test]
    fn both_kinds_of_message_are_in_the_log() {
        crate::note!("trouble {}", 7);
        crate::note_out!("news {}", 7);
        let text = super::log_text();
        assert!(text.contains("trouble 7\n") && text.contains("news 7\n"), "{text}");
    }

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
