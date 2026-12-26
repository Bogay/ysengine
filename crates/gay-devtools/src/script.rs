//! `gay script FILE [ARGS..]`: run a YS file as a command-line tool
//! (docs/scripts.md). gay-server-core's [`Script`] runs the code; this does
//! its asks: files, the standard input, other programs, fetch, sleep, random
//! and crypto, one at a time, or at once for `ask-all`. `--test` gives the
//! asks a test file's answers instead, and `--record` writes one.

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use gay_server_core::script::{Script, Start, Step};
use gay_ys_host::gay_ys;
use gay_ys::eval::R;
use gay_ys::value::Value as YsValue;

#[path = "script_conn.rs"]
mod conn;

pub const USAGE: &str = "usage: gay script FILE.ys [ARGS..]
       gay script --test FILE.ys [NAME]      run FILE.test.yaml's tests
       gay script --record FILE.ys [ARGS..]  run it, and add the run to FILE.test.yaml
(docs/scripts.md)";

/// Asks the program that runs the script carries out itself: the kind and
/// its body go in, and None comes back for a kind that isn't its own. The
/// engine's binary answers `remote` asks this way (crates/gay/src/remote/client.rs).
pub type More = dyn Fn(&str, &Value) -> Option<Result<Value, String>> + Sync;

/// Run the script named first in `args` with the rest as its arguments, and
/// exit with its status.
pub fn run(args: Vec<String>) -> ! {
    run_with(args, &|_, _| None)
}

/// [`run`], with the asks `more` answers besides the script's own.
pub fn run_with(args: Vec<String>, more: &More) -> ! {
    let mode = args.first().map(String::as_str);
    let (mode, args) = match mode {
        Some("--test" | "--record") => (mode, &args[1..]),
        _ => (None, &args[..]),
    };
    let Some(file) = args.first().filter(|a| !matches!(a.as_str(), "-h" | "--help")) else {
        eprintln!("{USAGE}");
        std::process::exit(if args.is_empty() { 2 } else { 0 });
    };
    let src = match std::fs::read_to_string(file) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("script: {file}: {e}");
            std::process::exit(2);
        }
    };
    if mode == Some("--test") {
        let code = match test_file(file, &src, args.get(1).map(String::as_str)) {
            Ok(code) => code,
            Err(e) => {
                eprintln!("{e}");
                2
            }
        };
        std::process::exit(code);
    }
    let files = match required(file, &src) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    let env: BTreeMap<String, String> = std::env::vars().collect();
    let cwd = std::env::current_dir().map(|p| p.display().to_string()).unwrap_or_default();
    let start = Start { name: file, src: &src, files: &files, args: &args[1..], env: &env, cwd: &cwd };
    let mut log = Vec::new();
    let recording = mode == Some("--record");
    if recording {
        SINK.with(|s| *s.borrow_mut() = Sink::Tee(String::new(), String::new()));
    }
    let code = {
        let mut ask = |effect: &Value, all: bool| {
            let answer = if all { perform_all(effect, more) } else { perform(effect, more) };
            if recording {
                log.push((effect.clone(), answer.clone()));
            }
            answer
        };
        finish(Script::start(&start, install).and_then(|(mut s, step)| drive(&mut s, step, &mut ask)))
    };
    at_exit(more);
    stop_spawned();
    if recording {
        let (out, err) = SINK.with(|s| std::mem::replace(&mut *s.borrow_mut(), Sink::Print).taken());
        if let Err(e) = record(file, &args[1..], &log, code, &out, &err) {
            eprintln!("script --record: {e}");
        }
    }
    let _ = std::io::stdout().flush();
    std::process::exit(code);
}

/// The YS files a script's `requires` names, read from the disk.
pub fn required(file: &str, src: &str) -> Result<Vec<(String, String)>, String> {
    gay_server_core::script::required_files(file, src, &|p| std::fs::read_to_string(p).map_err(|e| format!("read {p}: {e}")))
}

/// The status a script's run ends with, its error (if any) on stderr.
fn finish(r: Result<i32, String>) -> i32 {
    match r {
        Ok(code) => code,
        Err(e) => {
            emit(Stream::Err, &format!("{e}\n"));
            1
        }
    }
}

/// Do the script's asks with `ask` (the host's, or a test's answers) until
/// it is over; its exit status. `ask` failing stops the script there.
fn drive(s: &mut Script, mut step: Step, ask: &mut dyn FnMut(&Value, bool) -> Result<Value, String>) -> Result<i32, String> {
    loop {
        match step {
            Step::Exit { code, message } => {
                if let Some(m) = message {
                    emit(Stream::Err, &format!("{m}\n"));
                }
                return Ok(code);
            }
            Step::Ask { effect, all, k } => {
                let answer = ask(&effect, all)?;
                step = s.resume(k, &answer)?;
            }
        }
    }
}

// ---- tests: the asks get a test file's answers

/// `script --test FILE.ys [NAME]`: run FILE.test.yaml's tests (those whose
/// name has NAME); 0 when all pass, 1 when one fails.
pub fn test_file(file: &str, src: &str, filter: Option<&str>) -> Result<i32, String> {
    let path = tests_path(file);
    let p = path.display().to_string();
    let text = std::fs::read_to_string(&path).map_err(|e| format!("script --test: {p}: {e}"))?;
    let gay_formats::load::Yaml(v) = gay_formats::load::load::<gay_formats::load::Yaml>(&text).map_err(|e| format!("{p}: {}", e.0))?;
    let tests = gay_server_core::script::check_tests(&p, &v)?;
    let (mut passed, mut failed) = (0, 0);
    for t in tests.iter().filter(|t| filter.is_none_or(|f| t.name.contains(f))) {
        match run_test(file, src, t) {
            Ok(()) => {
                passed += 1;
                println!("ok   {}", t.name);
            }
            Err(why) => {
                failed += 1;
                println!("FAIL {}\n  {}", t.name, why.replace('\n', "\n  "));
            }
        }
    }
    println!("{p}: {passed} passed, {failed} failed");
    Ok(if failed > 0 || passed == 0 { 1 } else { 0 })
}

/// `tools/levels.ys` -> `tools/levels.test.yaml`.
fn tests_path(file: &str) -> std::path::PathBuf {
    Path::new(file).with_extension("test.yaml")
}

