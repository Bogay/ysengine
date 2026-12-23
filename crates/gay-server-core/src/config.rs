//! An app's settings (`app.yaml`) and its test files (`test/*.yaml`),
//! checked: what they mean, or an error naming the key that is wrong.
//!
//! Both arrive as JSON values from the loader (crates/gay-formats/src/load.rs `Yaml`). `app.yaml`
//! is read into serde structs (`SettingsFile` and the structs under it, as plugin_manifest.rs does
//! for plugin.yaml), which say which keys there are and what type each has; ranges and meanings
//! are checked after, on the typed fields. This file only depends on gay-formats'
//! `serde_read`, serde, serde_json and gay-schema, so crates/fuzz-cases includes it with
//! `#[path]` and fuzzes the checks too.

use gay_formats::serde_read::read;
use serde::Deserialize;
use serde_json::{Map, Value};

/// What `app.yaml` sets. Every key is optional.
#[derive(Debug, Clone, PartialEq)]
pub struct AppConfig {
    pub port: u16,
    pub host: String,
    /// Isolates (threads, each with its own ysc runtime); 0: one per core.
    pub isolates: usize,
    /// The app's program, relative to the app folder.
    pub main: String,
    /// CPU time one call into YS may take (the handler, or one continuation).
    pub cpu_ms: f64,
    /// The largest request body of text (JSON, form fields, text).
    pub body_kb: usize,
    /// The largest upload (a body that isn't text, or multipart), in MB.
    pub upload_mb: usize,
    /// Wall time a whole request may take, asks included.
    pub deadline_ms: u64,
    /// The most asks one request may make.
    pub asks: usize,
    /// Hosts `fetch` may reach (crates/gay-http/src/lib.rs allow-list entries).
    pub fetch: Vec<String>,
    /// Environment variables the app sees as `req.env`.
    pub env: Vec<String>,
    /// The app's secrets: it sees a handle for each as `req.secrets`
    /// ([`crate::secrets`]), never the value.
    pub secrets: Vec<String>,
    /// Where a `fetch` may send each secret (`secrets: {NAME: {hosts, in}}`);
    /// one with no rule is only ever a key.
    pub secret_rules: std::collections::BTreeMap<String, SecretRule>,
    /// The secrets whose handle the app holds as an opaque value, not as
    /// text (`secrets: {NAME: {opaque: true}}`).
    pub secret_opaque: Vec<String>,
    /// Read the client's address from `X-Forwarded-For` (behind a proxy).
    pub trust_proxy: bool,
    /// The SQLite file of the `sql` and `kv` asks, relative to the app.
    pub db: String,
    /// The folder of the `blob` asks' files, relative to the app.
    pub blobs: String,
    /// How much one call into YS may allocate and keep (a runaway stops there).
    pub memory_mb: usize,
    /// On SIGTERM or Ctrl-C, how long requests in flight get to finish.
    pub drain_ms: u64,
    /// Password hashes (19 MiB each) computed at once; 0: one per core.
    pub hashes: usize,
    /// Client connections open at once (0: no limit); one more gets a 503
    /// (native only: Cloudflare takes the connections on Workers).
    pub connections: usize,
    /// Serve HTTPS with this certificate chain and key (PEM files, relative to the app).
    pub tls: Option<(String, String)>,
    /// Where to serve Prometheus metrics (`127.0.0.1:9090`); none by default.
    pub metrics: Option<String>,
    /// When to call main.ys's `scheduled(event)`: cron expressions, in UTC.
    pub cron: Vec<Cron>,
    /// Built-in plugins to load before main.ys (src packages.rs).
    pub requires: Vec<String>,
    /// Folders of text the app reads as data (src files.rs), relative to the app.
    pub content: Vec<String>,
    /// The folder of files served as they are, relative to the app.
    pub static_dir: Option<String>,
    /// `cache-control` for the static files (files.rs `DEFAULT_CACHE` when none).
    pub static_cache: Option<String>,
    /// More headers sent with every static file (`static-headers`), such as
    /// `access-control-allow-origin` so a page on another origin may load them.
    pub static_headers: Vec<(String, String)>,
    /// Headers on the errors gay-server answers itself (`error-headers`),
    /// which no code of the app sees: a `content-security-policy`, say.
    pub error_headers: Vec<(String, String)>,
    /// `gay-server build --target workers` only: the Worker's name and the
    /// Cloudflare resources it binds as they are (app.yaml `workers`).
    pub workers: WorkersConfig,
    /// app.yaml `actors`: WebSockets that join an actor by key, each actor
    /// a pure YS reducer run one event at a time
    /// (crates/gay-server-core/src/actors.rs), by kind name in file order.
    pub actors: Vec<(String, ActorConfig)>,
    /// app.yaml `webtransport: {port: N}`: the UDP port WebTransport
    /// sessions come in on, for kinds with `webtransport: true` (default:
    /// the HTTP port's number).
    pub webtransport_port: Option<u16>,
}

/// One kind of actor under app.yaml `actors`: where its WebSockets come in
/// and how each actor runs.
#[derive(Debug, Clone, PartialEq)]
pub struct ActorConfig {
    /// A WebSocket path with the key last: `/room/:name` (`/room/pong-1`
    /// joins the actor keyed pong-1).
    pub path: String,
    /// The key a WebSocket to the path without one joins (`/room/`); none:
    /// it is refused.
    pub index: Option<String>,
    /// main.ys's reducer: `actor(state event now)`.
    pub handler: String,
    /// What one socket and one actor may do (`limits:`).
    pub limits: ActorLimits,
    /// `messages:`: each message `type` a socket may send and its schema
    /// (crates/gay-schema). Empty: frames reach the reducer unchecked, as text.
    pub messages: Vec<(String, gay_schema::Shape)>,
    /// `webtransport: true`: WebTransport sessions to this path join too
    /// (gay-server only; see `AppConfig::webtransport`).
    pub webtransport: bool,
}

/// `actors.<kind>.limits`, enforced by gay-server before the reducer runs
/// (crates/gay-server-core/src/actors.rs `Rate`, the same on Workers).
#[derive(Debug, Clone, PartialEq)]
pub struct ActorLimits {
    /// The biggest frame a socket may send.
    pub message_bytes: usize,
    /// Frames a second one socket may send, on average ...
    pub messages_per_sec: f64,
    /// ... and at once, after a quiet spell.
    pub burst: f64,
    /// Bytes a second one socket may send (bursts of 2 frames' worth).
    pub bytes_per_sec: f64,
    /// Sockets one actor takes at once.
    pub sockets: usize,
    /// Sockets one address may have open across this kind's actors (0: no limit).
    pub per_ip: usize,
    /// Actors of this kind alive at once.
    pub actors: usize,
    /// An actor's log (`log` in its replies) is dropped past this, in MB.
    pub log_mb: usize,
    /// All the logs of the kind's actors together, in MB: past it, an actor
    /// whose log would grow drops it instead (native only: on Workers each
    /// actor keeps its log in its own storage).
    pub logs_mb: usize,
}

impl Default for ActorLimits {
    /// The numbers the old Rust relay had (`gay serve`, before 0.6.0).
    fn default() -> Self {
        ActorLimits { message_bytes: 1 << 20, messages_per_sec: 1200.0, burst: 2400.0, bytes_per_sec: (4u64 << 20) as f64, sockets: 64, per_ip: 32, actors: 1000, log_mb: 64, logs_mb: 512 }
    }
}

/// `actors.<kind>.limits` as written: any key may be left out.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case", expecting = "a map like {sockets: 16}")]
struct LimitsFile {
    message_bytes: Option<u64>,
    messages_per_sec: Option<u64>,
    burst: Option<u64>,
    bytes_per_sec: Option<u64>,
    sockets: Option<u64>,
    per_ip: Option<u64>,
    actors: Option<u64>,
    log_mb: Option<u64>,
    logs_mb: Option<u64>,
}

fn actor_limits(f: LimitsFile, kind: &str) -> Result<ActorLimits, String> {
    let mut l = ActorLimits::default();
    let k = |name: &str| format!("actors.{kind}.limits.{name}");
    set(&mut l.message_bytes, f.message_bytes, &k("message-bytes"), 16, 64 << 20, |n| n as usize)?;
    set(&mut l.messages_per_sec, f.messages_per_sec, &k("messages-per-sec"), 1, 1_000_000, |n| n as f64)?;
    set(&mut l.burst, f.burst, &k("burst"), 1, 1_000_000, |n| n as f64)?;
    set(&mut l.bytes_per_sec, f.bytes_per_sec, &k("bytes-per-sec"), 1, 1 << 34, |n| n as f64)?;
    set(&mut l.sockets, f.sockets, &k("sockets"), 1, 100_000, |n| n as usize)?;
    set(&mut l.per_ip, f.per_ip, &k("per-ip"), 0, 100_000, |n| n as usize)?;
    set(&mut l.actors, f.actors, &k("actors"), 1, 10_000_000, |n| n as usize)?;
    set(&mut l.log_mb, f.log_mb, &k("log-mb"), 0, 4096, |n| n as usize)?;
    set(&mut l.logs_mb, f.logs_mb, &k("logs-mb"), 0, 1 << 20, |n| n as usize)?;
    Ok(l)
}

fn actor_messages(kind: &str, m: Option<Map<String, Value>>) -> Result<Vec<(String, gay_schema::Shape)>, String> {
    m.unwrap_or_default()
        .iter()
        .map(|(t, schema)| gay_schema::Shape::read(schema).map(|s| (t.clone(), s)).map_err(|e| format!("app.yaml: actors.{kind}.messages.{t}: {e}")))
        .collect()
}

