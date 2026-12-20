//! `http` effects: plain GET and POST requests with JSON, from game code.
//!
//! A game lists the hosts it may talk to in `config()`, `http: ["api.example.com"
//! "localhost:8787"]`; without that list every request fails. It returns
//! `{"http" "get" "id" "top" "url" "https://api.example.com/top"}` (or `"post"`
//! with a `"body"`, any JSON-able data) from `update` or `init`, and an input
//! **after** the response came back answers it in `input.http`:
//!
//! ```json
//! "http": {"top": {"ok": true, "status": 200, "body": [...]}}
//! ```
//!
//! - `ok` is true for a 2xx status; `body` is the response parsed as JSON,
//!   or nil with the raw `text` when it isn't JSON.
//! - A request that never got a response (refused, timed out, a host not in
//!   the list) answers `{"ok" false "status" 0 "error" "..."}`.
//!
//! Requests go out through the platform's [`Transport`] (natively, a thread
//! each), so a game keeps ticking while one is out; the answer comes with the
//! first input after it finished (it also wakes a turn-based game). Redirects are not followed (a 3xx comes back as it is),
//! so a request never leaves the allowed hosts. HTTPS trusts the system's
//! certificates, as curl and git do (`SSL_CERT_FILE` and `SSL_CERT_DIR` count),
//! so a network with a TLS-inspecting proxy works; see [`roots`].
//!
//! Determinism: the answers are part of the input, so `--record` writes them
//! and `replay`, `shot`, `movie` and `test` play them back without touching the
//! network. Only an interactive `run` (or a desktop bundle) sends requests
//! ([`Http::live`]). Hosted games (src/host.rs) don't send them.
//!
//! Secrets (#493): a header's value can be `{"secret" "github"}`, the
//! name of a token the game stored with `{"secret" "set" "name" "github"
//! "value" v}` ([`secret_effect`], kept by crates/gay-desktop/src/secrets.rs on the desktop
//! and in page storage in the browser). The engine puts the token in when
//! the request goes out ([`fill_secrets`]), so it is never in the state, the
//! effects a replay runs or a recording.
//!
//! Online games (lockstep and rollback) send a request once its tick is
//! settled (confirmed by every player), as `save` is applied, and only from
//! one machine: the player in `"from"` (default 0). The answer is not
//! delivered: each machine would get a different one at a different tick, so
//! putting it in the input would desync the game ([`Http::send_unanswered`]).

//!
//! This crate is the engine's http rules, used by the engine, its browser
//! module (web/engine) and gay-server (its `fetch` ask). Sending natively is
//! the `ureq` feature; decoding `"as" "image"` answers the `images` one.

use gay_formats::load;
#[cfg(feature = "ureq")]
use gay_formats::version;
use serde_json::{json, Map, Value};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

pub mod download;
pub use download::{Done, Download, Failure, Kind, Limits, Step};

/// Pictures an `"as" "image"` request reads (crates/gay-formats/src/load_media.rs).
#[cfg(feature = "images")]
pub use gay_formats::load_media;

/// Without the `images` feature (gay-server): no picture is decoded, so an
/// `"as" "image"` request answers that it can't.
#[cfg(not(feature = "images"))]
pub mod load_media {
    use gay_formats::load::{Fuzzable, InputKind, LoadError};

    pub struct NetImage(());

    impl NetImage {
        pub fn size(&self) -> (u32, u32) {
            (0, 0)
        }
    }

    impl Fuzzable for NetImage {
        const KINDS: &'static [InputKind] = &[InputKind::Image];
        type Input<'a> = &'a [u8];
        fn parse(_: &[u8]) -> Result<NetImage, LoadError> {
            Err(LoadError("gay-server doesn't decode images".into()))
        }
    }
}

/// At most this many requests out at once; more fail at once.
pub const MAX_IN_FLIGHT: usize = 8;
/// A response body larger than this fails.
pub const MAX_RESPONSE: u64 = 1 << 20;
/// An image response (`"as" "image"`) larger than this fails.
pub const MAX_IMAGE: u64 = 8 << 20;
/// An asset pack response (`"as" "pack"`) larger than this fails.
pub const MAX_PACK: u64 = 32 << 20;
/// The widest or tallest image fetched over http may be (as a `canvas`:
/// a texture any GPU this engine runs on can hold).
pub const MAX_IMAGE_SIDE: u32 = 4096;
/// The longest name an image fetched over http may have.
pub const MAX_IMAGE_NAME: usize = 128;
/// A request body larger than this (as JSON) fails.
pub const MAX_REQUEST: usize = 64 << 10;
/// Seconds a request may take, unless it says otherwise (at most `MAX_TIMEOUT`).
pub const DEFAULT_TIMEOUT: f64 = 10.0;
pub const MAX_TIMEOUT: f64 = 60.0;

pub fn is_effect(e: &Value) -> bool {
    e.get("http").is_some_and(Value::is_string)
}

/// The id a request is answered under: a string as it is, anything else as
/// JSON text, "http" when there is none.
pub fn request_id(e: &Value) -> String {
    match e.get("id") {
        None | Some(Value::Null) => "http".into(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

/// config `http`: a list of hosts (`api.example.com`, `localhost:8787`,
/// `*.example.com`), or one host. An entry that isn't a host name is
/// dropped, and `warn` hears why; a value of the wrong type (no list, an
/// entry that isn't text) is config_keys::check's warning.
pub fn host_list(v: Option<&Value>, warn: &mut dyn FnMut(String)) -> Vec<String> {
    match v {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::String(s)) => vec![s.clone()],
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|h| match h.as_str() {
                Some(s) if !s.trim().is_empty() && !s.contains('/') => Some(s.trim().to_string()),
                Some(_) => {
                    warn(format!("http wants host names like \"api.example.com\" or \"localhost:8787\", not {h}"));
                    None
                }
                None => None,
            })
            .collect(),
        Some(_) => Vec::new(),
    }
}

/// config `servers`: the servers a game talks to, by name, each a base URL
/// (`{"hall" "http://localhost:8787"}`), with `overrides` (`--server
/// hall=https://...` on the desktop, `?server.hall=https://...` in the
/// browser) put in place of the game's own address. `init` sees the result as
/// `env.servers`, and the http allow-list takes each http(s) server's host and
/// port, so a game pointed at a deployed copy of its server can reach it. An
/// override names a server the game lists; any other is left out (a warning).
pub fn servers(v: Option<&Value>, overrides: &[(String, String)], warn: &mut dyn FnMut(String)) -> Map<String, Value> {
    let mut out = Map::new();
    let check = |name: &str, url: &str, warn: &mut dyn FnMut(String)| match url::Url::parse(url) {
        Ok(u) if matches!(u.scheme(), "http" | "https" | "ws" | "wss") && u.host_str().is_some() => true,
        _ => {
            warn(format!("servers: {name} wants an http(s):// or ws(s):// address, not {url:?}"));
            false
        }
    };
    match v {
        None | Some(Value::Null) => {}
        Some(Value::Object(m)) => {
            for (name, url) in m {
                match url.as_str() {
                    Some(u) if check(name, u, warn) => {
                        out.insert(name.clone(), json!(u));
                    }
                    Some(_) => {}
                    None => warn(format!("servers: {name} wants an address like \"http://localhost:8787\", not {url}")),
                }
            }
        }
        Some(other) => warn(format!("servers wants a map of names to addresses, like {{hall: \"http://localhost:8787\"}}, not {other}")),
    }
    for (name, url) in overrides {
        if !out.contains_key(name) {
            warn(format!("server {name} (--server or ?server.{name}=): the game has no server named {name:?} in config servers"));
        } else if check(name, url, warn) {
            out.insert(name.clone(), json!(url));
        }
    }
    out
}

/// The allow-list entries (`host:port`) of the http(s) servers in `servers`.
pub fn server_hosts(servers: &Map<String, Value>) -> Vec<String> {
    let mut hosts: Vec<String> = servers
        .values()
        .filter_map(|u| url::Url::parse(u.as_str()?).ok())
        .filter(|u| matches!(u.scheme(), "http" | "https"))
        .filter_map(|u| {
            let host = u.host_str()?;
            let port = u.port_or_known_default()?;
            // An IPv6 host keeps its brackets (split_port reads [::1]:8080).
            Some(if host.contains(':') && !host.starts_with('[') { format!("[{host}]:{port}") } else { format!("{host}:{port}") })
        })
        .collect();
    hosts.sort();
    hosts.dedup();
    hosts
}

static SERVER_OVERRIDES: std::sync::OnceLock<Vec<(String, String)>> = std::sync::OnceLock::new();

/// The `--server NAME=URL` flags of this process, for every game it opens.
pub fn set_server_overrides(o: Vec<(String, String)>) {
    let _ = SERVER_OVERRIDES.set(o);
}

/// The overrides set by [`set_server_overrides`] (none by default).
pub fn server_overrides() -> &'static [(String, String)] {
    SERVER_OVERRIDES.get().map(Vec::as_slice).unwrap_or(&[])
}

/// A checked request, ready to send.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub id: String,
    pub post: bool,
    pub url: String,
    /// The body of a POST: JSON, or form fields when `form`.
    pub body: Option<String>,
    /// The body is `"form"` fields (application/x-www-form-urlencoded), not JSON.
    pub form: bool,
    pub headers: Vec<(String, String)>,
    /// Headers whose value is a stored secret, by the secret's name: filled
    /// into `headers` when the request goes out ([`fill_secrets`]).
    pub secrets: Vec<(String, String)>,
    pub timeout: Duration,
    /// `"as" "image"`: the name the response's picture is drawn by
    /// (`sprite: name`), instead of a body in the answer.
    pub image: Option<String>,
    /// `"as" "pack"`: the pack to load.
    pub pack: Option<PackAsk>,
    /// Only to public addresses, as resolved too (a sandboxed game:
    /// [`Http::public_only`]).
    pub public_only: bool,
    /// A POST body made of files the player picked (`"file"` or
    /// `"multipart"`), read only as the request goes out.
    pub upload: Option<Upload>,
}

/// A POST body from files the player picked with `fs` `open-file` `"as"
/// "file"`, named by the handle its answer gave (`"file-1-…"`). The bytes
/// never pass through the game: the platform reads them as the request
/// leaves (natively crates/gay-desktop/src/file_dialogs.rs `picked`, in the browser web/picked.js).
#[derive(Debug, Clone, PartialEq)]
pub enum Upload {
    /// `"file" handle`: the file is the whole body, sent as `kind` (the
    /// game's `"type"`), else as its name's type, else octet-stream.
    File { file: String, kind: Option<String> },
    /// `"multipart" {name value}`: multipart/form-data, in the map's order.
    Multipart(Vec<Part>),
}

/// One field of a multipart body.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub name: String,
    pub value: PartValue,
}

/// A multipart field's value: text, or a picked file sent under `name`
/// (else its own name) as `kind` (else its name's type).
#[derive(Debug, Clone, PartialEq)]
pub enum PartValue {
    Text(String),
    File { file: String, name: Option<String>, kind: Option<String> },
}

/// The most files one multipart body sends.
pub const MAX_PARTS: usize = 16;

/// The largest file an upload sends (as large as an `open-file` reads).
pub const MAX_UPLOAD: u64 = 64 << 20;

/// What an `"as" "pack"` request asks for.
#[derive(Debug, Clone, PartialEq)]
pub struct PackAsk {
    /// The name it is used by (`pack://<name>/`).
    pub name: String,
    /// The hash it must have, if the game gave one.
    pub hash: Option<String>,
    /// `"game" true`: a whole game package (`gay bundle --out FILE.gay`),
    /// kept on disk by [`GAME_PACK`] rather than checked in memory.
    pub game: bool,
    /// How much of a game package has come (`input.http-progress`).
    pub progress: Progress,
}