/// Run one test: each ask takes the next answer, and the run must end as
/// the test says.
fn run_test(file: &str, src: &str, t: &gay_server_core::script::ScriptTest) -> Result<(), String> {
    SINK.with(|s| *s.borrow_mut() = Sink::Capture(String::new(), String::new()));
    let files = required(file, src)?;
    let start = Start { name: file, src, files: &files, args: &t.args, env: &t.env, cwd: &t.cwd };
    let mut answers = t.answers.iter();
    let mut n = 0;
    let mut wrong = None;
    let code = {
        let mut ask = |effect: &Value, _all: bool| {
            n += 1;
            let Some(a) = answers.next() else {
                wrong = Some(format!("ask {n} has no answer in the test: {effect}"));
                return Err("(no answer)".to_string());
            };
            if let Some(w) = &a.ask
                && !gay_server_core::config::partial(w, effect)
            {
                wrong = Some(format!("ask {n} is {effect}\n  the test wants {w}"));
                return Err("(a different ask)".to_string());
            }
            a.answer.clone()
        };
        finish(Script::start(&start, install).and_then(|(mut s, step)| drive(&mut s, step, &mut ask)))
    };
    let (out, err) = SINK.with(|s| std::mem::replace(&mut *s.borrow_mut(), Sink::Print).taken());
    if let Some(w) = wrong {
        return Err(w);
    }
    let mut why = Vec::new();
    let left = answers.count();
    if left > 0 {
        why.push(format!("{left} answer(s) left over: the script made {n} ask(s)"));
    }
    if code != t.exit {
        why.push(format!("exit status {code}, the test wants {}{}", t.exit, if err.is_empty() { String::new() } else { format!("\n  stderr: {}", err.trim_end()) }));
    }
    if let Some(w) = t.out.as_ref().filter(|w| **w != out) {
        why.push(format!("stdout is {out:?}\n  the test wants {w:?}"));
    }
    if let Some(w) = t.err.as_ref().filter(|w| **w != err) {
        why.push(format!("stderr is {err:?}\n  the test wants {w:?}"));
    }
    if why.is_empty() { Ok(()) } else { Err(why.join("\n")) }
}

/// `script --record`: add this run to FILE.test.yaml as a test: its
/// arguments, each ask with its answer, and how it ended. The environment
/// is left out (it can hold secrets); a test's ENV is empty unless it says.
fn record(file: &str, args: &[String], log: &[(Value, Result<Value, String>)], code: i32, out: &str, err: &str) -> Result<(), String> {
    use serde_yaml_ng::{Mapping, Value as Y};
    let y = |v: &Value| serde_yaml_ng::to_value(v).unwrap_or(Y::Null);
    let map = |pairs: Vec<(&str, Y)>| Y::Mapping(pairs.into_iter().map(|(k, v)| (Y::String(k.into()), v)).collect::<Mapping>());
    let answers: Vec<Y> = log
        .iter()
        .map(|(ask, a)| match a {
            Ok(a) => map(vec![("ask", y(ask)), ("answer", y(a))]),
            Err(why) => map(vec![("ask", y(ask)), ("fail", Y::String(why.clone()))]),
        })
        .collect();
    let name = if args.is_empty() { "no arguments".to_string() } else { args.join(" ") };
    let mut t = vec![("name", Y::String(name.clone())), ("args", y(&json!(args))), ("answers", Y::Sequence(answers)), ("exit", Y::from(code)), ("out", Y::String(out.into()))];
    if !err.is_empty() {
        t.push(("err", Y::String(err.into())));
    }
    let text = serde_yaml_ng::to_string(&Y::Sequence(vec![map(t)])).map_err(|e| e.to_string())?;
    let path = tests_path(file);
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    f.write_all(text.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
    eprintln!("script --record: added {name:?} to {}", path.display());
    Ok(())
}

/// Which run of a script this thread works for. What a script leaves open is
/// kept in tables of the whole process, and tests run scripts side by side:
/// the end of one run stops only what that run started.
#[derive(Clone, Copy, PartialEq)]
struct RunId(u64);

thread_local! {
    static RUN: std::cell::Cell<RunId> = const { std::cell::Cell::new(RunId(0)) };
}

/// The most asks of one `ask-all` done at the same time.
const ASKS_AT_ONCE: usize = 32;

fn perform_all(effects: &Value, more: &More) -> Result<Value, String> {
    let Value::Array(list) = effects else { return Ok(failed("ask-all wants a list of asks")) };
    // A bounded number at once: a folder's files, each with a file and a
    // connection open, would run into the system's limit.
    let next = std::sync::atomic::AtomicUsize::new(0);
    let run = RUN.get();
    let worker = || {
        RUN.set(run);
        let mut done = Vec::new();
        loop {
            let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let Some(e) = list.get(i) else { return done };
            let a = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| perform(e, more))).unwrap_or_else(|_| Err("an ask panicked".into()));
            done.push((i, a));
        }
    };
    let mut answers: Vec<(usize, Result<Value, String>)> = std::thread::scope(|sc| {
        let jobs: Vec<_> = (0..list.len().min(ASKS_AT_ONCE)).map(|_| sc.spawn(worker)).collect();
        jobs.into_iter().flat_map(|j| j.join().unwrap_or_default()).collect()
    });
    answers.sort_by_key(|(i, _)| *i);
    answers.into_iter().map(|(_, a)| a).collect::<Result<Vec<_>, _>>().map(Value::Array)
}