impl ActorConfig {
    /// The path before the key: `/room/` for `/room/:name`.
    pub fn prefix(&self) -> &str {
        self.path.rsplit_once(':').map(|(p, _)| p).unwrap_or(&self.path)
    }
}

impl Default for ActorConfig {
    fn default() -> Self {
        ActorConfig { path: "/:name".into(), index: None, handler: "actor".into(), limits: ActorLimits::default(), messages: Vec::new(), webtransport: false }
    }
}

/// The longest actor key, in bytes.
pub const MAX_ACTOR_KEY: usize = 200;

/// An actor's key as a client gives it: 1 to 200 bytes, no control
/// characters.
pub fn actor_key_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= MAX_ACTOR_KEY && !s.chars().any(char::is_control)
}

/// An actor kind's name: letters, digits and -.
fn actor_kind_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 63 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// One kind under `actors` as written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, expecting = "a map like {path: /room/:name, handler: actor}")]
struct ActorFile {
    path: Option<String>,
    index: Option<String>,
    handler: Option<String>,
    limits: Option<LimitsFile>,
    messages: Option<Map<String, Value>>,
    webtransport: Option<bool>,
}

fn actor_config(kind: &str, f: ActorFile) -> Result<ActorConfig, String> {
    let mut a = ActorConfig::default();
    let key = |name: &str| format!("actors.{kind}.{name}");
    if let Some(p) = f.path {
        let ok = p.starts_with('/') && !p.contains(['?', '#', '*']) && !p.contains(char::is_whitespace) && p.matches(':').count() == 1 && p.rsplit_once('/').is_some_and(|(_, last)| last.len() > 1 && last.starts_with(':'));
        if !ok {
            return Err(format!("app.yaml: {} wants a path with the key last, like /room/:name, not {p:?}", key("path")));
        }
        a.path = p;
    }
    if let Some(i) = f.index {
        if !actor_key_ok(&i) || i.contains('/') {
            return Err(format!("app.yaml: {} wants a key like lobby, not {i:?}", key("index")));
        }
        a.index = Some(i);
    }
    if let Some(h) = f.handler {
        if h.trim().is_empty() {
            return Err(format!("app.yaml: {} wants a function's name, not {h:?}", key("handler")));
        }
        a.handler = h.trim().into();
    }
    if let Some(l) = f.limits {
        a.limits = actor_limits(l, kind)?;
    }
    a.messages = actor_messages(kind, f.messages)?;
    a.webtransport = f.webtransport.unwrap_or(false);
    Ok(a)
}

fn actors_config(m: Map<String, Value>) -> Result<Vec<(String, ActorConfig)>, String> {
    let mut out: Vec<(String, ActorConfig)> = Vec::new();
    for (kind, v) in &m {
        if !actor_kind_ok(kind) {
            return Err(format!("app.yaml: actors: {kind:?} isn't a kind name (letters, digits and -)"));
        }
        let a = actor_config(kind, read(FILE, &format!("actors.{kind}"), v)?)?;
        if let Some((other, _)) = out.iter().find(|(_, o)| o.prefix() == a.prefix()) {
            return Err(format!("app.yaml: actors.{kind} and actors.{other} have the same path"));
        }
        out.push((kind.clone(), a));
    }
    Ok(out)
}

/// app.yaml `workers`: what `gay-server build --target workers` writes into a
/// new wrangler.toml in place of its defaults. Every key is optional.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WorkersConfig {
    /// The Worker's name (default: the app folder's name). The D1 database
    /// is named after it too.
    pub name: Option<String>,
    /// The id of the D1 database the Worker binds as DB (a UUID), so the
    /// deploy binds that database as it is instead of making or looking one up.
    pub d1: Option<String>,
    /// The R2 bucket bound as BLOBS (default: `<name>-blobs`).
    pub r2: Option<String>,
    /// Values of app.yaml `env` names, written into wrangler.toml's `[vars]`
    /// (secrets stay out: `wrangler secret put`).
    pub vars: Vec<(String, String)>,
    /// Workers Logs (`[observability]`), each request with its CPU time; on
    /// unless `logs: false`.
    pub logs: Option<bool>,
}

/// Where a `fetch` may send one secret (app.yaml `secrets: {NAME: {hosts, in}}`).
/// A secret with no rule is never sent.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SecretRule {
    /// The hosts it may go to, written as app.yaml `fetch:` writes them.
    pub hosts: Vec<String>,
    /// The headers it may be in, lowercased (`in: header` is `authorization`).
    pub headers: Vec<String>,
    /// It may be in the URL.
    pub url: bool,
    /// It may be in the body: JSON, a form's or a multipart's fields.
    pub body: bool,
}

/// The longest a secret's name can be.
pub const SECRET_NAME_MAX: usize = 128;

/// A secret's name that its handle can carry: letters, digits and `_`, as a variable's.
pub fn secret_name_ok(n: &str) -> bool {
    !n.is_empty() && n.len() <= SECRET_NAME_MAX && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// A Worker name: 1 to 63 lower-case letters, digits or -, not at either end.
fn worker_name_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 63 && !s.starts_with('-') && !s.ends_with('-') && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// A D1 database id: a UUID, 8-4-4-4-12 hex digits.
fn uuid_ok(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12]) && parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// An R2 bucket name: 3 to 63 lower-case letters, digits or -, not at either end.
fn bucket_ok(s: &str) -> bool {
    (3..=63).contains(&s.len()) && worker_name_ok(s)
}

/// `workers` as written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, expecting = "a map like {name: my-app, d1: <database id>, r2: my-bucket}")]
struct WorkersFile {
    name: Option<String>,
    d1: Option<String>,
    r2: Option<String>,
    vars: Option<Map<String, Value>>,
    logs: Option<bool>,
}

fn workers_vars(m: Map<String, Value>) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for (k, v) in m {
        let value = match v {
            Value::String(s) => s,
            Value::Number(n) => n.to_string(),
            Value::Bool(b) => b.to_string(),
            _ => return Err(format!("app.yaml: workers.vars.{k} wants text, not {v}")),
        };
        out.push((k, value));
    }
    Ok(out)
}

fn workers(f: WorkersFile) -> Result<WorkersConfig, String> {
    let mut w = WorkersConfig { logs: f.logs, ..Default::default() };
    if let Some(s) = f.name.map(|s| s.trim().to_string()) {
        if !worker_name_ok(&s) {
            return Err(format!("app.yaml: workers.name wants a Worker name (lower-case letters, digits and -, up to 63), not {s:?}"));
        }
        w.name = Some(s);
    }
    if let Some(s) = f.d1.map(|s| s.trim().to_string()) {
        if !uuid_ok(&s) {
            return Err(format!("app.yaml: workers.d1 wants a D1 database id (a UUID, as `wrangler d1 list` shows it), not {s:?}"));
        }
        w.d1 = Some(s.to_ascii_lowercase());
    }
    if let Some(s) = f.r2.map(|s| s.trim().to_string()) {
        if !bucket_ok(&s) {
            return Err(format!("app.yaml: workers.r2 wants an R2 bucket name (3 to 63 lower-case letters, digits and -), not {s:?}"));
        }
        w.r2 = Some(s);
    }
    w.vars = f.vars.map(workers_vars).transpose()?.unwrap_or_default();
    Ok(w)
}

/// app.yaml `workers` (or the same map from the environment, which
/// `gay-server build` reads from GAY_WORKERS_NAME, GAY_WORKERS_D1 and
/// GAY_WORKERS_R2 over app.yaml's).
pub fn workers_config(v: &Value) -> Result<WorkersConfig, String> {
    match v {
        Value::Null => Ok(WorkersConfig::default()),
        v => workers(read(FILE, "workers", v)?),
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        AppConfig {
            port: 8787,
            host: "127.0.0.1".into(),
            isolates: 0,
            main: "main.ys".into(),
            cpu_ms: 100.0,
            body_kb: 1024,
            upload_mb: 10,
            deadline_ms: 30_000,
            asks: 64,
            fetch: Vec::new(),
            env: Vec::new(),
            secrets: Vec::new(),
            secret_rules: Default::default(),
            secret_opaque: Vec::new(),
            trust_proxy: false,
            db: ".data/app.sqlite".into(),
            blobs: ".data/blobs".into(),
            memory_mb: 128,
            drain_ms: 10_000,
            hashes: 0,
            connections: 10_000,
            tls: None,
            metrics: None,
            cron: Vec::new(),
            requires: Vec::new(),
            content: Vec::new(),
            static_dir: None,
            static_cache: None,
            static_headers: Vec::new(),
            error_headers: Vec::new(),
            workers: WorkersConfig::default(),
            actors: Vec::new(),
            webtransport_port: None,
        }
    }
}

const FILE: &str = "app.yaml";

/// `app.yaml` as written: each key as the YAML has it, checked after.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct SettingsFile {
    port: Option<u64>,
    host: Option<String>,
    isolates: Option<u64>,
    main: Option<String>,
    limits: Option<LimitsOfApp>,
    fetch: Option<Names>,
    env: Option<Names>,
    secrets: Option<SecretsFile>,
    trust_proxy: Option<bool>,
    db: Option<String>,
    blobs: Option<String>,
    tls: Option<Tls>,
    metrics: Option<Metrics>,
    cron: Option<Names>,
    requires: Option<Names>,
    content: Option<Names>,
    #[serde(rename = "static")]
    static_dir: Option<String>,
    static_cache: Option<String>,
    static_headers: Option<Map<String, Value>>,
    error_headers: Option<Map<String, Value>>,
    workers: Option<WorkersFile>,
    actors: Option<Map<String, Value>>,
    webtransport: Option<WebTransport>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case", expecting = "a map like {cpu-ms: 50}")]