/// How much of a download has come: bytes so far, and the size the server
/// gave (0 when it gave none). Shared by the request's thread and the game.
#[derive(Debug, Clone, Default)]
pub struct Progress(pub std::sync::Arc<(std::sync::atomic::AtomicU64, std::sync::atomic::AtomicU64)>);

impl Progress {
    /// (bytes so far, size or 0).
    pub fn get(&self) -> (u64, u64) {
        use std::sync::atomic::Ordering::Relaxed;
        (self.0.0.load(Relaxed), self.0.1.load(Relaxed))
    }
}

impl PartialEq for Progress {
    /// Not part of what a request asks for.
    fn eq(&self, _: &Progress) -> bool {
        true
    }
}

/// How a game package (`"as" "pack" "game" true`) is kept: given the
/// response's body, the request and its status, it writes the package to
/// disk (counting into the request's [`PackAsk::progress`]), checks it,
/// verifies its signature and gives the game's answer
/// (src/packages/runtime_packs.rs `keep_game`, set by the desktop binary). It runs
/// on the request's own thread. Unset, such requests fail.
pub static GAME_PACK: std::sync::OnceLock<GamePack> = std::sync::OnceLock::new();

/// A [`GAME_PACK`] function.
pub type GamePack = fn(&mut dyn std::io::Read, &PackAsk, u16) -> Value;

/// The answer for a game package with the hash it asks for that is kept
/// on this machine already, without downloading it again
/// (src/packages/runtime_packs.rs `kept_answer`, set by the desktop binary): None
/// sends the request as usual.
pub static GAME_KEPT: std::sync::OnceLock<fn(&PackAsk) -> Option<Value>> = std::sync::OnceLock::new();

/// A game package response larger than this fails.
pub const MAX_GAME_PACK: u64 = 512 << 20;
/// Seconds a game package download may take (its default `timeout`).
pub const MAX_GAME_TIMEOUT: f64 = 3600.0;

/// An `"as" "pack"` response that came back with a 2xx status, before
/// [`PACK_CHECK`] looks inside it.
#[derive(Debug)]
pub struct PackBytes {
    pub name: String,
    pub hash: Option<String>,
    pub status: u16,
    pub bytes: Vec<u8>,
}

/// An asset pack, checked: its name, its files (no `.gay/`) and its hash.
pub type CheckedPack = (String, Vec<(String, Vec<u8>)>, String);

/// How an `"as" "pack"` response is checked: the archive opened, its index,
/// kind and hash checked, and the answer the game gets (src/packages/runtime_packs.rs
/// `check`, set by the desktop binary). Unset, such responses fail.
pub static PACK_CHECK: std::sync::OnceLock<PackCheck> = std::sync::OnceLock::new();

/// A [`PACK_CHECK`] function: the pack and the game's answer, or why not.
pub type PackCheck = fn(PackBytes) -> Result<(CheckedPack, Value), String>;

/// What a request got: the answer the game sees, and with `"as" "image"`
/// the decoded picture, which goes to the renderer under its name.
pub struct Answer {
    pub value: Value,
    pub image: Option<(String, crate::load_media::NetImage)>,
    /// With `"as" "pack"`: the archive's bytes, checked when the answer
    /// reaches the game ([`PACK_CHECK`]).
    pub pack: Option<PackBytes>,
}

impl From<Value> for Answer {
    fn from(value: Value) -> Answer {
        Answer { value, image: None, pack: None }
    }
}

/// The most secrets a game keeps, the longest name and the largest value.
pub const MAX_SECRETS: usize = 64;
pub const MAX_SECRET_NAME: usize = 64;
pub const MAX_SECRET: usize = 8 << 10;

/// Is `e` a `secret` effect?
pub fn is_secret_effect(e: &Value) -> bool {
    e.get("secret").is_some()
}

/// A secret's name: 1 to 64 letters, digits, `-`, `_` and `.`.
fn secret_name(v: Option<&Value>) -> Result<String, String> {
    match v.and_then(Value::as_str) {
        Some(n) if !n.is_empty() && n.len() <= MAX_SECRET_NAME && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)) => Ok(n.to_string()),
        _ => Err(format!("a secret's \"name\" is 1 to {MAX_SECRET_NAME} letters, digits, -, _ and .")),
    }
}

/// A `secret` effect, `{"secret" "set" "name" n "value" v}`: the name, and
/// the value to keep (None: forget it, for a nil or empty value). The value
/// goes into a header as it is, so it is one line of printable text.
pub fn secret_effect(e: &Value) -> Result<(String, Option<String>), String> {
    match e.get("secret").and_then(Value::as_str) {
        Some("set") => {}
        Some(other) => return Err(format!("unknown secret operation {other:?} (use set)")),
        None => return Err("secret wants an operation: {\"secret\" \"set\" \"name\" n \"value\" v}".into()),
    }
    let name = secret_name(e.get("name"))?;
    let value = match e.get("value") {
        None | Some(Value::Null) => None,
        Some(Value::String(v)) if v.is_empty() => None,
        Some(Value::String(v)) if v.len() > MAX_SECRET => return Err(format!("secret {name:?} is longer than {} KB", MAX_SECRET >> 10)),
        Some(Value::String(v)) if v.chars().any(char::is_control) => return Err(format!("secret {name:?} has a line break or a control character")),
        Some(Value::String(v)) => Some(v.clone()),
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
    /// Keep (or, for None, forget) one secret.
    fn set(&mut self, name: String, value: Option<String>) -> Result<(), String>;
}

impl SecretStore for std::collections::BTreeMap<String, String> {
    fn get(&mut self, name: &str) -> Lookup {
        match std::collections::BTreeMap::get(self, name) {
            Some(v) => Lookup::Found(v.clone()),
            None => Lookup::Missing,
        }
    }
    fn set(&mut self, name: String, value: Option<String>) -> Result<(), String> {
        set_secret(self, name, value)
    }
}

/// Keep (or, for None, forget) one secret in `secrets`. Err when the game
/// already keeps [`MAX_SECRETS`].
pub fn set_secret(secrets: &mut std::collections::BTreeMap<String, String>, name: String, value: Option<String>) -> Result<(), String> {
    match value {
        None => {
            secrets.remove(&name);
        }
        Some(v) => {
            if !secrets.contains_key(&name) && secrets.len() >= MAX_SECRETS {
                return Err(format!("more than {MAX_SECRETS} secrets"));
            }
            secrets.insert(name, v);
        }
    }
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

/// The answer for a request that never got a response.
pub fn failed(msg: impl std::fmt::Display) -> Value {
    json!({"ok": false, "status": 0, "error": format!("http: {msg}")})
}

/// Does the allow-list let `url` through? Entries are `host` (any port),
/// `host:port`, `*.domain` (any subdomain of it, not the domain itself) or
/// `*` (any host: for a launcher or browser that goes where its player says).
/// `did:web` lets through one URL on any host: a `did:web` owner's DID
/// document, `https://<domain>/.well-known/did.json` (a package registry
/// checks signatures with it).
pub fn host_allowed(allow: &[String], url: &url::Url) -> bool {
    let Some(host) = url.host_str() else { return false };
    if allow.iter().any(|e| e.trim() == DID_WEB)
        && url.scheme() == "https"
        && url.port().is_none()
        && url.path() == "/.well-known/did.json"
        && url.query().is_none()
        && matches!(url.host(), Some(url::Host::Domain(d)) if public_name(d))
    {
        return true;
    }
    let host = host.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    let port = url.port_or_known_default();
    allow.iter().any(|entry| {
        let entry = entry.trim().to_ascii_lowercase();
        if entry == "*" { return true; }
        let (name, want_port) = split_port(&entry);
        let port_ok = want_port.is_none() || want_port == port;
        let name_ok = match name.strip_prefix("*.") {
            Some(domain) => !domain.is_empty() && host.len() > domain.len() + 1 && host.ends_with(&format!(".{domain}")),
            None => name.trim_start_matches('[').trim_end_matches(']') == host,
        };
        port_ok && name_ok
    })
}

/// Is `host` (a URL's host, as written) this machine or its network? A
/// sandboxed game's requests (`gay run --sandboxed`) can't go there.
pub fn local_name(host: &str) -> bool {
    let h = host.trim_start_matches('[').trim_end_matches(']').trim_end_matches('.').to_ascii_lowercase();
    if let Ok(ip) = h.parse::<std::net::IpAddr>() {
        return local_ip(&ip);
    }
    let private = ["localhost", "local", "internal", "intranet", "lan", "home", "corp", "home.arpa", "localdomain"];
    !h.contains('.') || private.iter().any(|p| h == *p || h.ends_with(&format!(".{p}")))
}

/// Is `ip` this machine (loopback), its network (private, link-local,
/// unique local, CGNAT) or not a real address (unspecified, multicast,
/// broadcast)?
pub fn local_ip(ip: &std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v) => {
            let o = v.octets();
            v.is_loopback() || v.is_private() || v.is_link_local() || v.is_unspecified() || v.is_broadcast() || v.is_multicast() || (o[0] == 100 && (64..128).contains(&o[1])) || o[0] == 0
        }
        std::net::IpAddr::V6(v) => {
            if let Some(v4) = v.to_ipv4_mapped() {
                return local_ip(&std::net::IpAddr::V4(v4));
            }
            let s = v.segments();
            v.is_loopback() || v.is_unspecified() || v.is_multicast() || (s[0] & 0xfe00) == 0xfc00 || (s[0] & 0xffc0) == 0xfe80
        }
    }
}

/// The allow-list entry for `did:web` DID documents ([`host_allowed`]).
pub const DID_WEB: &str = "did:web";

/// Could `d` be a public domain, as a `did:web` owner's is? Not a name this
/// machine or its network keeps for itself (`localhost`, `*.local`,
/// `*.internal`, a name without a dot), which `did:web` would otherwise
/// let a registry be pointed at. (DNS can still say anything; the path,
/// https and no redirects keep that to one fixed GET.)
fn public_name(d: &str) -> bool {
    let d = d.trim_end_matches('.').to_ascii_lowercase();
    let private = ["localhost", "local", "internal", "intranet", "lan", "home", "corp", "home.arpa", "localdomain"];
    d.contains('.') && !private.iter().any(|p| d == *p || d.ends_with(&format!(".{p}")))
}

/// `host:port` into its parts (an IPv6 entry is `[::1]:8080`).
fn split_port(entry: &str) -> (&str, Option<u16>) {
    if let Some(rest) = entry.strip_prefix('[') {
        return match rest.split_once(']') {
            Some((h, tail)) => (h, tail.strip_prefix(':').and_then(|p| p.parse().ok())),
            None => (entry, None),
        };
    }
    match entry.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => match p.parse() {
            Ok(n) => (h, Some(n)),
            Err(_) => (entry, None),
        },
        _ => (entry, None),
    }
}