fn failed(msg: impl std::fmt::Display) -> Value {
    json!({"ok": false, "status": 0, "error": msg.to_string()})
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Do one ask. Err stops the script (a file or stdin ask that failed);
/// other asks answer `{"ok" false ..}` as they do in a server.
fn perform(effect: &Value, more: &More) -> Result<Value, String> {
    let Some((kind, body)) = effect.as_object().and_then(|m| m.iter().next()) else {
        return Ok(failed(format!("an ask is a map like {{\"file\" {{..}}}}, not {effect}")));
    };
    if let Some(answer) = more(kind, body) {
        return answer;
    }
    Ok(match kind.as_str() {
        "file" => file(body)?,
        "stdin" => {
            let mut t = String::new();
            std::io::stdin().read_to_string(&mut t).map_err(|e| format!("read-stdin: {e}"))?;
            Value::String(t)
        }
        "fetch" => fetch(body)?,
        "now" => json!(now_ms()),
        "upload" => upload(body)?,
        "run" => run_program(body)?,
        "spawn" => spawn(body)?,
        "proc" => proc(body)?,
        "conn" => conn::perform(body)?,
        "at-exit" => {
            AT_EXIT.lock().map_err(|e| e.to_string())?.push((RUN.get(), body.clone()));
            Value::Null
        }
        "sleep" => match body.as_f64().filter(|n| *n >= 0.0 && n.is_finite()) {
            Some(ms) => {
                std::thread::sleep(Duration::from_secs_f64(ms / 1000.0));
                Value::Null
            }
            None => failed("sleep wants milliseconds"),
        },
        "random" => gay_server_core::crypto::random(body, |b| getrandom::fill(b).map_err(|e| e.to_string())),
        "sql" | "sql-batch" | "kv" | "blob" | "channel" | "password-hash" | "password-check" => {
            failed(format!("{kind} is for gay-server apps, not scripts"))
        }
        k => match gay_server_core::crypto::perform(effect, now_ms()) {
            Some(a) => a,
            None => {
                let mut kinds: Vec<&str> = gay_server_core::script::SCRIPT_KINDS.to_vec();
                kinds.extend(["fetch", "sleep", "random", "hash", "hmac", "same", "jwt", "sign-jwt"]);
                failed(format!("unknown ask {k:?} (asks in scripts: {})", kinds.join(", ")))
            }
        },
    })
}

/// The allow-list for a script's request: the host it names.
fn own_host(e: &Value) -> Vec<String> {
    let host = e.get("url").and_then(Value::as_str).and_then(|u| url::Url::parse(u).ok()).and_then(|u| u.host_str().map(str::to_string));
    host.into_iter().collect()
}

/// A fetch from a script. A `"to"` that can't be written stops the script, as a file ask does.
fn fetch(body: &Value) -> Result<Value, String> {
    let (s, raw) = match script_request("fetch", body)? {
        Ok(r) => r,
        Err(a) => return Ok(a),
    };
    let to: Option<Box<dyn Write + Send>> = match &s.to {
        None => None,
        Some(p) => Some(Box::new(std::fs::File::create(p).map_err(|e| format!("fetch: write {p}: {e}"))?)),
    };
    Ok(gay_server_core::asks::reword(gay_http::send_script(&s.req, raw, to)))
}

/// The request a script's `ask` (fetch, open-stream) makes and its body, or the answer to a bad
/// one. It may go to any host: the script is the user's own tool, not a game or an app on the
/// web. A `"file"` that can't be read stops the script.
fn script_request(ask: &str, body: &Value) -> Result<Result<(gay_http::ScriptRequest, Option<gay_http::Outgoing>), Value>, String> {
    let mut e = body.clone();
    if !e.is_object() {
        return Ok(Err(failed(format!("{ask} wants {{\"url\" ..}}"))));
    }
    e["id"] = json!(ask);
    let s = match gay_http::check_script(&e, &own_host(&e)) {
        Ok(s) => s,
        Err(a) => return Ok(Err(gay_server_core::asks::reword(a))),
    };
    let raw = match &s.raw {
        None => None,
        Some(gay_http::RawBody::Text(t)) => Some(gay_http::Outgoing::bytes(t.clone().into_bytes(), s.kind.as_deref().unwrap_or("text/plain; charset=utf-8"))),
        Some(gay_http::RawBody::File(path)) => {
            let (file, size) = open_file(ask, path)?;
            Some(gay_http::Outgoing::file(file, size, s.kind.as_deref().unwrap_or(gay_server_core::files::content_type(path))))
        }
    };
    Ok(Ok((s, raw)))
}

/// The seconds an upload-file may take, unless it says (`timeout`), and at most.
const UPLOAD_TIMEOUT: f64 = 600.0;
const MAX_UPLOAD_TIMEOUT: f64 = 3600.0;

/// `{"upload" {"path" "url" "headers" "timeout"}}`: PUT a file as it is. A
/// file that can't be read stops the script, as a file ask does; anything
/// about the request answers `{"ok" false ..}`, as a fetch does.
fn upload(body: &Value) -> Result<Value, String> {
    let path = body.get("path").and_then(Value::as_str).ok_or("upload-file: wants a path")?;
    let (file, size) = open_file("upload-file", path)?;
    // The content type is a header here (a signed URL's answer lists it
    // with the others), which a fetch sets itself.
    let mut headers = body.get("headers").cloned().unwrap_or(Value::Null);
    let mut kind = gay_server_core::files::content_type(path).to_string();
    if let Value::Object(m) = &mut headers
        && let Some(name) = m.keys().find(|k| k.eq_ignore_ascii_case("content-type")).cloned()
    {
        match m.remove(&name) {
            Some(Value::String(t)) if !t.contains(['\r', '\n']) => kind = t,
            other => return Ok(failed(format!("upload-file: bad header {name:?}: {}", other.unwrap_or_default()))),
        }
    }
    let secs = match body.get("timeout") {
        None | Some(Value::Null) => UPLOAD_TIMEOUT,
        Some(t) => match t.as_f64().filter(|s| *s > 0.0 && *s <= MAX_UPLOAD_TIMEOUT) {
            Some(s) => s,
            None => return Ok(failed(format!("upload-file: timeout wants seconds, more than 0 and at most {MAX_UPLOAD_TIMEOUT}"))),
        },
    };
    let e = json!({"id": "upload", "http": "put", "url": body.get("url"), "headers": headers});
    let answer = match gay_http::check_server(&e, &own_host(&e)) {
        Ok(req) if !req.secrets.is_empty() => return Ok(failed("upload-file: scripts have no stored secrets (put the header's text itself)")),
        Ok(mut req) => {
            req.timeout = Duration::from_secs_f64(secs);
            gay_http::send_script(&req, Some(gay_http::Outgoing::file(file, size, &kind)), None)
        }
        Err(a) => a,
    };
    let mut answer = answer;
    if let Some(Value::String(e)) = answer.get_mut("error") {
        *e = format!("upload-file: {}", e.trim_start_matches("http: "));
    }
    Ok(answer)
}

/// Open a file to read its bytes, and its size. Only a plain file: a pipe
/// or a device has no size and may never end.
fn open_file(op: &str, path: &str) -> Result<(std::fs::File, u64), String> {
    let fail = |e: std::io::Error| format!("{op} {path}: {e}");
    let m = std::fs::metadata(path).map_err(fail)?;
    if !m.is_file() {
        return Err(format!("{op} {path}: it is {}, not a file", if m.is_dir() { "a folder" } else { "a pipe or a device" }));
    }
    let f = std::fs::File::open(path).map_err(fail)?;
    let size = f.metadata().map_err(fail)?.len();
    Ok((f, size))
}

/// Every file under `root`, as `{"path" "size"}` with the path from `root`
/// (`/` between names on every system), in order of path. A link to a file
/// is that file; a link to a folder is left out, so a loop of links ends.
fn list_files(root: &str) -> Result<Value, String> {
    let fail = |p: &Path, e: std::io::Error| format!("list-files {}: {e}", p.display());
    let mut found = Vec::new();
    let mut folders = vec![(Path::new(root).to_path_buf(), String::new())];
    while let Some((dir, under)) = folders.pop() {
        for entry in std::fs::read_dir(&dir).map_err(|e| fail(&dir, e))? {
            let entry = entry.map_err(|e| fail(&dir, e))?;
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_str().ok_or_else(|| format!("list-files {}: the name is not UTF-8", path.display()))?;
            let rel = format!("{under}{name}");
            if entry.file_type().map_err(|e| fail(&path, e))?.is_dir() {
                folders.push((path, format!("{rel}/")));
                continue;
            }
            // A link to nothing stops the script: a folder sent without one
            // of its files would look whole.
            let meta = std::fs::metadata(&path).map_err(|e| fail(&path, e))?;
            if meta.is_file() {
                found.push((rel, meta.len()));
            }
        }
    }
    found.sort();
    Ok(found.into_iter().map(|(path, size)| json!({"path": path, "size": size})).collect())
}

/// A file's sha256 and size, read through in pieces.
fn hash_file(path: &str) -> Result<Value, String> {
    use sha2::Digest;
    let mut hash = sha2::Sha256::new();
    let size = std::io::copy(&mut open_file("hash-file", path)?.0, &mut hash).map_err(|e| format!("hash-file {path}: {e}"))?;
    let hex: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    Ok(json!({"sha256": hex, "size": size}))
}

fn file(body: &Value) -> Result<Value, String> {
    let op = body.get("op").and_then(Value::as_str).unwrap_or("");
    let path = body.get("path").and_then(Value::as_str);
    let to = body.get("to").and_then(Value::as_str);
    let need = |p: Option<&str>, what: &str| p.map(str::to_string).ok_or_else(|| format!("{op}: wants a {what}"));
    let fail = |p: &str, e: std::io::Error| format!("{op} {p}: {e}");
    Ok(match op {
        "read" => {
            let p = need(path, "path")?;
            Value::String(std::fs::read_to_string(&p).map_err(|e| fail(&p, e))?)
        }
        "write" | "append" => {
            let p = need(path, "path")?;
            // Bytes as base64 (a picture a WebDriver or a linked game answered), or text.
            let bytes = gay_core::fs_check::bytes_of(body, op)?;
            let text = body.get("text").and_then(Value::as_str).unwrap_or("");
            let mut f = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .append(op == "append")
                .truncate(op == "write")
                .open(&p)
                .map_err(|e| fail(&p, e))?;
            f.write_all(bytes.as_deref().unwrap_or(text.as_bytes())).map_err(|e| fail(&p, e))?;
            Value::Null
        }
        "exists" => Value::Bool(Path::new(&need(path, "path")?).exists()),
        "list" => {
            let p = need(path, "path")?;
            let mut names: Vec<String> = std::fs::read_dir(&p)
                .map_err(|e| fail(&p, e))?
                .filter_map(|d| d.ok().map(|d| d.file_name().to_string_lossy().into_owned()))
                .collect();
            names.sort();
            json!(names)
        }
        "list-files" => list_files(&need(path, "path")?)?,
        "hash" => hash_file(&need(path, "path")?)?,
        "mkdir" => {
            let p = need(path, "path")?;
            std::fs::create_dir_all(&p).map_err(|e| fail(&p, e))?;
            Value::Null
        }
        "copy" => {
            let (p, t) = (need(path, "path")?, need(to, "to")?);
            std::fs::copy(&p, &t).map_err(|e| fail(&p, e))?;
            Value::Null
        }
        "move" => {
            let (p, t) = (need(path, "path")?, need(to, "to")?);
            std::fs::rename(&p, &t).map_err(|e| fail(&p, e))?;
            Value::Null
        }
        "remove" => {
            let p = need(path, "path")?;
            let r = if Path::new(&p).is_dir() { std::fs::remove_dir(&p) } else { std::fs::remove_file(&p) };
            r.map_err(|e| fail(&p, e))?;
            Value::Null
        }
        "remove-tree" => {
            let p = need(path, "path")?;
            if Path::new(&p).exists() {
                std::fs::remove_dir_all(&p).map_err(|e| fail(&p, e))?;
            }
            Value::Null
        }
        "temp-dir" => {
            let mut b = [0u8; 6];
            getrandom::fill(&mut b).map_err(|e| e.to_string())?;
            let name: String = b.iter().map(|x| format!("{x:02x}")).collect();
            let p = std::env::temp_dir().join(format!("gay-script-{name}"));
            std::fs::create_dir_all(&p).map_err(|e| fail(&p.display().to_string(), e))?;
            Value::String(p.display().to_string())
        }
        other => return Err(format!("file: unknown op {other:?}")),
    })
}

// ---- other programs

/// The programs `spawn` started, by id, until they are waited for or
/// stopped; [`stop_spawned`] stops the rest when the script ends.
static SPAWNED: std::sync::Mutex<BTreeMap<u64, (RunId, std::process::Child)>> = std::sync::Mutex::new(BTreeMap::new());
static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// A program to start, from a run or spawn ask: argv, cwd and env.
fn command(body: &Value) -> Result<(std::process::Command, String), String> {
    let argv: Vec<String> = match body.get("argv") {
        Some(Value::Array(a)) if !a.is_empty() => a.iter().map(|x| x.as_str().map(str::to_string).unwrap_or_else(|| x.to_string())).collect(),
        _ => return Err(format!("run: wants a program, not {}", body.get("argv").unwrap_or(&Value::Null))),
    };
    let shown = argv.join(" ");
    let mut c = std::process::Command::new(&argv[0]);
    c.args(&argv[1..]);
    if let Some(d) = body.get("cwd").and_then(Value::as_str) {
        c.current_dir(d);
    }
    match body.get("env") {
        None | Some(Value::Null) => {}
        Some(Value::Object(e)) => {
            for (k, v) in e {
                c.env(k, v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()));
            }
        }
        Some(other) => return Err(format!("{shown}: env wants a map, not {other}")),
    }
    Ok((c, shown))
}

