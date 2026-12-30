//! `http` effects: plain GET, POST and PUT requests with JSON, from game code.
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
//! so a network with a TLS-inspecting proxy works; see `roots`.
//!
//! Determinism: the answers are part of the input, so `--record` writes them
//! and `replay`, `shot`, `movie` and `test` play them back without touching the
//! network. Only an interactive `run` (or a desktop bundle) sends requests
//! ([`Http::live`]). Hosted games (crates/gay/src/host.rs) don't send them.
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

mod secrets;
pub use secrets::*;
pub mod range;
mod upload;
pub use upload::*;
#[cfg(feature = "ureq")]
mod native;
#[cfg(feature = "ureq")]
pub use native::*;
#[cfg(feature = "ureq")]
mod script;
#[cfg(feature = "ureq")]
pub use script::*;
mod queue;
pub use queue::*;

/// Pictures an `"as" "image"` request reads (crates/gay-formats/src/load_media.rs).
#[cfg(feature = "images")]
pub use gay_formats::load_media;

/// Without the `images` feature (gay-server): no picture is decoded, so an
/// `"as" "image"` request answers that it can't.
#[cfg(not(feature = "images"))]
pub mod load_media {
    use gay_formats::load::{Fuzzable, InputKind, LoadError};

    pub struct NetImage(());

    pub fn image_size(_: &[u8]) -> Option<(u32, u32)> {
        None
    }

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
/// A `null` address is one only an override gives (a webhook, which is a secret).
pub fn servers(v: Option<&Value>, overrides: &[(String, String)], warn: &mut dyn FnMut(String)) -> Map<String, Value> {
    let mut out = Map::new();
    // `not` is what the warning says it got.
    let check = |name: &str, url: &str, not: &str, warn: &mut dyn FnMut(String)| match url::Url::parse(url) {
        Ok(u) if matches!(u.scheme(), "http" | "https" | "ws" | "wss") && u.host_str().is_some() => true,
        _ => {
            warn(format!("servers: {name} wants an http(s):// or ws(s):// address, not {not}"));
            false
        }
    };
    match v {
        None | Some(Value::Null) => {}
        Some(Value::Object(m)) => {
            for (name, url) in m {
                match url.as_str() {
                    Some(u) if check(name, u, &format!("{u:?}"), warn) => {
                        out.insert(name.clone(), json!(u));
                    }
                    Some(_) => {}
                    None if url.is_null() => {
                        out.insert(name.clone(), Value::Null);
                    }
                    None => warn(format!("servers: {name} wants an address like \"http://localhost:8787\", not {url}")),
                }
            }
        }
        Some(other) => warn(format!("servers wants a map of names to addresses, like {{hall: \"http://localhost:8787\"}}, not {other}")),
    }
    for (name, url) in overrides {
        if !out.contains_key(name) {
            warn(format!("server {name} (--server or ?server.{name}=): the game has no server named {name:?} in config http: servers"));
        // The address may be a secret, and warnings go in the log, which bug reports send.
        } else if check(name, url, "what --server or ?server. gave", warn) {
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

/// How a request asks ([`check`] and [`check_server`] say who may use which).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
    Head,
    Options,
}

impl Method {
    /// What a game's `http` effect sends.
    const GAME: &[Method] = &[Method::Get, Method::Post, Method::Put];
    /// What a server app's `fetch` sends.
    const SERVER: &[Method] = &[Method::Get, Method::Post, Method::Put, Method::Patch, Method::Delete];
    /// What a script's `fetch` sends.
    #[cfg(feature = "ureq")]
    const SCRIPT: &[Method] = &[Method::Get, Method::Post, Method::Put, Method::Patch, Method::Delete, Method::Head, Method::Options];

    /// The name on the wire.
    pub fn name(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Patch => "PATCH",
            Method::Delete => "DELETE",
            Method::Head => "HEAD",
            Method::Options => "OPTIONS",
        }
    }

    /// The name as an effect gives it, for messages.
    fn word(self) -> &'static str {
        match self {
            Method::Get => "get",
            Method::Post => "post",
            Method::Put => "put",
            Method::Patch => "patch",
            Method::Delete => "delete",
            Method::Head => "head",
            Method::Options => "options",
        }
    }

    /// Does the request carry a body?
    pub fn has_body(self) -> bool {
        matches!(self, Method::Post | Method::Put | Method::Patch)
    }
}

/// A checked request, ready to send.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub id: String,
    pub method: Method,
    pub url: String,
    /// The body of a POST, PUT or PATCH: JSON, or form fields when `form`.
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
    /// `"as" "release"`: a release statement, checked ([`HttpHooks::release`]).
    pub release: Option<ReleaseAsk>,
    /// Only to public addresses, as resolved too (a sandboxed game:
    /// [`Http::public_only`]).
    pub public_only: bool,
    /// A file beside the game's page ([`beside_page`]): the page asks for it
    /// as it asks for its own files, with the cookies of its own origin,
    /// which a host that serves the page only to its visitor wants.
    pub beside: bool,
    /// A POST or PUT body made of files (`"file"` or `"multipart"`), read
    /// only as the request goes out.
    pub upload: Option<Upload>,
}