/// Check an `http` effect against the allow-list: the request to send, or
/// the answer it gets at once.
pub fn check(e: &Value, allow: &[String]) -> Result<Request, Value> {
    let id = request_id(e);
    let method = e.get("http").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
    let post = match method.as_str() {
        "get" => false,
        "post" => true,
        other => return Err(failed(format!("unknown method {other:?} (use get or post)"))),
    };
    let Some(raw) = e.get("url").and_then(Value::as_str) else {
        return Err(failed("a request needs a \"url\""));
    };
    let url = url::Url::parse(raw).map_err(|err| failed(format!("bad url {raw:?}: {err}")))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(failed(format!("only http and https urls: {raw:?}")));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(failed("no user or password in the url (use a header)"));
    }
    if allow.is_empty() {
        return Err(failed("requests are off: list the hosts the game may use in config(), http: [\"api.example.com\"]"));
    }
    if !host_allowed(allow, &url) {
        let host = url.host_str().unwrap_or("");
        let at = url.port().map(|p| format!("{host}:{p}")).unwrap_or_else(|| host.to_string());
        return Err(failed(format!("{at} is not in config() http")));
    }
    let form = e.get("form").filter(|f| !f.is_null());
    let upload = upload_of(e)?;
    if upload.is_some() {
        if !post {
            return Err(failed("a get sends no file (use post)"));
        }
        if form.is_some() || e.get("body").is_some_and(|b| !b.is_null()) {
            return Err(failed("a post sends one of body, form, file or multipart"));
        }
    }
    let body = match (post, e.get("body")) {
        _ if upload.is_some() => None,
        (false, Some(b)) if !b.is_null() => return Err(failed("a get has no body (use post)")),
        (false, _) if form.is_some() => return Err(failed("a get has no form (use post)")),
        (true, Some(b)) if form.is_some() && !b.is_null() => return Err(failed("a post has a body or a form, not both")),
        (true, _) if form.is_some() => {
            let text = form_body(form.unwrap_or(&Value::Null))?;
            if text.len() > MAX_REQUEST {
                return Err(failed(format!("the form is {} KB, more than {} KB", text.len() >> 10, MAX_REQUEST >> 10)));
            }
            Some(text)
        }
        (true, b) => {
            let text = b.unwrap_or(&Value::Null).to_string();
            if text.len() > MAX_REQUEST {
                return Err(failed(format!("the body is {} KB, more than {} KB", text.len() >> 10, MAX_REQUEST >> 10)));
            }
            Some(text)
        }
        _ => None,
    };
    let mut headers = Vec::new();
    let mut secrets = Vec::new();
    match e.get("headers") {
        None | Some(Value::Null) => {}
        Some(Value::Object(m)) => {
            for (k, v) in m {
                let secret = v.as_object().filter(|o| o.len() == 1).and_then(|o| o.get("secret"));
                let Some(v) = v.as_str().or(secret.map(|_| "")) else {
                    return Err(failed(format!("header {k:?} wants a string, or {{\"secret\" name}}")));
                };
                let lower = k.to_ascii_lowercase();
                let token = !k.is_empty() && k.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b));
                if !token || v.contains(['\r', '\n']) {
                    return Err(failed(format!("bad header {k:?}")));
                }
                if matches!(lower.as_str(), "host" | "content-length" | "content-type" | "cookie" | "connection" | "transfer-encoding") {
                    return Err(failed(format!("the engine sets header {k:?} itself")));
                }
                match secret {
                    Some(n) => secrets.push((k.clone(), secret_name(Some(n)).map_err(failed)?)),
                    None => headers.push((k.clone(), v.to_string())),
                }
            }
        }
        Some(_) => return Err(failed("headers wants a map of strings")),
    }
    let game_pack = e.get("as").and_then(Value::as_str) == Some("pack") && e.get("game") == Some(&Value::Bool(true));
    let (default_secs, max_secs) = if game_pack { (MAX_GAME_TIMEOUT, MAX_GAME_TIMEOUT) } else { (DEFAULT_TIMEOUT, MAX_TIMEOUT) };
    let secs = match e.get("timeout") {
        None | Some(Value::Null) => default_secs,
        Some(t) => match t.as_f64() {
            Some(s) if s > 0.0 && s <= max_secs => s,
            _ => return Err(failed(format!("timeout wants seconds, more than 0 and at most {max_secs}"))),
        },
    };
    let (mut image, mut pack) = (None, None);
    match e.get("as") {
        None | Some(Value::Null) => {}
        Some(Value::String(a)) if a == "body" => {}
        Some(Value::String(a)) if a == "image" => match e.get("name").and_then(Value::as_str) {
            Some(n) if !n.is_empty() && n.len() <= MAX_IMAGE_NAME => image = Some(n.to_string()),
            _ => return Err(failed(format!("\"as\" \"image\" needs a \"name\" of 1 to {MAX_IMAGE_NAME} bytes to draw it by"))),
        },
        Some(Value::String(a)) if a == "pack" => {
            if post {
                return Err(failed("\"as\" \"pack\" is for a get"));
            }
            let name = match e.get("name").and_then(Value::as_str) {
                Some(n) if pack_name_ok(n) => n.to_string(),
                _ => return Err(failed("\"as\" \"pack\" needs a \"name\" to use it by (pack://<name>/...): letters, digits, -, _ and ., starting with a letter or digit")),
            };
            let hash = match e.get("hash") {
                None | Some(Value::Null) => None,
                Some(Value::String(h)) if h.starts_with("sha256-") => Some(h.clone()),
                Some(other) => return Err(failed(format!("hash wants the pack's sha256-... (gay pkg show prints it), not {other}"))),
            };
            let game = match e.get("game") {
                None | Some(Value::Null) | Some(Value::Bool(false)) => false,
                Some(Value::Bool(true)) => true,
                Some(other) => return Err(failed(format!("\"game\" wants true (a whole game package) or false, not {other}"))),
            };
            pack = Some(PackAsk { name, hash, game, progress: Progress::default() });
        }
        Some(other) => return Err(failed(format!("\"as\" is \"image\", \"pack\" or \"body\", not {other}"))),
    }
    Ok(Request { id, post, url: url.to_string(), body, form: form.is_some(), headers, secrets, timeout: Duration::from_secs_f64(secs), image, pack, upload, public_only: false })
}

/// A picked file's handle, as `open-file` `"as" "file"` answered it.
fn handle_of(v: &Value, what: &str) -> Result<String, Value> {
    match v.as_str() {
        Some(h) if !h.is_empty() && h.len() <= 64 && h.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') => Ok(h.to_string()),
        _ => Err(failed(format!("{what} wants the handle an open-file \"as\" \"file\" answered (\"file\" in its answer), not {v}"))),
    }
}

/// A content type the game gave (`"type" "image/png"`): one line of
/// printable text with a `/`.
fn type_of(v: Option<&Value>, what: &str) -> Result<Option<String>, Value> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(t)) if t.len() <= 128 && t.contains('/') && t.bytes().all(|b| (0x20..0x7f).contains(&b)) => Ok(Some(t.clone())),
        Some(other) => Err(failed(format!("{what} type wants a content type like \"image/png\", not {other}"))),
    }
}

/// The `"file"` or `"multipart"` of a POST, checked (no IO: the handles
/// are looked up as the request leaves).
fn upload_of(e: &Value) -> Result<Option<Upload>, Value> {
    let file = e.get("file").filter(|f| !f.is_null());
    let multi = e.get("multipart").filter(|f| !f.is_null());
    match (file, multi) {
        (None, None) => {
            if e.get("type").is_some_and(|t| !t.is_null()) {
                return Err(failed("\"type\" goes with \"file\" (the engine sets a JSON or form body's type itself)"));
            }
            Ok(None)
        }
        (Some(_), Some(_)) => Err(failed("a post sends one of body, form, file or multipart")),
        (Some(f), None) => Ok(Some(Upload::File { file: handle_of(f, "file")?, kind: type_of(e.get("type"), "the file's")? })),
        (None, Some(m)) => {
            let Value::Object(m) = m else { return Err(failed("multipart wants a map of fields")) };
            let (mut parts, mut text, mut files) = (Vec::new(), 0, 0);
            for (k, v) in m {
                if k.is_empty() || k.chars().any(char::is_control) {
                    return Err(failed(format!("bad multipart field name {k:?}")));
                }
                let list = match v {
                    Value::Array(items) => items.as_slice(),
                    one => std::slice::from_ref(one),
                };
                for v in list {
                    let value = match v {
                        Value::Null => continue,
                        Value::String(t) => PartValue::Text(t.clone()),
                        Value::Number(_) | Value::Bool(_) => PartValue::Text(v.to_string()),
                        Value::Object(o) if o.contains_key("file") => {
                            if let Some(extra) = o.keys().find(|k| !matches!(k.as_str(), "file" | "name" | "type")) {
                                return Err(failed(format!("multipart field {k:?}: a file part has file, name and type, not {extra:?}")));
                            }
                            let name = match o.get("name") {
                                None | Some(Value::Null) => None,
                                Some(Value::String(n)) if !n.is_empty() && n.len() <= 255 && !n.chars().any(char::is_control) => Some(n.clone()),
                                Some(other) => return Err(failed(format!("multipart field {k:?}: name wants a file name, not {other}"))),
                            };
                            files += 1;
                            PartValue::File { file: handle_of(&o["file"], &format!("multipart field {k:?}"))?, name, kind: type_of(o.get("type"), &format!("multipart field {k:?}:"))? }
                        }
                        _ => return Err(failed(format!("multipart field {k:?} wants text, a number, true/false or {{\"file\" handle}}"))),
                    };
                    if let PartValue::Text(t) = &value {
                        text += k.len() + t.len();
                    }
                    parts.push(Part { name: k.clone(), value });
                }
            }
            if files > MAX_PARTS {
                return Err(failed(format!("multipart sends at most {MAX_PARTS} files, not {files}")));
            }
            if text > MAX_REQUEST {
                return Err(failed(format!("multipart's text is {} KB, more than {} KB", text >> 10, MAX_REQUEST >> 10)));
            }
            Ok(Some(Upload::Multipart(parts)))
        }
    }
}

/// An upload as JSON, for the browser (web/http.js builds the body):
/// `{"file" h "type" t}` or `{"multipart" [[name {"text" s}|{"file" h "name" n "type" t}] ...]}`.
#[allow(dead_code)] // the browser's (web/engine/src/http.rs)
pub fn upload_json(u: &Upload) -> Value {
    match u {
        Upload::File { file, kind } => json!({"file": file, "type": kind}),
        Upload::Multipart(parts) => json!({"multipart": parts.iter().map(|p| match &p.value {
            PartValue::Text(t) => json!([p.name, {"text": t}]),
            PartValue::File { file, name, kind } => json!([p.name, {"file": file, "name": name, "type": kind}]),
        }).collect::<Vec<_>>()}),
    }
}

/// The content type of a file called `name`, by its extension, for an
/// upload the game gave no `"type"`.
pub fn guess_type(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "mp3" => "audio/mpeg",
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "zip" | "gay" => "application/zip",
        "pdf" => "application/pdf",
        "json" => "application/json",
        "yaml" | "yml" => "application/yaml",
        "txt" | "md" => "text/plain",
        "csv" => "text/csv",
        _ => "application/octet-stream",
    }
}

/// Where a picked file is, by its handle (crates/gay-desktop/src/file_dialogs.rs `picked`, set by
/// the desktop binary). Unset, uploads fail.
pub static PICKED: std::sync::OnceLock<fn(&str) -> Option<std::path::PathBuf>> = std::sync::OnceLock::new();