fn status_of(s: std::process::ExitStatus) -> Value {
    // A program stopped by a signal has no status: -1, as Python has -N.
    json!({"ok": s.success(), "status": s.code().unwrap_or(-1)})
}

/// Run a program to its end. Its output goes to ours, or into the answer
/// with `capture`. A failing status stops the script unless `check` is
/// false; so does a program that can't start.
fn run_program(body: &Value) -> Result<Value, String> {
    use std::process::Stdio;
    let (mut c, shown) = command(body)?;
    let capture = body.get("capture").and_then(Value::as_bool).unwrap_or(false);
    let check = body.get("check").and_then(Value::as_bool).unwrap_or(true);
    let stdin = body.get("stdin").and_then(Value::as_str);
    if stdin.is_some() {
        c.stdin(Stdio::piped());
    }
    if capture {
        c.stdout(Stdio::piped()).stderr(Stdio::piped());
    }
    let _ = std::io::stdout().flush();
    let mut child = match c.spawn() {
        Ok(ch) => ch,
        Err(e) if !check => return Ok(json!({"ok": false, "status": -1, "error": format!("{shown}: {e}")})),
        Err(e) => return Err(format!("run {shown}: {e}")),
    };
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        let text = text.to_string();
        // Written beside the wait, so a program that writes a lot before
        // it reads all its input doesn't stall.
        std::thread::spawn(move || {
            let _ = pipe.write_all(text.as_bytes());
        });
    }
    let o = child.wait_with_output().map_err(|e| format!("run {shown}: {e}"))?;
    let mut answer = status_of(o.status);
    if capture {
        answer["out"] = json!(String::from_utf8_lossy(&o.stdout));
        answer["err"] = json!(String::from_utf8_lossy(&o.stderr));
    }
    if check && !o.status.success() {
        let err = if capture { String::from_utf8_lossy(&o.stderr).trim_end().to_string() } else { String::new() };
        let code = o.status.code().map_or("a signal".to_string(), |c| format!("status {c}"));
        return Err(format!("run {shown}: exit {code}{}{err}", if err.is_empty() { "" } else { "\n" }));
    }
    Ok(answer)
}

