//! gay-server's core (crates/ys-server-core) as a plain wasm module for a
//! Cloudflare Worker: no wasm-bindgen, JSON in and out through the module's
//! memory, and one import (`env.gs_random`, the Worker's
//! `crypto.getRandomValues`). worker.js is the JavaScript side.
//!
//!   gs_alloc(len) -> ptr                   a buffer for the caller to fill
//!   gs_load(app) -> 0 | 1                  {"config": app.yaml text | null, "main": name, "src": text, "content": {path text}}
//!   gs_begin(meta, body) -> 0 | 1          {"method" "target" "headers" [[k v]] "ip" "id" "now" "env"}, raw body
//!   gs_scheduled(event) -> 0 | 1          {"cron" "time" "id" "now" "env"}: main.ys's scheduled(event)
//!   gs_resume(k, answers) -> 0 | 1         [[i answer] ..] for the jobs of ask k
//!   gs_drop(k)                             forget ask k (its request timed out)
//!   gs_out_ptr(), gs_out_len()             the last answer; the error's text on 1
//!
//! A step's answer is one line of JSON, then (for a reply) a newline and the
//! body's bytes:
//!
//! - `{"reply" {"status" n "headers" [[k v]]} "log" [..]}` `\n` body (for a
//!   scheduled run, what it ended with, as a reply)
//! - `{"jobs" [{"i" 0 "fetch" {..}} {"i" 1 "sleep" ms} {"i" 2 "sql" ..} {"i" 3 "channel" ..} ..] "k" n "log" [..]}`:
//!   asks for the Worker, answered with gs_resume(n, ..). Crypto asks and
//!   bad ones are answered here and never show up as jobs.
//! - `{"error" text "status" 400|500 "log" [..]}`: the request failed.
//! - `{"stream" {"status" n "headers" [[k v]]} "k" n "log" [..]}`: a reply
//!   sent in parts; gs_resume(n, []) pulls the first part, which is
//! - `{"chunk" true "k" n|null "log" [..]}` `\n` text: a part, and how to
//!   pull the next (null: that was the last), or jobs as above, or
//! - `{"end" true "log" [..]}`: the streamed reply is complete.
//!
//! The asks limit (app.yaml `limits.asks`) is kept here; the deadline and
//! body limit in worker.js. ysc's CPU limit needs a clock, which a Worker
//! doesn't advance while code runs: Workers' own CPU limit applies instead.

use serde_json::{json, Map, Value as Json};
use std::cell::RefCell;
use std::collections::HashMap;
use ys_server_core::asks::{failed, reword, sort, Sorted};
use ys_server_core::config::AppConfig;
use ys_server_core::isolate::{config_from_text, scheduled_event, App, Isolate, Step};
use ys_server_core::load::{load, Json as JsonIn};
use ys_server_core::request::{build, Incoming};
use ys_server_core::{crypto, http};
use ysc::value::Value;

#[link(wasm_import_module = "env")]
unsafe extern "C" {
    /// Fill len bytes at ptr with random ones.
    fn gs_random(ptr: *mut u8, len: usize);
}

/// An ask waiting for the Worker.
struct Pending {
    k: Value,
    /// One answer per ask (one ask unless `all`); None until it comes.
    answers: Vec<Option<Json>>,
    /// The fetches among them (their raw answers get [`http::answer`]).
    fetches: Vec<usize>,
    all: bool,
    asks: usize,
    now: u64,
    /// Part of a streamed reply ([`Isolate::part`] rather than resume).
    part: bool,
}

struct State {
    iso: Isolate,
    config: AppConfig,
    pending: HashMap<u64, Pending>,
    next: u64,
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
        let config = match v.get("config").and_then(Json::as_str) {
            Some(t) => config_from_text(t)?,
            None => AppConfig::default(),
        };
        let main_src = v.get("src").and_then(Json::as_str).ok_or("the app has no main.ys")?.to_string();
        let mut app = App::from_source(config.clone(), main_src);
        // The content: folders, which gay-server build put in app.js. The
        // static: folder is Cloudflare's to serve ([assets] in wrangler.toml).
        if let Some(Json::Object(files)) = v.get("content") {
            let content = files.iter().filter_map(|(k, t)| Some((k.clone(), t.as_str()?.to_string()))).collect();
            app.content = std::sync::Arc::new(content);
        }
        let iso = Isolate::load(&app)?;
        let out = json!({
            "env": config.env,
            "body-kb": config.body_kb,
            "deadline-ms": config.deadline_ms,
            "trust-proxy": config.trust_proxy,
            "cron": config.cron.iter().map(|c| c.expr.clone()).collect::<Vec<_>>(),
        });
        ST.with(|s| *s.borrow_mut() = Some(State { iso, config, pending: HashMap::new(), next: 0 }));
        Ok(out.to_string().into_bytes())
    })())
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
        let stale = st.config.deadline_ms.saturating_mul(2);
        st.pending.retain(|_, p| p.now.saturating_add(stale) > now);
        let incoming = Incoming {
            method: text(m.get("method")),
            target: text(m.get("target")),
            headers: &headers,
            body: &body,
            ip: text(m.get("ip")).to_string(),
            id: text(m.get("id")).to_string(),
            now,
            env: &env,
        };
        let req = match build(&incoming) {
            Ok(r) => r,
            Err(e) => return Ok(error(400, &e, st)),
        };
        let step = st.iso.begin(req);
        Ok(next(st, step, 0, now, false))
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
        let event = scheduled_event(text(m.get("cron")), time, now, &env, text(m.get("id")));
        let step = st.iso.scheduled(event);
        Ok(next(st, step, 0, now, false))
    }))
}