/// A picked file's bytes and name ([`PICKED`]).
#[cfg(not(target_arch = "wasm32"))]
pub fn picked_bytes(handle: &str) -> Result<(Vec<u8>, String), String> {
    let path = PICKED.get().and_then(|find| find(handle)).ok_or_else(|| format!("no picked file {handle:?} (handles last until the game closes; pick it again with open-file \"as\" \"file\")"))?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let size = std::fs::metadata(&path).map_err(|e| format!("the picked file {name}: {e}"))?.len();
    if size > MAX_UPLOAD {
        return Err(format!("the picked file {name} is {} MB, more than {} MB", size >> 20, MAX_UPLOAD >> 20));
    }
    // Read no more than the cap, should the file have grown since.
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(std::fs::File::open(&path).map_err(|e| format!("the picked file {name}: {e}"))?, MAX_UPLOAD + 1), &mut bytes).map_err(|e| format!("the picked file {name}: {e}"))?;
    if bytes.len() as u64 > MAX_UPLOAD {
        return Err(format!("the picked file {name} is more than {} MB", MAX_UPLOAD >> 20));
    }
    Ok((bytes, name))
}

/// Reads a picked file by its handle: its bytes and name.
#[cfg(not(target_arch = "wasm32"))]
pub type ReadPicked<'a> = &'a dyn Fn(&str) -> Result<(Vec<u8>, String), String>;

/// The body and content type of an upload, its files read now.
#[cfg(not(target_arch = "wasm32"))]
pub fn upload_body(u: &Upload, read: ReadPicked<'_>) -> Result<(String, Vec<u8>), String> {
    match u {
        Upload::File { file, kind } => {
            let (bytes, name) = read(file)?;
            Ok((kind.clone().unwrap_or_else(|| guess_type(&name).to_string()), bytes))
        }
        Upload::Multipart(parts) => {
            use std::hash::{BuildHasher, Hasher};
            let salt = std::collections::hash_map::RandomState::new().build_hasher().finish();
            let boundary = format!("----gay-engine-{salt:016x}");
            // Quotes and line breaks in names are escaped as browsers do.
            let quote = |s: &str| s.replace('"', "%22").replace('\r', "%0D").replace('\n', "%0A");
            let mut body = Vec::new();
            for p in parts {
                body.extend_from_slice(format!("--{boundary}\r\ncontent-disposition: form-data; name=\"{}\"", quote(&p.name)).as_bytes());
                match &p.value {
                    PartValue::Text(t) => {
                        body.extend_from_slice(b"\r\n\r\n");
                        body.extend_from_slice(t.as_bytes());
                    }
                    PartValue::File { file, name, kind } => {
                        let (bytes, own) = read(file)?;
                        let name = name.clone().unwrap_or(own);
                        let kind = kind.clone().unwrap_or_else(|| guess_type(&name).to_string());
                        body.extend_from_slice(format!("; filename=\"{}\"\r\ncontent-type: {kind}\r\n\r\n", quote(&name)).as_bytes());
                        body.extend_from_slice(&bytes);
                        if body.len() as u64 > MAX_UPLOAD + MAX_REQUEST as u64 {
                            return Err(format!("the multipart body is more than {} MB", MAX_UPLOAD >> 20));
                        }
                    }
                }
                body.extend_from_slice(b"\r\n");
            }
            body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
            Ok((format!("multipart/form-data; boundary={boundary}"), body))
        }
    }
}

/// `"form" {name value}` as an application/x-www-form-urlencoded body, in
/// the map's order: values are text, numbers or true/false (a list sends
/// the name once per item); nil leaves the field out.
fn form_body(form: &Value) -> Result<String, Value> {
    let Value::Object(m) = form else { return Err(failed("form wants a map of fields")) };
    let mut out = url::form_urlencoded::Serializer::new(String::new());
    for (k, v) in m {
        let list = match v {
            Value::Array(items) => items.as_slice(),
            one => std::slice::from_ref(one),
        };
        for v in list {
            match v {
                Value::Null => {}
                Value::String(t) => {
                    out.append_pair(k, t);
                }
                Value::Number(_) | Value::Bool(_) => {
                    out.append_pair(k, &v.to_string());
                }
                _ => return Err(failed(format!("form field {k:?} wants text, a number or true/false"))),
            }
        }
    }
    Ok(out.finish())
}

/// A name a pack loaded with `"as" "pack"` can have: a package name
/// (crates/gay-formats/src/package.rs `valid_name`).
fn pack_name_ok(n: &str) -> bool {
    let mut c = n.chars();
    c.next().is_some_and(|f| f.is_ascii_alphanumeric()) && c.all(|ch| ch.is_ascii_alphanumeric() || "-_.".contains(ch)) && n.len() <= 64
}

/// The content type of a checked POST's body.
pub fn content_type(req: &Request) -> &'static str {
    if req.form { "application/x-www-form-urlencoded" } else { "application/json" }
}

/// The answer for an image that came back and decoded: its name and size.
pub fn image_answer(status: u16, name: &str, w: u32, h: u32) -> Value {
    json!({"ok": (200..300).contains(&status), "status": status, "image": name, "size": [w, h]})
}

/// The answer for an `"as" "image"` response's bytes: decoded (PNG or
/// JPEG) for a 2xx status; any other status answers as a plain response.
pub fn image_response(status: u16, name: &str, bytes: &[u8]) -> Answer {
    if !(200..300).contains(&status) {
        return answer(status, &String::from_utf8_lossy(bytes)).into();
    }
    match crate::load::load::<crate::load_media::NetImage>(bytes) {
        Ok(img) => match img.size() {
            (w, h) if w > MAX_IMAGE_SIDE || h > MAX_IMAGE_SIDE => {
                json!({"ok": false, "status": status, "error": format!("http: the image is {w} x {h}, more than {MAX_IMAGE_SIDE} a side")}).into()
            }
            (w, h) => Answer { value: image_answer(status, name, w, h), image: Some((name.to_string(), img)), pack: None },
        },
        Err(e) => json!({"ok": false, "status": status, "error": format!("http: the image: {e}")}).into(),
    }
}

/// The answer for a response: its status, and the body as JSON (or text).
pub fn answer(status: u16, text: &str) -> Value {
    // HttpAnswer never fails: a body that isn't JSON is kept as text.
    crate::load::load::<crate::load::HttpAnswer>((status, text)).map(|a| a.0).unwrap_or(Value::Null)
}

/// How requests go out: [`Threads`] natively; `fetch` in the browser
/// (crates/gay-core/src/platform.rs). `send` starts one and returns; `reply` gets its answer
/// (an [`answer`], or a [`failed`] one) once, from any thread.
pub trait Transport {
    fn send(&self, req: Request, reply: Box<dyn FnOnce(Answer) + Send>);
}

/// Each request on its own thread, through ureq.
#[cfg(feature = "ureq")]
pub struct Threads;

#[cfg(feature = "ureq")]
impl Transport for Threads {
    fn send(&self, req: Request, reply: Box<dyn FnOnce(Answer) + Send>) {
        std::thread::spawn(move || reply(send(&req)));
    }
}

fn default_transport() -> Option<Box<dyn Transport>> {
    #[cfg(feature = "ureq")]
    return Some(Box::new(Threads));
    #[cfg(not(feature = "ureq"))]
    return None;
}

/// The certificates HTTPS answers may chain to: the system's, loaded once.
/// `SSL_CERT_FILE` and `SSL_CERT_DIR` replace the system store when set, as
/// for curl, git and the relay's `wss://`. With no system certificates at
/// all (a bare container), the Mozilla roots bundled with ureq.
#[cfg(feature = "ureq")]
fn roots() -> &'static ureq::tls::RootCerts {
    static ROOTS: std::sync::OnceLock<ureq::tls::RootCerts> = std::sync::OnceLock::new();
    ROOTS.get_or_init(|| {
        // Unreadable files in the store are skipped, as the relay does.
        let found = rustls_native_certs::load_native_certs();
        system_roots(found.certs.iter().map(|c| c.as_ref()))
    })
}

/// The roots from these system certificates (DER), or the Mozilla roots
/// when there are none.
#[cfg(feature = "ureq")]
fn system_roots<'a>(certs: impl Iterator<Item = &'a [u8]>) -> ureq::tls::RootCerts {
    let certs: Vec<_> = certs.map(|der| ureq::tls::Certificate::from_der(der).to_owned()).collect();
    if certs.is_empty() {
        ureq::tls::RootCerts::WebPki
    } else {
        ureq::tls::RootCerts::new_with_certs(&certs)
    }
}

/// Send one request and wait for its answer (on a request's own thread,
/// which also decodes an image).
#[cfg(feature = "ureq")]
pub fn send(req: &Request) -> Answer {
    if let Some(ask) = req.pack.as_ref().filter(|a| a.game && a.hash.is_some())
        && let Some(v) = GAME_KEPT.get().and_then(|kept| kept(ask))
    {
        return v.into();
    }
    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_global(Some(req.timeout))
        .user_agent(format!("gay-engine/{}", crate::version::VERSION))
        .tls_config(ureq::tls::TlsConfig::builder().root_certs(roots().clone()).build())
        .build();
    let agent: ureq::Agent = if req.public_only {
        ureq::Agent::with_parts(config, ureq::unversioned::transport::DefaultConnector::default(), PublicResolver::default())
    } else {
        config.into()
    };
    let result = if req.post {
        let upload = match &req.upload {
            Some(u) => match upload_body(u, &picked_bytes) {
                Ok(b) => Some(b),
                Err(e) => return failed(e).into(),
            },
            None => None,
        };
        let kind = upload.as_ref().map_or(content_type(req), |(k, _)| k.as_str());
        let mut r = agent.post(&req.url).header("accept", "application/json").header("content-type", kind);
        for (k, v) in &req.headers {
            r = r.header(k, v);
        }
        match &upload {
            Some((_, bytes)) => r.send(&bytes[..]),
            None => r.send(req.body.as_deref().unwrap_or("null")),
        }
    } else {
        let accept = if req.image.is_some() {
            "image/png,image/jpeg"
        } else if req.pack.is_some() {
            "application/zip,application/octet-stream"
        } else {
            "application/json"
        };
        let mut r = agent.get(&req.url).header("accept", accept);
        for (k, v) in &req.headers {
            r = r.header(k, v);
        }
        r.call()
    };
    match result {
        Ok(mut resp) => {
            let status = resp.status().as_u16();
            let length = resp.headers().get("content-length").and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
            let mut dl = Download::new(req, &Limits::DESKTOP);
            let game = req.pack.as_ref().filter(|a| a.game && (200..300).contains(&status));
            let keep = match game {
                Some(_) => match GAME_PACK.get() {
                    Some(keep) => Some(keep),
                    None => return failed("game packages can't be loaded here").into(),
                },
                None => None,
            };
            if keep.is_some() {
                // The keeper writes the package to disk itself, as it reads it.
                dl = dl.spool(Box::new(std::io::sink()));
            }
            if dl.head(status, length) == Step::Stop {
                return dl.finish().answer();
            }
            let mut body = download::Metered { body: resp.body_mut().as_reader(), dl, progress: game.map(|a| a.progress.clone()) };
            if let (Some(keep), Some(ask)) = (keep, game) {
                body.show();
                let v = keep(&mut body, ask, status);
                return if body.dl.failed() { body.dl.finish().answer() } else { v.into() };
            }
            let mut buf = vec![0u8; 64 << 10];
            while std::io::Read::read(&mut body, &mut buf).is_ok_and(|n| n > 0) {}
            body.dl.finish().answer()
        }
        Err(err) => failed(explain(err.to_string())).into(),
    }
}

/// Resolves names as ureq does, then drops this machine's and its network's
/// addresses ([`local_ip`]): a sandboxed game's request can't reach them
/// through a name that points there.
#[cfg(feature = "ureq")]
#[derive(Debug, Default)]
struct PublicResolver(ureq::unversioned::resolver::DefaultResolver);