/// Start a program and go on: `{"id" "pid"}`. `out` and `err` name files
/// for its output (made new); else it prints to ours.
fn spawn(body: &Value) -> Result<Value, String> {
    use std::process::Stdio;
    let (mut c, shown) = command(body)?;
    let to = |k: &str| -> Result<Option<std::fs::File>, String> {
        body.get(k).and_then(Value::as_str).map(|p| std::fs::File::create(p).map_err(|e| format!("spawn {shown}: {k} {p}: {e}"))).transpose()
    };
    if let Some(f) = to("out")? {
        c.stdout(f);
    }
    if let Some(f) = to("err")? {
        c.stderr(f);
    }
    let stdin = body.get("stdin").and_then(Value::as_str);
    c.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() });
    let mut child = c.spawn().map_err(|e| format!("spawn {shown}: {e}"))?;
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        let text = text.to_string();
        std::thread::spawn(move || {
            let _ = pipe.write_all(text.as_bytes());
        });
    }
    let id = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let pid = child.id();
    SPAWNED.lock().map_err(|e| e.to_string())?.insert(id, (RUN.get(), child));
    Ok(json!({"id": id, "pid": pid}))
}

/// wait-for and kill of a spawned program.
fn proc(body: &Value) -> Result<Value, String> {
    let op = body.get("op").and_then(Value::as_str).unwrap_or("");
    let id = body.get("id").and_then(Value::as_u64).ok_or_else(|| format!("{op}: wants what spawn answered, not {}", body.get("id").unwrap_or(&Value::Null)))?;
    let child = SPAWNED.lock().map_err(|e| e.to_string())?.remove(&id);
    let Some((_, mut child)) = child else { return Err(format!("{op}: no program {id} (it was waited for already, or never spawned)")) };
    match op {
        "wait" => Ok(status_of(child.wait().map_err(|e| format!("wait-for: {e}"))?)),
        "kill" => {
            let _ = child.kill();
            let _ = child.wait();
            Ok(Value::Null)
        }
        other => Err(format!("proc: unknown op {other:?}")),
    }
}

