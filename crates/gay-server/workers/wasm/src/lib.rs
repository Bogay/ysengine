//! gay-server's core (crates/gay-server-core) as a plain wasm module for a
//! Cloudflare Worker: no wasm-bindgen, JSON in and out through the module's
//! memory, and a few imports: `env.gs_random`, the Worker's
//! `crypto.getRandomValues`, and the app's own plugins (plugins.rs).
//! worker.js is the JavaScript side.
//!
//!   gs_alloc(len) -> ptr                   a buffer for the caller to fill
//!   gs_load(app) -> 0 | 1                  {"config": app.yaml text | null, "main": name, "src": text, "content": {path text},
//!                                          "plugins": [{"name" "yaml" "functions" | "wasm" base64}]}
//!   gs_begin(meta, body) -> 0 | 1          {"method" "target" "headers" [[k v]] "ip" "id" "now" "env" "secrets"}, raw body
//!   gs_scheduled(event) -> 0 | 1          {"cron" "time" "id" "now" "env" "secrets"}: main.ys's scheduled(event)
//!   gs_scrub(input) -> 0                   {"secrets" "text"}: text with no secret's value in it, for a log line
//!   gs_job(input) -> 0 | 1                 {"row" "now" "env" "secrets" "id"}: a run of the background job in that row of `_jobs`
//!   gs_jobs(input) -> 0 | 1                {"op" ..}: what to write to that table (jobs.rs)
//!   gs_resume(k, answers) -> 0 | 1         [[i answer] ..] for the jobs of ask k
//!   gs_drop(k)                             forget ask k (its request timed out)
//!   gs_fetch_also(hosts) -> 0              more hosts to fetch, comma-separated (GAY_FETCH_ALSO)
//!   gs_actor_route(path) -> 0              {"kind" "key"} of the actor a WebSocket at path joins, or null
//!   gs_frame(input) -> 0                   {"kind" "rate" "now" "text"}: a socket's frame, checked (below)
//!   gs_actor(input) -> 0 | 1               {"kind" "key" "type" "sockets" "log" "extra" "state" "now" "env" "secrets"}: one event
//!   gs_out_ptr(), gs_out_len()             the last answer; the error's text on 1
//!
//! A step's answer is one line of JSON, then (for a reply) a newline and the
//! body's bytes:
//!
//! - `{"reply" {"status" n "headers" [[k v]]} "later" [jobs] "log" [..]}` `\n`
//!   body (for a scheduled run, what it ended with, as a reply); `later`: jobs
//!   (as below) to do once the reply is sent, answered to no one
//! - `{"jobs" [{"i" 0 "fetch" {..}} {"i" 1 "sleep" ms} {"i" 2 "sql" ..} {"i" 3 "channel" ..} ..] "k" n "log" [..]}`:
//!   asks for the Worker, answered with gs_resume(n, ..). Crypto asks and
//!   bad ones are answered here and never show up as jobs. Passwords: a
//!   `{"i" n "pbkdf2" {"password" "salt" hex "iterations"}}` job answers
//!   `{"derived" hex}` (32 bytes, WebCrypto); checking an argon2id hash runs here.
//! - `{"ended" reply "later" [jobs] "log" [..]}`: what a job's function ended with.
//! - `{"error" text "status" 400|500 "log" [..]}`: the request failed.
//! - `{"stream" {"status" n "headers" [[k v]]} "k" n "log" [..]}`: a reply
//!   sent in parts; gs_resume(n, []) pulls the first part, which is
//! - `{"chunk" true "k" n|null "log" [..]}` `\n` text: a part, and how to
//!   pull the next (null: that was the last), or jobs as above, or
//! - `{"end" true "log" [..]}`: the streamed reply is complete.
//!
//! `secrets` is the value of each app.yaml `secrets:` name, which worker.js
//! reads from the Worker's secrets. They stay on this side: main.ys gets
//! handles, a job holds a value only where an ask sends it (a fetch), and
//! every answer is scrubbed before main.ys sees it.
//!
//! The asks limit (app.yaml `limits.asks`) is kept here; the deadline in
//! worker.js. worker.js reads a body up to the larger of `limits.body-kb`
//! and `limits.upload-mb`; gs_begin answers 413 when it is past the one
//! that holds for its route and content type. ysc's CPU limit needs a clock, which a Worker
//! doesn't advance while code runs: Workers' own CPU limit applies instead.

mod jobs;
mod plugins;

use serde_json::{json, Map, Value as Json};
use std::cell::RefCell;
use std::rc::Rc;
use gay_server_core::blobs::{self, Ask as BlobAsk, Source};
use gay_server_core::request::Upload;
use std::collections::HashMap;
use gay_server_core::asks::{failed, reword, sort, Sorted};
use gay_server_core::config::AppConfig;
use gay_server_core::isolate::{config_from_text, scheduled_event, App, Isolate, Reply, Step};
use gay_server_core::load::{load, Json as JsonIn};
use gay_server_core::request::{build, Incoming};
use gay_server_core::router::upload_rule;
use gay_server_core::load::{PasswordAlg, PasswordHash};
use gay_server_core::password::{self, Own};
use gay_server_core::secrets::Secrets;
use gay_server_core::jobs::Taken;
use gay_server_core::plugins::Plugin;
use gay_server_core::{actors, crypto, http, plugin_file};
use gay_ys::value::Value;

#[link(wasm_import_module = "env")]
unsafe extern "C" {
    /// Fill len bytes at ptr with random ones.
    fn gs_random(ptr: *mut u8, len: usize);
}

