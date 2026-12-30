//! One isolate: a ysc runtime with the server prelude and the app loaded,
//! and the request protocol on top of it. Single-threaded and synchronous:
//! the server (crates/gay-server/src/server.rs) runs one per worker thread and does the asks
//! with tokio; the test runner (crates/gay-devtools/src/testrun.rs) answers them from the test.
//!
//! A request goes in as data; what comes out is a [`Step`]: a reply, or an
//! ask (an effect for the host to do) with the continuation `k` that gets
//! its answer. The continuation is a closure inside this runtime, so it
//! never leaves the isolate's thread.

use crate::config::{check_config, AppConfig};
use crate::files::{read_content, Statics};
use std::collections::BTreeMap;
use crate::load::{load, Yaml};
use crate::router::{find, never_reached, Found, Route, UploadRule};
use crate::secrets::Secrets;
use serde_json::{json, Map, Value as Json};
use std::path::{Path, PathBuf};
use gay_ys::value::{from_json, to_json, to_json_with, Value};
use gay_ys_host::Instance;

/// The server prelude: the engine's batteries that need no engine (core
/// helpers, collections, math, deterministic math, RNG, events, state
/// machines; docs/prelude/), then the server's own answers, asks and
/// middleware.
pub const PRELUDE: &[(&str, &str)] = &[
    ("00-core.ys", include_str!("../../gay-core/prelude/00-core.ys")),
    ("05-coll.ys", include_str!("../../gay-core/prelude/05-coll.ys")),
    ("10-math.ys", include_str!("../../gay-core/prelude/10-math.ys")),
    ("12-det.ys", include_str!("../../gay-core/prelude/12-det.ys")),
    ("25-rng.ys", include_str!("../../gay-core/prelude/25-rng.ys")),
    ("41-events.ys", include_str!("../../gay-core/prelude/41-events.ys")),
    ("42-fsm.ys", include_str!("../../gay-core/prelude/42-fsm.ys")),
];
pub const SERVER_PRELUDE: &str = include_str!("prelude.ys");

/// An app as read from its folder: settings and source, ready for any
/// number of isolates to load.
#[derive(Debug, Clone)]
pub struct App {
    pub dir: PathBuf,
    pub config: AppConfig,
    /// main.ys (or app.yaml `main`): its name and text.
    pub main_name: String,
    pub main_src: String,
    /// The `content:` folders' files, by path from the app folder.
    pub content: std::sync::Arc<BTreeMap<String, String>>,
    /// The `static:` folder, served before the routes.
    pub statics: std::sync::Arc<Statics>,
    /// Its own WebAssembly plugins (`plugins/`).
    pub plugins: Vec<crate::plugins::Plugin>,
}

impl App {
    /// Read `dir/app.yaml` (optional) and the main program.
    pub fn read(dir: &Path) -> Result<App, String> {
        let cfg_path = dir.join("app.yaml");
        let mut config = match std::fs::read_to_string(&cfg_path) {
            Ok(text) => config_from_text(&text)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => AppConfig::default(),
            Err(e) => return Err(format!("{}: {e}", cfg_path.display())),
        };
        let plugins = crate::plugins::read(dir, &mut config)?;
        let main_path = dir.join(&config.main);
        let main_src = std::fs::read_to_string(&main_path).map_err(|e| format!("{}: {e}", main_path.display()))?;
        let content = read_content(dir, &config.content).map_err(|e| format!("app.yaml content: {e}"))?;
        let statics = match &config.static_dir {
            Some(f) => Statics { headers: config.static_headers.clone(), ..Statics::read(dir, f, config.static_cache.as_deref()).map_err(|e| format!("app.yaml static: {e}"))? },
            None => Statics::default(),
        };
        Ok(App { dir: dir.to_path_buf(), main_name: config.main.clone(), config, main_src, content: content.into(), statics: statics.into(), plugins })
    }

    /// An app from its program alone (no folder), with no content or static files.
    pub fn from_source(config: AppConfig, main_src: String) -> App {
        App { dir: ".".into(), main_name: config.main.clone(), config, main_src, content: Default::default(), statics: Default::default(), plugins: Vec::new() }
    }
}

/// app.yaml's text, checked.
pub fn config_from_text(text: &str) -> Result<AppConfig, String> {
    let Yaml(v) = load::<Yaml>(text).map_err(|e| format!("app.yaml: {e}"))?;
    check_config(&v)
}