/// Stop this run's programs still running when the script ends, and hang up its connections.
fn stop_spawned() {
    conn::close_all();
    if let Ok(mut m) = SPAWNED.lock() {
        let (own, others): (BTreeMap<_, _>, _) = std::mem::take(&mut *m).into_iter().partition(|(_, (run, _))| *run == RUN.get());
        *m = others;
        for (_, (_, mut c)) in own {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// The asks a script left for its end (`at-exit`), oldest first.
static AT_EXIT: std::sync::Mutex<Vec<(RunId, Value)>> = std::sync::Mutex::new(Vec::new());

/// Do the asks the script left for its end, the last one first, whatever
/// they answer: a WebDriver session is deleted this way, so a script that
/// stops on an error leaves no browser behind.
fn at_exit(more: &More) {
    let asks = AT_EXIT.lock().map(|mut a| a.extract_if(.., |(run, _)| *run == RUN.get()).collect::<Vec<_>>()).unwrap_or_default();
    for (_, ask) in asks.iter().rev() {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| perform(ask, more)));
    }
}

// ---- printing: straight to stdout and stderr as the script runs, or
// kept for a test (and both, when recording)

enum Sink {
    Print,
    Capture(String, String),
    Tee(String, String),
}

impl Sink {
    fn taken(self) -> (String, String) {
        match self {
            Sink::Print => (String::new(), String::new()),
            Sink::Capture(o, e) | Sink::Tee(o, e) => (o, e),
        }
    }
}

thread_local! {
    static SINK: std::cell::RefCell<Sink> = const { std::cell::RefCell::new(Sink::Print) };
}

#[derive(Clone, Copy)]
enum Stream {
    Out,
    Err,
}

fn emit(to: Stream, text: &str) {
    SINK.with(|s| {
        let mut s = s.borrow_mut();
        let print = match &mut *s {
            Sink::Print => true,
            Sink::Capture(o, e) => {
                (if matches!(to, Stream::Out) { o } else { e }).push_str(text);
                false
            }
            Sink::Tee(o, e) => {
                (if matches!(to, Stream::Out) { o } else { e }).push_str(text);
                true
            }
        };
        if print {
            match to {
                Stream::Out => {
                    print!("{text}");
                    let _ = std::io::stdout().flush();
                }
                Stream::Err => {
                    let _ = std::io::stdout().flush();
                    eprint!("{text}");
                }
            }
        }
    });
}

fn text_of(a: &[YsValue], sep: &str) -> String {
    let mut s = String::new();
    for (i, x) in a.iter().enumerate() {
        if i > 0 {
            s.push_str(sep);
        }
        gay_ys::value::print(x, false, &mut s);
    }
    s
}

fn say(a: &[YsValue]) -> R<YsValue> {
    emit(Stream::Out, &format!("{}\n", text_of(a, "")));
    Ok(YsValue::Nil)
}

fn println_fn(a: &[YsValue]) -> R<YsValue> {
    emit(Stream::Out, &format!("{}\n", text_of(a, " ")));
    Ok(YsValue::Nil)
}

fn out(a: &[YsValue]) -> R<YsValue> {
    emit(Stream::Out, &text_of(a, ""));
    Ok(YsValue::Nil)
}

fn warn(a: &[YsValue]) -> R<YsValue> {
    emit(Stream::Err, &format!("{}\n", text_of(a, "")));
    Ok(YsValue::Nil)
}

/// Run YS built into the engine as a script, with `args` (as `gay doc`
/// renders its pages with doc/site.ys): its asks are done as `gay script`
/// does them. Gives its exit status, or the error that stopped it.
pub(crate) fn run_embedded(name: &str, src: &str, args: &[String]) -> anyhow::Result<i32> {
    run_builtin(name, src, args, &BTreeMap::new(), &|_, _| None)
}

/// [`run_embedded`] for a command of the binary's own (`gay test --web`):
/// with the environment `env`, and `more` for the asks the caller answers.
pub fn run_builtin(name: &str, src: &str, args: &[String], env: &BTreeMap<String, String>, more: &More) -> anyhow::Result<i32> {
    let cwd = std::env::current_dir().map(|p| p.display().to_string()).unwrap_or_default();
    let start = Start { name, src, files: &[], args, env, cwd: &cwd };
    static RUNS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let outer = RUN.replace(RunId(RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let r = Script::start(&start, install).and_then(|(mut s, step)| drive(&mut s, step, &mut |e, all| if all { perform_all(e, more) } else { perform(e, more) }));
    at_exit(more);
    stop_spawned();
    RUN.set(outer);
    r.map_err(anyhow::Error::msg)
}

/// The engine's yaml/load and yaml/dump, and printing that goes out at once.
fn install(inst: &mut gay_ys_host::Instance) {
    gay_core::yaml_fns::install(inst);
    gay_core::text_fns::install(inst);
    inst.define_native("clojure.core/say", say, 0);
    inst.define_native("clojure.core/println", println_fn, 0);
    inst.define_native("clojure.core/out", out, 0);
    inst.define_native("clojure.core/warn", warn, 0);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No asks of a caller's own.
    fn none(_: &str, _: &Value) -> Option<Result<Value, String>> {
        None
    }

    fn run_src(src: &str, args: &[&str]) -> Result<i32, String> {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let env = BTreeMap::new();
        let start = Start { name: "t.ys", src, files: &[], args: &args, env: &env, cwd: "." };
        Script::start(&start, install).and_then(|(mut s, step)| drive(&mut s, step, &mut |e, all| if all { perform_all(e, &none) } else { perform(e, &none) }))
    }

    /// Bytes are written from base64, and an ask left for the end is done
    /// when the script stops on an error.
    #[test]
    fn bytes_are_written_and_the_end_has_its_asks() {
        let d = std::env::temp_dir().join(format!("gay-script-end-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let src = r#"!ys-0
defn main(dir):
  asks:
    ask: write-bytes("$dir/a.bin" "AAEC/w==")
    ask: at-exit(write-file("$dir/first.txt" "1"))
    ask: at-exit(move-file("$dir/first.txt" "$dir/last.txt"))
    ask: read-file("$dir/none.txt")
"#;
        let root = d.to_str().unwrap();
        let e = run_src(src, &[root]).unwrap_err();
        assert!(e.contains("none.txt"), "{e}");
        assert_eq!(std::fs::read(d.join("a.bin")).unwrap(), [0, 1, 2, 255]);
        assert!(!d.join("first.txt").exists(), "nothing is done before the end");
        // The last one left runs first: the move finds no file, and the write still happens.
        at_exit(&none);
        assert!(d.join("first.txt").exists() && !d.join("last.txt").exists());
        at_exit(&none);
        assert!(perform(&json!({"file": {"op": "write", "path": format!("{root}/b.bin"), "bytes": "not base64!"}}), &none).unwrap_err().contains("base64"));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The webdriver plugin's own test file passes: every function, with
    /// the driver's answers scripted (plugins/webdriver/script/).
    #[test]
    fn the_webdriver_package_drives_a_browser() {
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../../plugins/webdriver/script/drive.ys");
        let src = std::fs::read_to_string(file).unwrap();
        assert_eq!(test_file(file, &src, None), Ok(0));
    }

    #[test]
    fn files_lists_and_exit_status() {
        let d = std::env::temp_dir().join(format!("gay-script-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let src = r#"!ys-0
defn main(dir):
  asks:
    ask: make-dir("$dir/a/b")
    ask: write-file("$dir/a/b/x.yaml" yaml/dump(hash-map("n" 3)))
    text =: ask(read-file("$dir/a/b/x.yaml"))
    data =: yaml/load(text)
    for-asks [w ["x" "y"]]:
      ask: append-file("$dir/log.txt" "$w$(data.n)\n")
    ask: copy-file("$dir/log.txt" "$dir/a/log2.txt")
    names =: ask(list-dir("$dir/a"))
    there =: ask(file-exists?("$dir/nope"))
    xs =: ask-all([sleep(1) sleep(1) random-hex(2)])
    when there: exit(9)
    exit: (count(names) + count(xs)) "done"
"#;
        assert_eq!(run_src(src, &[d.to_str().unwrap()]), Ok(5));
        assert_eq!(std::fs::read_to_string(d.join("a/log2.txt")).unwrap(), "x3\ny3\n");
        let missing = run_src("!ys-0\ndefn main(): ask(read-file('/no/such/file'))\n", &[]);
        assert!(missing.as_ref().is_err_and(|e| e.starts_with("read /no/such/file")), "{missing:?}");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn files_below_a_folder_hashes_and_uploads() {
        let d = std::env::temp_dir().join(format!("gay-script-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("a/b")).unwrap();
        // Not UTF-8, and larger than one read.
        let big: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(d.join("a/b/x.wasm"), &big).unwrap();
        std::fs::write(d.join("a.txt"), "").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&d, d.join("a/loop")).unwrap();
        let root = d.to_str().unwrap();
        assert_eq!(list_files(root).unwrap(), json!([{"path": "a.txt", "size": 0}, {"path": "a/b/x.wasm", "size": 300_000}]));
        let sum = gay_server_core::crypto::perform(&json!({"hash": {"text": ""}}), 0).unwrap();
        assert_eq!(hash_file(&format!("{root}/a.txt")).unwrap()["sha256"], sum);
        assert_eq!(hash_file(&format!("{root}/a/b/x.wasm")).unwrap()["size"], 300_000);
        assert_eq!(hash_file(root).unwrap_err(), format!("hash-file {root}: it is a folder, not a file"));
        #[cfg(unix)]
        {
            assert!(hash_file("/dev/zero").unwrap_err().ends_with("not a file"));
            std::os::unix::fs::symlink(d.join("gone"), d.join("a/dangling")).unwrap();
            assert!(list_files(root).unwrap_err().contains("a/dangling: "));
            std::fs::remove_file(d.join("a/dangling")).unwrap();
        }
        // More than run at once, answered in order.
        let many: Vec<Value> = (0..100).map(|i| json!({"file": {"op": "exists", "path": if i % 3 == 0 { root } else { "/no/such" }}})).collect();
        let want: Vec<Value> = (0..100).map(|i| json!(i % 3 == 0)).collect();
        assert_eq!(perform_all(&json!(many), &none).unwrap(), json!(want));

        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/k?X-Amz-Signature=1", l.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let mut got = Vec::new();
            for reply in ["200 OK\r\ncontent-length: 0\r\n\r\n", "412 Precondition Failed\r\ncontent-length: 7\r\n\r\n<Error>"] {
                let (mut s, _) = l.accept().unwrap();
                let (mut all, mut buf) = (Vec::new(), [0u8; 65536]);
                loop {
                    let n = s.read(&mut buf).unwrap();
                    all.extend_from_slice(&buf[..n]);
                    let Some(end) = all.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
                    let head = String::from_utf8_lossy(&all[..end]).to_ascii_lowercase();
                    let len: usize = head.lines().find_map(|l| l.strip_prefix("content-length: ")).expect("a content-length").parse().unwrap();
                    if all.len() >= end + 4 + len {
                        got.push((head, all[end + 4..].to_vec()));
                        break;
                    }
                }
                s.write_all(format!("HTTP/1.1 {reply}").as_bytes()).unwrap();
            }
            got
        });
        let put = |path: &str, headers: Value| perform(&json!({"upload": {"path": format!("{root}/{path}"), "url": url, "headers": headers}}), &none);
        let a = put("a/b/x.wasm", json!({"Content-Type": "application/x-own", "if-none-match": "*"})).unwrap();
        assert_eq!((a["ok"].as_bool(), a["status"].as_u64()), (Some(true), Some(200)), "{a}");
        let a = put("a.txt", Value::Null).unwrap();
        assert_eq!((a["ok"].as_bool(), a["status"].as_u64(), a["text"].as_str()), (Some(false), Some(412), Some("<Error>")), "{a}");
        let got = server.join().unwrap();
        assert!(got[0].0.starts_with("put /k?x-amz-signature=1 "), "{}", got[0].0);
        assert!(got[0].0.contains("content-type: application/x-own") && got[0].0.contains("if-none-match: *"), "{}", got[0].0);
        assert_eq!(got[0].0.matches("content-type").count(), 1);
        assert!(got[0].1 == big, "the bytes arrive as they are");
        assert!(got[1].0.contains("content-type: text/plain") && got[1].1.is_empty(), "{}", got[1].0);

        assert!(put("nope", Value::Null).unwrap_err().contains("nope: "));
        let bad = |b: Value| perform(&json!({"upload": b}), &none).unwrap()["error"].as_str().unwrap().to_string();
        let file = format!("{root}/a.txt");
        assert!(bad(json!({"path": file, "url": "ftp://h/"})).contains("only http and https"));
        assert!(bad(json!({"path": file, "url": url, "timeout": 0})).contains("timeout wants"));
        assert!(bad(json!({"path": file, "url": url, "headers": {"content-type": 3}})).contains("bad header"));
        assert!(bad(json!({"path": file, "url": url, "headers": {"x": {"secret": "s"}}})).contains("no stored secrets"));

        // A server that refuses a big file before reading it is heard.
        std::fs::write(d.join("big.html"), vec![b'x'; 40 << 20]).unwrap();
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/k", l.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = s.read(&mut buf).unwrap();
            s.write_all(b"HTTP/1.1 413 Too Large\r\ncontent-length: 3\r\n\r\nbig").unwrap();
            String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase()
        });
        let a = perform(&json!({"upload": {"path": format!("{root}/big.html"), "url": url}}), &none).unwrap();
        assert_eq!((a["status"].as_u64(), a["text"].as_str()), (Some(413), Some("big")), "{a}");
        let head = server.join().unwrap();
        // One that hangs up part of the way through is explained.
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/k", l.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let _ = s.read(&mut [0u8; 4096]).unwrap();
            s.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").unwrap();
            let _ = s.read(&mut [0u8; 4096]).unwrap();
        });
        let a = perform(&json!({"upload": {"path": format!("{root}/big.html"), "url": url}}), &none).unwrap();
        assert!(a["error"].as_str().unwrap().starts_with("upload-file: the server closed the connection"), "{a}");
        server.join().unwrap();
        assert!(head.contains("content-type: text/html; charset=utf-8") && head.contains("expect: 100-continue"), "{head}");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// What a fetch sends and answers beyond a server app's: HEAD, OPTIONS,
    /// text, a file, a cookie, the answer's headers, its bytes in a file.
    #[test]
    fn a_fetch_sends_and_keeps_what_a_tool_needs() {
        let d = std::env::temp_dir().join(format!("gay-script-fetch-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let path = |n: &str| d.join(n).display().to_string();
        std::fs::write(d.join("a.png"), [0x89, 0, 0xff]).unwrap();
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/k", l.local_addr().unwrap());
        let replies: [&[u8]; 6] = [
            b"200 OK\r\ncontent-length: 9000000\r\nETag: \"v1\"\r\n\r\n",
            b"204 No Content\r\nset-cookie: a=1\r\nset-cookie: b=2; Path=/\r\n\r\n",
            b"303 See Other\r\nlocation: /next\r\ncontent-length: 0\r\n\r\n",
            b"201 Created\r\ncontent-length: 2\r\n\r\n[]",
            b"200 OK\r\ncontent-length: 4\r\n\r\n\x89\x00\xff\n",
            b"404 Not Found\r\ncontent-length: 2\r\n\r\nno",
        ];
        let server = std::thread::spawn(move || {
            replies.map(|reply| {
                let (mut s, _) = l.accept().unwrap();
                let (mut all, mut buf) = (Vec::new(), [0u8; 4096]);
                loop {
                    let n = s.read(&mut buf).unwrap();
                    all.extend_from_slice(&buf[..n]);
                    let Some(end) = all.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
                    let head = String::from_utf8_lossy(&all[..end]).to_ascii_lowercase();
                    let len: usize = head.lines().find_map(|l| l.strip_prefix("content-length: ")).map_or(0, |n| n.parse().unwrap());
                    if all.len() >= end + 4 + len {
                        s.write_all(&[b"HTTP/1.1 ", reply].concat()).unwrap();
                        break (head, all[end + 4..].to_vec());
                    }
                }
            })
        });
        let ask = |mut e: Value| {
            e["url"] = json!(url);
            perform(&json!({"fetch": e}), &none).unwrap()
        };
        let head = ask(json!({"http": "head"}));
        assert_eq!((&head["ok"], &head["headers"]["etag"], &head["text"]), (&json!(true), &json!("\"v1\""), &json!("")), "{head}");
        let options = ask(json!({"http": "options", "headers": {"origin": "https://a.example"}}));
        assert_eq!((&options["status"], &options["headers"]["set-cookie"]), (&json!(204), &json!(["a=1", "b=2; Path=/"])), "{options}");
        let text = ask(json!({"http": "post", "text": "{ \"a\": 1.50 }", "type": "application/json", "headers": {"Cookie": "sid=1"}}));
        assert_eq!((&text["status"], &text["headers"]["location"]), (&json!(303), &json!("/next")), "{text}");
        let file = ask(json!({"http": "post", "file": path("a.png")}));
        assert_eq!((&file["status"], &file["body"]), (&json!(201), &json!([])), "{file}");
        let kept = ask(json!({"http": "get", "as": "file", "to": path("b.bin")}));
        assert_eq!((&kept["ok"], &kept["size"], &kept["headers"]["content-length"]), (&json!(true), &json!(4), &json!("4")), "{kept}");
        assert_eq!(std::fs::read(d.join("b.bin")).unwrap(), [0x89, 0, 0xff, b'\n']);
        let gone = ask(json!({"http": "get", "as": "file", "to": path("c.bin")}));
        assert_eq!((&gone["ok"], &gone["status"], &gone["text"]), (&json!(false), &json!(404), &json!("no")), "{gone}");
        let got = server.join().unwrap();
        assert!(got[0].0.starts_with("head /k ") && got[1].0.starts_with("options /k ") && got[1].0.contains("origin: https://a.example"), "{got:?}");
        assert!(got[2].0.contains("content-type: application/json") && got[2].0.contains("cookie: sid=1"), "{}", got[2].0);
        assert_eq!(got[2].1, b"{ \"a\": 1.50 }");
        assert!(got[3].0.contains("content-type: image/png"), "{}", got[3].0);
        assert_eq!(got[3].1, [0x89, 0, 0xff]);

        let bad = |e: Value| ask(e)["error"].as_str().unwrap().to_string();
        assert!(bad(json!({"http": "get", "text": "x"})).contains("a get has no body"));
        assert!(bad(json!({"http": "head", "body": 1})).contains("a head has no body"));
        assert!(bad(json!({"http": "post", "text": "x", "body": 1})).contains("one of body, text, form"));
        assert!(bad(json!({"http": "post", "body": 1, "type": "text/plain"})).contains("goes with"));
        assert!(bad(json!({"http": "get", "as": "image", "name": "x"})).contains("\"as\" \"file\""));
        assert!(bad(json!({"http": "trace"})).contains("unknown method"));
        assert!(perform(&json!({"fetch": {"http": "post", "url": url, "file": path("nope")}}), &none).unwrap_err().contains("nope: "));
        let now = perform(&json!({"now": "ms"}), &none).unwrap().as_u64().unwrap();
        assert!(now > 1_700_000_000_000, "{now}");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn programs_run_capture_fail_and_spawn() {
        let src = r#"!ys-0
defn main():
  asks:
    a =: ask(sh("printf hi; echo oops >&2; exit 3" {"capture" true "check" false}))
    b =: ask(run(["cat"] {"stdin" "fed" "capture" true}))
    c =: ask(sh('echo $GREETING' {"env" {"GREETING" "yo"} "capture" true}))
    p =: ask(spawn(["sleep" "30"]))
    ask: kill(p)
    q =: ask(spawn(["sh" "-c" "exit 4"]))
    r =: ask(wait-for(q))
    exit: (a.status + r.status) str(a.out a.err b.out c.out)
"#;
        let mut got = None;
        let code = run_src_with(src, &mut |e, all| {
            let a = if all { perform_all(e, &none) } else { perform(e, &none) };
            if e.get("run").is_some() {
                got = Some(a.clone());
            }
            a
        });
        assert_eq!(code, Ok(7), "{got:?}");
        let bad = run_src("!ys-0\ndefn main(): ask(run(['sh' '-c' 'exit 2']))\n", &[]);
        assert_eq!(bad, Err("run sh -c exit 2: exit status 2".to_string()));
        let missing = run_src("!ys-0\ndefn main(): ask(run('no-such-program-gay'))\n", &[]);
        assert!(missing.as_ref().is_err_and(|e| e.starts_with("run no-such-program-gay: ")), "{missing:?}");
    }

    fn run_src_with(src: &str, ask: &mut dyn FnMut(&Value, bool) -> Result<Value, String>) -> Result<i32, String> {
        let env = BTreeMap::new();
        let start = Start { name: "t.ys", src, files: &[], args: &[], env: &env, cwd: "." };
        Script::start(&start, install).and_then(|(mut s, step)| drive(&mut s, step, ask))
    }

    #[test]
    fn a_test_file_passes_and_a_wrong_one_says_why() {
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../..", "/crates/gay-server-core/tests/scripts/count.ys");
        let src = std::fs::read_to_string(file).unwrap();
        assert_eq!(test_file(file, &src, None), Ok(0));
        let t = |answers: serde_json::Value, exit: i32| {
            let v = json!([{"name": "x", "args": ["d"], "answers": answers, "exit": exit}]);
            let mut ts = gay_server_core::script::check_tests("t", &v).unwrap();
            run_test(file, &src, &ts.remove(0))
        };
        assert_eq!(t(json!([{"answer": []}]), 1), Ok(()));
        assert_eq!(t(json!([{"answer": []}]), 0).unwrap_err().lines().next(), Some("exit status 1, the test wants 0"));
        assert!(t(json!([{"ask": {"file": {"op": "read"}}, "answer": []}]), 1).unwrap_err().starts_with("ask 1 is {\"file\""));
        assert!(t(json!([]), 1).unwrap_err().starts_with("ask 1 has no answer"));
        assert!(t(json!([{"answer": []}, {"answer": 1}]), 1).unwrap_err().starts_with("1 answer(s) left over"));
    }
}
