//! Remote debugging (#906): a game running on another device (a Steam Deck,
//! a second PC) links to the editor, and the editor's debugger, profiler,
//! live state and log work on it as they do on a hosted game (src/host.rs).
//!
//! The game dials out: the editor listens (a `{"game" "listen" "id" id}`
//! effect, docs/prelude/host.md) and the device runs `gay run <game>
//! --remote ws://PC:PORT/?token=TOKEN` with the address the editor shows. The
//! editor takes links only from the local network (`wire::lan`) and only
//! with the token it made when it started listening, one game at a time.
//!
//! The link is one WebSocket. The editor sends requests, one JSON object a
//! text message, and the game answers each with one reply, in order, as a
//! hosted game's process does on its stdin and stdout:
//!
//!   {"op" "poll"}                      just the reply
//!   {"op" "pause"} {"op" "play"}       stop updating, go on
//!   {"op" "step" "ticks" n}            n updates, then held
//!   {"op" "step" "ticks" n "input" i}  the same on a sent input: the first update gets i,
//!                                      the rest hold its keys and mouse down
//!   {"op" "step" "inputs" [i ..]}      one update on each input (a recording's lines)
//!   {"op" "shot" "width" w}            its picture now, at most w pixels wide (640)
//!   {"op" "state"|"set-state"|"eval"|"debug"|"profile" ...}
//!                                      as for a hosted game (src/host/ops.rs)
//!   {"op" "scene-edit" "edit" e}       e goes to its next update's input.scene-edit
//!   {"op" "close"}                     the editor is done (no reply); the game plays on
//!
//! Every reply has `tick`, `rate`, `config`, `title` and `playing`, `error`
//! when the game has stopped with one, `debug` while the debugger is on,
//! `logs` (its `log` effects since the last reply, `{"tick" "text"}`) and
//! `problem` for a request it could not do, besides what the request asked
//! for. Unlike a hosted game, a remote one ticks itself, with its own
//! window, input (but for a step that sends one) and clock, and its draw
//! commands stay on its device: no `view` comes back. Both ends ping every 2
//! s; a link that drops, or brings nothing for 8 s (a machine asleep, Wi-Fi
//! gone), ends, and the game plays on, unheld, and dials again every 3 s. A
//! reply to a request of an older link is dropped, so each link's replies
//! pair with its requests.
//!
//! All of this is behind the `remote` cargo feature (on by default); without
//! it, `--remote` and the listen effect say so (src/remote/off.rs). A bundled
//! game takes no command line, so it never links.

pub(crate) mod client;
mod serve;
pub(crate) use serve::{answer, reply, Ask};
#[cfg(feature = "remote")]
mod link;
#[cfg(feature = "remote")]
mod listen;
#[cfg(feature = "remote")]
mod qr;
#[cfg(feature = "remote")]
mod sync;
#[cfg(feature = "remote")]
mod web;
#[cfg(feature = "remote")]
mod wire;
#[cfg(feature = "remote")]
pub(crate) use self::{link::Remote, listen::Listener};

#[cfg(not(feature = "remote"))]
mod off;
#[cfg(not(feature = "remote"))]
pub(crate) use self::off::{Listener, Remote};

/// The port the editor listens on unless the listen effect gives one.
pub(crate) const DEFAULT_PORT: u16 = 7781;

#[cfg(all(test, feature = "remote"))]
mod tests;