struct LimitsOfApp {
    cpu_ms: Option<u64>,
    body_kb: Option<u64>,
    upload_mb: Option<u64>,
    deadline_ms: Option<u64>,
    asks: Option<u64>,
    memory_mb: Option<u64>,
    drain_ms: Option<u64>,
    hashes: Option<u64>,
    connections: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, expecting = "a map like {cert: cert.pem, key: key.pem}")]
struct Tls {
    cert: Option<String>,
    key: Option<String>,
}

/// `metrics`: an address, or `false` for none.
#[derive(Deserialize)]
#[serde(untagged, expecting = "expected an address like 127.0.0.1:9090, or false")]
enum Metrics {
    Off(bool),
    Addr(String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, expecting = "a map like {port: 7878} (UDP)")]
struct WebTransport {
    port: Option<u64>,
}

/// `secrets`: names, or a map of each name to where a fetch may send it.
#[derive(Deserialize)]
#[serde(untagged, expecting = "expected a list of names, or a map like {API_KEY: {hosts: [api.example.com]}}")]
enum SecretsFile {
    Names(Names),
    Rules(Map<String, Value>),
}

/// Where a fetch may send one secret, as app.yaml has it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, expecting = "a map like {hosts: [api.example.com], in: header}")]
struct SecretRuleFile {
    hosts: Option<Names>,
    #[serde(rename = "in")]
    places: Option<Names>,
    opaque: Option<bool>,
}

/// Can one URL's host match both entries, each written as `fetch:` writes
/// them (`host`, `host:port`, `*.domain`)?
fn hosts_meet(a: &str, b: &str) -> bool {
    fn split(s: &str) -> (&str, Option<&str>) {
        match s.rsplit_once(':') {
            Some((h, p)) if !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()) && (!h.contains(':') || h.ends_with(']')) => (h, Some(p)),
            _ => (s, None),
        }
    }
    let (a, b) = (a.to_ascii_lowercase(), b.to_ascii_lowercase());
    let ((a, pa), (b, pb)) = (split(&a), split(&b));
    let under = |x: &str, y: &str| y.strip_prefix('*').is_some_and(|d| x.ends_with(d));
    (a == b || under(a, b) || under(b, a)) && (pa.is_none() || pb.is_none() || pa == pb)
}

/// One secret's rule, checked: its hosts are among `fetch`, and `in` is
/// `header` (the authorization header), `header:<name>`, `url` or `body`.
/// With it, whether the secret is `opaque`.
fn secret_rule(name: &str, v: Value, fetch: &[String]) -> Result<(Option<SecretRule>, bool), String> {
    if v.is_null() {
        return Ok((None, false));
    }
    let at = format!("secrets.{name}");
    let r: SecretRuleFile = read("app.yaml", &at, &v)?;
    let opaque = r.opaque.unwrap_or(false);
    Ok((secret_places(&at, r, fetch)?, opaque))
}

fn secret_places(at: &str, r: SecretRuleFile, fetch: &[String]) -> Result<Option<SecretRule>, String> {
    let mut rule = SecretRule { hosts: names(r.hosts, &format!("{at}.hosts"))?, ..Default::default() };
    for h in &rule.hosts {
        if h == "*" || h == "did:web" || h.contains('/') {
            return Err(format!("app.yaml: {at}.hosts wants host names like api.example.com, not {h:?}"));
        }
        if !fetch.iter().any(|f| f == "*" || hosts_meet(f, h)) {
            return Err(format!("app.yaml: {at}.hosts has {h}, which fetch doesn't list, so no request could take the secret there"));
        }
    }
    let places = names(r.places, &format!("{at}.in"))?;
    if rule.hosts.is_empty() {
        return match places.is_empty() {
            true => Ok(None),
            false => Err(format!("app.yaml: {at} has in but no hosts: name the hosts a fetch may send it to")),
        };
    }
    if places.is_empty() {
        rule.headers.push("authorization".into());
    }
    for p in places {
        match p.as_str() {
            "header" => rule.headers.push("authorization".into()),
            "url" => rule.url = true,
            "body" => rule.body = true,
            other => match other.strip_prefix("header:").map(str::trim).filter(|h| !h.is_empty()) {
                Some(h) => rule.headers.push(h.to_ascii_lowercase()),
                None => return Err(format!("app.yaml: {at}.in wants header, header:<name>, url or body (or a list of them), not {other:?}")),
            },
        }
    }
    Ok(Some(rule))
}

/// A name, or a list of names (`fetch`, `env`, `secrets`, `requires`, `content`, `cron`).
#[derive(Deserialize)]
#[serde(untagged, expecting = "expected a name, or a list of names")]
enum Names {
    One(String),
    Many(Vec<String>),
}

/// The headers the static files get, set by the server itself, which
/// `static-headers` may not change.
const OWN_STATIC_HEADERS: &[&str] = &["content-type", "content-length", "etag", "cache-control", "location", "transfer-encoding", "connection"];

/// The same for `error-headers`.
const OWN_ERROR_HEADERS: &[&str] = &["content-type", "content-length", "retry-after", "transfer-encoding", "connection"];

/// `static-headers: {access-control-allow-origin: "*"}` or `error-headers`
/// (`key`), which can't set `own`: names in lower case.
fn header_map(key: &str, own: &[&str], m: Map<String, Value>) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for (k, v) in m {
        let name = k.trim().to_ascii_lowercase();
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)) {
            return Err(format!("app.yaml: {key}: {k:?} isn't a header name"));
        }
        if own.contains(&name.as_str()) {
            let hint = if name == "cache-control" { " (use static-cache)" } else { "" };
            return Err(format!("app.yaml: {key} can't set {name}: gay-server sets it{hint}"));
        }
        let value = match v {
            Value::String(t) => t.trim().to_string(),
            Value::Number(n) => n.to_string(),
            _ => return Err(format!("app.yaml: {key}: {name} wants text, not {v}")),
        };
        // What a header can't be sent with (the http crate's rule).
        if value.chars().any(|c| c.is_ascii_control() && c != '\t') {
            return Err(format!("app.yaml: {key}: {name} can't hold a line break or another control character"));
        }
        out.push((name, value));
    }
    Ok(out)
}

fn unknown(what: &str, k: &str, known: &[&str]) -> String {
    format!("{what}: unknown key {k:?} (known: {})", known.join(", "))
}

/// Set `slot` from a whole number key, if it is there and from `lo` to `hi`.
fn set<T>(slot: &mut T, n: Option<u64>, key: &str, lo: u64, hi: u64, to: impl FnOnce(u64) -> T) -> Result<(), String> {
    match n {
        Some(n) if !(lo..=hi).contains(&n) => Err(format!("app.yaml: {key} wants a whole number from {lo} to {hi}, not {n}")),
        Some(n) => {
            *slot = to(n);
            Ok(())
        }
        None => Ok(()),
    }
}

fn names(v: Option<Names>, key: &str) -> Result<Vec<String>, String> {
    match v {
        None => Ok(Vec::new()),
        Some(Names::One(s)) => Ok(vec![s]),
        Some(Names::Many(a)) => a
            .iter()
            .map(|s| match s.trim() {
                "" => Err(format!("app.yaml: {key} wants a list of names, not {s:?}")),
                s => Ok(s.to_string()),
            })
            .collect(),
    }
}

/// A folder in the app folder: relative, without `..`.
fn folder(s: &str, key: &str) -> Result<String, String> {
    let t = s.trim().trim_end_matches('/');
    let bad = t.is_empty() || t.starts_with('/') || t.starts_with('\\') || t.contains(':') || t.split(['/', '\\']).any(|p| p == ".." || p == "." || p.is_empty());
    if bad {
        return Err(format!("app.yaml: {key} wants a folder in the app folder, like public, not {s:?}"));
    }
    Ok(t.to_string())
}

