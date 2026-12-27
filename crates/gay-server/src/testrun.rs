//! `gay-server test <app> [NAME]`: the tests in `<app>/test/*.yaml`.
//!
//! A test is a request, the answers its asks get (in order), and what the
//! reply must have. It runs the app's handlers as the server does, but the
//! asks never leave: nothing goes to the network, and no clock is read (the
//! request's `now` is the test's).
//!
//! ```yaml
//! - name: unknown user is 404
//!   request: {method: GET, path: /users/9}
//!   answers:
//!   - ask: {fetch: {url: https://api.example.com/users/9}}   # optional check
//!     answer: {ok: false, status: 404}
//!   reply: {status: 404, json: {error: no such user}}
//! ```
//!
//! A test of main.ys's `scheduled(event)` (app.yaml `cron`) has `scheduled:
//! {cron, time}` in place of the request; its reply (optional) is what the
//! run ended with, as a handler's would be (nil: 204).
//!
//! A test of a background job (app.yaml `jobs`) has `job: {name, args, try}`
//! in place of the request, and with `outcome` it calls the job's `done:`
//! function; its reply is `{job: done, result, sql}`, or `{job: fail, error}`
//! (or `retry`).

use crate::asks::local;
use crate::blobs::Uploads;
use crate::config::{check_tests, partial, same, TestCase};
use crate::storage::{migrations, Slot};
use crate::isolate::{scheduled_event, App, Isolate, Reply, Step};
use crate::load::{load, Yaml};
use crate::request::{build, Incoming};
use crate::router::is_upload;
use gay_server_core::secrets::{Secrets, TEST_NONCE};
use serde_json::Value;
use std::path::Path;

/// What a test run found.
#[derive(Debug, Default)]
pub struct Outcome {
    pub passed: usize,
    /// (file: name, why).
    pub failed: Vec<(String, String)>,
}

/// Run the tests whose name contains `filter` (all without one), printing
/// one line each. With `db`, storage and crypto asks run for real: each test
/// file gets a fresh database (migrations run), which its tests share in
/// order; `answers` then lists only the other asks (fetch, sleep).
pub fn run(dir: &Path, filter: Option<&str>, db: bool) -> Result<Outcome, String> {
    let app = crate::wasm::read_app(dir)?;
    // A load error once, not once per test.
    Isolate::load(&app)?;
    let tdir = dir.join("test");
    let mut files: Vec<_> = std::fs::read_dir(&tdir)
        .map_err(|e| format!("{}: {e} (tests go in test/*.yaml)", tdir.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "yaml" || x == "yml"))
        .collect();
    files.sort();
    let mut out = Outcome::default();
    // One number per run in this process: two runs at once (tests on
    // parallel threads) must not share, or delete, each other's database.
    static RUNS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let run = RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    for f in files {
        let shown = format!("test/{}", f.file_name().unwrap_or_default().to_string_lossy());
        let text = std::fs::read_to_string(&f).map_err(|e| format!("{shown}: {e}"))?;
        let Yaml(v) = load::<Yaml>(&text).map_err(|e| format!("{shown}: {e}"))?;
        let db_file = db.then(|| std::env::temp_dir().join(format!("gay-server-test-{}-{run}-{}.sqlite", std::process::id(), out.passed + out.failed.len())));
        let remove = |p: &Path| {
            for ext in ["", "-wal", "-shm", ".lock"] {
                let _ = std::fs::remove_file(format!("{}{ext}", p.display()));
            }
            // Blobs, kept beside the test's database.
            let _ = std::fs::remove_dir_all(p.with_extension("blobs"));
        };
        let slot = match &db_file {
            Some(p) => {
                remove(p);
                let mut slot = Slot::new(p.clone(), migrations(dir, &app.config.requires)?).map_err(|e| format!("{shown}: {e}"))?;
                slot.jobs = app.config.jobs.clone();
                Some(slot)
            }
            None => None,
        };
        for case in check_tests(&shown, &v)? {
            if filter.is_some_and(|n| !case.name.contains(n)) {
                continue;
            }
            let label = format!("{shown}: {}", case.name);
            match run_case(&app, &case, slot.as_ref()) {
                Ok(()) => {
                    println!("ok    {label}");
                    out.passed += 1;
                }
                Err(why) => {
                    println!("FAIL  {label}\n      {}", why.replace('\n', "\n      "));
                    out.failed.push((label, why));
                }
            }
        }
        // Close the database before its files go.
        drop(slot);
        if let Some(p) = &db_file {
            remove(p);
        }
    }
    Ok(out)
}

