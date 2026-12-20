//! The multiplayer wire format: one KYAML map per message (strict flow-style
//! YAML, crates/gay-formats/src/kyaml.rs; JSON is KYAML too), the protocol
//! version, how a URL path names a room, and the shape of a player's `meta`.
//! The clients use this file: the engine's (crates/gay-formats/src/netcode.rs,
//! crates/gay/src/network/net.rs) and the browser's (web/engine). The relay
//! itself is a gay-server app (examples/server/relay), whose Rust side reads
//! the same KYAML (crates/gay-formats/src/kyaml.rs). It only depends on
//! serde_json and the loader, so it builds for wasm32.
//!
//! The messages themselves are listed at the top of crates/gay/src/network/net.rs.

use serde_json::{Map, Value};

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

/// A seat's `meta` (`check_meta`): at most this many keys...
pub const MAX_META_KEYS: usize = 16;
/// ...and this many bytes as JSON.
pub const MAX_META_BYTES: usize = 256;

/// A hello's `meta`: what a player tells the others about themselves, such
/// as a display name or a colour (#486). The relay checks its shape (the
/// YS relay keeps these numbers in step; so does the client, before it sends): a
/// flat map (each value a string, number, true/false or null) of at most
/// `MAX_META_KEYS` keys and `MAX_META_BYTES` bytes as JSON. What it means,
/// and whether to trust it, is the game's call: anyone can send anything.
/// None (or null) is an empty map.
pub fn check_meta(v: Option<&Value>) -> Result<Map<String, Value>, String> {
    let m = match v {
        None | Some(Value::Null) => return Ok(Map::new()),
        Some(Value::Object(m)) => m,
        Some(other) => return Err(format!("meta must be a map, not {other}")),
    };
    if m.len() > MAX_META_KEYS {
        return Err(format!("meta can have at most {MAX_META_KEYS} keys, not {}", m.len()));
    }
    if let Some((k, _)) = m.iter().find(|(_, v)| v.is_array() || v.is_object()) {
        return Err(format!("meta is a flat map: {k:?} holds a list or a map"));
    }
    let n = Value::Object(m.clone()).to_string().len();
    if n > MAX_META_BYTES {
        return Err(format!("meta can be at most {MAX_META_BYTES} bytes as JSON, not {n}"));
    }
    Ok(m.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A hello's `meta` (#486): only its shape is checked.
    #[test]
    fn meta_is_a_small_flat_map() {
        assert_eq!(check_meta(None), Ok(Map::new()));
        assert_eq!(check_meta(Some(&Value::Null)), Ok(Map::new()));
        let ok = json!({"name": "Ann", "hue": 210, "ready": true, "team": null});
        assert_eq!(Value::Object(check_meta(Some(&ok)).unwrap()), ok);
        assert!(check_meta(Some(&json!("Ann"))).unwrap_err().contains("must be a map"));
        assert!(check_meta(Some(&json!({"name": ["A"]}))).unwrap_err().contains("flat map: \"name\""));
        assert!(check_meta(Some(&json!({"x": {"y": 1}}))).unwrap_err().contains("flat map"));
        let many: Map<String, Value> = (0..17).map(|i| (format!("k{i}"), json!(i))).collect();
        assert!(check_meta(Some(&Value::Object(many))).unwrap_err().contains("at most 16 keys"));
        assert!(check_meta(Some(&json!({"name": "x".repeat(250)}))).unwrap_err().contains("at most 256 bytes"));
    }

    #[test]
    fn paths_name_rooms() {
        assert_eq!(room_of_path("/pong-1?token=x"), "pong-1");
        assert_eq!(room_of_path("/"), "lobby");
    }
}