/// Check `app.yaml` (null for an empty or missing file).
pub fn check_config(v: &Value) -> Result<AppConfig, String> {
    let mut c = AppConfig::default();
    if v.is_null() {
        return Ok(c);
    }
    // serde reads a list as a struct's fields in order; app.yaml is a map.
    if !v.is_object() {
        return Err(format!("app.yaml: wants a map of settings, not {v}"));
    }
    let s: SettingsFile = read(FILE, "", v)?;
    set(&mut c.port, s.port, "port", 0, 65535, |n| n as u16)?;
    set(&mut c.isolates, s.isolates, "isolates", 0, 1024, |n| n as usize)?;
    if let Some(l) = s.limits {
        set(&mut c.cpu_ms, l.cpu_ms, "limits.cpu-ms", 1, 60_000, |n| n as f64)?;
        set(&mut c.body_kb, l.body_kb, "limits.body-kb", 0, 1 << 20, |n| n as usize)?;
        set(&mut c.upload_mb, l.upload_mb, "limits.upload-mb", 0, 4096, |n| n as usize)?;
        set(&mut c.deadline_ms, l.deadline_ms, "limits.deadline-ms", 1, 3_600_000, |n| n)?;
        set(&mut c.asks, l.asks, "limits.asks", 0, 100_000, |n| n as usize)?;
        set(&mut c.memory_mb, l.memory_mb, "limits.memory-mb", 1, 1 << 20, |n| n as usize)?;
        set(&mut c.drain_ms, l.drain_ms, "limits.drain-ms", 0, 3_600_000, |n| n)?;
        set(&mut c.hashes, l.hashes, "limits.hashes", 0, 1024, |n| n as usize)?;
        set(&mut c.connections, l.connections, "limits.connections", 0, 1 << 20, |n| n as usize)?;
    }
    if let Some(h) = s.host {
        if h.is_empty() {
            return Err("app.yaml: host wants an address like 127.0.0.1 or 0.0.0.0".into());
        }
        c.host = h;
    }
    if let Some(m) = s.main {
        if !m.ends_with(".ys") || m.contains("..") || m.starts_with('/') {
            return Err(format!("app.yaml: main wants a .ys file in the app folder, not {m:?}"));
        }
        c.main = m;
    }
    c.fetch = names(s.fetch, "fetch")?;
    if let Some(bad) = c.fetch.iter().find(|h| h.contains('/')) {
        return Err(format!("app.yaml: fetch wants host names like api.example.com or localhost:8080, not {bad:?}"));
    }
    c.env = names(s.env, "env")?;
    match s.secrets {
        None => {}
        Some(SecretsFile::Names(n)) => c.secrets = names(Some(n), "secrets")?,
        Some(SecretsFile::Rules(m)) => {
            for (name, v) in m {
                let (rule, opaque) = secret_rule(&name, v, &c.fetch)?;
                if let Some(rule) = rule {
                    c.secret_rules.insert(name.clone(), rule);
                }
                if opaque {
                    c.secret_opaque.push(name.clone());
                }
                c.secrets.push(name);
            }
        }
    }
    if let Some(bad) = c.secrets.iter().find(|n| !secret_name_ok(n)) {
        return Err(format!("app.yaml: secrets wants names of letters, digits and _, like API_KEY, not {bad:?}"));
    }
    if let Some(both) = c.secrets.iter().find(|n| c.env.contains(n)) {
        return Err(format!("app.yaml: {both} is in env and in secrets; a secret's value is never the app's to read, so keep it in secrets alone"));
    }
    c.requires = names(s.requires, "requires")?;
    c.content = names(s.content, "content")?.iter().map(|f| folder(f, "content")).collect::<Result<_, _>>()?;
    c.static_dir = s.static_dir.map(|f| folder(&f, "static")).transpose()?;
    if let Some(t) = s.static_cache {
        if t.trim().is_empty() || t.contains(['\r', '\n']) {
            return Err(format!("app.yaml: static-cache wants a cache-control value, like \"public, max-age=3600\", not {t:?}"));
        }
        c.static_cache = Some(t.trim().to_string());
    }
    c.static_headers = s.static_headers.map(|m| header_map("static-headers", OWN_STATIC_HEADERS, m)).transpose()?.unwrap_or_default();
    c.error_headers = s.error_headers.map(|m| header_map("error-headers", OWN_ERROR_HEADERS, m)).transpose()?.unwrap_or_default();
    if let Some(w) = s.workers {
        c.workers = workers(w)?;
    }
    c.actors = s.actors.map(actors_config).transpose()?.unwrap_or_default();
    if let Some(p) = s.webtransport.and_then(|w| w.port) {
        c.webtransport_port = Some(u16::try_from(p).ok().filter(|p| *p >= 1).ok_or(format!("app.yaml: webtransport.port wants a UDP port, 1 to 65535, not {p}"))?);
    }
    if let Some(b) = s.blobs {
        if b.trim().is_empty() {
            return Err("app.yaml: blobs wants a folder, like .data/blobs".into());
        }
        c.blobs = b;
    }
    if let Some(d) = s.db {
        if d.trim().is_empty() {
            return Err("app.yaml: db wants a file name, like .data/app.sqlite".into());
        }
        c.db = d;
    }
    if let Some(t) = s.tls {
        let file = |f: Option<String>| f.filter(|f| !f.trim().is_empty());
        let (Some(cert), Some(key)) = (file(t.cert), file(t.key)) else { return Err("app.yaml: tls wants {cert: cert.pem, key: key.pem}, both as file names".into()) };
        c.tls = Some((cert, key));
    }
    c.metrics = match s.metrics {
        None | Some(Metrics::Off(false)) => None,
        Some(Metrics::Addr(a)) if a.parse::<std::net::SocketAddr>().is_ok() => Some(a),
        Some(Metrics::Addr(a)) => return Err(format!("app.yaml: metrics wants an address like 127.0.0.1:9090, not {a:?}")),
        Some(Metrics::Off(true)) => return Err("app.yaml: metrics wants an address like 127.0.0.1:9090, not true".into()),
    };
    c.cron = names(s.cron, "cron")?.iter().map(|e| Cron::parse(e).map_err(|why| format!("app.yaml: cron {e:?}: {why}"))).collect::<Result<_, _>>()?;
    if c.cron.len() > MAX_CRONS {
        return Err(format!("app.yaml: cron has more than {MAX_CRONS} schedules"));
    }
    c.trust_proxy = s.trust_proxy.unwrap_or(false);
    if let Some((k, _)) = c.workers.vars.iter().find(|(k, _)| c.secrets.contains(k)) {
        return Err(format!("app.yaml: workers.vars.{k} is a secret, and a variable is plain text in wrangler.toml; set it with `npx wrangler secret put {k}`"));
    }
    if let Some((k, _)) = c.workers.vars.iter().find(|(k, _)| !c.env.contains(k)) {
        return Err(format!("app.yaml: workers.vars.{k} isn't in env, so the app wouldn't see it"));
    }
    Ok(c)
}

/// The most cron schedules one app may have.
pub const MAX_CRONS: usize = 64;

/// A cron schedule: five fields, `minute hour day-of-month month
/// day-of-week`, in UTC, as Cloudflare's Cron Triggers read them. A field is
/// `*`, a number, a range `a-b`, any of those with a step (`*/15`, `0-30/10`,
/// `5/10` = from 5 on), or a list of them (`1,15,30`). Months and days may be
/// names (`jan`). Day of week takes names only (`mon`, `sat-sun` is
/// backwards, `mon-fri`, `*/2`): Cloudflare counts 1 as Sunday where most
/// crons count it as Monday, so a number would run on different days on
/// the two. When both day fields are
/// restricted, a day matching either one runs (as Vixie cron does).
#[derive(Debug, Clone, PartialEq)]
pub struct Cron {
    /// As written in app.yaml (the event's `cron`, and how a run is named).
    pub expr: String,
    minutes: u64,
    hours: u64,
    days: u64,
    months: u64,
    weekdays: u64,
    /// Day of month and day of week were both restricted: either matches.
    either_day: bool,
}