/// A scheduled run's event: the cron expression that came due, when it was
/// due (`time`, ms) and when it runs (`now`), the app's env and the handles
/// of its secrets, an id for logs.
pub fn scheduled_event(cron: &str, time: u64, now: u64, env: &Map<String, Json>, secrets: &Map<String, Json>, id: &str) -> Map<String, Json> {
    let mut m = Map::new();
    m.insert("cron".into(), json!(cron));
    m.insert("time".into(), json!(time));
    m.insert("now".into(), json!(now));
    m.insert("env".into(), Json::Object(env.clone()));
    m.insert("secrets".into(), Json::Object(secrets.clone()));
    m.insert("id".into(), json!(id));
    m
}

/// A finished answer: status, headers, body bytes.
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// The reply as YS gave it (for tests): status, headers, json/text/html.
    pub data: Json,
    /// An error the server made itself ([`Reply::error`], or the prelude's
    /// `not-found` and `not-allowed`: `"own-error" true`), which gets app.yaml
    /// `error-headers` ([`Reply::with_error_headers`]).
    pub own_error: bool,
}

impl Reply {
    /// A reply map from YS: `{"status" n "headers" {..} "json"|"text"|"html" ..}`.
    pub fn from_data(data: Json) -> Result<Reply, String> {
        let Json::Object(m) = &data else { return Err(format!("a reply is a map, not {data}")) };
        let status = match m.get("status") {
            None | Some(Json::Null) => 200,
            Some(s) => match s.as_f64() {
                Some(n) if n.fract() == 0.0 && (100.0..=599.0).contains(&n) => n as u16,
                _ => return Err(format!("a reply's status is a number from 100 to 599, not {s}")),
            },
        };
        let mut headers = Vec::new();
        match m.get("headers") {
            None | Some(Json::Null) => {}
            Some(Json::Object(h)) => {
                for (k, v) in h {
                    // A list sends the header once per item (several set-cookie).
                    let list = match v {
                        Json::Array(items) => items.as_slice(),
                        one => std::slice::from_ref(one),
                    };
                    for v in list {
                        let v = match v {
                            Json::String(s) => s.clone(),
                            Json::Null => continue,
                            other => other.to_string(),
                        };
                        headers.push((k.to_ascii_lowercase(), v));
                    }
                }
            }
            Some(other) => return Err(format!("a reply's headers are a map, not {other}")),
        }
        match m.get("blob") {
            None | Some(Json::Null) => {}
            Some(Json::String(k)) => crate::blobs::check_key(k).map_err(|e| format!("blob-reply: {e}"))?,
            Some(other) => return Err(format!("blob-reply wants a key, not {other}")),
        }
        let (ct, body) = if let Some(j) = m.get("json") {
            ("application/json", j.to_string().into_bytes())
        } else if let Some(t) = m.get("text") {
            ("text/plain; charset=utf-8", text_of(t).into_bytes())
        } else if let Some(h) = m.get("html") {
            ("text/html; charset=utf-8", text_of(h).into_bytes())
        } else {
            ("", Vec::new())
        };
        if !ct.is_empty() && !headers.iter().any(|(k, _)| k == "content-type") {
            headers.push(("content-type".into(), ct.into()));
        }
        Ok(Reply { status, headers, body, own_error: data.get("own-error") == Some(&Json::Bool(true)), data })
    }

    /// The effects main.ys asked to do once this reply is sent (`later`),
    /// whose answers nothing waits for.
    pub fn later(&self) -> Vec<Json> {
        match self.data.get("later") {
            Some(Json::Array(l)) => l.clone(),
            None | Some(Json::Null) => Vec::new(),
            Some(one) => vec![one.clone()],
        }
    }

    /// A `blob-reply`'s key: the host sends that stored file in place of a
    /// body ([`crate::blobs::reply_head`]).
    pub fn blob(&self) -> Option<&str> {
        self.data.get("blob").and_then(Json::as_str)
    }

    /// A JSON error answer, as the server sends it.
    pub fn error(status: u16, data: Json) -> Reply {
        let d = json!({"status": status, "json": data});
        Reply {
            status,
            headers: vec![("content-type".into(), "application/json".into())],
            body: data.to_string().into_bytes(),
            data: d,
            own_error: true,
        }
    }

    /// With app.yaml `error-headers`, when it is an error of the server's
    /// own. A header it has already (middleware's, on a 404) stays.
    pub fn with_error_headers(mut self, headers: &[(String, String)]) -> Reply {
        if self.own_error {
            let more: Vec<_> = headers.iter().filter(|(k, _)| !self.headers.iter().any(|(have, _)| have == k)).cloned().collect();
            self.headers.extend(more);
        }
        self
    }
}