#[unsafe(no_mangle)]
pub extern "C" fn gs_resume(k: u32, ptr: *mut u8, len: usize) -> u32 {
    let input = take(ptr, len);
    put(with_state(|st| {
        let Some(mut p) = st.pending.remove(&(k as u64)) else { return Err(format!("no ask {k}")) };
        let list = json_in(&input, "the answers")?;
        for pair in list.as_array().into_iter().flatten() {
            let (Some(i), Some(a)) = (pair.get(0).and_then(Json::as_u64), pair.get(1)) else { continue };
            let i = i as usize;
            if i < p.answers.len() {
                p.answers[i] = Some(if p.fetches.contains(&i) { fetched(a) } else { a.clone() });
            }
        }
        let answers: Vec<Json> = p.answers.into_iter().map(|a| a.unwrap_or_else(|| failed("no answer"))).collect();
        let answer = if p.all { Json::Array(answers) } else { answers.into_iter().next().unwrap_or(Json::Null) };
        let step = if p.part { st.iso.part(p.k, &answer) } else { st.iso.resume(p.k, &answer) };
        Ok(next(st, step, p.asks, p.now, p.part))
    }))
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

/// Answer what the app gave: a reply, jobs for the Worker, or (with every
/// ask answered here) straight on into the app again.
fn next(st: &mut State, mut step: Result<Step, String>, mut asks: usize, now: u64, part: bool) -> Vec<u8> {
    // Wait for k with nothing to answer but nil: pulling a part.
    let pull = |st: &mut State, k| {
        let n = st.next;
        st.next += 1;
        st.pending.insert(n, Pending { k, answers: vec![Some(Json::Null)], fetches: Vec::new(), all: false, asks: 0, now, part: true });
        n
    };
    loop {
        let (effect, all, k) = match step {
            Err(e) => return error(500, &e, st),
            Ok(Step::Stream { reply, k }) if !part => {
                let n = pull(st, k);
                let head = json!({"stream": {"status": reply.status, "headers": reply.headers}, "k": n, "log": st.iso.take_log()});
                return head.to_string().into_bytes();
            }
            Ok(Step::Chunk { text, k }) if part => {
                let n = k.map(|k| pull(st, k));
                let mut out = json!({"chunk": true, "k": n, "log": st.iso.take_log()}).to_string().into_bytes();
                out.push(b'\n');
                out.extend_from_slice(text.as_bytes());
                return out;
            }
            Ok(Step::End) if part => return json!({"end": true, "log": st.iso.take_log()}).to_string().into_bytes(),
            Ok(Step::Stream { .. } | Step::Chunk { .. } | Step::End) => return error(500, "a streamed reply's part out of place", st),
            Ok(Step::Reply(_)) if part => return error(500, "a reply in the middle of a streamed one", st),
            Ok(Step::Reply(r)) => {
                let head = json!({"reply": {"status": r.status, "headers": r.headers}, "log": st.iso.take_log()});
                let mut out = head.to_string().into_bytes();
                out.push(b'\n');
                out.extend_from_slice(&r.body);
                return out;
            }
            Ok(Step::Ask { effect, all, k }) => (effect, all, k),
        };
        if asks >= st.config.asks {
            return error(500, &format!("more than {} asks in one request (app.yaml limits.asks)", st.config.asks), st);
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
        let left = st.config.deadline_ms as f64;
        let mut answers = Vec::new();
        let mut jobs = Vec::new();
        let mut fetches = Vec::new();
        for (i, e) in effects.iter().enumerate() {
            let job = match sort(e, &st.config, left, now) {
                Sorted::Done(a) => {
                    answers.push(Some(a));
                    continue;
                }
                Sorted::Random(body) => {
                    // SAFETY: gs_random fills exactly b.len() bytes of b.
                    answers.push(Some(crypto::random(&body, |b| {
                        unsafe { gs_random(b.as_mut_ptr(), b.len()) };
                        Ok(())
                    })));
                    continue;
                }
                Sorted::Fetch(r) => {
                    fetches.push(i);
                    json!({"i": i, "fetch": {
                        "method": if r.post { "POST" } else { "GET" },
                        "url": r.url,
                        "headers": r.headers,
                        "body": r.body,
                        "timeout-ms": r.timeout.as_secs_f64() * 1000.0,
                        "user-agent": format!("gay-engine/{}", ys_server_core::version::VERSION),
                    }})
                }
                Sorted::Sleep(ms) => json!({"i": i, "sleep": ms}),
                // worker.js keeps channels in Durable Objects.
                Sorted::Channel(a) => json!({"i": i, "channel": a.to_json()}),
                Sorted::Store(e) => {
                    // D1 would run a second statement; SQLite refuses it.
                    if let Some(a) = ys_server_core::sql::more_than_one(&e) {
                        answers.push(Some(a));
                        continue;
                    }
                    let mut j = e;
                    j["i"] = json!(i);
                    j
                }
            };
            answers.push(None);
            jobs.push(job);
        }
        if jobs.is_empty() {
            let answers: Vec<Json> = answers.into_iter().map(Option::unwrap_or_default).collect();
            let answer = if all { Json::Array(answers) } else { answers.into_iter().next().unwrap_or(Json::Null) };
            step = if part { st.iso.part(k, &answer) } else { st.iso.resume(k, &answer) };
            continue;
        }
        let n = st.next;
        st.next += 1;
        st.pending.insert(n, Pending { k, answers, fetches, all, asks, now, part });
        return json!({"jobs": jobs, "k": n, "log": st.iso.take_log()}).to_string().into_bytes();
    }
}