const MONTHS: &[&str] = &["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
const WEEKDAYS: &[&str] = &["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

/// One field's values as bits: `lo..=hi`, names counted from `names_from`.
fn cron_field(f: &str, what: &str, lo: u32, hi: u32, names: &[&str], names_from: u32) -> Result<u64, String> {
    let num = |t: &str| -> Result<u32, String> {
        if let Some(i) = names.iter().position(|n| t.eq_ignore_ascii_case(n)) {
            return Ok(i as u32 + names_from);
        }
        match t.parse::<u32>() {
            Ok(n) if (lo..=hi).contains(&n) => Ok(n),
            _ => Err(format!("{what} wants {lo} to {hi}{}, not {t:?}", if names.is_empty() { "" } else { " or a name" })),
        }
    };
    let mut bits = 0u64;
    for item in f.split(',') {
        let (range, step) = match item.split_once('/') {
            Some((r, s)) => match s.parse::<u32>() {
                Ok(s) if s >= 1 && s <= hi => (r, s),
                _ => return Err(format!("{what}: a step wants a number from 1 to {hi}, not {s:?}")),
            },
            None => (item, 1),
        };
        let (a, b) = match range {
            "*" => (lo, hi),
            r => match r.split_once('-') {
                Some((a, b)) => (num(a)?, num(b)?),
                // `5/10`: from 5 on; `5`: just 5.
                None if step > 1 || item.contains('/') => (num(r)?, hi),
                None => (num(r)?, num(r)?),
            },
        };
        if a > b {
            return Err(format!("{what}: the range {range} runs backwards"));
        }
        let mut n = a;
        while n <= b {
            bits |= 1 << n;
            n += step;
        }
    }
    Ok(bits)
}

impl Cron {
    pub fn parse(expr: &str) -> Result<Cron, String> {
        let f: Vec<&str> = expr.split_whitespace().collect();
        if f.len() != 5 {
            return Err("wants five fields: minute hour day-of-month month day-of-week (like */5 * * * *)".into());
        }
        // Names only (see above); `*` and steps on it are the same on both.
        for item in f[4].split(',') {
            let range = item.split_once('/').map_or(item, |(r, _)| r);
            if range != "*" && range.split('-').any(|t| t.bytes().all(|b| b.is_ascii_digit()) && !t.is_empty()) {
                return Err(format!(
                    "day of week wants names like mon or mon-fri, not {item:?} (Cloudflare counts 1 as Sunday, most crons count it as Monday)"
                ));
            }
        }
        let weekdays = cron_field(f[4], "day of week", 0, 6, WEEKDAYS, 0)?;
        Ok(Cron {
            expr: f.join(" "),
            minutes: cron_field(f[0], "minute", 0, 59, &[], 0)?,
            hours: cron_field(f[1], "hour", 0, 23, &[], 0)?,
            days: cron_field(f[2], "day of month", 1, 31, &[], 0)?,
            months: cron_field(f[3], "month", 1, 12, MONTHS, 1)?,
            weekdays,
            either_day: !f[2].starts_with('*') && !f[4].starts_with('*'),
        })
    }

    /// Does the minute starting at `secs` (Unix time) match?
    pub fn matches(&self, secs: u64) -> bool {
        let (minute, hour) = ((secs / 60) % 60, (secs / 3600) % 24);
        let days = secs / 86400;
        // 1970-01-01 was a Thursday.
        let weekday = (days + 4) % 7;
        let (_, month, day) = civil(days);
        let bit = |set: u64, n: u64| set & (1 << n) != 0;
        let day_ok = if self.either_day {
            bit(self.days, day) || bit(self.weekdays, weekday)
        } else {
            bit(self.days, day) && bit(self.weekdays, weekday)
        };
        bit(self.minutes, minute) && bit(self.hours, hour) && bit(self.months, month) && day_ok
    }

    /// The first minute at or after `secs` that matches (None if none
    /// within about eight years: `0 0 31 2 *` never comes).
    pub fn next(&self, secs: u64) -> Option<u64> {
        let mut t = secs.div_ceil(60) * 60;
        let end = t + 8 * 366 * 86400;
        while t < end {
            let days = t / 86400;
            let (_, month, day) = civil(days);
            let weekday = (days + 4) % 7;
            let day_ok = if self.either_day {
                self.days & (1 << day) != 0 || self.weekdays & (1 << weekday) != 0
            } else {
                self.days & (1 << day) != 0 && self.weekdays & (1 << weekday) != 0
            };
            if self.months & (1 << month) == 0 || !day_ok {
                t = (days + 1) * 86400;
                continue;
            }
            if self.hours & (1 << ((t / 3600) % 24)) == 0 {
                t = (t / 3600 + 1) * 3600;
                continue;
            }
            if self.matches(t) {
                return Some(t);
            }
            t += 60;
        }
        None
    }
}

/// Unix time in ms as an RFC 3339 UTC time to the millisecond
/// (`2026-12-07T09:30:00.123Z`), for JSON log lines.
pub fn utc_time(ms: u64) -> String {
    let s = ms / 1000;
    let (y, mo, d) = civil(s / 86_400);
    let t = s % 86_400;
    format!("{y:04}-{mo:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z", t / 3600, t / 60 % 60, t % 60, ms % 1000)
}

/// Days since 1970-01-01 as (year, month 1-12, day 1-31) (Howard Hinnant's
/// civil_from_days).
fn civil(days: u64) -> (u64, u64, u64) {
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + u64::from(month <= 2), month, day)
}

/// A test's `env:` or `secrets:` map.
fn test_map(at: &str, m: &Map<String, Value>, key: &str) -> Result<Map<String, Value>, String> {
    match m.get(key) {
        None | Some(Value::Null) => Ok(Map::new()),
        Some(Value::Object(e)) => Ok(e.clone()),
        Some(other) => Err(format!("{at}: {key} wants a map, not {other}")),
    }
}

/// A test's `secrets:`, each a made-up value (text) or nil for one not set.
fn test_secrets(at: &str, m: &Map<String, Value>) -> Result<Map<String, Value>, String> {
    let s = test_map(at, m, "secrets")?;
    match s.iter().find(|(n, v)| !secret_name_ok(n) || !(v.is_string() || v.is_null())) {
        Some((n, v)) => Err(format!("{at}: secrets wants names with a made-up value as text, like {{API_KEY: test-key}}, not {n}: {v}")),
        None => Ok(s),
    }
}

/// One test of a test file: a request, the answers its asks get, and what
/// the reply must have.
#[derive(Debug, Clone, PartialEq)]
pub struct TestCase {
    pub name: String,
    pub method: String,
    /// Path and query.
    pub target: String,
    /// Lowercased names.
    pub headers: Vec<(String, String)>,
    pub content_type: Option<String>,
    /// The body, unless it is an upload or multipart ([`TestCase::body_bytes`]).
    pub body: Vec<u8>,
    /// `upload:` the whole body, sent as an upload.
    pub upload: Option<TestBytes>,
    /// `files:` sent as `multipart/form-data`, with `body`'s text fields.
    pub files: Vec<TestFile>,
    /// The text fields of a multipart body.
    pub fields: Vec<(String, String)>,
    /// What the request's `env` is (only these names).
    pub env: Map<String, Value>,
    /// The values of the app's secrets in this test (only these names):
    /// the request's `secrets` has a handle for each.
    pub secrets: Map<String, Value>,
    /// The request's `now` (ms).
    pub now: u64,
    /// Each ask in turn: what it must have (keys it lists, compared
    /// as [`partial`] does), and the answer it gets.
    pub answers: Vec<(Option<Value>, Value)>,
    /// What the reply must have: `status`, `headers` (those listed), `json`,
    /// `text` or `html`.
    pub reply: Map<String, Value>,
    /// A scheduled run instead of a request: its cron expression (`now` is
    /// its time).
    pub scheduled: Option<String>,
}

const TEST_KEYS: &[&str] = &["name", "request", "scheduled", "env", "secrets", "answers", "reply"];
const SCHEDULED_KEYS: &[&str] = &["cron", "time"];
const REQUEST_KEYS: &[&str] = &["method", "path", "headers", "body", "upload", "files", "now"];
const FILE_KEYS: &[&str] = &["name", "filename", "type", "file", "base64", "text"];

/// The boundary of a test's multipart body.
pub const TEST_BOUNDARY: &str = "gay-server-test-boundary-7MA4YWxkTrZu0gW";

/// Bytes a test sends: given in the test, or a file of the app folder,
/// read when the test runs.
#[derive(Debug, Clone, PartialEq)]
pub enum TestBytes {
    Inline(Vec<u8>),
    File(String),
}

/// One file of a test's multipart body.
#[derive(Debug, Clone, PartialEq)]
pub struct TestFile {
    pub name: String,
    pub filename: String,
    pub content_type: String,
    pub bytes: TestBytes,
}

impl TestBytes {
    /// `{file: fixtures/a.png}`, `{base64: ..}` or `{text: ..}` (and, in
    /// `files`, the part's other keys, checked by the caller).
    fn from_map(at: &str, m: &Map<String, Value>) -> Result<TestBytes, String> {
        use base64::Engine;
        let given: Vec<&str> = ["file", "base64", "text"].into_iter().filter(|k| m.contains_key(*k)).collect();
        if given.len() != 1 {
            return Err(format!("{at}: wants one of file: (a path in the app folder), base64: or text:"));
        }
        let Some(v) = m[given[0]].as_str() else { return Err(format!("{at}: {} wants text", given[0])) };
        Ok(match given[0] {
            "file" => {
                if v.is_empty() || v.starts_with('/') || v.split(['/', '\\']).any(|p| p == "..") {
                    return Err(format!("{at}: file wants a path inside the app folder, not {v:?}"));
                }
                TestBytes::File(v.to_string())
            }
            "base64" => TestBytes::Inline(
                base64::engine::general_purpose::STANDARD.decode(v.split_whitespace().collect::<String>()).map_err(|e| format!("{at}: base64: {e}"))?,
            ),
            _ => TestBytes::Inline(v.as_bytes().to_vec()),
        })
    }

    fn read(&self, dir: &std::path::Path) -> Result<Vec<u8>, String> {
        match self {
            TestBytes::Inline(b) => Ok(b.clone()),
            TestBytes::File(f) => std::fs::read(dir.join(f)).map_err(|e| format!("{f}: {e}")),
        }
    }
}

impl TestCase {
    /// The request's body: `body`, or the upload, or a multipart body of
    /// `fields` and `files` (files read from the app folder `dir`).
    pub fn body_bytes(&self, dir: &std::path::Path) -> Result<Vec<u8>, String> {
        if let Some(u) = &self.upload {
            return u.read(dir);
        }
        if self.files.is_empty() {
            return Ok(self.body.clone());
        }
        let quote = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let mut out = Vec::new();
        for (k, v) in &self.fields {
            out.extend_from_slice(format!("--{TEST_BOUNDARY}\r\ncontent-disposition: form-data; name=\"{}\"\r\n\r\n{v}\r\n", quote(k)).as_bytes());
        }
        for f in &self.files {
            out.extend_from_slice(
                format!(
                    "--{TEST_BOUNDARY}\r\ncontent-disposition: form-data; name=\"{}\"; filename=\"{}\"\r\ncontent-type: {}\r\n\r\n",
                    quote(&f.name),
                    quote(&f.filename),
                    f.content_type
                )
                .as_bytes(),
            );
            out.extend_from_slice(&f.bytes.read(dir)?);
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(format!("--{TEST_BOUNDARY}--\r\n").as_bytes());
        Ok(out)
    }
}
const REPLY_KEYS: &[&str] = &["status", "headers", "json", "text", "html", "later", "blob"];

/// Check a test file: a list of tests.
pub fn check_tests(file: &str, v: &Value) -> Result<Vec<TestCase>, String> {
    let Value::Array(items) = v else {
        return Err(format!("{file}: wants a list of tests"));
    };
    items.iter().enumerate().map(|(i, t)| check_test(file, i, t)).collect()
}

fn check_test(file: &str, i: usize, t: &Value) -> Result<TestCase, String> {
    let at = format!("{file} test {}", i + 1);
    let Value::Object(m) = t else { return Err(format!("{at}: wants a map")) };
    if let Some(k) = m.keys().find(|k| !TEST_KEYS.contains(&k.as_str())) {
        return Err(unknown(&at, k, TEST_KEYS));
    }
    let name = match m.get("name") {
        Some(Value::String(s)) => s.clone(),
        None => format!("test {}", i + 1),
        Some(other) => return Err(format!("{at}: name wants text, not {other}")),
    };
    let at = format!("{file}: {name}");
    let scheduled = match (m.get("request"), m.get("scheduled")) {
        (None, Some(Value::Object(s))) => {
            if let Some(k) = s.keys().find(|k| !SCHEDULED_KEYS.contains(&k.as_str())) {
                return Err(unknown(&format!("{at} scheduled"), k, SCHEDULED_KEYS));
            }
            let cron = match s.get("cron") {
                None => "* * * * *".to_string(),
                Some(Value::String(e)) => Cron::parse(e).map_err(|why| format!("{at}: scheduled cron {e:?}: {why}"))?.expr,
                Some(other) => return Err(format!("{at}: scheduled cron wants text like */5 * * * *, not {other}")),
            };
            let time = match s.get("time") {
                None => 0,
                Some(v) => v.as_u64().ok_or(format!("{at}: scheduled time wants a whole number of ms"))?,
            };
            Some((cron, time))
        }
        (Some(Value::Object(_)), None) => None,
        (Some(_), Some(_)) => return Err(format!("{at}: wants a request or scheduled, not both")),
        _ => return Err(format!("{at}: wants a request: {{method, path, headers, body}}, or scheduled: {{cron, time}}")),
    };
    if let Some((cron, now)) = scheduled {
        let (env, secrets) = (test_map(&at, m, "env")?, test_secrets(&at, m)?);
        let reply = match m.get("reply") {
            None => Map::new(),
            Some(Value::Object(r)) => r.clone(),
            Some(other) => return Err(format!("{at}: reply wants a map, not {other}")),
        };
        if let Some(k) = reply.keys().find(|k| !REPLY_KEYS.contains(&k.as_str())) {
            return Err(unknown(&format!("{at} reply"), k, REPLY_KEYS));
        }
        return Ok(TestCase {
            name,
            method: String::new(),
            target: String::new(),
            headers: Vec::new(),
            content_type: None,
            body: Vec::new(),
            upload: None,
            files: Vec::new(),
            fields: Vec::new(),
            env,
            secrets,
            now,
            answers: test_answers(&at, m.get("answers"))?,
            reply,
            scheduled: Some(cron),
        });
    }
    let Some(Value::Object(req)) = m.get("request") else { unreachable!("checked above") };
    if let Some(k) = req.keys().find(|k| !REQUEST_KEYS.contains(&k.as_str())) {
        return Err(unknown(&format!("{at} request"), k, REQUEST_KEYS));
    }
    let method = req.get("method").and_then(Value::as_str).unwrap_or("GET").to_ascii_uppercase();
    if method.is_empty() || !method.bytes().all(|b| b.is_ascii_alphabetic()) {
        return Err(format!("{at}: request method wants a word like GET"));
    }
    let target = match req.get("path") {
        Some(Value::String(p)) if p.starts_with('/') => p.clone(),
        other => return Err(format!("{at}: request path wants text starting with /, not {}", other.unwrap_or(&Value::Null))),
    };
    let mut headers = Vec::new();
    match req.get("headers") {
        None | Some(Value::Null) => {}
        Some(Value::Object(h)) => {
            for (k, v) in h {
                let Some(v) = v.as_str() else { return Err(format!("{at}: header {k} wants text")) };
                headers.push((k.to_ascii_lowercase(), v.to_string()));
            }
        }
        Some(other) => return Err(format!("{at}: request headers wants a map, not {other}")),
    }
    let given_ct = headers.iter().find(|(k, _)| k == "content-type").map(|(_, v)| v.clone());
    let (mut upload, mut files, mut fields) = (None, Vec::new(), Vec::new());
    let (content_type, body) = match (req.get("upload"), req.get("files")) {
        (Some(_), Some(_)) => return Err(format!("{at}: a request has upload or files, not both")),
        (Some(u), None) => {
            if req.get("body").is_some_and(|b| !b.is_null()) {
                return Err(format!("{at}: an upload is the whole body: leave body out"));
            }
            let Value::Object(u) = u else { return Err(format!("{at}: upload wants {{file: fixtures/a.png}}, {{base64: ..}} or {{text: ..}}")) };
            if let Some(k) = u.keys().find(|k| !["file", "base64", "text"].contains(&k.as_str())) {
                return Err(unknown(&format!("{at} upload"), k, &["file", "base64", "text"]));
            }
            upload = Some(TestBytes::from_map(&format!("{at} upload"), u)?);
            (given_ct.or(Some("application/octet-stream".into())), Vec::new())
        }
        (None, Some(fs)) => {
            let Value::Array(list) = fs else { return Err(format!("{at}: files wants a list of {{name, filename, type, file}}")) };
            for (j, f) in list.iter().enumerate() {
                let fat = format!("{at} file {}", j + 1);
                let Value::Object(f) = f else { return Err(format!("{fat}: wants a map")) };
                if let Some(k) = f.keys().find(|k| !FILE_KEYS.contains(&k.as_str())) {
                    return Err(unknown(&fat, k, FILE_KEYS));
                }
                let text = |k: &str, or: &str| match f.get(k) {
                    None => Ok(or.to_string()),
                    Some(Value::String(s)) if !s.contains(['\r', '\n']) => Ok(s.clone()),
                    Some(other) => Err(format!("{fat}: {k} wants text on one line, not {other}")),
                };
                let name = text("name", "")?;
                if name.is_empty() {
                    return Err(format!("{fat}: wants a name (the form field's)"));
                }
                let filename = text("filename", "file")?;
                let content_type = text("type", "application/octet-stream")?;
                files.push(TestFile { name, filename, content_type, bytes: TestBytes::from_map(&fat, f)? });
            }
            match req.get("body") {
                None | Some(Value::Null) => {}
                Some(Value::Object(b)) => {
                    for (k, v) in b {
                        let vs = match v {
                            Value::Array(a) => a.clone(),
                            v => vec![v.clone()],
                        };
                        for v in vs {
                            let Value::String(v) = v else { return Err(format!("{at}: with files, body is a map of text fields; {k} is not text")) };
                            fields.push((k.clone(), v));
                        }
                    }
                }
                Some(other) => return Err(format!("{at}: with files, body is a map of text fields, not {other}")),
            }
            (Some(format!("multipart/form-data; boundary={TEST_BOUNDARY}")), Vec::new())
        }
        (None, None) => match req.get("body") {
            None | Some(Value::Null) => (given_ct, Vec::new()),
            Some(Value::String(s)) => (given_ct.or(Some("text/plain".into())), s.clone().into_bytes()),
            Some(v) => (given_ct.or(Some("application/json".into())), v.to_string().into_bytes()),
        },
    };
    // A multipart body's content type names its boundary: the test's wins.
    if !files.is_empty() {
        headers.retain(|(k, _)| k != "content-type");
    }
    if !headers.iter().any(|(k, _)| k == "content-type")
        && let Some(ct) = &content_type
    {
        headers.push(("content-type".into(), ct.clone()));
    }
    let now = match req.get("now") {
        None => 0,
        Some(v) => v.as_u64().ok_or(format!("{at}: request now wants a whole number of ms"))?,
    };
    let (env, secrets) = (test_map(&at, m, "env")?, test_secrets(&at, m)?);
    let answers = test_answers(&at, m.get("answers"))?;
    let reply = match m.get("reply") {
        Some(Value::Object(r)) => r.clone(),
        _ => return Err(format!("{at}: wants a reply: {{status, json, text, headers}}")),
    };
    if let Some(k) = reply.keys().find(|k| !REPLY_KEYS.contains(&k.as_str())) {
        return Err(unknown(&format!("{at} reply"), k, REPLY_KEYS));
    }
    Ok(TestCase { name, method, target, headers, content_type, body, upload, files, fields, env, secrets, now, answers, reply, scheduled: None })
}

type Answers = Vec<(Option<Value>, Value)>;

fn test_answers(at: &str, v: Option<&Value>) -> Result<Answers, String> {
    let mut answers = Vec::new();
    match v {
        None | Some(Value::Null) => {}
        Some(Value::Array(a)) => {
            for (j, x) in a.iter().enumerate() {
                let Some(o) = x.as_object().filter(|o| o.contains_key("answer") && o.keys().all(|k| k == "answer" || k == "ask")) else {
                    return Err(format!("{at}: answer {} wants {{answer: ..}}, with ask: {{..}} to check the ask", j + 1));
                };
                answers.push((o.get("ask").cloned(), o["answer"].clone()));
            }
        }
        Some(other) => return Err(format!("{at}: answers wants a list, not {other}")),
    }
    Ok(answers)
}

/// Does `got` have what `want` lists? Maps: each key of `want`, recursively;
/// anything else: equal (whole-number floats equal integers).
pub fn partial(want: &Value, got: &Value) -> bool {
    match (want, got) {
        (Value::Object(w), Value::Object(g)) => w.iter().all(|(k, v)| g.get(k).is_some_and(|x| partial(v, x))),
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same(x, y)),
        _ => want == got,
    }
}

/// Equal, with whole-number floats equal to integers.
pub fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same(x, y)),
        (Value::Object(a), Value::Object(b)) => a.len() == b.len() && a.iter().all(|(k, v)| b.get(k).is_some_and(|x| same(v, x))),
        _ => a == b,
    }
}

