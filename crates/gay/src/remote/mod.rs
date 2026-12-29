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
//!   {"op" "restart" "seed" n}          its `init` again, from that seed (or the last one)
//!   {"op" "hash"}                      the state's hash (gay_core's `Game::state_hash`)
//!   {"op" "shot" "width" w}            its picture now, at most w pixels wide (640)
//!   {"op" "state"|"set-state"|"eval"|"debug"|"profile" ...}
//!                                      as for a hosted game (src/host/ops.rs)
//!   {"op" "scene-edit" "edit" e}       e goes to its next update's input.scene-edit
//!   {"op" "close"}                     the editor is done (no reply); the game plays on, and doesn't dial again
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
//! `gay mcp --window` and `--listen` (src/mcp/remote.rs) also keep what the game did:
//! `{"op" "restart" "seed" n "record" true "live" b}` starts it held, with its saves in memory, no
//! writing of files, and its http requests, sources and notifications off unless `live`. From then
//! on every reply has `recording` and `ran`, the inputs of the updates since the last reply with
//! the answers they got (`more`: there are others, ask again), and `restarted`, `reloaded` and
//! `quit` when the game did that; `start` is the recording's first line. A `step` on `inputs` takes
//! `"pace" true` (at the game's own speed), `"exact" false` (a turn-based game also gets the updates
//! it asks for), `"until" id` (stop at the answer to that call of one of the game's tools) and
//! `"hash" true`, and its reply has `done`, the number of inputs that ran.
//! A page does the same (web/remote.js, `Kept`).
//!
//! An agent's link to an open editor window (src/app/agent.rs) uses the same listener, on this
//! machine only; there the window listens and the agent's side dials ([`join`]).
//!
//! All of this is behind the `remote` cargo feature (on by default); without
//! it, `--remote` and the listen effect say so (src/remote/off.rs). A bundled
//! game takes no command line, so it never links.

pub(crate) mod client;
mod kept;
mod serve;
pub(crate) use kept::Kept;
pub(crate) use serve::{answer, reply, Ask, Restart, Steps};
#[cfg(feature = "remote")]
mod link;
#[cfg(feature = "remote")]
mod listen;
mod notes;
#[cfg(feature = "remote")]
mod qr;
#[cfg(feature = "remote")]
mod sync;
#[cfg(feature = "remote")]
mod web;
#[cfg(feature = "remote")]
mod wire;
#[cfg(feature = "remote")]
pub(crate) use self::{link::{Join, Remote, join}, listen::Listener};
pub(crate) use self::notes::{Note, open_on};

#[cfg(not(feature = "remote"))]
mod off;
#[cfg(not(feature = "remote"))]
pub(crate) use self::off::{Join, Listener, Remote, join};

/// The port the editor listens on unless the listen effect gives one.
pub(crate) const DEFAULT_PORT: u16 = 7781;

#[cfg(all(test, feature = "remote"))]
mod tests;