/// A string's text, or another value as JSON.
pub(crate) fn text_of(v: &Json) -> String {
    match v {
        Json::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// What a call into the app gave.
pub enum Step {
    Reply(Reply),
    /// An effect (or a list of them, when `all`) for the host to do; then
    /// `k` gets the answer (a list of answers, when `all`).
    Ask { effect: Json, all: bool, k: Value },
    /// A reply sent in parts (`stream`): send the status and headers, then
    /// get each part with [`Isolate::part`] from `k` (nil in, as with an
    /// ask's answer).
    Stream { reply: Reply, k: Value },
    /// A part of a streamed reply; `k` gives the next one ([`Isolate::part`]),
    /// None: this was the last.
    Chunk { text: String, k: Option<Value> },
    /// The streamed reply is complete.
    End,
}

/// A route of the table, as `gay-server routes` lists it.
pub struct RouteRow {
    pub method: String,
    pub path: String,
    pub handler: String,
    pub middleware: Vec<String>,
    pub upload: UploadRule,
    /// The earlier row that takes all its requests (its number, from 1).
    pub behind: Option<usize>,
}

/// A route row's options map: `{upload: true, upload-mb: 1}`.
fn route_options(v: &Json) -> Result<UploadRule, String> {
    let Json::Object(m) = v else { unreachable!("a map") };
    let mut rule = UploadRule::default();
    for (k, v) in m {
        match (k.as_str(), v) {
            ("upload", Json::Bool(b)) => rule.any_body = *b,
            ("upload", other) => return Err(format!("upload is true or false, not {other}")),
            ("upload-mb", v) => match v.as_u64().filter(|n| (1..=4096).contains(n)) {
                Some(n) => rule.max_mb = Some(n as usize),
                None => return Err(format!("upload-mb is a whole number from 1 to 4096, not {v}")),
            },
            (k, _) => return Err(format!("no route option {k:?}: there are upload and upload-mb")),
        }
    }
    Ok(rule)
}

/// How many asks (crypto, random) one actor event may make.
pub const MAX_ACTOR_ASKS: usize = 64;

pub struct Isolate {
    inst: Instance,
    routes: Vec<Route>,
    rows: Vec<RouteRow>,
    /// Each route's handler wrapped in its middleware and the app's.
    chains: Vec<Value>,
    not_found: Value,
    not_allowed: Value,
    /// main.ys's `scheduled(event)`, for app.yaml `cron`.
    scheduled: Option<Value>,
    /// main.ys's actor reducers, by kind (app.yaml `actors`).
    actors: std::collections::HashMap<String, Value>,
    /// main.ys's job functions (app.yaml `jobs`), by name, each with its `done:` one.
    jobs: std::collections::HashMap<String, (Value, Option<Value>)>,
    cpu_ms: f64,
    memory_mb: usize,
    /// The opaque secrets handed to main.ys (`secrets: {NAME: {opaque:
    /// true}}`), each a value with no text and the handle it stands for:
    /// an ask that holds the value leaves with the handle in its place.
    opaque: Vec<(std::rc::Weak<std::cell::RefCell<Value>>, String)>,
}

/// A function named in route data: its name (looked up) or the function.
fn resolve(inst: &Instance, v: &Value, what: &str) -> Result<(Value, String), String> {
    match v {
        Value::Str(name) | Value::Sym(name) => match inst.get(name) {
            Some(f @ (Value::Fn(_) | Value::Var(_))) => Ok((f, name.to_string())),
            _ => Err(format!("{what} {name:?} is not a function main.ys defines")),
        },
        f @ Value::Fn(_) => Ok((f.clone(), "fn".into())),
        other => Err(format!("{what} wants a function's name, not {}", to_json(other))),
    }
}

pub(crate) fn items(v: &Value) -> Option<Vec<Value>> {
    match v {
        Value::Vec(v) => Some(v.iter().cloned().collect()),
        Value::Nil => Some(Vec::new()),
        _ => None,
    }
}

/// YAML text as data (map keys are strings, an empty text is nil); bad YAML
/// is a catchable error that says where.
fn yaml_load(a: &[Value]) -> gay_ys::eval::R<Value> {
    let Value::Str(text) = &a[0] else {
        return gay_ys::eval::err("yaml/load takes a string");
    };
    match crate::load::load::<crate::load::Yaml>(text) {
        Ok(y) => Ok(gay_ys::value::from_json(&y.0)),
        Err(e) => gay_ys::eval::err(format!("yaml/load: {e}")),
    }
}

/// Text percent-encoded for a URL's query or a form (`a b&c` is `a+b%26c`):
/// what YS can't do itself, as it has no bytes.
fn url_encode(a: &[Value]) -> gay_ys::eval::R<Value> {
    let t = match &a[0] {
        Value::Str(t) => t.to_string(),
        Value::Nil => String::new(),
        other => to_json(other).to_string(),
    };
    Ok(Value::str(&url::form_urlencoded::byte_serialize(t.as_bytes()).collect::<String>()))
}

/// Text as standard base64 (with padding), for an `Authorization: Basic`
/// header: YS has no bytes to do it with.
fn base64_encode(a: &[Value]) -> gay_ys::eval::R<Value> {
    use base64::Engine;
    let t = match &a[0] {
        Value::Str(t) => t.to_string(),
        Value::Nil => String::new(),
        other => to_json(other).to_string(),
    };
    Ok(Value::str(&base64::engine::general_purpose::STANDARD.encode(t.as_bytes())))
}

/// A runtime with the natives, the prelude and the server prelude, and
/// `content` (path -> text) for content-file and content-paths: what an
/// app and a script ([`crate::script`]) start from.
pub(crate) fn base_instance(content: &BTreeMap<String, String>) -> Result<Instance, String> {
    let mut inst = Instance::new();
    // yaml/load, as games have it (crates/gay-core/src/yaml_fns.rs): front matter and
    // data files read with the engine's own loader.
    inst.define_native("ys.v0.yaml/load", yaml_load, 1);
    inst.define_native("clojure.core/url-encode", url_encode, 1);
    inst.define_native("clojure.core/base64-encode", base64_encode, 1);
    // The content: folders, for the prelude's content-file and content-paths.
    let content = content.iter().map(|(k, v)| (Value::str(k), Value::str(v))).collect();
    inst.define("clojure.core/app-content", Value::map(gay_ys::map::Map::from_distinct(content)));
    let mut prelude = String::from("!ys-0\n");
    for (_, src) in PRELUDE {
        prelude.push_str(src);
        prelude.push('\n');
    }
    inst.eval_file("prelude.ys", &prelude).map_err(|e| format!("the prelude: {e}"))?;
    inst.eval_file("server-prelude.ys", SERVER_PRELUDE).map_err(|e| format!("the server prelude: {e}"))?;
    Ok(inst)
}

impl Isolate {
    /// Load the prelude and the app, and build the route table.
    pub fn load(app: &App) -> Result<Isolate, String> {
        let mut inst = base_instance(&app.content)?;
        let packages = crate::packages::files_for(&app.config.requires).map_err(|e| format!("app.yaml: {e}"))?;
        crate::packages::clash(&packages, &app.plugins)?;
        crate::packages::load(&mut inst, &packages)?;
        for p in &app.plugins {
            crate::plugins::load(&mut inst, p)?;
        }
        inst.eval_file(&app.main_name, &app.main_src).map_err(|e| e.to_string())?;
        inst.check_kernels().map_err(|e| e.to_string())?;
        let m = &app.main_name;

        let routes_v = inst.get("routes").filter(|v| !matches!(v, Value::Nil));
        let Some(routes_v) = routes_v else {
            return Err(format!("{m} defines no routes: routes =:: [[GET, /, home]]"));
        };
        let Some(rows) = items(&routes_v) else {
            return Err(format!("{m}: routes wants a list of [method path handler middleware] rows"));
        };
        let global_mw = match inst.get("middleware") {
            None | Some(Value::Nil) => Vec::new(),
            Some(v) => items(&v).ok_or(format!("{m}: middleware wants a list of functions"))?,
        };
        let global_mw: Vec<(Value, String)> =
            global_mw.iter().map(|v| resolve(&inst, v, "middleware")).collect::<Result<_, _>>()?;

        let mut iso = Isolate {
            inst,
            routes: Vec::new(),
            rows: Vec::new(),
            chains: Vec::new(),
            not_found: Value::Nil,
            not_allowed: Value::Nil,
            scheduled: None,
            actors: Default::default(),
            jobs: Default::default(),
            cpu_ms: app.config.cpu_ms,
            memory_mb: app.config.memory_mb,
            opaque: Vec::new(),
        };
        for (i, row) in rows.iter().enumerate() {
            let at = format!("{m}: route {}", i + 1);
            let cells = items(row).filter(|c| (3..=5).contains(&c.len())).ok_or(format!(
                "{at} wants [method path handler], then maybe [middleware ..] and {{upload: true}}, not {}",
                to_json(row)
            ))?;
            let (Value::Str(method), Value::Str(path)) = (&cells[0], &cells[1]) else {
                return Err(format!("{at}: method and path are text"));
            };
            let mut route = Route::new(method, path).map_err(|e| format!("{at}: {e}"))?;
            let (handler, label) = resolve(&iso.inst, &cells[2], "handler").map_err(|e| format!("{at}: {e}"))?;
            let mut own_mw = Vec::new();
            for (n, cell) in cells[3..].iter().enumerate() {
                match cell {
                    Value::Map(_) => {
                        if n + 4 != cells.len() {
                            return Err(format!("{at}: the options map ({{upload: true}}) comes last"));
                        }
                        route.upload = route_options(&to_json(cell)).map_err(|e| format!("{at}: {e}"))?;
                    }
                    v if n == 0 => own_mw = items(v).ok_or(format!("{at}: middleware wants a list"))?,
                    v => return Err(format!("{at}: after the middleware comes an options map like {{upload: true}}, not {}", to_json(v))),
                }
            }
            let own_mw: Vec<(Value, String)> =
                own_mw.iter().map(|v| resolve(&iso.inst, v, "middleware")).collect::<Result<_, _>>().map_err(|e| format!("{at}: {e}"))?;
            let chain = iso.wrap(handler, global_mw.iter().chain(&own_mw)).map_err(|e| format!("{at}: {e}"))?;
            iso.rows.push(RouteRow {
                method: route.method.clone().unwrap_or("ANY".into()),
                path: route.path.clone(),
                handler: label,
                middleware: global_mw.iter().chain(&own_mw).map(|(_, n)| n.clone()).collect(),
                upload: route.upload,
                behind: None,
            });
            iso.routes.push(route);
            iso.chains.push(chain);
        }
        for (i, first) in never_reached(&iso.routes) {
            iso.rows[i].behind = Some(first + 1);
        }
        for (name, slot) in [("not-found", 0), ("not-allowed", 1)] {
            let (f, _) = resolve(&iso.inst, &Value::str(name), "the prelude's")?;
            let f = iso.wrap(f, global_mw.iter())?;
            if slot == 0 {
                iso.not_found = f;
            } else {
                iso.not_allowed = f;
            }
        }
        iso.scheduled = match iso.inst.get("scheduled") {
            Some(f @ (Value::Fn(_) | Value::Var(_))) => Some(f),
            None | Some(Value::Nil) if app.config.cron.is_empty() => None,
            None | Some(Value::Nil) => {
                return Err(format!("app.yaml has cron, but {m} defines no scheduled(event) for it to call"));
            }
            Some(other) => return Err(format!("{m}: scheduled is a function of the event, not {}", to_json(&other))),
        };
        for (kind, a) in &app.config.actors {
            let (f, _) = resolve(&iso.inst, &Value::str(&a.handler), "app.yaml actors handler")
                .map_err(|_| format!("app.yaml has actors.{kind}, but {m} defines no {}(state event now) for it", a.handler))?;
            iso.actors.insert(kind.clone(), f);
        }
        for (name, j) in &app.config.jobs {
            let find = |f: &str, key: &str| resolve(&iso.inst, &Value::str(f), "job").map(|(f, _)| f).map_err(|_| format!("app.yaml has {key}, but {m} defines no {f}(event) for it"));
            let work = find(name, &format!("jobs.{name}"))?;
            let done = j.done.as_ref().map(|d| find(d, &format!("jobs.{name}.done"))).transpose()?;
            iso.jobs.insert(name.clone(), (work, done));
        }
        Ok(iso)
    }

    /// `handler` inside middleware `mw` (innermost first in the iterator's
    /// reverse: the first listed is the outermost).
    fn wrap<'a>(&mut self, handler: Value, mw: impl DoubleEndedIterator<Item = &'a (Value, String)>) -> Result<Value, String> {
        let mut h = handler;
        for (m, name) in mw.rev() {
            h = self.inst.call_values("call", &[m.clone(), h]).map_err(|e| format!("middleware {name}: {e}"))?;
            if !matches!(h, Value::Fn(_) | Value::Var(_)) {
                return Err(format!("middleware {name} gave back {}, not a handler function", to_json(&h)));
            }
        }
        Ok(h)
    }

    /// main.ys's `export-paths()`, for `gay-server export`: the pages to
    /// write, as paths (`/`, `/docs/setup`). None when main.ys has none.
    pub fn export_paths(&mut self) -> Result<Option<Vec<String>>, String> {
        let m = self.inst.get("export-paths");
        if !matches!(m, Some(Value::Fn(_) | Value::Var(_))) {
            return Ok(None);
        }
        let v = self.inst.call("export-paths", &[]).map_err(|e| format!("export-paths: {e}"))?;
        let items = match &v {
            Json::Array(a) => a.clone(),
            Json::Null => Vec::new(),
            other => return Err(format!("export-paths gives a list of paths like \"/docs/\", not {other}")),
        };
        items
            .iter()
            .map(|p| match p.as_str() {
                Some(s) if s.starts_with('/') => Ok(s.to_string()),
                _ => Err(format!("export-paths: a path starts with /, not {p}")),
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Some)
    }

    pub fn rows(&self) -> &[RouteRow] {
        &self.rows
    }

    /// The route table, for the host to see which routes take uploads
    /// before it reads a body ([`crate::router::upload_rule`]).
    pub fn routes(&self) -> &[Route] {
        &self.routes
    }

    /// Start a request: `req` has method, path, query, headers, body, ...;
    /// this adds `params` (or `allow` for a 405) and calls the handler.
    pub fn begin(&mut self, mut req: Map<String, Json>) -> Result<Step, String> {
        let method = req.get("method").and_then(Json::as_str).unwrap_or("GET").to_string();
        let path = req.get("path").and_then(Json::as_str).unwrap_or("/").to_string();
        let f = match find(&self.routes, &method, &path) {
            Found::Route(i, params) => {
                req.insert("params".into(), Json::Object(params));
                self.chains[i].clone()
            }
            Found::WrongMethod(allow) => {
                req.insert("params".into(), json!({}));
                req.insert("allow".into(), json!(allow));
                self.not_allowed.clone()
            }
            Found::NotFound => {
                req.insert("params".into(), json!({}));
                self.not_found.clone()
            }
        };
        let req = self.arg(&Json::Object(req));
        self.run(f, req)
    }

    /// A request or an event as main.ys gets it. An opaque secret in its
    /// `secrets` ([`crate::secrets::OPAQUE`]) becomes an atom this isolate
    /// knows again: main.ys can pass it on, and nothing it does to it
    /// (`str`, `deref`, JSON) gives the handle.
    fn arg(&mut self, v: &Json) -> Value {
        let opaque = |x: &Json| x.as_object().filter(|m| m.len() == 1).and_then(|m| m.get(crate::secrets::OPAQUE)).and_then(Json::as_str).map(str::to_string);
        let whole = from_json(v);
        let (Value::Map(m), Some(secrets)) = (&whole, v.get("secrets").and_then(Json::as_object).filter(|s| s.values().any(|x| opaque(x).is_some()))) else { return whole };
        // The ones no value is left of have gone with their request.
        self.opaque.retain(|(a, _)| a.strong_count() > 0);
        let mut out = gay_ys::value::Map::default();
        for (name, x) in secrets {
            let value = match opaque(x) {
                Some(handle) => {
                    let atom = std::rc::Rc::new(std::cell::RefCell::new(Value::Nil));
                    self.opaque.push((std::rc::Rc::downgrade(&atom), handle));
                    Value::Atom(atom)
                }
                None => from_json(x),
            };
            out.insert(Value::str(name), value);
        }
        let mut m = (**m).clone();
        m.insert(Value::str("secrets"), Value::map(out));
        Value::Map(std::rc::Rc::new(m))
    }

    /// An ask (or a reply's `later`) as the host gets it: JSON, with each
    /// opaque secret's handle where main.ys put the secret.
    fn ask(&self, v: &Value) -> Json {
        to_json_with(v, &|x| match x {
            Value::Atom(a) => self.opaque.iter().find(|(o, _)| std::ptr::eq(o.as_ptr(), std::rc::Rc::as_ptr(a))).map_or(Json::Null, |(_, h)| json!(h)),
            _ => Json::Null,
        })
    }

    /// A reply as the host gets it. Only its `later` asks keep their opaque
    /// secrets: anywhere else one is nil, as any value that is no data.
    fn reply(&self, v: &Value) -> Json {
        let mut data = to_json(v);
        if let (Value::Map(m), Some(o)) = (v, data.as_object_mut())
            && !self.opaque.is_empty()
            && let Some(later) = m.get(&Value::str("later"))
        {
            o.insert("later".into(), self.ask(later));
        }
        data
    }

    /// Start a scheduled run (app.yaml `cron`): main.ys's `scheduled(event)`,
    /// with `event` {"cron" expr "time" ms "now" ms "env" {..} "id" ..}. It
    /// may ask as a handler does; what it ends with becomes a reply as a
    /// handler's would (nil: 204), which the host only logs.
    pub fn scheduled(&mut self, event: Map<String, Json>) -> Result<Step, String> {
        let f = self.scheduled.clone().ok_or("main.ys defines no scheduled(event)")?;
        let event = self.arg(&Json::Object(event));
        self.run(f, event)
    }

    /// Start a run of job `name` (app.yaml `jobs`): its function, or with
    /// `done` its `done:` one, on `event`. It asks as a handler does, and
    /// what it ends with is read by [`crate::jobs::verdict`].
    pub fn job(&mut self, name: &str, done: bool, event: Map<String, Json>) -> Result<Step, String> {
        let f = self.jobs.get(name).and_then(|(work, finish)| if done { finish.clone() } else { Some(work.clone()) });
        let f = f.ok_or(format!("app.yaml has no jobs.{name}{}", if done { ".done" } else { "" }))?;
        let event = self.arg(&Json::Object(event));
        self.run(f, event)
    }

    /// Does main.ys define `scheduled(event)`?
    pub fn has_scheduled(&self) -> bool {
        self.scheduled.is_some()
    }

    /// Run actor kind `kind`'s reducer (app.yaml `actors`) on one event:
    /// `actor(state event now)`, under the app's CPU and memory limits.
    /// What it gives back is read by [`crate::actors::reply`]. `secrets`
    /// fills the handles its crypto asks name.
    pub fn actor(&mut self, kind: &str, state: &Json, event: &Json, now: u64, secrets: &Secrets, fill: &mut dyn FnMut(&mut [u8]) -> Result<(), String>) -> Result<Json, String> {
        let f = self.actors.get(kind).cloned().ok_or(format!("app.yaml has no actors.{kind}"))?;
        let cpu = self.cpu_ms;
        gay_ys::mem::set_thread_budget(Some(self.memory_mb << 20));
        let event = self.arg(event);
        let inst = &mut self.inst;
        let mut v = gay_ys::eval::with_time_limit(cpu, || inst.call_values("call", &[f, from_json(state), event, from_json(&Json::from(now))])).map_err(|e| e.to_string())?;
        // A reducer may ask for what needs no I/O (crypto, random): those
        // are answered here and the reducer goes on, as a handler's would.
        for _ in 0..MAX_ACTOR_ASKS {
            let Value::Map(m) = &v else { break };
            let Some(effect) = m.get(&Value::str("ask")) else { break };
            let then = m.get(&Value::str("then")).cloned().unwrap_or(Value::Nil);
            if !matches!(then, Value::Fn(_) | Value::Var(_)) {
                return Err(format!("an ask's then is a function, not {}", to_json(&then)));
            }
            let all = m.get(&Value::str("all")).is_some_and(Value::truthy);
            let effect = self.ask(effect);
            let one = |e: &Json, fill: &mut dyn FnMut(&mut [u8]) -> Result<(), String>| -> Result<Json, String> {
                match crate::asks::sort(e, &AppConfig::default(), secrets, 0.0, now) {
                    crate::asks::Sorted::Done(a) => Ok(secrets.scrub(a)),
                    crate::asks::Sorted::Random(body) => Ok(crate::crypto::random(&body, |b| fill(b))),
                    _ => Err(format!("an actor's reducer can only ask for crypto and random (no I/O: no sql, fetch, ..), not {}", secrets.scrub(e.clone()))),
                }
            };
            let answer = if all {
                Json::Array(effect.as_array().cloned().unwrap_or_default().iter().map(|e| one(e, fill)).collect::<Result<_, _>>()?)
            } else {
                one(&effect, fill)?
            };
            v = self.call(then, from_json(&answer))?;
        }
        if let Value::Map(m) = &v
            && m.get(&Value::str("ask")).is_some()
        {
            return Err(format!("an actor's reducer asked more than {MAX_ACTOR_ASKS} times for one event"));
        }
        Ok(to_json(&v))
    }

    /// Does app.yaml have actors (and main.ys their reducers)?
    pub fn has_actors(&self) -> bool {
        !self.actors.is_empty()
    }

    /// Hand an ask's answer to its continuation.
    pub fn resume(&mut self, k: Value, answer: &Json) -> Result<Step, String> {
        self.run(k, from_json(answer))
    }

    /// The next part of a streamed reply: `k` (from [`Step::Stream`],
    /// [`Step::Chunk`], or an ask made while streaming) with `answer` (nil
    /// when pulling a part). Gives Chunk, Ask or End.
    pub fn part(&mut self, k: Value, answer: &Json) -> Result<Step, String> {
        let r = self.call(k, from_json(answer)).and_then(|v| self.inst.call_values("server-impl-part", &[v]).map_err(|e| e.to_string()))?;
        let parts = items(&r).unwrap_or_default();
        let then = |v: Option<&Value>| match v {
            None | Some(Value::Nil) => Ok(None),
            Some(f @ (Value::Fn(_) | Value::Var(_))) => Ok(Some(f.clone())),
            Some(other) => Err(format!("a chunk's then is a function, not {}", to_json(other))),
        };
        match parts.first() {
            Some(Value::Str(k)) if &**k == "chunk" => {
                let text = match &parts[1] {
                    Value::Str(t) => t.to_string(),
                    other => to_json(other).to_string(),
                };
                Ok(Step::Chunk { text, k: then(parts.get(2))? })
            }
            Some(Value::Str(k)) if &**k == "end" => Ok(Step::End),
            Some(Value::Str(k)) if &**k == "ask" => match then(parts.get(2))? {
                Some(k_fn) => Ok(Step::Ask { effect: self.ask(&parts[1]), all: parts[3].truthy(), k: k_fn }),
                None => Err("an ask's then is a function, not nil".into()),
            },
            _ => Err(format!(
                "a streamed reply's part is chunk(text then), an ask, done() or nil, not {}",
                parts.get(1).map(to_json).unwrap_or(Json::Null)
            )),
        }
    }

    /// Call `f` with `arg` under the app's CPU and memory limits: from
    /// here, this call may keep memory_mb more (with gay-server's counting
    /// allocator; nothing counts in a Worker).
    fn call(&mut self, f: Value, arg: Value) -> Result<Value, String> {
        let cpu = self.cpu_ms;
        gay_ys::mem::set_thread_budget(Some(self.memory_mb << 20));
        let inst = &mut self.inst;
        gay_ys::eval::with_time_limit(cpu, || inst.call_values("call", &[f, arg])).map_err(|e| e.to_string())
    }

    fn run(&mut self, f: Value, arg: Value) -> Result<Step, String> {
        let r = self.call(f, arg).and_then(|v| self.inst.call_values("server-impl-split", &[v]).map_err(|e| e.to_string()))?;
        let parts = items(&r).unwrap_or_default();
        match parts.first() {
            Some(Value::Str(k)) if &**k == "reply" => {
                // A streamed reply's function stays here; the rest is data.
                if let Value::Map(m) = &parts[1]
                    && let Some(k_fn) = m.get(&Value::str("stream"))
                    && !matches!(k_fn, Value::Nil)
                {
                    if !matches!(k_fn, Value::Fn(_) | Value::Var(_)) {
                        return Err(format!("a stream's next is a function, not {}", to_json(k_fn)));
                    }
                    let k_fn = k_fn.clone();
                    let mut rest = (**m).clone();
                    rest.remove(&Value::str("stream"));
                    let rest = Value::Map(std::rc::Rc::new(rest));
                    return Reply::from_data(self.reply(&rest)).map(|reply| Step::Stream { reply, k: k_fn });
                }
                Reply::from_data(self.reply(&parts[1])).map(Step::Reply)
            }
            Some(Value::Str(k)) if &**k == "ask" => {
                let k_fn = parts[2].clone();
                if !matches!(k_fn, Value::Fn(_) | Value::Var(_)) {
                    return Err(format!("an ask's then is a function, not {}", to_json(&k_fn)));
                }
                Ok(Step::Ask { effect: self.ask(&parts[1]), all: parts[3].truthy(), k: k_fn })
            }
            _ => Err(format!("server-impl-split gave {}", to_json(&r))),
        }
    }

    /// What `say` and friends printed since the last call.
    pub fn take_log(&mut self) -> Vec<String> {
        self.inst.take_log()
    }
}