/// app.yaml's text, read with the engine's loader, for tests elsewhere in
/// the crate.
#[cfg(test)]
pub(crate) fn config_from_text_for_test(text: &str) -> AppConfig {
    crate::isolate::config_from_text(text).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn workers_settings() {
        let c = check_config(&json!({"workers": {"name": "my-api", "d1": "06691309-B533-42ac-b7a9-13f45bbf9c1e", "r2": "my-files"}})).unwrap();
        assert_eq!(c.workers, WorkersConfig { name: Some("my-api".into()), d1: Some("06691309-b533-42ac-b7a9-13f45bbf9c1e".into()), r2: Some("my-files".into()), ..Default::default() });
        let c = check_config(&json!({"env": ["KEEP_DAYS", "MODE"], "workers": {"vars": {"KEEP_DAYS": 1, "MODE": "demo"}, "logs": false}})).unwrap();
        assert_eq!((c.workers.vars, c.workers.logs), (vec![("KEEP_DAYS".into(), "1".into()), ("MODE".into(), "demo".into())], Some(false)));
        assert!(check_config(&json!({"workers": {"vars": {"KEEP_DAYS": 1}}})).unwrap_err().contains("isn't in env"));
        assert_eq!(check_config(&json!({"workers": null})).unwrap().workers, WorkersConfig::default());
        for bad in [json!({"d1": "nope"}), json!({"name": "My_API"}), json!({"r2": "x"}), json!({"zone": "a"}), json!({"d1": 5}), json!("my-api"), json!({"vars": ["A"]}), json!({"vars": {"A": [1]}}), json!({"logs": "yes"})] {
            assert!(check_config(&json!({"workers": bad})).is_err(), "{bad}");
        }
    }

    #[test]
    fn config_defaults_and_keys() {
        assert_eq!(check_config(&Value::Null).unwrap(), AppConfig::default());
        let c = check_config(&json!({"port": 9000, "limits": {"cpu-ms": 20}, "fetch": ["api.example.com"], "env": "KEY"})).unwrap();
        assert_eq!((c.port, c.cpu_ms, c.fetch.len(), c.env), (9000, 20.0, 1, vec!["KEY".to_string()]));
        assert!(check_config(&json!({"prot": 1})).unwrap_err().contains("unknown key \"prot\""));
        assert!(check_config(&json!({"limits": {"cpu": 1}})).is_err());
        assert!(check_config(&json!({"port": 70000})).is_err());
        assert!(check_config(&json!({"main": "../x.ys"})).is_err());
        assert!(check_config(&json!({"fetch": ["https://x.com/"]})).is_err());
        let c = check_config(&json!({"limits": {"memory-mb": 64, "drain-ms": 0}, "tls": {"cert": "c.pem", "key": "k.pem"}, "metrics": "127.0.0.1:9090"})).unwrap();
        assert_eq!((c.memory_mb, c.drain_ms, c.tls, c.metrics), (64, 0, Some(("c.pem".into(), "k.pem".into())), Some("127.0.0.1:9090".into())));
        assert!(check_config(&json!({"tls": {"cert": "c.pem"}})).is_err());
        assert!(check_config(&json!({"metrics": "localhost"})).is_err());
        let c = check_config(&json!({"content": ["content/", "views"], "static": "public", "static-cache": "public, max-age=60"})).unwrap();
        assert_eq!((c.content, c.static_dir, c.static_cache), (vec!["content".into(), "views".into()], Some("public".into()), Some("public, max-age=60".into())));
        let c = check_config(&json!({"error-headers": {"Content-Security-Policy": "default-src 'none'", "cache-control": "no-store"}})).unwrap();
        assert_eq!(c.error_headers, [("content-security-policy".to_string(), "default-src 'none'".to_string()), ("cache-control".to_string(), "no-store".to_string())]);
        for bad in ["Content-Type", "content-length", "a b"] {
            let e = check_config(&json!({"error-headers": {bad: "x"}})).unwrap_err();
            assert!(e.contains("app.yaml: error-headers"), "{e}");
        }
        assert!(check_config(&json!({"error-headers": {"x-a": "b\r\nc: d"}})).unwrap_err().contains("line break"));
        for bad in ["a\u{1}b", "a\u{7f}"] {
            assert!(check_config(&json!({"error-headers": {"x-a": bad}})).unwrap_err().contains("control character"));
        }
        assert!(check_config(&json!({"error-headers": {"x-a": "a\tb 日"}})).is_ok());
        let c = check_config(&json!({"static-headers": {"Access-Control-Allow-Origin": "*", "x-n": 1}})).unwrap();
        assert_eq!(c.static_headers, [("access-control-allow-origin".to_string(), "*".to_string()), ("x-n".to_string(), "1".to_string())]);
        for bad in [json!({"content": "../x"}), json!({"content": "/etc"}), json!({"static": "a/../b"}), json!({"static": ["a", "b"]}), json!({"static": "C:x"}), json!({"static": "."}), json!({"static-cache": "x\ny"}), json!({"static-headers": ["x"]}), json!({"static-headers": {"cache-control": "x"}}), json!({"static-headers": {"a b": "x"}}), json!({"static-headers": {"x-a": "1\n2"}}), json!({"static-headers": {"x-a": [1]}})] {
            assert!(check_config(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn errors_name_the_key_and_what_it_wants() {
        let err = |v: Value| check_config(&v).unwrap_err();
        // Unknown keys, at each level, with the known ones.
        let e = err(json!({"prot": 1})); assert!(e.starts_with("app.yaml: unknown key \"prot\" (known: port, host, isolates,"), "{e}");
        assert_eq!(err(json!({"limits": {"cpu": 1}})), "app.yaml: limits: unknown key \"cpu\" (known: cpu-ms, body-kb, upload-mb, deadline-ms, asks, memory-mb, drain-ms, hashes, connections)");
        assert_eq!(err(json!({"tls": {"cert": "c", "kye": "k"}})), "app.yaml: tls: unknown key \"kye\" (known: cert, key)");
        assert_eq!(err(json!({"workers": {"zone": "a"}})), "app.yaml: workers: unknown key \"zone\" (known: name, d1, r2, vars, logs)");
        assert_eq!(err(json!({"webtransport": {"prot": 1}})), "app.yaml: webtransport: unknown key \"prot\" (known: port)");
        assert!(err(json!({"actors": {"a": {"paht": "/:n"}}})).starts_with("app.yaml: actors.a: unknown key \"paht\" (known: path, index,"));
        assert!(err(json!({"actors": {"a": {"limits": {"socket": 1}}}})).starts_with("app.yaml: actors.a.limits: unknown key \"socket\" (known: message-bytes,"));
        // Wrong types.
        assert_eq!(err(json!({"port": "80"})), "app.yaml: port: invalid type: text \"80\", expected a whole number");
        assert_eq!(err(json!({"limits": {"asks": 1.5}})), "app.yaml: limits.asks: invalid type: floating point `1.5`, expected a whole number");
        assert_eq!(err(json!({"trust-proxy": "yes"})), "app.yaml: trust-proxy: invalid type: text \"yes\", expected a boolean");
        assert_eq!(err(json!({"limits": 5})), "app.yaml: limits: invalid type: integer `5`, expected a map like {cpu-ms: 50}");
        assert_eq!(err(json!({"tls": "c.pem"})), "app.yaml: tls: invalid type: text \"c.pem\", expected a map like {cert: cert.pem, key: key.pem}");
        assert_eq!(err(json!({"workers": "my-api"})), "app.yaml: workers: invalid type: text \"my-api\", expected a map like {name: my-app, d1: <database id>, r2: my-bucket}");
        assert_eq!(err(json!("x")), "app.yaml: wants a map of settings, not \"x\"");
        assert_eq!(err(json!([8080, "0.0.0.0"])), "app.yaml: wants a map of settings, not [8080,\"0.0.0.0\"]");
        assert_eq!(err(json!({"actors": {"a": {"webtransport": 1}}})), "app.yaml: actors.a.webtransport: invalid type: integer `1`, expected a boolean");
        assert_eq!(err(json!({"actors": {"a": null}})), "app.yaml: actors.a: invalid type: null, expected a map like {path: /room/:name, handler: actor}");
        // Keys that take two shapes.
        assert_eq!(err(json!({"fetch": 5})), "app.yaml: fetch: expected a name, or a list of names");
        assert_eq!(err(json!({"env": ["A", 1]})), "app.yaml: env: expected a name, or a list of names");
        assert_eq!(err(json!({"metrics": 5})), "app.yaml: metrics: expected an address like 127.0.0.1:9090, or false");
        assert_eq!(check_config(&json!({"env": ["A", "B"]})).unwrap().env, ["A", "B"]);
        // secrets: names, or each name with where a fetch may send it.
        assert_eq!(check_config(&json!({"secrets": ["A", "B"]})).unwrap().secrets, ["A", "B"]);
        let c = check_config(&json!({"fetch": ["h.dev", "*.x.dev"], "secrets": {"A": null, "B": {"hosts": "h.dev"}, "C": {"hosts": ["h.dev", "*.x.dev"], "in": ["url", "body", "header:X-Key"]}, "D": {}}})).unwrap();
        assert_eq!(c.secrets, ["A", "B", "C", "D"]);
        let rule = |hosts: &[&str], headers: &[&str], url, body| SecretRule { hosts: hosts.iter().map(|s| s.to_string()).collect(), headers: headers.iter().map(|s| s.to_string()).collect(), url, body };
        assert_eq!(c.secret_rules, [("B".to_string(), rule(&["h.dev"], &["authorization"], false, false)), ("C".to_string(), rule(&["h.dev", "*.x.dev"], &["x-key"], true, true))].into());
        assert_eq!(err(json!({"secrets": {"A": {"hosts": "h.dev"}}})), "app.yaml: secrets.A.hosts has h.dev, which fetch doesn't list, so no request could take the secret there");
        // A host may be one of those a wider entry of fetch lets through.
        for (f, h, ok) in [("*.x.dev", "a.x.dev", true), ("h.dev", "h.dev:8080", true), ("h.dev:80", "h.dev:81", false), ("*.x.dev", "x.dev", false), ("*.x.dev", "ax.dev", false), ("[::1]:80", "[::1]", true), ("*", "a.dev", true)] {
            assert_eq!(check_config(&json!({"fetch": f, "secrets": {"A": {"hosts": h}}})).is_ok(), ok, "{f} {h}");
        }
        assert_eq!(err(json!({"fetch": "*", "secrets": {"A": {"hosts": "*"}}})), "app.yaml: secrets.A.hosts wants host names like api.example.com, not \"*\"");
        assert_eq!(err(json!({"fetch": "h.dev", "secrets": {"A": {"hosts": "h.dev", "in": "query"}}})), "app.yaml: secrets.A.in wants header, header:<name>, url or body (or a list of them), not \"query\"");
        assert_eq!(err(json!({"secrets": {"A": {"in": "url"}}})), "app.yaml: secrets.A has in but no hosts: name the hosts a fetch may send it to");
        assert!(err(json!({"secrets": {"A": {"host": "h.dev"}}})).starts_with("app.yaml: secrets.A"), "{}", err(json!({"secrets": {"A": {"host": "h.dev"}}})));
        let c = check_config(&json!({"fetch": "h.dev", "secrets": {"A": {"opaque": true}, "B": {"hosts": "h.dev", "opaque": true}, "C": {"hosts": "h.dev", "opaque": false}}})).unwrap();
        assert_eq!((c.secret_opaque, c.secret_rules.len()), (vec!["A".to_string(), "B".to_string()], 2));
        assert!(err(json!({"secrets": {"A": {"opaque": "yes"}}})).starts_with("app.yaml: secrets.A"));
        assert_eq!(err(json!({"secrets": {"a-b": null}})), "app.yaml: secrets wants names of letters, digits and _, like API_KEY, not \"a-b\"");
        assert_eq!(check_config(&json!({"env": "A"})).unwrap().env, ["A"]);
        assert_eq!(check_config(&json!({"metrics": false})).unwrap().metrics, None);
        assert!(err(json!({"metrics": true})).contains("not true"));
        // Ranges and meanings keep their words, with the value.
        assert_eq!(err(json!({"port": 70000})), "app.yaml: port wants a whole number from 0 to 65535, not 70000");
        assert_eq!(err(json!({"limits": {"cpu-ms": 0}})), "app.yaml: limits.cpu-ms wants a whole number from 1 to 60000, not 0");
        assert_eq!(err(json!({"port": -1})), "app.yaml: port: invalid value: integer `-1`, expected a whole number");
        assert_eq!(err(json!({"tls": {"cert": "c.pem"}})), "app.yaml: tls wants {cert: cert.pem, key: key.pem}, both as file names");
        assert_eq!(err(json!({"webtransport": {"port": 0}})), "app.yaml: webtransport.port wants a UDP port, 1 to 65535, not 0");
        assert!(err(json!({"actors": {"a": {"limits": {"sockets": 0}}}})).contains("actors.a.limits.sockets wants a whole number from 1 to 100000, not 0"));
        assert!(err(json!({"actors": {"a": {"path": "/room"}}})).contains("actors.a.path wants a path with the key last"));
        assert!(err(json!({"workers": {"d1": 5}})).starts_with("app.yaml: workers.d1: invalid type: integer `5`, expected text"));
        assert_eq!(check_config(&json!({"webtransport": {"port": 7878}})).unwrap().webtransport_port, Some(7878));
        assert_eq!(workers_config(&json!({"zone": 1})).unwrap_err(), "app.yaml: workers: unknown key \"zone\" (known: name, d1, r2, vars, logs)");
    }

    #[test]
    fn cron_schedules() {
        // 2026-12-02 (a Wednesday) 09:07 UTC.
        let wed = 1_796_202_420;
        assert_eq!(civil(wed / 86400), (2026, 12, 2));
        assert_eq!(utc_time(wed * 1000 + 7), "2026-12-02T09:07:00.007Z");
        assert_eq!(utc_time(0), "1970-01-01T00:00:00.000Z");
        let c = |e: &str| Cron::parse(e).unwrap();
        assert!(c("* * * * *").matches(wed));
        assert!(c("*/7 9 * * *").matches(wed));
        assert!(!c("*/5 * * * *").matches(wed));
        assert!(c("7 9 2 dec wed").matches(wed));
        assert!(c("0-10/7 9 * * mon-fri").matches(wed));
        assert!(c("7 9 * * mon,wed").matches(wed));
        assert!(!c("7 9 * * sun").matches(wed));
        // Weekday numbers mean different days on Cloudflare: names only.
        for bad in ["7 9 * * 3", "* * * * 0", "* * * * 7", "* * * * 1-5", "* * * * mon,3", "* * * * 1/2"] {
            assert!(Cron::parse(bad).unwrap_err().contains("names"), "{bad}");
        }
        // From mon on with a step ends at sat (as Cloudflare's 2/2: Mon Wed Fri).
        assert_eq!(c("* * * * mon/2").weekdays, c("* * * * mon,wed,fri").weekdays);
        assert_eq!(c("* * * * */2").weekdays, c("* * * * sun,tue,thu,sat").weekdays);
        // Both day fields restricted: either one.
        assert!(c("7 9 15 * wed").matches(wed));
        assert!(!c("7 9 15 * thu").matches(wed));
        assert!(c("7 9 * * SUN").matches(wed + 4 * 86400));
        assert_eq!(c("  */5   * * * * ").expr, "*/5 * * * *");
        assert_eq!(c("*/5 * * * *").next(wed), Some(wed + 3 * 60));
        assert_eq!(c("*/5 * * * *").next(wed + 3 * 60), Some(wed + 3 * 60));
        assert_eq!(c("0 0 1 jan *").next(wed), Some(1_798_761_600), "2027-01-01");
        assert_eq!(c("0 0 29 2 *").next(wed).map(|t| civil(t / 86400)), Some((2028, 2, 29)));
        assert_eq!(c("0 0 31 2 *").next(wed), None);
        for bad in ["* * * *", "60 * * * *", "* 24 * * *", "* * 0 * *", "* * * 13 *", "* * * * sat-sun", "5-1 * * * *", "*/0 * * * *", "x * * * *", "@daily"] {
            assert!(Cron::parse(bad).is_err(), "{bad}");
        }
        assert_eq!(check_config(&json!({"cron": ["*/5 * * * *", "0 3 * * *"]})).unwrap().cron.len(), 2);
        assert!(check_config(&json!({"cron": "61 * * * *"})).unwrap_err().contains("minute wants 0 to 59"));
    }

    #[test]
    fn tests_file() {
        let t = check_tests("t.yaml", &json!([{
            "name": "post", "request": {"method": "post", "path": "/u?x=1", "body": {"a": 1}},
            "answers": [{"answer": [1]}, {"ask": {"sleep": 1}, "answer": null}],
            "reply": {"status": 201}
        }]))
        .unwrap();
        assert_eq!(t[0].method, "POST");
        assert_eq!(t[0].content_type.as_deref(), Some("application/json"));
        assert_eq!(t[0].body, br#"{"a":1}"#);
        assert_eq!(t[0].answers.len(), 2);
        assert!(check_tests("t.yaml", &json!([{"request": {"path": "x"}, "reply": {}}])).is_err());
        assert!(check_tests("t.yaml", &json!([{"request": {"path": "/"}, "reply": {"stauts": 1}}])).is_err());
        assert!(check_tests("t.yaml", &json!([{"request": {"path": "/"}}])).is_err());
        let t = check_tests("t.yaml", &json!([{"scheduled": {"cron": "0  3 * * *", "time": 60000}, "answers": [{"answer": 1}]}])).unwrap();
        assert_eq!((t[0].scheduled.as_deref(), t[0].now, t[0].answers.len(), t[0].reply.len()), (Some("0 3 * * *"), 60000, 1, 0));
        assert!(check_tests("t.yaml", &json!([{"scheduled": {"cron": "nope"}}])).is_err());
        assert!(check_tests("t.yaml", &json!([{"scheduled": {}, "request": {"path": "/"}, "reply": {}}])).is_err());
    }

    #[test]
    fn partial_matches() {
        assert!(partial(&json!({"a": 1}), &json!({"a": 1.0, "b": 2})));
        assert!(!partial(&json!({"a": {"c": 1}}), &json!({"a": {"c": 2}})));
        assert!(partial(&json!([1, {"x": 2}]), &json!([1, {"x": 2.0}])));
        assert!(!partial(&json!([1]), &json!([1, 2])));
    }
}