#[cfg(feature = "ureq")]
impl ureq::unversioned::resolver::Resolver for PublicResolver {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: ureq::unversioned::transport::NextTimeout,
    ) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        let mut all = self.0.resolve(uri, config, timeout)?;
        // The proxy the player set up (HTTPS_PROXY) is theirs to point
        // anywhere; behind one, the request's own name was checked as
        // written (`Http::public`) and the proxy resolves it.
        if config.proxy().is_some_and(|p| uri.host() == Some(p.host()) && uri.port_u16().unwrap_or(p.port()) == p.port()) {
            return Ok(all);
        }
        let mut kept = 0;
        for i in 0..all.len() {
            if !local_ip(&all[i].ip()) {
                all.swap(kept, i);
                kept += 1;
            }
        }
        all.truncate(kept);
        if all.is_empty() {
            return Err(ureq::Error::HostNotFound);
        }
        Ok(all)
    }
}

/// Say what to do when no trusted certificate vouches for the server.
#[cfg(feature = "ureq")]
fn explain(msg: String) -> String {
    if msg.contains("invalid peer certificate") {
        format!("{msg} (no trusted certificate vouches for this server; behind a TLS-inspecting proxy, trust its CA in the system store or set SSL_CERT_FILE to a PEM file with it)")
    } else {
        msg
    }
}

/// The requests of one game: checked, out, and answered.
pub struct Http {
    /// Send requests (an interactive run). Otherwise checked requests are
    /// dropped, and recorded inputs bring their answers.
    pub live: bool,
    /// Checked requests not sent yet.
    queued: Vec<Request>,
    /// Answers that need no network (a bad request), for the next input.
    now: Map<String, Value>,
    /// Answers that came back, for the next input.
    ready: Map<String, Value>,
    /// Online requests: sent, never answered (see `send_unanswered`).
    unanswered: Vec<Request>,
    /// How many of those are still out.
    unanswered_out: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    out: usize,
    /// A restart (init again) forgets requests from before it.
    generation: u64,
    tx: Sender<(u64, String, Answer)>,
    rx: Receiver<(u64, String, Answer)>,
    /// Pictures that came back for `"as" "image"` requests, for the
    /// renderer (`Game::take_http_images`), by name.
    pub images: Vec<(String, crate::load_media::NetImage)>,
    /// Asset packs that came back for `"as" "pack"` requests and passed
    /// [`PACK_CHECK`], to mount (src/packages/runtime_packs.rs).
    pub packs: Vec<CheckedPack>,
    /// How requests go out (None: they fail).
    pub transport: Option<Box<dyn Transport>>,
    /// The game's stored secrets, by name, for headers that name one.
    pub secrets: Box<dyn SecretStore>,
    /// Requests waiting for the secrets store to open (queued, unanswered).
    held: (Vec<Request>, Vec<Request>),
    /// Game packages coming: request id, progress, and the progress the
    /// game last saw (`input.http-progress`).
    downloads: Vec<(String, Progress, (u64, u64))>,
    /// Requests go only to public addresses: none to this machine or its
    /// network, by name ([`local_name`]) or as resolved ([`local_ip`]). A
    /// sandboxed game's (src/sandbox.rs).
    pub public_only: bool,
}

impl Default for Http {
    fn default() -> Self {
        let (tx, rx) = channel();
        Http { live: false, queued: Vec::new(), now: Map::new(), ready: Map::new(), unanswered: Vec::new(), unanswered_out: Default::default(), out: 0, generation: 0, tx, rx, images: Vec::new(), packs: Vec::new(), transport: default_transport(), secrets: Box::new(std::collections::BTreeMap::new()), held: Default::default(), downloads: Vec::new(), public_only: false }
    }
}

impl Http {
    /// Forget every request: a restart.
    pub fn reset(&mut self) {
        self.generation += 1;
        self.queued.clear();
        self.unanswered.clear();
        self.held.0.clear();
        self.held.1.clear();
        self.now.clear();
        self.ready.clear();
        self.images.clear();
        self.packs.clear();
        self.downloads.clear();
    }

    /// Before an update: when not live, forget what no input will answer (a
    /// hosted game, whose inputs never carry http), so nothing piles up. A
    /// live game's queue waits for the next pump.
    pub fn settle(&mut self) {
        if !self.live {
            self.queued.clear();
            self.now.clear();
        }
    }

    /// Take the `http` effects out of fx: check each, and queue it or note
    /// its answer. Returns the other effects. Offline only: online games send
    /// from a settled tick instead (`Game::take_http`, `send_unanswered`).
    pub fn take(&mut self, fx: Vec<Value>, allow: &[String]) -> Vec<Value> {
        let (reqs, rest): (Vec<Value>, Vec<Value>) = fx.into_iter().partition(is_effect);
        if reqs.is_empty() {
            return rest;
        }
        for e in &reqs {
            match check(e, allow).and_then(|r| self.public(r)) {
                Ok(r) => self.queued.push(r),
                Err(a) => {
                    eprintln!("[http] {}: {}", request_id(e), a["error"].as_str().unwrap_or(""));
                    self.now.insert(request_id(e), a);
                }
            }
        }
        rest
    }

    /// Online: check an `http` effect of a settled tick and send it, with
    /// nobody told the answer (a refused request is only logged). The caller
    /// has chosen the one machine that sends.
    pub fn send_unanswered(&mut self, e: &Value, allow: &[String]) {
        match check(e, allow).and_then(|r| self.public(r)) {
            Ok(r) => self.unanswered.push(r),
            Err(a) => eprintln!("[http] {}: {}", request_id(e), a["error"].as_str().unwrap_or("")),
        }
        self.pump();
    }