/// A POST or PUT body from files the player picked with `fs` `open-file`
/// `"as" "file"`, or the game wrote (`fs` `handle`), named by the handle the
/// answer gave (`"file-1-…"`). The bytes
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

/// What an `"as" "release"` request asks for: a game's release statement
/// (`gay-release/1`, docs/release-statements.md).
#[derive(Debug, Clone, PartialEq)]
pub struct ReleaseAsk {
    /// The game's id it must be about (`"game" id`), if the game gave one.
    pub game: Option<String>,
}

/// What an `"as" "pack"` request asks for.
#[derive(Debug, Clone, PartialEq)]
pub struct PackAsk {
    /// The name it is used by (`pack://<name>/`).
    pub name: String,
    /// The hash it must have, if the game gave one.
    pub hash: Option<String>,
    /// `"game" true`: a whole game package (`gay bundle --out FILE.gay`),
    /// kept on disk by [`HttpHooks::game_pack`] rather than checked in memory.
    pub game: bool,
    /// `"from" hash`: the kept copy of an older version of this game package
    /// (a game package with a `hash` only). When the server answers `Range`
    /// requests, only the files that changed are fetched ([`HttpHooks::game_delta`]).
    pub from: Option<String>,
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

/// A game package keeper: given the response's body, the request and its
/// status, it writes the package to disk (counting into the request's
/// [`PackAsk::progress`]), checks it, verifies its signature and gives the
/// game's answer (crates/gay-packages/src/runtime_packs.rs `keep_game`). It runs on the
/// request's own thread. See [`HttpHooks::game_pack`].
pub type GamePack = fn(&mut dyn std::io::Read, &PackAsk, u16) -> Value;

/// The answer for a game package with the hash it asks for that is kept on
/// this machine already, without downloading it again (crates/gay-packages/src/runtime_packs.rs
/// `kept_answer`): None sends the request as usual. See [`HttpHooks::game_kept`].
pub type GameKept = fn(&PackAsk) -> Option<Value>;

/// A game package read in parts, by byte range, for an update that fetches
/// only what changed (crates/gay-packages/src/pack_delta.rs). An error is why it can't be
/// (the server doesn't do ranges, say): the package is then downloaded whole.
pub trait RangeRead {
    /// The package's size and its last `n` bytes (fewer when it is shorter).
    fn tail(&mut self, n: u64) -> Result<(u64, Vec<u8>), String>;
    /// Bytes `start..end` (`end` not included), exactly that many.
    fn range(&mut self, start: u64, end: u64) -> Result<Vec<u8>, String>;
    /// How much of the request's `timeout` is left for the network. Only
    /// time on the network counts (the range requests, and what [`spend`]
    /// adds): checking and writing the files doesn't. None: no limit.
    ///
    /// [`spend`]: RangeRead::spend
    fn left(&self) -> Option<std::time::Duration> {
        None
    }
    /// Count `d` of other network time (the signer's DID document) against it.
    fn spend(&mut self, _d: std::time::Duration) {}
}

/// The budget of a request's `timeout` for its network time: what is spent
/// and what is left ([`RangeRead::left`]).
#[derive(Debug, Clone, Copy)]
pub struct NetBudget {
    pub timeout: std::time::Duration,
    pub spent: std::time::Duration,
}

impl NetBudget {
    pub fn new(timeout: std::time::Duration) -> NetBudget {
        NetBudget { timeout, spent: std::time::Duration::ZERO }
    }
    pub fn left(&self) -> std::time::Duration {
        self.timeout.saturating_sub(self.spent)
    }
}

/// Keeps a game package that updates a kept one (`"from"`) from its ranges
/// (crates/gay-packages/src/pack_delta.rs `keep_game_delta`): the game's answer, or None
/// when it can't, and the package is downloaded whole as usual. See
/// [`HttpHooks::game_delta`].
pub type GameDelta = fn(&mut dyn RangeRead, &PackAsk) -> Option<Value>;

/// Keeps a file for an upload: the handle that names it. See [`HttpHooks::pick`].
pub type Pick = fn(&std::path::Path) -> String;

/// Where a picked file is, by its handle (crates/gay-desktop/src/file_dialogs.rs
/// `picked`). See [`HttpHooks::picked`].
pub type Picked = fn(&str) -> Option<std::path::PathBuf>;

/// What the program around the engine brings to http: the parts that look
/// inside packs and files, which this crate does not. The platform hands them
/// to each game (gay-core's `Platform::http_hooks`, which the desktop's
/// `Desktop` keeps), and the game puts them in its [`Http::hooks`]; the
/// platform's transport ([`Threads`], natively) gets its own copy. Each is `None` by default, and then the
/// requests that need it fail with an answer that says so.
#[derive(Debug, Clone, Copy, Default)]
pub struct HttpHooks {
    /// Checks an `"as" "pack"` response (crates/gay-packages/src/runtime_packs.rs
    /// `check`): the archive opened, its index, kind and hash checked, and the
    /// answer the game gets.
    pub pack_check: Option<PackCheck>,
    /// Keeps a game package (`"game" true`) as it arrives.
    pub game_pack: Option<GamePack>,
    /// Answers a game package already kept, with no download.
    pub game_kept: Option<GameKept>,
    /// Updates a kept game package (`"from"`) by fetching only its changed files.
    pub game_delta: Option<GameDelta>,
    /// Finds the files the player picked, for uploads and `fs` `copy`.
    pub picked: Option<Picked>,
    /// Gives a file the game wrote under `user://` a handle, as if the player
    /// had picked it (`fs` `handle`).
    pub pick: Option<Pick>,
    /// Checks an `"as" "release"` answer (crates/gay-packages/src/release.rs):
    /// its signature, against the key kept for the game or its owner's DID
    /// document, and that it is not older than one seen before. Runs on the
    /// request's own thread.
    pub release: Option<ReleaseCheck>,
}

/// How an `"as" "release"` answer (`{"ok" "status" "body"}`) is checked: the
/// answer the game gets, given what is left of the request's timeout. See
/// [`HttpHooks::release`].
pub type ReleaseCheck = fn(Value, &ReleaseAsk, Duration) -> Value;

/// The answer to `req` as the game gets it: an `"as" "release"` answer
/// checked by [`HttpHooks::release`] (which fails without one). `took` is the
/// time the request took.
pub fn release_answer(req: &Request, hooks: &HttpHooks, a: Answer, took: Duration) -> Answer {
    match (&req.release, hooks.release) {
        (None, _) => a,
        (Some(ask), Some(check)) => check(a.value, ask, req.timeout.saturating_sub(took)).into(),
        (Some(_), None) => failed("release statements can't be checked here").into(),
    }
}

/// A game package response larger than this fails.
pub const MAX_GAME_PACK: u64 = 512 << 20;
/// Seconds a game package download may take (its default `timeout`).
pub const MAX_GAME_TIMEOUT: f64 = 3600.0;

/// An `"as" "pack"` response that came back with a 2xx status, before
/// [`HttpHooks::pack_check`] looks inside it.
#[derive(Debug)]
pub struct PackBytes {
    pub name: String,
    pub hash: Option<String>,
    pub status: u16,
    pub bytes: Vec<u8>,
}

/// An asset pack, checked: its name, its files (no `.gay/`) and its hash.
pub type CheckedPack = (String, Vec<(String, Vec<u8>)>, String);

/// How an `"as" "pack"` response is checked: the pack and the game's answer,
/// or why not. See [`HttpHooks::pack_check`].
pub type PackCheck = fn(PackBytes) -> Result<(CheckedPack, Value), String>;

/// What a request got: the answer the game sees, and with `"as" "image"`
/// the decoded picture, which goes to the renderer under its name.
pub struct Answer {
    pub value: Value,
    pub image: Option<(String, crate::load_media::NetImage)>,
    /// With `"as" "pack"`: the archive's bytes, checked when the answer
    /// reaches the game ([`HttpHooks::pack_check`]).
    pub pack: Option<PackBytes>,
}

impl From<Value> for Answer {
    fn from(value: Value) -> Answer {
        Answer { value, image: None, pack: None }
    }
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
    did_web_allowed(allow, url) || host_allowed_explicit(allow, url)
}

fn did_web_allowed(allow: &[String], url: &url::Url) -> bool {
    allow.iter().any(|e| e.trim() == DID_WEB)
        && url.scheme() == "https"
        && url.port().is_none()
        && url.path() == "/.well-known/did.json"
        && url.query().is_none()
        && matches!(url.host(), Some(url::Host::Domain(d)) if public_name(d))
}

fn host_allowed_explicit(allow: &[String], url: &url::Url) -> bool {
    host_matches(allow, url, true)
}

/// Does `allow` explicitly name a local host or address matching `url`
/// (excluding `*` and `did:web`)?
pub fn is_explicit_local(allow: &[String], url: &url::Url) -> bool {
    url.host_str().is_some_and(local_name) && host_matches(allow, url, false)
}

fn host_matches(allow: &[String], url: &url::Url, allow_star: bool) -> bool {
    let Some(host) = url.host_str() else { return false };
    let host = host.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    let port = url.port_or_known_default();
    allow.iter().any(|entry| {
        let entry = entry.trim().to_ascii_lowercase();
        if entry == DID_WEB {
            return false;
        }
        if entry == "*" {
            return allow_star;
        }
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

/// Refuse a request to `url` when its host is this machine or its network
/// by name ([`local_name`]): the answer a sandboxed game gets. A name that
/// only resolves there is the transport's to refuse (`Request::public_only`).
pub fn refuse_local(url: &str) -> Result<(), Value> {
    let host = url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
    if local_name(&host) {
        return Err(failed(format!("{host} is this machine or its network, which a sandboxed game can't reach")));
    }
    Ok(())
}

/// Is `ip` this machine (loopback), its network (private, link-local,
/// unique local, CGNAT) or not a real address (unspecified, multicast,
/// broadcast, reserved)?
pub fn local_ip(ip: &std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v) => {
            let o = v.octets();
            v.is_loopback()
                || v.is_private()
                || v.is_link_local()
                || v.is_unspecified()
                || v.is_broadcast()
                || v.is_multicast()
                || (o[0] == 100 && (64..128).contains(&o[1])) // CGNAT 100.64.0.0/10
                || o[0] == 0
                || (o[0] == 192 && o[1] == 0 && o[2] == 0) // IETF protocol 192.0.0.0/24
                || (o[0] == 198 && (18..=19).contains(&o[1])) // benchmarking 198.18.0.0/15
                || o[0] >= 240 // reserved 240.0.0.0/4
        }
        std::net::IpAddr::V6(v) => {
            if let Some(v4) = v.to_ipv4_mapped() {
                return local_ip(&std::net::IpAddr::V4(v4));
            }
            let s = v.segments();
            // NAT64 64:ff9b::/96: how an IPv6-only network reaches an IPv4
            // address, so it is as local as the address in it.
            if s[..6] == [0x0064, 0xff9b, 0, 0, 0, 0] {
                let [a, b, c, d] = [s[6] >> 8, s[6] & 0xff, s[7] >> 8, s[7] & 0xff].map(|o| o as u8);
                return local_ip(&std::net::IpAddr::V4(std::net::Ipv4Addr::new(a, b, c, d)));
            }
            v.is_loopback()
                || v.is_unspecified()
                || v.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00 // unique local fc00::/7
                || (s[0] & 0xffc0) == 0xfe80 // link-local fe80::/10
                || (s[0] & 0xffc0) == 0xfec0 // deprecated site-local fec0::/10
                || s[..6] == [0; 6] // IPv4-compatible ::/96
                || (s[..4] == [0; 4] && s[4] == 0xffff && s[5] == 0) // IPv4-translated ::ffff:0:0/96
                || (s[0] == 0x0064 && s[1] == 0xff9b && s[2] == 1) // local-use NAT64 64:ff9b:1::/48
                || s[0] == 0x2002 // 6to4 2002::/16
                || (s[0] == 0x2001 && s[1] == 0) // Teredo 2001::/32
        }
    }
}

/// The allow-list entry for `did:web` DID documents ([`host_allowed`]).
pub const DID_WEB: &str = "did:web";

/// Could `d` be a public domain, as a `did:web` owner's is? Not a name this
/// machine or its network keeps for itself (`localhost`, `*.local`,
/// `*.internal`, a name without a dot), which `did:web` would otherwise
/// let a registry be pointed at. (DNS can still say anything; the path,
/// https, GET-only, `public_only` and no redirects keep that to one fixed GET.)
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
    check_methods(e, allow, Method::GAME)
}

/// [`check`] for a server app's or a script's `fetch`, which may also patch
/// and delete.
pub fn check_server(e: &Value, allow: &[String]) -> Result<Request, Value> {
    check_methods(e, allow, Method::SERVER)
}

/// A request for a file beside the game's own page: an `http` effect whose
/// `url` is a path (`"booths/forest.gay"`), with `page`, the address of the
/// folder the page is in (None off the browser, and for a sandboxed game).
/// Answers the effect with the whole address and the host to allow for it,
/// None for any other effect, or the answer that refuses it: only a `get`,
/// only below the page's folder.
pub fn beside_page(e: &Value, page: Option<&str>) -> Result<Option<(Value, String)>, Value> {
    let Some(raw) = e.get("url").and_then(Value::as_str) else { return Ok(None) };
    if !matches!(url::Url::parse(raw), Err(url::ParseError::RelativeUrlWithoutBase)) {
        return Ok(None);
    }
    let Some(page) = page else {
        return Err(failed(format!("bad url {raw:?}: a path names a file beside the game's page, which only a game in the browser has (and not a sandboxed one); give an http or https address")));
    };
    if !e.get("http").and_then(Value::as_str).is_some_and(|m| m.eq_ignore_ascii_case("get")) {
        return Err(failed(format!("a file beside the page is only read: use get for {raw:?}")));
    }
    let path = raw.split(['?', '#']).next().unwrap_or("");
    if path.is_empty() || path.starts_with('/') || path.contains('\\') || path.split('/').any(|part| part == "..") {
        return Err(failed(format!("bad url {raw:?}: a file beside the page is a path below the page's folder (no leading /, no ..)")));
    }
    let base = url::Url::parse(page).map_err(|err| failed(format!("the page's address {page:?}: {err}")))?;
    let url = base.join(raw).map_err(|err| failed(format!("bad url {raw:?}: {err}")))?;
    if !base.path().ends_with('/') || base.query().is_some() || base.fragment().is_some() || !url.as_str().starts_with(base.as_str()) {
        return Err(failed(format!("bad url {raw:?}: a file beside the page is a path below the page's folder")));
    }
    let host = url.host_str().unwrap_or("");
    let at = url.port().map(|p| format!("{host}:{p}")).unwrap_or_else(|| host.to_string());
    let mut e = e.clone();
    e["url"] = Value::String(url.into());
    Ok(Some((e, at)))
}

/// [`check`], with a path as `url` read as a file beside the page ([`beside_page`]).
pub fn check_beside(e: &Value, allow: &[String], page: Option<&str>) -> Result<Request, Value> {
    match beside_page(e, page)? {
        Some((e, host)) => check(&e, &[allow, &[host]].concat()).map(|r| Request { beside: true, ..r }),
        None => check(e, allow),
    }
}

fn check_methods(e: &Value, allow: &[String], methods: &[Method]) -> Result<Request, Value> {
    let id = request_id(e);
    let asked = e.get("http").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
    let Some(method) = methods.iter().copied().find(|m| m.word() == asked) else {
        let words: Vec<&str> = methods.iter().map(|m| m.word()).collect();
        let (last, first) = words.split_last().unwrap_or((&"", &[]));
        return Err(failed(format!("unknown method {asked:?} (use {} or {last})", first.join(", "))));
    };
    let (word, sends) = (method.word(), method.has_body());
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
        return Err(failed("requests are off: list the hosts the game may use in config(), http: {hosts: [api.example.com]}"));
    }
    if !host_allowed_explicit(allow, &url) {
        if did_web_allowed(allow, &url) {
            if method != Method::Get {
                return Err(failed("did:web only allows get"));
            }
        } else {
            let host = url.host_str().unwrap_or("");
            let at = url.port().map(|p| format!("{host}:{p}")).unwrap_or_else(|| host.to_string());
            return Err(failed(format!("{at} is not in config() http: hosts")));
        }
    }
    let form = e.get("form").filter(|f| !f.is_null());
    let upload = upload_of(e)?;
    if upload.is_some() {
        if !sends {
            return Err(failed(format!("a {word} sends no file (use post)")));
        }
        if form.is_some() || e.get("body").is_some_and(|b| !b.is_null()) {
            return Err(failed(format!("a {word} sends one of body, form, file or multipart")));
        }
    }
    let body = match (sends, e.get("body")) {
        _ if upload.is_some() => None,
        (false, Some(b)) if !b.is_null() => return Err(failed(format!("a {word} has no body (use post)"))),
        (false, _) if form.is_some() => return Err(failed(format!("a {word} has no form (use post)"))),
        (true, Some(b)) if form.is_some() && !b.is_null() => return Err(failed(format!("a {word} has a body or a form, not both"))),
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
    let (mut image, mut pack, mut release) = (None, None, None);
    match e.get("as") {
        None | Some(Value::Null) => {}
        Some(Value::String(a)) if a == "body" => {}
        Some(Value::String(a)) if a == "image" => match e.get("name").and_then(Value::as_str) {
            Some(n) if !n.is_empty() && n.len() <= MAX_IMAGE_NAME => image = Some(n.to_string()),
            _ => return Err(failed(format!("\"as\" \"image\" needs a \"name\" of 1 to {MAX_IMAGE_NAME} bytes to draw it by"))),
        },
        Some(Value::String(a)) if a == "pack" => {
            if method != Method::Get {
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
            let from = match e.get("from") {
                None | Some(Value::Null) => None,
                Some(Value::String(_)) if !game => return Err(failed("\"from\" is for \"game\" true (the kept game package this one updates)")),
                Some(Value::String(_)) if hash.is_none() => return Err(failed("\"from\" needs the new package's \"hash\": an update is checked against the hash asked for")),
                Some(Value::String(h)) if h.starts_with("sha256-") => Some(h.clone()),
                Some(other) => return Err(failed(format!("from wants the kept game package's sha256-... (what the last answer's hash was), not {other}"))),
            };
            pack = Some(PackAsk { name, hash, game, from, progress: Progress::default() });
        }
        Some(Value::String(a)) if a == "release" => {
            if method != Method::Get {
                return Err(failed("\"as\" \"release\" is for a get"));
            }
            let game = match e.get("game") {
                None | Some(Value::Null) => None,
                Some(Value::String(g)) => Some(g.clone()),
                Some(other) => return Err(failed(format!("\"game\" wants the id the release statement is about (<domain>/<name>), not {other}"))),
            };
            release = Some(ReleaseAsk { game });
        }
        Some(other) => return Err(failed(format!("\"as\" is \"image\", \"pack\", \"release\" or \"body\", not {other}"))),
    }
    Ok(Request { id, method, url: url.to_string(), body, form: form.is_some(), headers, secrets, timeout: Duration::from_secs_f64(secs), image, pack, release, upload, public_only: false, beside: false })
}

/// The content type of a checked request's body.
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
    // From its header: a small file can hold a picture that fills the memory.
    if let Some((w, h)) = crate::load_media::image_size(bytes).filter(|(w, h)| w.max(h) > &MAX_IMAGE_SIDE) {
        return json!({"ok": false, "status": status, "error": format!("http: the image is {w} x {h}, more than {MAX_IMAGE_SIDE} a side")}).into();
    }
    match crate::load::load::<crate::load_media::NetImage>(bytes) {
        Ok(img) => {
            let (w, h) = img.size();
            Answer { value: image_answer(status, name, w, h), image: Some((name.to_string(), img)), pack: None }
        }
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

fn default_transport() -> Option<Box<dyn Transport>> {
    #[cfg(feature = "ureq")]
    return Some(Box::new(Threads::default()));
    #[cfg(not(feature = "ureq"))]
    return None;
}

#[cfg(test)]
mod tests;
