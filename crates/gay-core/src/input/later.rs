//! Key and button events that wait for a later update.
//!
//! A tap or click quicker than an update would show the game a key pressed and
//! released at once and never held, and a game that looks at `keys` alone
//! would miss it. So the release waits for the update after: that game gets
//! one update with the key down and the next with it released, as after a
//! slower tap. Several quick presses of a key land in as many updates.
//! Events after one that waits do too, so their order stays.
//!
//! The mouse's position, the wheel, `touches` and pasted text don't wait.

use super::Input;
use std::time::Duration;

/// Events that may wait. A longer backlog (nothing updates, as while paused)
/// is carried out at once.
const MOST: usize = 64;

pub(super) enum Event {
    /// A key or button goes down, at this time.
    Down(String, Duration),
    /// A mouse button goes down, for the nth click in a row, at this time.
    Click(String, u8, Duration),
    /// The OS repeats a held key; for a turn-based game (`true`) it is also a press.
    Repeat(String, bool),
    Up(String),
    /// Every key and button goes up: the focus went elsewhere.
    AllUp,
    /// Typed text.
    Text(String),
}

#[derive(Default)]
pub(super) struct Later {
    events: Vec<Event>,
    /// The next update has events that waited for it.
    pub(super) due: bool,
}

impl Input {
    /// Carry out `e` now, or keep it for the next update: when it lets go of
    /// a key whose press no update has seen, or others wait already.
    pub(super) fn event(&mut self, e: Event) {
        if self.later.events.len() >= MOST {
            self.catch_up();
        }
        let unseen = match &e {
            Event::Up(k) => self.pressed.contains(k),
            Event::AllUp => self.held.iter().any(|k| self.pressed.contains(k)),
            _ => false,
        };
        if unseen || !self.later.events.is_empty() {
            self.later.events.push(e);
        } else {
            self.carry_out(e);
        }
    }

    fn carry_out(&mut self, e: Event) {
        match e {
            Event::Down(k, at) => {
                if self.held.insert(k.clone()) {
                    self.pressed.insert(k.clone());
                    self.press_times.insert(k, at);
                }
            }
            Event::Click(b, n, at) => {
                if self.held.insert(b.clone()) {
                    self.pressed.insert(b.clone());
                    self.press_times.insert(b, at);
                    self.clicks = n;
                }
            }
            Event::Repeat(k, press) => {
                if press {
                    self.pressed.insert(k.clone());
                }
                self.repeated.insert(k);
            }
            Event::Up(k) => {
                if self.held.remove(&k) {
                    self.released.insert(k);
                }
            }
            Event::AllUp => {
                let held = std::mem::take(&mut self.held);
                self.released.extend(held);
            }
            Event::Text(t) => self.text.push_str(&t),
        }
    }

    /// Everything that waits happens now.
    fn catch_up(&mut self) {
        for e in std::mem::take(&mut self.later.events) {
            self.carry_out(e);
        }
    }

    /// After an update: what waited for the next one, up to an event that
    /// has to wait again.
    pub(super) fn next_events(&mut self) {
        let events = std::mem::take(&mut self.later.events);
        self.later.due = !events.is_empty();
        for e in events {
            self.event(e);
        }
    }

    /// Whether the player holds `key`, whatever the game has seen of it.
    pub(super) fn really_held(&self, key: &str) -> bool {
        let last = self.later.events.iter().rev().find_map(|e| match e {
            Event::Down(k, _) | Event::Click(k, ..) if k == key => Some(true),
            Event::Up(k) if k == key => Some(false),
            Event::AllUp => Some(false),
            _ => None,
        });
        last.unwrap_or_else(|| self.held.contains(key))
    }

    /// Forget what was pressed, typed and scrolled, and what waits: the next
    /// update starts with only what is held.
    pub fn forget_edges(&mut self) {
        self.catch_up();
        self.clear_edges();
    }
}