    /// With [`Http::public_only`]: refuse a request to this machine or its
    /// network by name, and mark it to refuse one that resolves there.
    fn public(&self, mut r: Request) -> Result<Request, Value> {
        if !self.public_only {
            return Ok(r);
        }
        let host = url::Url::parse(&r.url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
        if local_name(&host) {
            return Err(failed(format!("{host} is this machine or its network, which a sandboxed game can't reach")));
        }
        r.public_only = true;
        Ok(r)
    }

    /// Send the queued requests (when live), and collect the answers that
    /// came back.
    pub fn pump(&mut self) {
        use std::sync::atomic::Ordering::Relaxed;
        let mut unanswered = std::mem::take(&mut self.held.1);
        unanswered.append(&mut self.unanswered);
        for mut r in unanswered {
            let Some(transport) = self.transport.as_ref().filter(|_| self.live) else { continue };
            match fill_from(&mut r, self.secrets.as_mut()) {
                Ok(true) => {}
                Ok(false) => {
                    self.held.1.push(r);
                    continue;
                }
                Err(a) => {
                    eprintln!("[http] {}: {}", r.id, a["error"].as_str().unwrap_or(""));
                    continue;
                }
            }
            if self.unanswered_out.load(Relaxed) >= MAX_IN_FLIGHT {
                eprintln!("[http] {}: more than {MAX_IN_FLIGHT} requests out at once", r.id);
                continue;
            }
            self.unanswered_out.fetch_add(1, Relaxed);
            let out = self.unanswered_out.clone();
            transport.send(r, Box::new(move |_| {
                out.fetch_sub(1, Relaxed);
            }));
        }
        let mut queued = std::mem::take(&mut self.held.0);
        queued.append(&mut self.queued);
        for mut r in queued {
            if !self.live {
                // A replay, shot or test: the recording answers it, if anything.
                continue;
            }
            match fill_from(&mut r, self.secrets.as_mut()) {
                Ok(true) => {}
                Ok(false) => {
                    self.held.0.push(r);
                    continue;
                }
                Err(a) => {
                    eprintln!("[http] {}: {}", r.id, a["error"].as_str().unwrap_or(""));
                    self.now.insert(r.id.clone(), a);
                    continue;
                }
            }
            if self.out >= MAX_IN_FLIGHT {
                self.now.insert(r.id.clone(), failed(format!("more than {MAX_IN_FLIGHT} requests out at once")));
                continue;
            }
            let Some(transport) = &self.transport else {
                self.now.insert(r.id.clone(), failed("no network here"));
                continue;
            };
            self.out += 1;
            if let Some(ask) = r.pack.as_ref().filter(|a| a.game) {
                self.downloads.push((r.id.clone(), ask.progress.clone(), (u64::MAX, 0)));
            }
            let (tx, generation, id) = (self.tx.clone(), self.generation, r.id.clone());
            transport.send(r, Box::new(move |a| {
                let _ = tx.send((generation, id, a));
            }));
        }
        while let Ok((generation, id, a)) = self.rx.try_recv() {
            self.out = self.out.saturating_sub(1);
            if generation == self.generation {
                self.downloads.retain(|(d, _, _)| *d != id);
                self.images.extend(a.image);
                let value = match a.pack {
                    Some(p) => {
                        let status = p.status;
                        match PACK_CHECK.get().map(|check| check(p)) {
                            Some(Ok((pack, value))) => {
                                self.packs.push(pack);
                                value
                            }
                            Some(Err(e)) => json!({"ok": false, "status": status, "error": format!("http: the pack: {e}")}),
                            None => failed("asset packs can't be loaded here"),
                        }
                    }
                    None => a.value,
                };
                self.ready.insert(id, value);
            }
        }
    }

    /// Is there an answer for the next input (or a request to send)? Pumps.
    pub fn waiting(&mut self) -> bool {
        self.pump();
        !self.now.is_empty() || !self.ready.is_empty() || self.downloads.iter().any(|(_, p, seen)| p.get() != *seen)
    }

    /// Requests sent and not answered yet.
    #[cfg(test)]
    pub fn out(&self) -> usize {
        self.out
    }

    /// Put the answers into input.http. An input that already has http (a
    /// replay) keeps its recorded answers.
    pub fn answer(&mut self, input: &mut Value) {
        self.pump();
        if !input.is_object() {
            return;
        }
        if !self.downloads.is_empty() && input.get("http-progress").is_none() {
            let mut all = Map::new();
            for (id, p, seen) in &mut self.downloads {
                *seen = p.get();
                all.insert(id.clone(), json!({"got": seen.0, "size": if seen.1 > 0 { json!(seen.1) } else { Value::Null }}));
            }
            input["http-progress"] = Value::Object(all);
        }
        if self.now.is_empty() && self.ready.is_empty() {
            return;
        }
        let mut all = std::mem::take(&mut self.now);
        all.extend(std::mem::take(&mut self.ready));
        if input.get("http").is_none() {
            input["http"] = Value::Object(all);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn allow(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn ok(e: Value, list: &[&str]) -> Request {
        check(&e, &allow(list)).unwrap_or_else(|a| panic!("{e} refused: {a}"))
    }

    fn err(e: Value, list: &[&str]) -> String {
        match check(&e, &allow(list)) {
            Ok(r) => panic!("{e} allowed: {r:?}"),
            Err(a) => a["error"].as_str().unwrap().to_string(),
        }
    }

    #[test]
    fn secrets_go_into_headers_only_as_the_request_leaves() {
        let a = allow(&["h.dev"]);
        let e = json!({"http": "get", "url": "https://h.dev/", "headers": {"Authorization": {"secret": "github"}, "X-A": "1"}});
        let mut r = check(&e, &a).unwrap();
        assert_eq!(r.headers, vec![("X-A".into(), "1".into())]);
        assert_eq!(r.secrets, vec![("Authorization".into(), "github".into())]);
        let mut none = r.clone();
        let missing = fill_secrets(&mut none, &|_| None).unwrap_err();
        assert!(missing["error"].as_str().unwrap().contains("no secret named \"github\""), "{missing}");
        fill_secrets(&mut r, &|n| (n == "github").then(|| "Bearer ghp_x".to_string())).unwrap();
        assert!(r.secrets.is_empty());
        assert!(r.headers.contains(&("Authorization".into(), "Bearer ghp_x".into())));
        assert!(err(json!({"http": "get", "url": "https://h.dev/", "headers": {"A": {"secret": "a b"}}}), &["h.dev"]).contains("name"));
        assert!(err(json!({"http": "get", "url": "https://h.dev/", "headers": {"A": {"secret": "a", "x": 1}}}), &["h.dev"]).contains("wants a string"));
        assert!(err(json!({"http": "get", "url": "https://h.dev/", "headers": {"Cookie": {"secret": "a"}}}), &["h.dev"]).contains("itself"));
    }

    #[test]
    fn secret_effects() {
        let set = |v: Value| secret_effect(&json!({"secret": "set", "name": "github", "value": v}));
        assert_eq!(set(json!("ghp_x")), Ok(("github".into(), Some("ghp_x".into()))));
        assert_eq!(set(Value::Null), Ok(("github".into(), None)));
        assert_eq!(set(json!("")), Ok(("github".into(), None)));
        assert!(set(json!("a\nb")).unwrap_err().contains("line break"));
        assert!(set(json!(7)).unwrap_err().contains("string"));
        assert!(set(json!("x".repeat(MAX_SECRET + 1))).unwrap_err().contains("longer"));
        assert!(secret_effect(&json!({"secret": "get", "name": "github"})).unwrap_err().contains("unknown"));
        assert!(secret_effect(&json!({"secret": "set", "name": ""})).unwrap_err().contains("name"));
    }

    /// A live game fills the header from its secrets as it sends; a missing
    /// secret answers the request at once.
    #[test]
    fn a_live_game_sends_its_secret() {
        struct Seen(std::sync::Arc<std::sync::Mutex<Vec<Request>>>);
        impl Transport for Seen {
            fn send(&self, req: Request, reply: Box<dyn FnOnce(Answer) + Send>) {
                self.0.lock().unwrap().push(req);
                reply(json!({"ok": true}).into());
            }
        }
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut h = Http { live: true, transport: Some(Box::new(Seen(seen.clone()))), ..Http::default() };
        h.secrets = Box::new(std::collections::BTreeMap::from([("api".to_string(), "k1".to_string())]));
        let fx = vec![
            json!({"http": "get", "id": "a", "url": "https://h.dev/", "headers": {"X-Key": {"secret": "api"}}}),
            json!({"http": "get", "id": "b", "url": "https://h.dev/", "headers": {"X-Key": {"secret": "gone"}}}),
        ];
        h.take(fx, &allow(&["h.dev"]));
        let mut input = json!({});
        h.answer(&mut input);
        assert_eq!(seen.lock().unwrap()[0].headers, vec![("X-Key".to_string(), "k1".to_string())]);
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert!(input["http"]["b"]["error"].as_str().unwrap().contains("no secret named \"gone\""), "{input}");
        assert_eq!(input["http"]["a"], json!({"ok": true}));
    }

    #[test]
    fn form_bodies() {
        let r = ok(json!({"http": "post", "url": "https://h.dev/t", "form": {"code": "a b&c", "n": 2, "skip": null, "s": ["x", "y"]}}), &["h.dev"]);
        assert!(r.form);
        assert_eq!(r.body.as_deref(), Some("code=a+b%26c&n=2&s=x&s=y"));
        assert_eq!(content_type(&r), "application/x-www-form-urlencoded");
        let j = ok(json!({"http": "post", "url": "https://h.dev/t", "body": {"a": 1}}), &["h.dev"]);
        assert_eq!((j.form, content_type(&j)), (false, "application/json"));
        assert!(err(json!({"http": "get", "url": "https://h.dev/t", "form": {"a": "1"}}), &["h.dev"]).contains("a get has no form"));
        assert!(err(json!({"http": "post", "url": "https://h.dev/t", "form": {"a": "1"}, "body": 1}), &["h.dev"]).contains("not both"));
        assert!(err(json!({"http": "post", "url": "https://h.dev/t", "form": {"a": {"b": 1}}}), &["h.dev"]).contains("form field \"a\""));
        assert!(err(json!({"http": "post", "url": "https://h.dev/t", "form": "a=1"}), &["h.dev"]).contains("form wants a map"));
    }

    #[test]
    fn uploads_are_checked() {
        let at = &["h.dev"];
        let url = "https://h.dev/up";
        let raw = ok(json!({"http": "post", "url": url, "file": "file-1-ab12cd34", "type": "image/png"}), at);
        assert_eq!((raw.body.clone(), raw.upload.clone()), (None, Some(Upload::File { file: "file-1-ab12cd34".into(), kind: Some("image/png".into()) })));
        assert_eq!(upload_json(raw.upload.as_ref().unwrap()), json!({"file": "file-1-ab12cd34", "type": "image/png"}));
        // Keys written sorted: fields go in map order, sorted or (workspace builds, #714) as written.
        let m = ok(json!({"http": "post", "url": url, "multipart": {"n": 2, "photo": {"file": "file-2-00ff00ff", "name": "c.png"}, "skip": null, "tag": ["a", "b"], "title": "cat"}}), at);
        let Some(Upload::Multipart(parts)) = &m.upload else { panic!("{m:?}") };
        let names: Vec<&str> = parts.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["n", "photo", "tag", "tag", "title"]);
        assert_eq!(parts[1].value, PartValue::File { file: "file-2-00ff00ff".into(), name: Some("c.png".into()), kind: None });
        assert_eq!(upload_json(m.upload.as_ref().unwrap())["multipart"][0], json!(["n", {"text": "2"}]));
        for (e, why) in [
            (json!({"http": "get", "url": url, "file": "file-1-a"}), "a get sends no file"),
            (json!({"http": "post", "url": url, "file": "file-1-a", "body": 1}), "one of body, form, file or multipart"),
            (json!({"http": "post", "url": url, "file": "file-1-a", "multipart": {}}), "one of body, form, file or multipart"),
            (json!({"http": "post", "url": url, "file": "../etc/passwd"}), "wants the handle"),
            (json!({"http": "post", "url": url, "file": 3}), "wants the handle"),
            (json!({"http": "post", "url": url, "file": "file-1-a", "type": "png"}), "content type like"),
            (json!({"http": "post", "url": url, "file": "file-1-a", "type": "a/b\r\nx: y"}), "content type like"),
            (json!({"http": "post", "url": url, "body": 1, "type": "image/png"}), "goes with \"file\""),
            (json!({"http": "post", "url": url, "multipart": "a=1"}), "a map of fields"),
            (json!({"http": "post", "url": url, "multipart": {"a": {"b": 1}}}), "multipart field \"a\" wants"),
            (json!({"http": "post", "url": url, "multipart": {"a": {"file": "file-1-a", "size": 1}}}), "not \"size\""),
            (json!({"http": "post", "url": url, "multipart": {"a": "x".repeat(MAX_REQUEST + 1)}}), "more than 64 KB"),
            (json!({"http": "post", "url": url, "multipart": {"a": vec![json!({"file": "file-1-a"}); MAX_PARTS + 1]}}), "at most 16 files"),
        ] {
            let got = err(e.clone(), at);
            assert!(got.contains(why), "{e}: {got}");
        }
    }

    #[test]
    fn upload_bodies_are_built_from_the_picked_files() {
        let read = |h: &str| -> Result<(Vec<u8>, String), String> {
            match h {
                "file-1-a" => Ok((vec![0, 255, 1], "cat.PNG".into())),
                "file-2-b" => Ok((b"hi".to_vec(), "notes".into())),
                _ => Err(format!("no picked file {h:?}")),
            }
        };
        let (kind, body) = upload_body(&Upload::File { file: "file-1-a".into(), kind: None }, &read).unwrap();
        assert_eq!((kind.as_str(), body), ("image/png", vec![0, 255, 1]));
        let (kind, _) = upload_body(&Upload::File { file: "file-2-b".into(), kind: None }, &read).unwrap();
        assert_eq!(kind, "application/octet-stream");
        let (kind, _) = upload_body(&Upload::File { file: "file-2-b".into(), kind: Some("text/plain".into()) }, &read).unwrap();
        assert_eq!(kind, "text/plain");
        assert!(upload_body(&Upload::File { file: "file-9-z".into(), kind: None }, &read).unwrap_err().contains("no picked file"));
        let parts = vec![
            Part { name: "ti\"tle".into(), value: PartValue::Text("a cat".into()) },
            Part { name: "photo".into(), value: PartValue::File { file: "file-1-a".into(), name: None, kind: None } },
            Part { name: "doc".into(), value: PartValue::File { file: "file-2-b".into(), name: Some("n.txt".into()), kind: Some("text/markdown".into()) } },
        ];
        let (kind, body) = upload_body(&Upload::Multipart(parts), &read).unwrap();
        let boundary = kind.strip_prefix("multipart/form-data; boundary=").unwrap();
        let mut want = format!("--{boundary}\r\ncontent-disposition: form-data; name=\"ti%22tle\"\r\n\r\na cat\r\n").into_bytes();
        want.extend_from_slice(format!("--{boundary}\r\ncontent-disposition: form-data; name=\"photo\"; filename=\"cat.PNG\"\r\ncontent-type: image/png\r\n\r\n").as_bytes());
        want.extend_from_slice(&[0, 255, 1]);
        want.extend_from_slice(format!("\r\n--{boundary}\r\ncontent-disposition: form-data; name=\"doc\"; filename=\"n.txt\"\r\ncontent-type: text/markdown\r\n\r\nhi\r\n--{boundary}--\r\n").as_bytes());
        assert_eq!(String::from_utf8_lossy(&body), String::from_utf8_lossy(&want));
    }

    /// A sandboxed game's uploads go only where its other requests may: a
    /// host off the allow-list, or this machine, is refused before any
    /// file is read.
    #[test]
    fn a_sandboxed_upload_obeys_the_allow_list() {
        let up = |url: &str| json!({"http": "post", "id": "up", "url": url, "file": "file-1-ab12cd34"});
        assert!(err(up("https://elsewhere.dev/up"), &["h.dev"]).contains("not in config() http"));
        let mut h = Http { public_only: true, ..Http::default() };
        h.take(vec![up("http://127.0.0.1:9/up")], &allow(&["127.0.0.1:9"]));
        let mut i = json!({});
        h.answer(&mut i);
        assert!(i["http"]["up"]["error"].as_str().unwrap().contains("this machine or its network"), "{i}");
    }

    /// A file picked with open-file "as" "file" goes out as the body, read
    /// only as the request leaves; a handle nobody was given fails.
    #[test]
    #[cfg(feature = "ureq")]
    fn a_live_upload_sends_the_picked_file() {
        // The one file this test picked (the engine's are its dialogs').
        fn picked(handle: &str) -> Option<std::path::PathBuf> {
            (handle == "file-1-cat").then(|| std::env::temp_dir().join(format!("gay-upload-{}", std::process::id())).join("cat.png"))
        }
        let _ = PICKED.set(picked);
        let dir = std::env::temp_dir().join(format!("gay-upload-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let at = dir.join("cat.png");
        std::fs::write(&at, [0x89, b'P', b'N', b'G', 0, 1, 2]).unwrap();
        let handle = "file-1-cat";
        let (port, server) = serve_once("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"id\": 42 }");
        let mut h = Http { live: true, ..Http::default() };
        let host = format!("127.0.0.1:{port}");
        let url = format!("http://{host}/media");
        h.take(vec![json!({"http": "post", "id": "up", "url": url, "file": handle}), json!({"http": "post", "id": "gone", "url": url, "file": "file-0-00000000"})], &allow(&[&host]));
        h.pump();
        let got = server.join().unwrap();
        assert!(got.starts_with("POST /media HTTP/1.1"), "{got}");
        assert!(got.to_ascii_lowercase().contains("content-type: image/png"), "{got}");
        assert!(got.ends_with("PNG\0\u{1}\u{2}"), "{got:?}");
        let start = std::time::Instant::now();
        let mut answers = Map::new();
        while answers.len() < 2 {
            assert!(start.elapsed() < Duration::from_secs(5), "no answer: {answers:?}");
            let mut input = json!({});
            h.answer(&mut input);
            if let Some(Value::Object(m)) = input.get("http") {
                answers.extend(m.clone());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(answers["up"], json!({"ok": true, "status": 200, "body": {"id": 42}}));
        assert!(answers["gone"]["error"].as_str().is_some_and(|e| e.contains("no picked file")), "{answers:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hosts_on_the_list_pass() {
        let get = |u: &str| json!({"http": "get", "url": u});
        ok(get("https://api.example.com/top"), &["api.example.com"]);
        ok(get("https://API.Example.com:8443/top"), &["api.example.com"]);
        ok(get("http://localhost:8787/x"), &["localhost:8787"]);
        ok(get("https://eu.scores.dev/x"), &["*.scores.dev"]);
        ok(get("https://example.com/"), &["example.com:443"]);
        ok(get("http://[::1]:9000/"), &["[::1]:9000"]);
        assert!(err(get("http://localhost:8788/x"), &["localhost:8787"]).contains("localhost:8788 is not in config() http"));
        assert!(err(get("https://scores.dev/x"), &["*.scores.dev"]).contains("not in config"));
        assert!(err(get("https://evil.com/?api.example.com"), &["api.example.com"]).contains("not in config"));
        assert!(err(get("https://api.example.com.evil.com/"), &["api.example.com"]).contains("not in config"));
        assert!(err(get("http://example.com/"), &["example.com:443"]).contains("not in config"));
        assert!(err(get("https://api.example.com/"), &[]).contains("requests are off"));
        assert!(err(get("https://evil.com./"), &["*."]).contains("not in config"), "an empty wildcard allows nothing");
        // did:web: any domain's DID document, nothing else.
        ok(get("https://bogay.dev/.well-known/did.json"), &["did:web"]);
        for bad in ["https://bogay.dev/.well-known/did.json?x=1", "http://bogay.dev/.well-known/did.json", "https://bogay.dev:8443/.well-known/did.json", "https://bogay.dev/admin", "https://127.0.0.1/.well-known/did.json", "https://localhost/.well-known/did.json", "https://a.localhost/.well-known/did.json", "https://metadata.google.internal/.well-known/did.json", "https://printer.local/.well-known/did.json", "https://intranet/.well-known/did.json", "https://[::1]/.well-known/did.json"] {
            assert!(err(get(bad), &["did:web"]).contains("not in config"), "{bad}");
        }
    }

    #[test]
    fn requests_are_checked() {
        let a = &["h.dev"];
        let r = ok(json!({"http": "POST", "id": "send", "url": "https://h.dev/s", "body": {"name": "ann", "score": 3},
                          "headers": {"Authorization": "Bearer x"}, "timeout": 2}), a);
        assert_eq!(r.id, "send");
        assert!(r.post);
        assert_eq!(r.body.as_deref(), Some(r#"{"name":"ann","score":3}"#));
        assert_eq!(r.headers, vec![("Authorization".into(), "Bearer x".into())]);
        assert_eq!(r.timeout, Duration::from_secs(2));
        assert_eq!(ok(json!({"http": "get", "url": "https://h.dev/"}), a).id, "http");
        assert!(err(json!({"http": "put", "url": "https://h.dev/"}), a).contains("unknown method"));
        assert!(err(json!({"http": "get"}), a).contains("needs a \"url\""));
        assert!(err(json!({"http": "get", "url": "file:///etc/passwd"}), a).contains("only http and https"));
        assert!(err(json!({"http": "get", "url": "https://u:p@h.dev/"}), a).contains("no user"));
        assert!(err(json!({"http": "get", "url": "https://h.dev/", "body": 1}), a).contains("has no body"));
        assert!(err(json!({"http": "get", "url": "https://h.dev/", "headers": {"Host": "x"}}), a).contains("itself"));
        assert!(err(json!({"http": "get", "url": "https://h.dev/", "headers": {"a b": "x"}}), a).contains("bad header"));
        assert!(err(json!({"http": "get", "url": "https://h.dev/", "headers": {"x": "a\r\nb: c"}}), a).contains("bad header"));
        assert!(err(json!({"http": "get", "url": "https://h.dev/", "timeout": 600}), a).contains("timeout"));
        let big = "x".repeat(MAX_REQUEST);
        assert!(err(json!({"http": "post", "url": "https://h.dev/", "body": big}), a).contains("more than 64 KB"));
    }

    #[test]
    fn config_servers_take_overrides_and_join_the_allow_list() {
        let mut warned = Vec::new();
        let cfg = json!({"hall": "http://localhost:8787", "post": "https://post.example.dev/api", "relay": "wss://relay.example.dev", "bad": "ftp://x", "num": 3});
        let o = vec![("hall".to_string(), "https://hall.example.workers.dev".to_string()), ("nope".to_string(), "https://x.dev".to_string()), ("post".to_string(), "not a url".to_string())];
        let s = servers(Some(&cfg), &o, &mut |w| warned.push(w));
        assert_eq!(Value::Object(s.clone()), json!({"hall": "https://hall.example.workers.dev", "post": "https://post.example.dev/api", "relay": "wss://relay.example.dev"}));
        // ftp, 3, the unknown override and the bad override each warn once.
        assert_eq!(warned.len(), 4, "{warned:?}");
        assert!(warned.iter().any(|w| w.contains("no server named \"nope\"")), "{warned:?}");
        // ws(s) servers aren't http hosts; the default ports are spelled out.
        let hosts = server_hosts(&s);
        assert_eq!(hosts, allow(&["hall.example.workers.dev:443", "post.example.dev:443"]));
        assert!(host_allowed(&hosts, &url::Url::parse("https://hall.example.workers.dev/rooms").unwrap()));
        assert!(!host_allowed(&hosts, &url::Url::parse("http://hall.example.workers.dev/rooms").unwrap()));
        let local = servers(Some(&json!({"hall": "http://localhost:8787", "v6": "http://[::1]:9000"})), &[], &mut |w| panic!("{w}"));
        let hosts = server_hosts(&local);
        assert_eq!(hosts, allow(&["[::1]:9000", "localhost:8787"]));
        assert!(host_allowed(&hosts, &url::Url::parse("http://[::1]:9000/x").unwrap()));
        assert!(servers(None, &[], &mut |w| panic!("{w}")).is_empty());
        let mut warned = Vec::new();
        assert!(servers(Some(&json!(["a"])), &[], &mut |w| warned.push(w)).is_empty());
        assert!(warned[0].contains("a map of names"), "{warned:?}");
    }

    #[test]
    fn config_lists_hosts() {
        let mut warned = Vec::new();
        let mut warn = |w: String| warned.push(w);
        assert_eq!(host_list(Some(&json!(["a.dev", " b.dev:80 ", "https://c.dev/", 3])), &mut warn), allow(&["a.dev", "b.dev:80"]));
        assert_eq!(host_list(Some(&json!("a.dev")), &mut warn), allow(&["a.dev"]));
        assert!(host_list(None, &mut warn).is_empty());
        assert!(host_list(Some(&json!({"a": 1})), &mut warn).is_empty());
        // Wrong types (3, the map) are config_keys::check's warnings.
        assert_eq!(warned.len(), 1, "{warned:?}");
        assert!(warned[0].contains("https://c.dev/"), "{warned:?}");
    }

    #[test]
    fn answers_parse_json_or_keep_text() {
        assert_eq!(answer(200, r#"{"a":1}"#), json!({"ok": true, "status": 200, "body": {"a": 1}}));
        assert_eq!(answer(404, "nope"), json!({"ok": false, "status": 404, "body": null, "text": "nope"}));
    }

    /// A one-shot HTTP server on a free port: answers one request with
    /// `reply`, and hands back what it got.
    fn serve_once(reply: &'static str) -> (u16, std::thread::JoinHandle<String>) {
        serve_bytes(reply.as_bytes().to_vec())
    }

    fn serve_bytes(reply: Vec<u8>) -> (u16, std::thread::JoinHandle<String>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let h = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut got = Vec::new();
            let mut buf = [0u8; 4096];
            // Read the head, then the body by its length.
            loop {
                let n = s.read(&mut buf).unwrap();
                got.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&got).to_string();
                if let Some(end) = text.find("\r\n\r\n") {
                    let len = text
                        .lines()
                        .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap()))
                        .unwrap_or(0);
                    if got.len() >= end + 4 + len {
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
            s.write_all(&reply).unwrap();
            String::from_utf8_lossy(&got).to_string()
        });
        (port, h)
    }

    /// A PNG of w x h pixels, red.
    #[cfg(feature = "images")]
    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([255, 0, 0, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    // gay-server-core includes this file too; the server decodes no pictures.
    #[cfg(feature = "images")]
    #[test]
    fn image_requests_are_checked_and_decoded() {
        let get = |extra: Value| {
            let mut e = json!({"http": "get", "id": "t", "url": "https://h.dev/t.png"});
            e.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            e
        };
        assert_eq!(ok(get(json!({"as": "image", "name": "tile"})), &["h.dev"]).image.as_deref(), Some("tile"));
        assert_eq!(ok(get(json!({"as": "body"})), &["h.dev"]).image, None);
        assert!(err(get(json!({"as": "image"})), &["h.dev"]).contains("needs a \"name\""));
        assert!(err(get(json!({"as": "image", "name": ""})), &["h.dev"]).contains("needs a \"name\""));
        assert!(err(get(json!({"as": "image", "name": "x".repeat(MAX_IMAGE_NAME + 1)})), &["h.dev"]).contains("needs a \"name\""));
        assert!(err(get(json!({"as": "text"})), &["h.dev"]).contains("\"as\" is"));
        // A 2xx PNG (or JPEG) decodes; the answer names it and gives its size.
        let a = image_response(200, "tile", &png(3, 2));
        assert_eq!(a.value, json!({"ok": true, "status": 200, "image": "tile", "size": [3, 2]}));
        let (name, img) = a.image.unwrap();
        assert_eq!((name.as_str(), img.0.dimensions(), img.0.get_pixel(0, 0).0), ("tile", (3, 2), [255, 0, 0, 255]));
        let mut jpg = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(4, 4, image::Rgb([0, 0, 255])).write_to(&mut jpg, image::ImageFormat::Jpeg).unwrap();
        assert_eq!(image_response(200, "j", jpg.get_ref()).value["size"], json!([4, 4]));
        // Another status answers as any response; bytes that aren't a picture fail.
        let a = image_response(404, "tile", b"not here");
        assert!(a.image.is_none());
        assert_eq!(a.value, json!({"ok": false, "status": 404, "body": null, "text": "not here"}));
        let a = image_response(200, "tile", b"GIF89a....");
        assert!(a.image.is_none() && a.value["ok"] == false, "{}", a.value);
        assert!(a.value["error"].as_str().unwrap().contains("PNG or JPEG"), "{}", a.value);
        // Larger than a texture may be: refused, not handed to the GPU.
        let a = image_response(200, "tile", &png(MAX_IMAGE_SIDE + 1, 1));
        assert!(a.image.is_none() && a.value["ok"] == false, "{}", a.value);
        assert!(a.value["error"].as_str().unwrap().contains("a side"), "{}", a.value);
    }

    #[cfg(feature = "images")]
    #[test]
    fn a_live_image_comes_with_its_answer() {
        let body = png(2, 2);
        let mut reply = format!("HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).into_bytes();
        reply.extend(&body);
        let (port, server) = serve_bytes(reply);
        let mut h = Http { live: true, ..Http::default() };
        let fx = vec![json!({"http": "get", "id": "t", "url": format!("http://127.0.0.1:{port}/t.png"), "as": "image", "name": "tile"})];
        h.take(fx, &allow(&[&format!("127.0.0.1:{port}")]));
        h.pump();
        let got = server.join().unwrap();
        assert!(got.to_ascii_lowercase().contains("accept: image/png,image/jpeg"), "{got}");
        let start = std::time::Instant::now();
        while !h.waiting() {
            assert!(start.elapsed() < Duration::from_secs(5), "no answer");
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut input = json!({});
        h.answer(&mut input);
        assert_eq!(input["http"]["t"], json!({"ok": true, "status": 200, "image": "tile", "size": [2, 2]}));
        assert_eq!(h.images.len(), 1);
        assert_eq!(h.images[0].0, "tile");
        // A restart forgets pictures not taken yet.
        h.reset();
        assert!(h.images.is_empty());
    }

    #[test]
    fn a_live_request_is_answered_in_a_later_input() {
        let (port, server) = serve_once("HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: 12\r\nConnection: close\r\n\r\n{\"rank\": 3 }");
        let mut h = Http { live: true, ..Http::default() };
        let fx = vec![
            json!({"http": "post", "id": "send", "url": format!("http://127.0.0.1:{port}/scores"), "body": {"score": 7}}),
            json!({"http": "get", "id": "bad", "url": "https://elsewhere.dev/"}),
            json!({"log": "hi"}),
        ];
        let rest = h.take(fx, &allow(&[&format!("127.0.0.1:{port}")]));
        assert_eq!(rest, vec![json!({"log": "hi"})]);
        // The refused one is answered in the very next input.
        let mut first = json!({});
        h.answer(&mut first);
        assert!(first["http"]["bad"]["error"].as_str().unwrap().contains("elsewhere.dev is not in config() http"), "{first}");
        let got = server.join().unwrap();
        assert!(got.starts_with("POST /scores HTTP/1.1"), "{got}");
        assert!(got.to_ascii_lowercase().contains("content-type: application/json"), "{got}");
        assert!(got.ends_with(r#"{"score":7}"#), "{got}");
        let start = std::time::Instant::now();
        while !h.waiting() {
            assert!(start.elapsed() < Duration::from_secs(5), "no answer");
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut later = json!({});
        h.answer(&mut later);
        assert_eq!(later["http"], json!({"send": {"ok": true, "status": 201, "body": {"rank": 3}}}));
        assert_eq!(h.out(), 0);
    }

    #[test]
    fn a_replay_keeps_its_recorded_answers_and_sends_nothing() {
        let mut h = Http::default(); // not live
        let rest = h.take(vec![json!({"http": "get", "id": "top", "url": "http://127.0.0.1:9/"})], &allow(&["127.0.0.1"]));
        assert!(rest.is_empty());
        assert!(!h.waiting(), "nothing sent, nothing waits");
        assert_eq!(h.out(), 0);
        let mut recorded = json!({"http": {"top": {"ok": true, "status": 200, "body": [1]}}});
        h.answer(&mut recorded);
        assert_eq!(recorded["http"]["top"]["body"], json!([1]));
    }

    #[test]
    fn restarts_drop_requests() {
        let mut h = Http::default();
        h.take(vec![json!({"http": "get", "url": "x"})], &[]);
        assert!(h.waiting());
        h.reset();
        assert!(!h.waiting(), "a restart forgets the answer");
    }

    #[cfg(feature = "ureq")]
    #[test]
    fn a_redirect_comes_back_as_it_is() {
        // The Location points at a host that is not on the list: following it
        // would leave the allowed hosts.
        let (port, server) = serve_once("HTTP/1.1 302 Found\r\nLocation: http://elsewhere.invalid/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        let r = ok(json!({"http": "get", "url": format!("http://127.0.0.1:{port}/top"), "timeout": 5}), &[&format!("127.0.0.1:{port}")]);
        let a = send(&r).value;
        server.join().unwrap();
        assert_eq!(a["status"], 302, "{a}");
        assert_eq!(a["ok"], false, "{a}");
    }

    #[cfg(feature = "ureq")]
    #[test]
    fn a_body_past_its_limit_fails_as_in_the_browser() {
        let big = "x".repeat(MAX_RESPONSE as usize + 1);
        let want = format!("http: reading the response: more than {MAX_RESPONSE} bytes");
        // By its header, before the body; and by its bytes, with no header.
        for head in [format!("Content-Length: {}\r\n", big.len()), String::new()] {
            let (port, server) = serve_bytes(format!("HTTP/1.1 200 OK\r\n{head}Connection: close\r\n\r\n{big}").into_bytes());
            let r = ok(json!({"http": "get", "url": format!("http://127.0.0.1:{port}/big"), "timeout": 5}), &[&format!("127.0.0.1:{port}")]);
            let a = send(&r).value;
            // The server may find the connection closed under it.
            let _ = server.join();
            assert_eq!(a["error"], want.as_str(), "{a}");
        }
        // Under the limit, the body is the answer.
        let (port, server) = serve_once("HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n{\"why\": \"gone\"}");
        let r = ok(json!({"http": "get", "url": format!("http://127.0.0.1:{port}/x"), "timeout": 5}), &[&format!("127.0.0.1:{port}")]);
        let a = send(&r).value;
        server.join().unwrap();
        assert_eq!(a["status"], 404, "{a}");
        assert_eq!(a["body"]["why"], "gone", "{a}");
    }

    #[cfg(feature = "ureq")]
    #[test]
    fn https_trusts_the_system_certificates_or_falls_back_to_mozillas() {
        assert!(matches!(system_roots(std::iter::empty()), ureq::tls::RootCerts::WebPki));
        let der: &[u8] = &[0x30, 0x03, 0x02, 0x01, 0x01];
        match system_roots([der, der].into_iter()) {
            ureq::tls::RootCerts::Specific(certs) => assert_eq!(certs.len(), 2),
            other => panic!("expected the system's certificates, got {other:?}"),
        }
    }

    #[cfg(feature = "ureq")]
    #[test]
    fn an_untrusted_certificate_says_what_to_do() {
        assert!(explain("io: invalid peer certificate: UnknownIssuer".into()).contains("SSL_CERT_FILE"));
        assert_eq!(explain("io: Connection refused".into()), "io: Connection refused");
    }

    #[test]
    fn a_game_package_is_asked_for_and_counted_as_it_comes() {
        let a = allow(&["127.0.0.1"]);
        let get = |extra: Value| {
            let mut e = json!({"http": "get", "id": "farm", "url": "http://127.0.0.1/farm.gay", "as": "pack", "name": "farm"});
            e.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            e
        };
        let r = check(&get(json!({"game": true})), &a).unwrap();
        assert!(r.pack.as_ref().unwrap().game);
        assert_eq!(r.timeout, Duration::from_secs_f64(MAX_GAME_TIMEOUT));
        assert!(!check(&get(json!({})), &a).unwrap().pack.unwrap().game);
        assert!(check(&get(json!({"game": true, "timeout": 600})), &a).is_ok());
        assert!(check(&get(json!({"timeout": 600})), &a).is_err(), "only a game package may take that long");
        assert!(err(get(json!({"game": "yes"})), &["127.0.0.1"]).contains("\"game\" wants true"));

        // The keeper (src/packages/runtime_packs.rs on the desktop) gets the body.
        fn keep(body: &mut dyn std::io::Read, ask: &PackAsk, status: u16) -> Value {
            let mut b = Vec::new();
            body.read_to_end(&mut b).unwrap();
            ask.progress.0.0.store(b.len() as u64, std::sync::atomic::Ordering::Relaxed);
            json!({"ok": true, "status": status, "pack": ask.name, "got": String::from_utf8_lossy(&b)})
        }
        let _ = GAME_PACK.set(keep);
        let body = "PKgame";
        let (port, server) = serve_bytes(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes());
        let mut h = Http { live: true, ..Http::default() };
        h.take(vec![get(json!({"game": true, "url": format!("http://127.0.0.1:{port}/farm.gay")}))], &a);
        let start = std::time::Instant::now();
        let mut i = json!({});
        while i.get("http").is_none() {
            assert!(start.elapsed() < Duration::from_secs(5), "no answer");
            std::thread::sleep(Duration::from_millis(5));
            if h.waiting() {
                h.answer(&mut i);
            }
        }
        server.join().unwrap();
        assert_eq!(i["http"]["farm"]["got"], body, "{i}");
        assert!(h.downloads.is_empty());

        // While one comes, each input counts it, and a change wakes the game.
        let p = Progress::default();
        h.downloads.push(("big".into(), p.clone(), (u64::MAX, 0)));
        p.0.0.store(5, std::sync::atomic::Ordering::Relaxed);
        assert!(h.waiting());
        let mut i = json!({});
        h.answer(&mut i);
        assert_eq!(i["http-progress"], json!({"big": {"got": 5, "size": null}}));
        assert!(!h.waiting(), "no change since");
        // A replay keeps what was recorded.
        let mut replayed = json!({"http-progress": {"big": {"got": 1, "size": 9}}});
        h.answer(&mut replayed);
        assert_eq!(replayed["http-progress"]["big"]["got"], 1);
    }

    #[cfg(feature = "ureq")]
    #[test]
    fn a_sandboxed_game_reaches_no_local_address() {
        let (port, _server) = serve_bytes(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}".to_vec());
        let url = format!("http://127.0.0.1:{port}/");
        let mut h = Http { public_only: true, ..Http::default() };
        h.take(vec![json!({"http": "get", "id": "x", "url": url})], &allow(&["127.0.0.1"]));
        let mut i = json!({});
        h.answer(&mut i);
        assert!(i["http"]["x"]["error"].as_str().unwrap().contains("this machine or its network"), "{i}");
        // A name, or anything else, that resolves to one: not sent there.
        let mut r = check(&json!({"http": "get", "id": "x", "url": url}), &allow(&["127.0.0.1"])).unwrap();
        r.public_only = true;
        let a = send(&r).value;
        assert_eq!(a["ok"], false, "{a}");
        r.public_only = false;
        assert_eq!(send(&r).value["ok"], true);
    }

    #[test]
    fn an_unreachable_host_answers_an_error() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        drop(l);
        let mut h = Http { live: true, ..Http::default() };
        h.take(vec![json!({"http": "get", "id": "x", "url": format!("http://127.0.0.1:{port}/"), "timeout": 2})], &allow(&["127.0.0.1"]));
        let start = std::time::Instant::now();
        while !h.waiting() {
            assert!(start.elapsed() < Duration::from_secs(5), "no answer");
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut i = json!({});
        h.answer(&mut i);
        assert_eq!(i["http"]["x"]["status"], 0);
        assert_eq!(i["http"]["x"]["ok"], false);
        assert!(i["http"]["x"]["error"].is_string());
    }
}