/// getrandom 0.2's source on this target (crates that id-token's RSA and
/// P-256 checks bring in want one, though checking needs no randomness).
fn worker_random(buf: &mut [u8]) -> Result<(), getrandom::Error> {
    // SAFETY: gs_random fills exactly buf.len() bytes of buf.
    unsafe { gs_random(buf.as_mut_ptr(), buf.len()) };
    Ok(())
}
getrandom::register_custom_getrandom!(worker_random);

/// How long after its last part a streamed reply is kept, when nobody asks
/// for the next one.
const PART_STALE_MS: u64 = 3_600_000;

/// An ask waiting for the Worker.
struct Pending {
    k: Value,
    /// One answer per ask (one ask unless `all`); None until it comes.
    answers: Vec<Option<Json>>,
    /// What each job's raw answer from worker.js becomes (by index).
    finish: HashMap<usize, Finish>,
    all: bool,
    asks: usize,
    /// When the request came, or a streamed reply's last answer (Unix ms).
    now: u64,
    /// Part of a streamed reply ([`Isolate::part`] rather than resume).
    part: bool,
    /// The request's uploads (where they are in the body worker.js keeps).
    uploads: Rc<[Upload]>,
    /// The app's secrets, with this request's handles.
    secrets: Rc<Secrets>,
    /// The background job this is a run of.
    run: Option<Rc<Taken>>,
}

struct State {
    iso: Isolate,
    config: AppConfig,
    /// The app's own WebAssembly plugins, in app.js's order.
    plugins: Vec<Plugin>,
    pending: HashMap<u64, Pending>,
    next: u64,
    /// What `later` said, for the step's log.
    later_log: Vec<String>,
    /// What this isolate's handles are made from (32 hex digits), random:
    /// a handle from another isolate stands for nothing here. Made with
    /// the first request, as a Worker has no randomness while it loads.
    nonce: Option<String>,
}

impl State {
    /// How long what `run` is part of may take: a request, or a job's run.
    fn deadline_ms(&self, run: Option<&Taken>) -> u64 {
        run.and_then(|r| gay_server_core::jobs::config(&self.config.jobs, &r.name)).map_or(self.config.deadline_ms, |c| c.deadline_ms)
    }
}

/// The app's secrets as worker.js sent them (`"secrets"`: each name's
/// value, or null), with handles for `scope` (the request's id).
fn secrets_of(st: &mut State, m: &Json, scope: &str) -> Rc<Secrets> {
    if st.config.secrets.is_empty() {
        return Rc::new(Secrets::default());
    }
    let nonce = st.nonce.get_or_insert_with(|| {
        let mut b = [0u8; 16];
        // SAFETY: gs_random fills exactly b.len() bytes of b.
        unsafe { gs_random(b.as_mut_ptr(), b.len()) };
        b.iter().map(|x| format!("{x:02x}")).collect()
    });
    let sent = m.get("secrets").and_then(Json::as_object);
    let values: Map<String, Json> = st.config.secrets.iter().map(|n| (n.clone(), sent.and_then(|s| s.get(n)).cloned().unwrap_or(Json::Null))).collect();
    Rc::new(Secrets::new(nonce, &values).opaque(&st.config.secret_opaque).settings(m.get("env").and_then(Json::as_object).unwrap_or(&Map::new())).scoped(scope))
}

