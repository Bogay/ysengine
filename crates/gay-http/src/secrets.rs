//! The `secret` effect and the secrets a request's headers name (#493).

use super::*;
pub use gay_formats::secret::Secret;

/// The most secrets a game keeps, the longest name and the largest value.
pub const MAX_SECRETS: usize = 64;
pub const MAX_SECRET_NAME: usize = 64;
pub const MAX_SECRET: usize = 8 << 10;
/// The most hosts one secret is bound to, and the longest of them.
const MAX_SECRET_HOSTS: usize = 8;
const MAX_SECRET_HOST: usize = 255;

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
    Keep(Secret),
    Forget,
    /// Keep a random one, unless the game keeps one by that name already.
    /// The game never sees it, so it is in no state, save or recording. The
    /// hosts it may go to; one that is kept without any gets these.
    Make(Vec<String>),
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

/// May a secret be bound to `h`? A host name, written as in `http: hosts`,
/// and not one of the entries that stand for hosts nobody named (`*`,
/// `did:web`). gay-server's `secrets: hosts` go by it too.
pub fn secret_host_ok(h: &str) -> bool {
    !h.is_empty() && !matches!(h, "*" | DID_WEB) && !h.contains('/') && !h.contains(char::is_whitespace)
}

/// May the secret `name`, bound to `hosts`, go to `url`? The one check of
/// it, for a game's secrets and gay-server's. Err says which secret and
/// host (`show`: false when the URL itself holds a secret).
pub fn secret_goes(name: &str, hosts: &[String], url: Option<&url::Url>, show: bool) -> Result<(), String> {
    if url.is_some_and(|u| host_allowed(hosts, u)) {
        return Ok(());
    }
    let host = match show {
        true => url.and_then(|u| u.host_str()).unwrap_or("this URL"),
        false => "this URL's host",
    };
    Err(format!("secret {name} may not go to {host}"))
}

/// A `secret` effect's `"hosts"`: none when it has no such key. An empty
/// list is refused: it reads like "nowhere", and no list means everywhere.
fn secret_hosts(name: &str, e: &Value) -> Result<Vec<String>, String> {
    let hosts = match e.get("hosts") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(a)) if !a.is_empty() && a.len() <= MAX_SECRET_HOSTS => a,
        Some(_) => return Err(format!("secret {name:?} wants \"hosts\" as a list of 1 to {MAX_SECRET_HOSTS} host names")),
    };
    let host = |h: &Value| match h.as_str() {
        Some(s) if s.len() <= MAX_SECRET_HOST && secret_host_ok(s) => Ok(s.to_string()),
        _ => Err(format!("secret {name:?} wants host names like api.example.com in \"hosts\", not {h}")),
    };
    hosts.iter().map(host).collect()
}

/// A `secret` effect, `{"secret" "set" "name" n "value" v}` (a nil or empty
/// value forgets it) or `{"secret" "make" "name" n}`, each with the `"hosts"`
/// it may go to: the name and what to do. The value goes into a header as it is, so it is one line of
/// printable text.
pub fn secret_effect(e: &Value) -> Result<(String, Change), String> {
    match e.get("secret").and_then(Value::as_str) {
        Some("set") => {}
        Some("make") => {
            let name = secret_name(e.get("name"))?;
            let hosts = secret_hosts(&name, e)?;
            return Ok((name, Change::Make(hosts)));
        }
        Some(other) => return Err(format!("unknown secret operation {other:?} (use set or make)")),
        None => return Err("secret wants an operation: {\"secret\" \"set\" \"name\" n \"value\" v}".into()),
    }
    let name = secret_name(e.get("name"))?;
    let value = match e.get("value") {
        None | Some(Value::Null) => Change::Forget,
        Some(Value::String(v)) if v.is_empty() => Change::Forget,
        Some(Value::String(v)) if v.len() > MAX_SECRET => return Err(format!("secret {name:?} is longer than {} KB", MAX_SECRET >> 10)),
        Some(Value::String(v)) if v.chars().any(char::is_control) => return Err(format!("secret {name:?} has a line break or a control character")),
        Some(Value::String(v)) => Change::Keep(Secret { value: v.clone(), hosts: secret_hosts(&name, e)? }),
        Some(_) => return Err(format!("secret {name:?} wants a string \"value\" (nil forgets it)")),
    };
    Ok((name, value))
}

/// Put the stored secrets into a request's headers, as it goes out. A
/// secret that isn't stored, or may not go to the request's host, is the
/// request's answer instead.
pub fn fill_secrets(r: &mut Request, get: &dyn Fn(&str) -> Option<Secret>) -> Result<(), Value> {
    let url = url::Url::parse(&r.url).ok();
    for (header, name) in std::mem::take(&mut r.secrets) {
        match get(&name) {
            Some(s) => {
                if !s.hosts.is_empty() {
                    secret_goes(&name, &s.hosts, url.as_ref(), true).map_err(|why| failed(format!("{why}: it was kept for {} only", s.hosts.join(", "))))?;
                }
                r.headers.push((header, s.value));
            }
            None => return Err(failed(format!("no secret named {name:?} for header {header:?}: store one with {{\"secret\" \"set\" \"name\" {name:?} \"value\" ...}}"))),
        }
    }
    Ok(())
}

/// What a store says about one secret.
#[derive(Debug, Clone, PartialEq)]
pub enum Lookup {
    Found(Secret),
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

impl SecretStore for std::collections::BTreeMap<String, Secret> {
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
pub fn change_secret(secrets: &mut std::collections::BTreeMap<String, Secret>, name: String, change: Change) -> Result<(), String> {
    let kept = secrets.contains_key(&name);
    let secret = match change {
        Change::Forget => {
            secrets.remove(&name);
            return Ok(());
        }
        Change::Make(hosts) => match secrets.get_mut(&name) {
            Some(s) => {
                bind_secret(s, hosts);
                return Ok(());
            }
            None => Secret { value: random_secret()?, hosts },
        },
        Change::Keep(s) => s,
    };
    if !kept && secrets.len() >= MAX_SECRETS {
        return Err(format!("more than {MAX_SECRETS} secrets"));
    }
    secrets.insert(name, secret);
    Ok(())
}

/// Bind a kept secret that was made without hosts to `hosts`. One that is
/// bound stays as it is: whoever names it can't send it elsewhere by making
/// it again.
pub fn bind_secret(s: &mut Secret, hosts: Vec<String>) {
    if s.hosts.is_empty() {
        s.hosts = hosts;
    }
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
