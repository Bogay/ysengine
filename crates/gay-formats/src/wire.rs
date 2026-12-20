//! The multiplayer wire format: one KYAML map per message (strict flow-style
//! YAML, crates/gay-formats/src/kyaml.rs; JSON is KYAML too), the protocol
//! version, and how a URL path names a room. Everything that speaks the
//! protocol uses this file: the relays (crates/gay-formats/src/relay.rs, so also the
//! Cloudflare Worker), the engine's client (crates/gay-formats/src/netcode.rs, crates/gay/src/network/net.rs) and
//! the browser's (web/engine). It only depends on serde_json and the loader,
//! so it builds for wasm32.
//!
//! The messages themselves are listed at the top of crates/gay/src/network/net.rs.

use serde_json::Value;

/// The protocol version in `hello`; the relay refuses other versions.
/// 2: messages are KYAML (1 was any YAML).
pub const VERSION: u64 = 2;
/// Ticks of input delay when the command line does not choose.
pub const DEFAULT_DELAY: u64 = 4;

/// A message as KYAML on one line: `{type: "input", tick: 3, input: {..}}`.
pub fn encode(v: &Value) -> String {
    crate::kyaml::write(v)
}

/// Why a message could not be read.
#[derive(Debug, thiserror::Error)]
pub enum DecodeError {
    #[error("bad message: {0}")]
    Kyaml(#[from] crate::kyaml::Error),
    #[error("a message must be a map")]
    NotAMap,
}

/// Parse a message (KYAML, so JSON works too). Whole-number floats become
/// integers (see `canon`). The parsing itself is crates/gay-formats/src/load.rs's
/// [`NetMessage`](crate::load::NetMessage), so it is fuzzed.
pub fn decode(text: &str) -> Result<Value, DecodeError> {
    match crate::load::NetMessage::decode(text) {
        Ok(m) => Ok(m.0),
        Err(crate::load::NetMessageError::Kyaml(e)) => Err(DecodeError::Kyaml(e)),
        Err(crate::load::NetMessageError::NotAMap) => Err(DecodeError::NotAMap),
    }
}

/// The canonical form of a value on the wire: whole-number floats become
/// integers, as they are in JavaScript. A machine runs its own input through
/// `encode`/`decode` too, so every machine hands YS exactly the same input,
/// whether the players are native or in a browser.
#[allow(unused_imports)] // relay/cloudflare doesn't use it
pub use crate::load::canon;

/// The lobby's path: a socket at `<relay>/_rooms` lists the open rooms
/// (`list` messages) instead of joining one. No room can have this name.
pub const LOBBY_PATH: &str = "_rooms";

/// The room named by a URL path: `/pong-1` is `pong-1`, and `/` is `lobby`.
/// (A full URL works too; see `netcode::room_of`.)
pub fn room_of_path(path: &str) -> String {
    let path = path.split(['?', '#']).next().unwrap_or("").trim_matches('/');
    if path.is_empty() { "lobby".into() } else { path.into() }
}