thread_local! {
    static ST: RefCell<Option<State>> = const { RefCell::new(None) };
    static OUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

#[unsafe(no_mangle)]
pub extern "C" fn gs_alloc(len: usize) -> *mut u8 {
    let mut b = Vec::<u8>::with_capacity(len.max(1));
    let p = b.as_mut_ptr();
    std::mem::forget(b);
    p
}

/// Take back a buffer gs_alloc made and the caller filled with `len` bytes.
fn take(ptr: *mut u8, len: usize) -> Vec<u8> {
    // SAFETY: ptr came from gs_alloc(len) (capacity max(len, 1)) and the
    // caller wrote len bytes into it; it is freed when the Vec drops.
    unsafe { Vec::from_raw_parts(ptr, len, len.max(1)) }
}

fn json_in(b: &[u8], what: &str) -> Result<Json, String> {
    load::<JsonIn>(b).map(|j| j.0).map_err(|e| format!("{what}: {e}"))
}

fn put(r: Result<Vec<u8>, String>) -> u32 {
    let (code, bytes) = match r {
        Ok(b) => (0, b),
        Err(e) => (1, e.into_bytes()),
    };
    OUT.with(|o| *o.borrow_mut() = bytes);
    code
}

#[unsafe(no_mangle)]
pub extern "C" fn gs_out_ptr() -> *const u8 {
    OUT.with(|o| o.borrow().as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn gs_out_len() -> usize {
    OUT.with(|o| o.borrow().len())
}

/// Load the app; the answer is what worker.js needs of app.yaml.
#[unsafe(no_mangle)]
pub extern "C" fn gs_load(ptr: *mut u8, len: usize) -> u32 {
    let input = take(ptr, len);
    put((|| {
        let v = json_in(&input, "the app")?;
        let mut config = match v.get("config").and_then(Json::as_str) {
            Some(t) => config_from_text(t)?,
            None => AppConfig::default(),
        };
        let main_src = v.get("src").and_then(Json::as_str).ok_or("the app has no main.ys")?.to_string();
        let own = plugins::read(&v, &mut config)?;
        let mut app = App::from_source(config.clone(), main_src);
        app.plugins = own.clone();
        // The content: folders, which gay-server build put in app.js. The
        // static: folder is Cloudflare's to serve ([assets] in wrangler.toml).
        if let Some(Json::Object(files)) = v.get("content") {
            let content = files.iter().filter_map(|(k, t)| Some((k.clone(), t.as_str()?.to_string()))).collect();
            app.content = std::sync::Arc::new(content);
        }
        let iso = Isolate::load(&app)?;
        let out = json!({
            "env": config.env,
            "secrets": config.secrets,
            "body-kb": config.body_kb,
            "upload-mb": config.upload_mb,
            "deadline-ms": config.deadline_ms,
            "trust-proxy": config.trust_proxy,
            "error-headers": config.error_headers,
            "cron": config.cron.iter().map(|c| c.expr.clone()).collect::<Vec<_>>(),
            "jobs": config.jobs.iter().map(|(n, j)| (n.clone(), json!(j.deadline_ms))).collect::<Map<String, Json>>(),
            "actors": config.actors.iter().map(|(kind, a)| (kind.clone(), json!({
                "sockets": a.limits.sockets,
                "per-ip": a.limits.per_ip,
                "message-bytes": a.limits.message_bytes,
                "log-bytes": a.limits.log_mb << 20,
            }))).collect::<Map<String, Json>>(),
        });
        ST.with(|s| *s.borrow_mut() = Some(State { iso, config, plugins: own, pending: HashMap::new(), next: 0, later_log: Vec::new(), nonce: None }));
        Ok(out.to_string().into_bytes())
    })())
}

/// More hosts the app may fetch (`GAY_FETCH_ALSO`, comma-separated: a fake
/// OAuth provider in tests), as `gay-server dev --fetch-also` adds them.
#[unsafe(no_mangle)]
pub extern "C" fn gs_fetch_also(ptr: *mut u8, len: usize) -> u32 {
    let input = take(ptr, len);
    put(with_state(|st| {
        let hosts = String::from_utf8_lossy(&input);
        for h in hosts.split(',').map(str::trim).filter(|h| !h.is_empty()) {
            if !st.config.fetch.iter().any(|f| f == h) {
                st.config.fetch.push(h.to_string());
            }
        }
        Ok(Vec::new())
    }))
}

/// The actor a WebSocket upgrade at `path` joins (app.yaml `actors`).
#[unsafe(no_mangle)]
pub extern "C" fn gs_actor_route(ptr: *mut u8, len: usize) -> u32 {
    let input = take(ptr, len);
    put(with_state(|st| {
        let path = String::from_utf8_lossy(&input);
        Ok(match actors::route(&st.config.actors, &path) {
            Some((kind, _, key)) => json!({"kind": kind, "key": key}),
            None => Json::Null,
        }
        .to_string()
        .into_bytes())
    }))
}

/// A socket's frame through its kind's limits and `messages:`
/// (actors::check_frame), with the socket's rate as it was: answers
/// `{"rate" r "pass" true "data"?}`, `{"rate" r "refuse" message}` (send the
/// socket an error frame, keep it) or `{"rate" r "close" code "reason"}`.
#[unsafe(no_mangle)]
pub extern "C" fn gs_frame(ptr: *mut u8, len: usize) -> u32 {
    let input = take(ptr, len);
    put(with_state(|st| {
        let m = json_in(&input, "a frame")?;
        let kind = text(m.get("kind"));
        let a = st.config.actors.iter().find(|(k, _)| k == kind).map(|(_, a)| a).ok_or_else(|| format!("no actor kind {kind:?}"))?;
        let now = m.get("now").and_then(Json::as_u64).unwrap_or(0);
        let mut rate = actors::Rate::from_json(m.get("rate").unwrap_or(&Json::Null), &a.limits, now);
        let out = match actors::check_frame(a, &mut rate, now, text(m.get("text"))) {
            actors::Frame::Pass(None) => json!({"pass": true}),
            actors::Frame::Pass(Some(d)) => json!({"pass": true, "data": d}),
            actors::Frame::Refuse(e) => json!({"refuse": actors::error_frame(&e)}),
            actors::Frame::Close(c, why) => json!({"close": c.number(), "reason": why, "error": actors::error_frame(&why)}),
        };
        let mut out = out;
        out["rate"] = rate.to_json();
        Ok(out.to_string().into_bytes())
    }))
}

/// One event for an actor: its reducer's reply, checked
/// ([`actors::RoomReply::to_json`]), with `"log"` lines under `"print"`.
/// A close event's `code` comes as the number on the wire.
#[unsafe(no_mangle)]
pub extern "C" fn gs_actor(ptr: *mut u8, len: usize) -> u32 {
    let input = take(ptr, len);
    put(with_state(|st| {
        let m = json_in(&input, "an actor event")?;
        let kind = text(m.get("kind")).to_string();
        let key = text(m.get("key"));
        let type_ = text(m.get("type"));
        let sockets: Vec<u64> = m.get("sockets").and_then(Json::as_array).map(|a| a.iter().filter_map(Json::as_u64).collect()).unwrap_or_default();
        let lg = m.get("log");
        let num = |k: &str| lg.and_then(|l| l.get(k)).and_then(Json::as_u64).unwrap_or(0) as usize;
        let info = actors::LogInfo { entries: num("entries"), bytes: num("bytes"), full: lg.and_then(|l| l.get("full")).and_then(Json::as_bool).unwrap_or(false) };
        let mut extra = m.get("extra").and_then(Json::as_object).cloned().unwrap_or_default();
        if let Some(c) = extra.get("code").and_then(Json::as_u64) {
            extra.insert("code".into(), actors::CloseCode::from_number(c.min(u16::MAX as u64) as u16).to_json());
        }
        let mut event = actors::event(type_, &kind, key, &sockets, info, extra);
        // The app's env (app.yaml `env`), as a request's req.env.
        event["env"] = m.get("env").cloned().unwrap_or_else(|| json!({}));
        let now = m.get("now").and_then(Json::as_u64).unwrap_or(0);
        // As gay-server's actor_scope: an event's handles are its own.
        let secrets = secrets_of(st, &m, &format!("actor {kind} {now}"));
        event["secrets"] = Json::Object(secrets.handles());
        let state = m.get("state").cloned().unwrap_or(Json::Null);
        let mut fill = |b: &mut [u8]| {
            // SAFETY: gs_random fills exactly b.len() bytes of b.
            unsafe { gs_random(b.as_mut_ptr(), b.len()) };
            Ok(())
        };
        // An error may quote what the reducer asked for.
        let r = st.iso.actor(&kind, &state, &event, now, &secrets, &mut fill).and_then(|v| actors::reply(&v));
        let print = log(st);
        let mut out = r.map_err(|e| scrub_text(&secrets, e))?.to_json();
        out["print"] = json!(print);
        Ok(out.to_string().into_bytes())
    }))
}

fn text(v: Option<&Json>) -> &str {
    v.and_then(Json::as_str).unwrap_or("")
}

#[unsafe(no_mangle)]
pub extern "C" fn gs_begin(meta: *mut u8, meta_len: usize, body: *mut u8, body_len: usize) -> u32 {
    let (meta, body) = (take(meta, meta_len), take(body, body_len));
    put(with_state(|st| {
        let m = json_in(&meta, "the request")?;
        let headers: Vec<(String, String)> = m
            .get("headers")
            .and_then(Json::as_array)
            .map(|hs| {
                hs.iter()
                    .filter_map(|h| Some((h.get(0)?.as_str()?.to_ascii_lowercase(), h.get(1)?.as_str()?.to_string())))
                    .collect()
            })
            .unwrap_or_default();
        let env: Map<String, Json> = m.get("env").and_then(Json::as_object).cloned().unwrap_or_default();
        let now = m.get("now").and_then(Json::as_u64).unwrap_or(0);
        // A request the Worker stopped waiting on (its client went away, so
        // gs_drop never came) is long past its deadline: forget its ask.
        // A streamed reply may go on for hours: each of its parts has a
        // deadline of its own, and waits as long as its client reads slowly.
        let mut pending = std::mem::take(&mut st.pending);
        pending.retain(|_, p| {
            let stale = st.deadline_ms(p.run.as_deref()).saturating_mul(2);
            p.now.saturating_add(if p.part { stale.max(PART_STALE_MS) } else { stale }) > now
        });
        st.pending = pending;
        let secrets = secrets_of(st, &m, text(m.get("id")));
        let handles = secrets.handles();
        let incoming = Incoming {
            method: text(m.get("method")),
            target: text(m.get("target")),
            headers: &headers,
            body: &body,
            ip: text(m.get("ip")).to_string(),
            id: text(m.get("id")).to_string(),
            now,
            env: &env,
            secrets: &handles,
            upload: upload_rule(st.iso.routes(), text(m.get("method")), text(m.get("target")).split('?').next().unwrap_or("/")),
            config: &st.config,
        };
        // worker.js read up to the larger of the two limits; which one holds
        // is decided here, where the routes are.
        let (req, uploads) = match build(&incoming) {
            Ok(b) => (b.req, Rc::from(b.uploads)),
            Err((status, e)) => return Ok(error(status, &e, st)),
        };
        let step = st.iso.begin(req);
        Ok(next(st, step, 0, now, false, uploads, secrets, None))
    }))
}

/// A scheduled run (a Cron Trigger): main.ys's `scheduled(event)`.
#[unsafe(no_mangle)]
pub extern "C" fn gs_scheduled(ptr: *mut u8, len: usize) -> u32 {
    let input = take(ptr, len);
    put(with_state(|st| {
        let m = json_in(&input, "the event")?;
        let now = m.get("now").and_then(Json::as_u64).unwrap_or(0);
        let env: Map<String, Json> = m.get("env").and_then(Json::as_object).cloned().unwrap_or_default();
        let time = m.get("time").and_then(Json::as_u64).unwrap_or(now);
        let secrets = secrets_of(st, &m, text(m.get("id")));
        let event = scheduled_event(text(m.get("cron")), time, now, &env, &secrets.handles(), text(m.get("id")));
        let step = st.iso.scheduled(event);
        Ok(next(st, step, 0, now, false, Rc::from([]), secrets, None))
    }))
}

#[unsafe(no_mangle)]
pub extern "C" fn gs_resume(k: u32, ptr: *mut u8, len: usize) -> u32 {
    let input = take(ptr, len);
    put(with_state(|st| {
        let Some(mut p) = st.pending.remove(&(k as u64)) else { return Err(format!("no ask {k}")) };
        let m = json_in(&input, "the answers")?;
        if p.part || p.run.is_some() {
            p.now = m.get("now").and_then(Json::as_u64).unwrap_or(p.now);
        }
        for pair in m.get("answers").and_then(Json::as_array).into_iter().flatten() {
            let (Some(i), Some(a)) = (pair.get(0).and_then(Json::as_u64), pair.get(1)) else { continue };
            let i = i as usize;
            if i < p.answers.len() {
                // Whatever came back (an echo, an error that quotes a URL): never a secret's value.
                p.answers[i] = Some(p.secrets.scrub(match p.finish.remove(&i) {
                    Some(f) => f.answer(a),
                    None => a.clone(),
                }));
            }
        }
        let answers: Vec<Json> = p.answers.into_iter().map(|a| a.unwrap_or_else(|| failed("no answer"))).collect();
        let answer = if p.all { Json::Array(answers) } else { answers.into_iter().next().unwrap_or(Json::Null) };
        let step = if p.part { st.iso.part(p.k, &answer) } else { st.iso.resume(p.k, &answer) };
        Ok(next(st, step, p.asks, p.now, p.part, p.uploads, p.secrets, p.run))
    }))
}

/// A `blob-reply`'s status, headers and byte range, from the stored file's
/// `{"size" "type" "sha256"}` (R2's head), the request's headers and the
/// reply's own: `{"meta" .. "headers" [[k v]] "status" n "own" [[k v]]}`
/// answers `{"status" n "headers" [[k v]] "range" [start end]|null}`.
#[unsafe(no_mangle)]
pub extern "C" fn gs_blob_head(ptr: *mut u8, len: usize) -> u32 {
    let input = take(ptr, len);
    put((|| {
        let v = json_in(&input, "the blob reply")?;
        let pairs = |k: &str| -> Vec<(String, String)> {
            v.get(k)
                .and_then(Json::as_array)
                .map(|hs| hs.iter().filter_map(|h| Some((h.get(0)?.as_str()?.to_ascii_lowercase(), h.get(1)?.as_str()?.to_string()))).collect())
                .unwrap_or_default()
        };
        let m = v.get("meta").ok_or("no meta")?;
        let meta = blobs::Meta {
            size: m.get("size").and_then(Json::as_u64).unwrap_or(0),
            content_type: text(m.get("type")).to_string(),
            sha256: text(m.get("sha256")).to_string(),
        };
        let status = v.get("status").and_then(Json::as_u64).unwrap_or(200) as u16;
        let h = blobs::reply_head(&meta, &pairs("headers"), status, &pairs("own"));
        Ok(json!({"status": h.status, "headers": h.headers, "range": h.range.map(|(a, b)| vec![a, b])}).to_string().into_bytes())
    })())
}

/// `text` with no secret's value in it (`{"secrets" {name value} "text" t}`):
/// what worker.js logs of a `later` job that failed, whose error may quote
/// the URL or the header a secret went in.
#[unsafe(no_mangle)]
pub extern "C" fn gs_scrub(ptr: *mut u8, len: usize) -> u32 {
    let input = take(ptr, len);
    put(with_state(|st| {
        let m = json_in(&input, "a text to scrub")?;
        Ok(scrub_text(&secrets_of(st, &m, ""), text(m.get("text")).to_string()).into_bytes())
    }))
}

fn scrub_text(secrets: &Secrets, text: String) -> String {
    match secrets.scrub(Json::String(text)) {
        Json::String(t) => t,
        _ => String::new(),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn gs_drop(k: u32) {
    let _ = with_state(|st| {
        st.pending.remove(&(k as u64));
        Ok(())
    });
}

/// A fetch's raw answer from worker.js: `{"status" n "text" t}`, or
/// `{"error" why}`.
fn fetched(a: &Json) -> Json {
    match (a.get("status").and_then(Json::as_u64), a.get("text").and_then(Json::as_str)) {
        (Some(s), Some(t)) => reword(http::answer(s as u16, t)),
        _ => failed(format!("fetch: {}", text(a.get("error")))),
    }
}

fn with_state<T>(f: impl FnOnce(&mut State) -> Result<T, String>) -> Result<T, String> {
    ST.with(|s| match s.borrow_mut().as_mut() {
        Some(st) => f(st),
        None => Err("no app loaded".into()),
    })
}

fn error(status: u16, e: &str, st: &mut State) -> Vec<u8> {
    json!({"error": e, "status": status, "log": st.iso.take_log()}).to_string().into_bytes()
}

/// One ask as a job for the Worker (`{"i" i "fetch" ..}`, `{"i" i "sleep"
/// ms}`, `{"i" i "sql" ..}`, `{"i" i "channel" ..}`), or its answer when it
/// is answered here (crypto, random, a bad ask).
fn job(e: &Json, i: usize, st: &State, secrets: &Secrets, now: u64, uploads: &[Upload], run: Option<&Taken>) -> Result<(Json, Option<Finish>), Json> {
    job_of(e, i, st, secrets, now, uploads, run).map_err(|a| secrets.scrub(a))
}

fn job_of(e: &Json, i: usize, st: &State, secrets: &Secrets, now: u64, uploads: &[Upload], run: Option<&Taken>) -> Result<(Json, Option<Finish>), Json> {
    let config = &st.config;
    Ok((match sort(e, config, secrets, st.deadline_ms(run) as f64, now) {
        Sorted::Done(a) => return Err(a),
        Sorted::Random(body) => {
            // SAFETY: gs_random fills exactly b.len() bytes of b.
            return Err(crypto::random(&body, |b| {
                unsafe { gs_random(b.as_mut_ptr(), b.len()) };
                Ok(())
            }));
        }
        Sorted::Fetch(r, files) => return Ok((json!({"i": i, "fetch": {
            "method": r.method.name(),
            "url": r.url,
            "headers": r.headers,
            "body": r.body,
            "content-type": http::content_type(&r),
            "multipart": r.upload.as_ref().map(|u| http::upload_json(u)["multipart"].take()),
            "files": files,
            "timeout-ms": r.timeout.as_secs_f64() * 1000.0,
            "user-agent": format!("gay-engine/{}", gay_server_core::version::VERSION),
        }}), Some(Finish::Fetch))),
        Sorted::Password(e) => return password_job(&e, i),
        Sorted::Sleep(ms) => json!({"i": i, "sleep": ms}),
        Sorted::Blob(a) => return blob_job(a, i, config, uploads),
        Sorted::File(a) => return file_job(a, i, &st.plugins).map(|(j, f)| (j, Some(f))),
        Sorted::Mail(m) => json!({"i": i, "mail": m}),
        // worker.js keeps channels in Durable Objects.
        Sorted::Channel(a) => json!({"i": i, "channel": a.to_json()}),
        Sorted::Store(e) => {
            // D1 would run a second statement; SQLite refuses it.
            if let Some(a) = gay_server_core::sql::more_than_one(&e) {
                return Err(a);
            }
            if gay_server_core::jobs::adds(&e) {
                return jobs::ask(&e, i, config, now, run).map(|(j, f)| (j, Some(f)));
            }
            let mut j = e;
            j["i"] = json!(i);
            j
        }
    }, None))
}

/// A blob ask as a job for worker.js, which keeps the files in R2 (bound as
/// BLOBS) and the request's body: `{"i" i "blob" {"op" .. "key" ..}}`.
/// Upload handles become where the bytes are in the body (`start`, `end`).
fn blob_job(a: BlobAsk, i: usize, config: &AppConfig, uploads: &[Upload]) -> Result<(Json, Option<Finish>), Json> {
    let cap = config.body_kb << 10;
    let b = match a {
        BlobAsk::Put { key, from: Source::Upload(h), content_type } => {
            let u = blobs::upload(uploads, &h)?;
            json!({"op": "put", "key": key, "start": u.start, "end": u.end, "type": content_type.unwrap_or_else(|| u.content_type.clone()), "sha256": u.sha256})
        }
        BlobAsk::Put { key, from: Source::Text(t), content_type } => {
            if t.len() > cap {
                return Err(failed(format!("blob put: the text is more than {} KB (limits.body-kb)", config.body_kb)));
            }
            let sha = crypto::sha256_hex(t.as_bytes());
            json!({"op": "put", "key": key, "text": t, "type": content_type.unwrap_or_else(|| "text/plain; charset=utf-8".into()), "sha256": sha})
        }
        BlobAsk::Put { key, from: Source::Bytes(bytes), content_type } => {
            use base64::Engine as _;
            if bytes.len() > cap {
                return Err(failed(format!("blob put: more than {} KB (limits.body-kb)", config.body_kb)));
            }
            let sha = crypto::sha256_hex(&bytes);
            let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
            json!({"op": "put", "key": key, "base64": b64, "type": content_type.unwrap_or_else(|| "application/octet-stream".into()), "sha256": sha})
        }
        BlobAsk::Head(key) => json!({"op": "head", "key": key}),
        BlobAsk::Hash(key) => json!({"op": "hash", "key": key}),
        BlobAsk::List { prefix, after, limit } => json!({"op": "list", "prefix": prefix, "after": after, "limit": limit}),
        BlobAsk::Delete(key) => json!({"op": "delete", "key": key}),
        BlobAsk::Text(key) => json!({"op": "text", "key": key, "cap": cap}),
        BlobAsk::Read { key, start, end } => json!({"op": "read", "key": key, "start": start, "end": end, "cap": cap}),
        BlobAsk::ReadUpload { handle, start, end } => {
            let u = blobs::upload(uploads, &handle)?;
            let size = (u.end - u.start) as u64;
            let (s, e) = blobs::read_span(start, end, size, cap);
            let job = json!({"i": i, "blob": {"op": "slice", "start": u.start as u64 + s, "end": u.start as u64 + e}});
            return Ok((job, Some(Finish::Slice { start: s, end: e, size })));
        }
        BlobAsk::Package { handle, did } => {
            // The whole upload comes back from worker.js and is read here.
            let u = blobs::upload(uploads, &handle)?;
            let job = json!({"i": i, "blob": {"op": "slice", "start": u.start, "end": u.end}});
            return Ok((job, Some(Finish::Package { did })));
        }
        BlobAsk::Creation(handle) => {
            let u = blobs::upload(uploads, &handle)?;
            let job = json!({"i": i, "blob": {"op": "slice", "start": u.start, "end": u.end}});
            return Ok((job, Some(Finish::Creation)));
        }
    };
    Ok((json!({"i": i, "blob": b}), None))
}

/// A `plugin-file` ask as a job for worker.js, which moves the files between
/// R2 and the plugin's memory: `args` is what follows their bytes, written
/// as gay-guest-abi has it.
fn file_job(a: plugin_file::Ask, i: usize, plugins: &[Plugin]) -> Result<(Json, Finish), Json> {
    use base64::Engine as _;
    let (p, f) = plugin_file::find(plugins, &a.function).map_err(plugin_file::failed)?;
    let own = plugin_file::args(&a).map_err(plugin_file::failed)?;
    let mut bytes = Vec::new();
    for v in &own {
        gay_guest_abi::encode(v, &mut bytes);
    }
    let name = &plugins[p].name;
    let job = json!({"i": i, "plugin-file": {
        "plugin": p,
        "name": name,
        "function": f,
        "from": a.from,
        "to": a.to,
        "type": a.content_type.unwrap_or_else(|| plugin_file::TYPE.into()),
        "count": a.from.len() + own.len(),
        "args": base64::engine::general_purpose::STANDARD.encode(&bytes),
        "max": plugin_file::MAX_BYTES,
        "too-big": plugin_file::too_big(),
        "numbers-only": plugin_file::numbers_only(&a.function),
    }});
    Ok((job, Finish::File { plugin: name.clone(), to: a.to }))
}

/// What a job's raw answer from worker.js becomes.
enum Finish {
    /// `{"bytes" b64}` of a slice of the body: a read-upload's answer.
    Slice { start: u64, end: u64, size: u64 },
    /// `{"bytes" b64}` of a whole upload: a `.gay` to check (`package-check`),
    /// and its signature against this DID document when there is one.
    Package { did: Option<Json> },
    /// `{"bytes" b64}` of a whole upload: a creation to check (`creation-check`).
    Creation,
    /// `{"status" n "text" t}` or `{"error" why}`: [`http::answer`].
    Fetch,
    /// `{"answer" b64}`: what a `plugin-file` function gave when it wasn't a
    /// file to keep. Anything else is the ask's answer.
    File { plugin: String, to: Option<String> },
    /// `{"derived" hex}` of a new password's PBKDF2: its PHC string.
    Hash { salt: Vec<u8>, i: u32 },
    /// `{"derived" hex}` with a stored hash's parameters: does it match.
    Check { stored: PasswordHash, dummy: bool },
    /// A `job` ask's statement, and a `sql-batch` with jobs in it.
    Job(gay_server_core::jobs::Then),
    Jobs(Vec<Option<gay_server_core::jobs::Then>>),
}

impl Finish {
    fn answer(self, a: &Json) -> Json {
        let derived = || -> Result<Vec<u8>, String> {
            let hex = a.get("derived").and_then(Json::as_str).ok_or_else(|| text(a.get("error")).to_string())?;
            (0..hex.len() / 2).map(|i| u8::from_str_radix(hex.get(2 * i..2 * i + 2).unwrap_or(""), 16).map_err(|e| e.to_string())).collect()
        };
        match self {
            Finish::Fetch => fetched(a),
            Finish::Job(then) => then.answer(a),
            Finish::Jobs(then) => gay_server_core::jobs::batch_answer(a.clone(), &then),
            Finish::Slice { start, end, size } => match a.get("bytes").and_then(Json::as_str) {
                Some(b) => json!({"ok": true, "bytes": b, "start": start, "end": end, "size": size}),
                None => failed(format!("blob read-upload: {}", text(a.get("error")))),
            },
            Finish::Package { did } => match sliced(a) {
                Ok(bytes) => gay_server_core::gaypkg::check(&bytes, did.as_ref()),
                Err(e) => failed(format!("package-check: {e}")),
            },
            Finish::Creation => match sliced(a) {
                Ok(bytes) => gay_server_core::creations::check(&bytes),
                Err(e) => failed(format!("creation-check: {e}")),
            },
            Finish::File { plugin, to } => {
                use base64::Engine as _;
                let Some(b) = a.get("answer").and_then(Json::as_str) else { return a.clone() };
                let bytes = base64::engine::general_purpose::STANDARD.decode(b).unwrap_or_default();
                let v = gay_guest_abi::decode_answer(&bytes).unwrap_or_else(|| Err("gave back bytes that aren't an answer".into()));
                // worker.js keeps a file itself, so one here is a fault of ours.
                plugin_file::gave(&plugin, to.as_deref(), v).map_or_else(|a| a, |_| failed("plugin-file: a file worker.js didn't keep"))
            }
            Finish::Hash { salt, i } => match derived() {
                Ok(d) => json!({"ok": true, "hash": password::pbkdf2_hash(salt, i, d).to_phc()}),
                Err(e) => failed(format!("password-hash: {e}")),
            },
            Finish::Check { stored, dummy } => match derived() {
                Ok(d) => password::checked(&stored, &d, dummy, Own::Pbkdf2, password::COST),
                Err(e) => failed(format!("password-check: {e}")),
            },
        }
    }
}

/// The bytes of a `slice` job's answer.
fn sliced(a: &Json) -> Result<Vec<u8>, String> {
    use base64::Engine as _;
    let b = a.get("bytes").and_then(Json::as_str).ok_or_else(|| text(a.get("error")).to_string())?;
    base64::engine::general_purpose::STANDARD.decode(b).map_err(|e| e.to_string())
}

/// A password ask on Workers: PBKDF2-SHA256 in WebCrypto (a `pbkdf2` job:
/// worker.js derives 32 bytes), or an argon2id hash made natively checked
/// here, in wasm.
fn password_job(e: &Json, i: usize) -> Result<(Json, Option<Finish>), Json> {
    let (kind, body) = e.as_object().and_then(|m| m.iter().next()).ok_or_else(|| failed("a password ask"))?;
    let new = kind == "password-hash";
    let pw = password::password_of(body, new).map_err(|err| failed(format!("{kind}: {err}")))?;
    let cost = password::COST;
    let (salt, i_count, finish) = if new {
        let mut salt = vec![0u8; 16];
        // SAFETY: gs_random fills exactly salt.len() bytes of salt.
        unsafe { gs_random(salt.as_mut_ptr(), salt.len()) };
        (salt.clone(), cost.pbkdf2_i, Finish::Hash { salt, i: cost.pbkdf2_i })
    } else {
        let (stored, dummy) = password::stored(body, Own::Pbkdf2, cost).map_err(|err| failed(format!("{kind}: {err}")))?;
        match stored.alg {
            PasswordAlg::Pbkdf2Sha256 { i: n } => (stored.salt.clone(), n, Finish::Check { stored, dummy }),
            PasswordAlg::Argon2id { .. } => {
                let d = password::derive(&pw, &stored).map_err(|err| failed(format!("{kind}: {err}")))?;
                return Err(password::checked(&stored, &d, dummy, Own::Pbkdf2, cost));
            }
        }
    };
    let salt_hex: String = salt.iter().map(|b| format!("{b:02x}")).collect();
    Ok((json!({"i": i, "pbkdf2": {"password": pw, "salt": salt_hex, "iterations": i_count}}), Some(finish)))
}

/// A reply's `later` effects as jobs for the Worker to do after it
/// answers (ctx.waitUntil); ones answered here are done already. Too many
/// (app.yaml limits.asks): none, and a line in the log.
fn later_jobs(r: &Reply, st: &mut State, secrets: &Secrets, now: u64) -> Vec<Json> {
    let list = r.later();
    if list.len() > st.config.asks {
        st.later_log.push(format!("later: more than {} effects (app.yaml limits.asks); none done", st.config.asks));
        return Vec::new();
    }
    let mut jobs = Vec::new();
    for (i, e) in list.iter().enumerate() {
        match job(e, i, st, secrets, now, &[], None) {
            Ok((j, _)) => jobs.push(j),
            Err(a) if a.get("ok") == Some(&Json::Bool(false)) => st.later_log.push(format!("later: {}", text(a.get("error")))),
            Err(_) => {}
        }
    }
    jobs
}

/// The log lines since the last step, with what `later` said.
fn log(st: &mut State) -> Vec<String> {
    let mut l = st.iso.take_log();
    l.append(&mut st.later_log);
    l
}

/// Answer what the app gave: a reply, jobs for the Worker, or (with every
/// ask answered here) straight on into the app again.
fn next(st: &mut State, mut step: Result<Step, String>, mut asks: usize, now: u64, part: bool, uploads: Rc<[Upload]>, secrets: Rc<Secrets>, run: Option<Rc<Taken>>) -> Vec<u8> {
    // Wait for k with nothing to answer but nil: pulling a part.
    let waits = secrets.clone();
    let pull = |st: &mut State, k, uploads: &Rc<[Upload]>| {
        let n = st.next;
        st.next += 1;
        st.pending.insert(n, Pending { k, answers: vec![Some(Json::Null)], finish: HashMap::new(), all: false, asks: 0, now, part: true, uploads: uploads.clone(), secrets: waits.clone(), run: None });
        n
    };
    loop {
        let (effect, all, k) = match step {
            Err(e) => return error(500, &e, st),
            Ok(Step::Stream { .. }) if run.is_some() => return error(500, "a job's function can't answer with a stream", st),
            Ok(Step::Stream { reply, k }) if !part => {
                let n = pull(st, k, &uploads);
                let later = later_jobs(&reply, st, &secrets, now);
                let head = json!({"stream": {"status": reply.status, "headers": reply.headers}, "k": n, "later": later, "log": log(st)});
                return head.to_string().into_bytes();
            }
            Ok(Step::Chunk { text, k }) if part => {
                let n = k.map(|k| pull(st, k, &uploads));
                let mut out = json!({"chunk": true, "k": n, "log": st.iso.take_log()}).to_string().into_bytes();
                out.push(b'\n');
                out.extend_from_slice(text.as_bytes());
                return out;
            }
            Ok(Step::End) if part => return json!({"end": true, "log": st.iso.take_log()}).to_string().into_bytes(),
            Ok(Step::Stream { .. } | Step::Chunk { .. } | Step::End) => return error(500, "a streamed reply's part out of place", st),
            Ok(Step::Reply(_)) if part => return error(500, "a reply in the middle of a streamed one", st),
            Ok(Step::Reply(r)) if run.is_some() => {
                let later = later_jobs(&r, st, &secrets, now);
                return json!({"ended": r.data, "later": later, "log": log(st)}).to_string().into_bytes();
            }
            Ok(Step::Reply(r)) => {
                let r = r.with_error_headers(&st.config.error_headers);
                let later = later_jobs(&r, st, &secrets, now);
                let head = json!({"reply": {"status": r.status, "headers": r.headers, "blob": r.blob()}, "later": later, "log": log(st)});
                let mut out = head.to_string().into_bytes();
                out.push(b'\n');
                out.extend_from_slice(&r.body);
                return out;
            }
            Ok(Step::Ask { effect, all, k }) => (effect, all, k),
        };
        let (most, of) = if run.is_some() { (st.config.job_asks, "one run of a job (app.yaml limits.job-asks)") } else { (st.config.asks, "one request (app.yaml limits.asks)") };
        if asks >= most {
            return error(500, &format!("more than {most} asks in {of}"), st);
        }
        asks += 1;
        let effects = match (all, effect) {
            (false, e) => vec![e],
            (true, Json::Array(list)) => list,
            (true, _) => {
                let a = failed("ask-all wants a list of asks");
                step = if part { st.iso.part(k, &a) } else { st.iso.resume(k, &a) };
                continue;
            }
        };
        let mut answers = Vec::new();
        let mut jobs = Vec::new();
        let mut finish = HashMap::new();
        for (i, e) in effects.iter().enumerate() {
            match job(e, i, st, &secrets, now, &uploads, run.as_deref()) {
                Err(a) => answers.push(Some(a)),
                Ok((job, f)) => {
                    if let Some(f) = f {
                        finish.insert(i, f);
                    }
                    answers.push(None);
                    jobs.push(job);
                }
            }
        }
        if jobs.is_empty() {
            let answers: Vec<Json> = answers.into_iter().map(Option::unwrap_or_default).collect();
            let answer = if all { Json::Array(answers) } else { answers.into_iter().next().unwrap_or(Json::Null) };
            step = if part { st.iso.part(k, &answer) } else { st.iso.resume(k, &answer) };
            continue;
        }
        let n = st.next;
        st.next += 1;
        st.pending.insert(n, Pending { k, answers, finish, all, asks, now, part, uploads, secrets, run });
        return json!({"jobs": jobs, "k": n, "log": st.iso.take_log()}).to_string().into_bytes();
    }
}