/// One test in a fresh isolate, so tests never see each other's globals.
pub fn run_case(app: &App, case: &TestCase, db: Option<&Slot>) -> Result<(), String> {
    // A plugin that keeps state between calls answers by which isolate it is asked in.
    let was = gay_ys_host::wasm_check_twice(true);
    let r = run_one(app, case, db);
    gay_ys_host::wasm_check_twice(was);
    r
}

fn run_one(app: &App, case: &TestCase, db: Option<&Slot>) -> Result<(), String> {
    // A file of the static: folder, as the server sends it.
    if case.scheduled.is_none()
        && case.job.is_none()
        && let Some(r) = app.statics.serve(&case.method, &case.target, &case.headers)
    {
        return check_reply(&case.reply, &r);
    }
    let mut iso = Isolate::load(app)?;
    // This request's uploads, for blob asks done for real (--db).
    let mut up: Option<Uploads> = None;
    let cap = app.config.body_kb << 10;
    // The test's secrets: the app's own names, with handles a test file can write out.
    if let Some(n) = case.secrets.keys().find(|n| !app.config.secrets.contains(n)) {
        return Err(format!("secrets: {n} isn't in app.yaml secrets"));
    }
    let secrets = Secrets::new(TEST_NONCE, &case.secrets).opaque(&app.config.secret_opaque).settings(&case.env);
    let handles = secrets.handles();
    let mut step = match (&case.scheduled, &case.job) {
        (None, Some(j)) => {
            let mut event = serde_json::json!({"id": "test", "name": j.name, "args": j.args, "now": case.now, "try": j.tried, "env": case.env, "secrets": handles});
            if let Some(o) = &j.outcome {
                event["outcome"] = o.as_str().into();
                event["result"] = j.result.clone();
                event["error"] = j.error.clone();
            }
            let Value::Object(event) = event else { unreachable!("a map") };
            iso.job(&j.name, j.outcome.is_some(), event)
        }
        (Some(cron), _) => iso.scheduled(scheduled_event(cron, case.now, case.now, &case.env, &handles, "test")),
        (None, None) => {
            let body = case.body_bytes(&app.dir)?;
            let path = case.target.split('?').next().unwrap_or("/");
            let incoming = Incoming {
                method: &case.method,
                target: &case.target,
                headers: &case.headers,
                body: &body,
                ip: "127.0.0.1".into(),
                id: "test".into(),
                now: case.now,
                env: &case.env,
                secrets: &handles,
                upload: is_upload(iso.routes(), &case.method, path),
                config: &app.config,
            };
            match build(&incoming) {
                Ok(b) => {
                    up = Some(Uploads { body: body.clone().into(), list: b.uploads });
                    iso.begin(b.req)
                }
                // A 400 or 413, as the server sends it.
                Err((status, e)) => return check_reply(&case.reply, &Reply::error(status, serde_json::json!({"error": e})).with_error_headers(&app.config.error_headers)),
            }
        }
    };
    let mut answers = case.answers.iter();
    let mut n = 0;
    // A streamed reply's head, and its body so far.
    let mut streamed: Option<(Reply, String)> = None;
    let reply = loop {
        match step? {
            Step::Reply(r) => break r,
            Step::Stream { reply, k } => {
                streamed = Some((reply, String::new()));
                step = iso.part(k, &Value::Null);
            }
            Step::Chunk { text, k } => {
                let Some((_, body)) = streamed.as_mut() else { return Err("a chunk without a streamed reply".into()) };
                body.push_str(&text);
                step = match k {
                    Some(k) => iso.part(k, &Value::Null),
                    None => Ok(Step::End),
                };
            }
            Step::End => {
                let Some((mut r, body)) = streamed.take() else { return Err("the end of a stream that never started".into()) };
                // Checked as a text reply with the whole body.
                if let Value::Object(m) = &mut r.data {
                    m.insert("text".into(), Value::String(body.clone()));
                }
                r.body = body.into_bytes();
                break r;
            }
            Step::Ask { effect, k, all } => {
                if let Some(db) = db {
                    let real = if all {
                        effect.as_array().and_then(|l| l.iter().map(|e| local(e, &secrets, db, up.as_ref(), cap, case.now)).collect::<Option<Vec<_>>>()).map(serde_json::Value::Array)
                    } else {
                        local(&effect, &secrets, db, up.as_ref(), cap, case.now)
                    };
                    if let Some(a) = real {
                        step = if streamed.is_some() { iso.part(k, &a) } else { iso.resume(k, &a) };
                        continue;
                    }
                }
                n += 1;
                // A scripted fetch sends nothing, but a secret it may not send is the test's failure.
                for e in if all { effect.as_array().map(Vec::as_slice).unwrap_or_default() } else { std::slice::from_ref(&effect) } {
                    if let Some(f) = e.get("fetch") {
                        secrets.fill_fetch(&mut f.clone(), &app.config.secret_rules, &gay_server_core::extend::signers()).map_err(|why| format!("ask {n}: fetch: {why}"))?;
                    }
                }
                let Some((want, answer)) = answers.next() else {
                    return Err(format!("ask {n} has no answer in the test: {effect}"));
                };
                if let Some(w) = want
                    && !partial(w, &effect)
                {
                    return Err(format!("ask {n} is {effect}\n  the test wants {w}"));
                }
                step = if streamed.is_some() { iso.part(k, answer) } else { iso.resume(k, answer) };
            }
        }
    };
    // What the reply left for later, done for real with --db (the next
    // test of the file sees it); without, the test can check reply `later`.
    if let Some(db) = db {
        for e in reply.later() {
            if let Some(a) = local(&e, &secrets, db, None, cap, case.now)
                && a.get("ok") == Some(&Value::Bool(false))
            {
                return Err(format!("a later ask failed: {e}\n  {a}"));
            }
        }
    }
    let left = answers.count();
    if left > 0 {
        return Err(format!("{left} answer(s) left over: the app made {n} ask(s)"));
    }
    check_reply(&case.reply, &reply.with_error_headers(&app.config.error_headers))
}

fn check_reply(want: &serde_json::Map<String, Value>, got: &Reply) -> Result<(), String> {
    let mut why = Vec::new();
    for (k, w) in want {
        let ok = match k.as_str() {
            "status" => w.as_f64() == Some(got.status as f64),
            "headers" => w.as_object().is_some_and(|h| {
                h.iter().all(|(name, v)| {
                    let name = name.to_ascii_lowercase();
                    got.headers.iter().any(|(n, x)| *n == name && v.as_str().is_some_and(|v| v == x))
                })
            }),
            // Each effect as an ask is checked: the keys listed.
            "later" => {
                let got = got.later();
                w.as_array().is_some_and(|w| w.len() == got.len() && w.iter().zip(&got).all(|(w, g)| partial(w, g)))
            }
            _ => got.data.get(k).is_some_and(|g| same(w, g)),
        };
        if !ok {
            let g = match k.as_str() {
                "status" => Value::from(got.status),
                "headers" => Value::Object(got.headers.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect()),
                _ => got.data.get(k).cloned().unwrap_or(Value::Null),
            };
            why.push(format!("{k}: want {w}\n  got {g}"));
        }
    }
    if why.is_empty() { Ok(()) } else { Err(why.join("\n")) }
}
