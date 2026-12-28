//! The `secret` effect and the secrets a request's headers name (#493).

use super::*;

/// The most secrets a game keeps, the longest name and the largest value.
pub const MAX_SECRETS: usize = 64;
pub const MAX_SECRET_NAME: usize = 64;
pub const MAX_SECRET: usize = 8 << 10;

/// Is `e` a `secret` effect?
pub fn is_secret_effect(e: &Value) -> bool {
    e.get("secret").is_some()
}

/// A secret's name: 1 to 64 letters, digits, `-`, `_` and `.`.
pub(crate) fn secret_name(v: Option<&Value>) -> Result<String, String> {
    match v.and_then(Value::as_str) {
        Some(n) if !n.is_empty() && n.len() <= MAX_SECRET_NAME && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)) => Ok(n.to_string()),
        _ => Err(format!("a secret's \"name\" is 1 to {MAX_SECRET_NAME} letters, digits, -, _ and .")),
    }
}

/// What a `secret` effect does with the secret it names.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Keep(String),
    Forget,
    /// Keep a random one, unless the game keeps one by that name already.
    /// The game never sees it, so it is in no state, save or recording.
    Make,
}

/// The random text of a [`Change::Make`]: 32 bytes as hex digits.
#[cfg(feature = "ureq")]
pub fn random_secret() -> Result<String, String> {
    use std::fmt::Write;
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| format!("no random numbers: {e}"))?;
    let mut out = String::new();
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    Ok(out)
}
#[cfg(not(feature = "ureq"))]
pub fn random_secret() -> Result<String, String> {
    Err("this build makes no secrets".into())
}

/// A `secret` effect, `{"secret" "set" "name" n "value" v}` (a nil or empty
/// value forgets it) or `{"secret" "make" "name" n}`: the name and what to
/// do. The value goes into a header as it is, so it is one line of
/// printable text.
pub fn secret_effect(e: &Value) -> Result<(String, Change), String> {
    match e.get("secret").and_then(Value::as_str) {
        Some("set") => {}
        Some("make") => return Ok((secret_name(e.get("name"))?, Change::Make)),
        Some(other) => return Err(format!("unknown secret operation {other:?} (use set or make)")),
        None => return Err("secret wants an operation: {\"secret\" \"set\" \"name\" n \"value\" v}".into()),
    }
    let name = secret_name(e.get("name"))?;
    let value = match e.get("value") {
        None | Some(Value::Null) => Change::Forget,
        Some(Value::String(v)) if v.is_empty() => Change::Forget,
        Some(Value::String(v)) if v.len() > MAX_SECRET => return Err(format!("secret {name:?} is longer than {} KB", MAX_SECRET >> 10)),
        Some(Value::String(v)) if v.chars().any(char::is_control) => return Err(format!("secret {name:?} has a line break or a control character")),
        Some(Value::String(v)) => Change::Keep(v.clone()),
        Some(_) => return Err(format!("secret {name:?} wants a string \"value\" (nil forgets it)")),
    };
    Ok((name, value))
}

/// Put the stored secrets into a request's headers, as it goes out. A
/// secret that isn't stored is the request's answer instead.
pub fn fill_secrets(r: &mut Request, get: &dyn Fn(&str) -> Option<String>) -> Result<(), Value> {
    for (header, name) in std::mem::take(&mut r.secrets) {
        match get(&name) {
            Some(v) => r.headers.push((header, v)),
            None => return Err(failed(format!("no secret named {name:?} for header {header:?}: store one with {{\"secret\" \"set\" \"name\" {name:?} \"value\" ...}}"))),
        }
    }
    Ok(())
}

/// What a store says about one secret.
#[derive(Debug, Clone, PartialEq)]
pub enum Lookup {
    Found(String),
    Missing,
    /// The store can't be read: why (never a value).
    Locked(String),
    /// The store is still opening (an OS keychain may be asking the player
    /// to unlock it): ask again on a later pump.
    Opening,
}

/// Where a live game's secrets are kept: a map in memory (a game with no
/// data folder, and tests), or crates/gay-desktop/src/secrets.rs's store on the desktop, which
/// opens on a thread of its own the first time a secret is needed.
pub trait SecretStore: Send {
    fn get(&mut self, name: &str) -> Lookup;
    /// Keep, forget or make one secret.
    fn change(&mut self, name: String, change: Change) -> Result<(), String>;
}

impl SecretStore for std::collections::BTreeMap<String, String> {
    fn get(&mut self, name: &str) -> Lookup {
        match std::collections::BTreeMap::get(self, name) {
            Some(v) => Lookup::Found(v.clone()),
            None => Lookup::Missing,
        }
    }
    fn change(&mut self, name: String, change: Change) -> Result<(), String> {
        change_secret(self, name, change)
    }
}

/// Keep, forget or make one secret in `secrets`. Err when the game already
/// keeps [`MAX_SECRETS`].
pub fn change_secret(secrets: &mut std::collections::BTreeMap<String, String>, name: String, change: Change) -> Result<(), String> {
    let kept = secrets.contains_key(&name);
    let value = match change {
        Change::Forget => {
            secrets.remove(&name);
            return Ok(());
        }
        Change::Make if kept => return Ok(()),
        Change::Make => random_secret()?,
        Change::Keep(v) => v,
    };
    if !kept && secrets.len() >= MAX_SECRETS {
        return Err(format!("more than {MAX_SECRETS} secrets"));
    }
    secrets.insert(name, value);
    Ok(())
}

/// Fill a request's secret headers from `store`: Ok(false) while the store
/// is still opening (the request waits; nothing is changed), Err with the
/// request's answer when a secret is missing or the store is locked.
pub fn fill_from(r: &mut Request, store: &mut dyn SecretStore) -> Result<bool, Value> {
    let mut found = std::collections::BTreeMap::new();
    for (_, name) in &r.secrets {
        match store.get(name) {
            Lookup::Found(v) => {
                found.insert(name.clone(), v);
            }
            Lookup::Missing => {}
            Lookup::Opening => return Ok(false),
            Lookup::Locked(why) => return Err(failed(format!("secrets are locked: {why}"))),
        }
    }
    fill_secrets(r, &|n| found.get(n).cloned()).map(|()| true)
}
