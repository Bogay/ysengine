//! Running an app in production: `gay-server db backup` and `db restore`,
//! and `run --log json`.

use gay_server::server::{start, Options, Running};
use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[global_allocator]
static GLOBAL: gay_ys::mem::Counting<std::alloc::System> = gay_ys::mem::Counting(std::alloc::System);

const MAIN: &str = r#"routes =::
- [POST, /add/:n, add]
- [GET, /count, count]
- [GET, /hi, hi]
- [GET, /boom, boom]
- [GET, /chunks, chunks]

defn add(req):
  ask sql("INSERT INTO notes (n) VALUES (?)" req.params.n): \(json(201 %))
defn count(req):
  ask sql("SELECT count(*) AS n FROM notes"): count-of
defn count-of(r): json(get(first(get(r "rows")) "n"))
defn hi(req):
  say: str("hello " get(req.query "who" "you"))
  ask sleep(1): \(text("hi\n"))
defn boom(req):
  say: "about to fail"
  die: "nope"
defn chunks(req):
  stream 200 hash-map("content-type" "text/plain"): \(part(0))
defn part(n):
  say: "part $n"
  if n < 2:
    chunk(str(n "\n") \(part(inc(n))))
    chunk("end\n")
"#;

fn app(name: &str) -> PathBuf {
    let dir = gay_test_tmp::dir().join(format!("gay-server-ops-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("migrations")).unwrap();
    std::fs::write(dir.join("main.ys"), format!("!ys-0\n{MAIN}")).unwrap();
    std::fs::write(dir.join("migrations/001.sql"), "CREATE TABLE notes (n INTEGER);").unwrap();
    dir
}

fn serve(dir: &Path) -> Running {
    start(dir, Options { port: Some(0), isolates: Some(2), quiet: true, ..Options::default() }).unwrap()
}

#[allow(clippy::disallowed_methods, reason = "the server's own replies, in a test")]
fn parse(s: &str) -> Value {
    serde_json::from_str(s).unwrap_or_else(|e| panic!("{e}: {s}"))
}

fn post(r: &Running, path: &str) {
    ureq::post(format!("http://{}{path}", r.addr)).send_empty().unwrap();
}

fn count(r: &Running) -> i64 {
    let mut res = ureq::get(format!("http://{}/count", r.addr)).call().unwrap();
    let body = res.body_mut().read_to_string().unwrap();
    parse(&body).as_i64().unwrap_or_else(|| panic!("{body}"))
}

/// A restore once the server dropped here has let go of the file (its
/// worker threads end a moment after the drop; a stopped process at once).
fn restore_after_stop(args: &[&str]) -> (bool, String) {
    for _ in 0..50 {
        let r = cli(args);
        if !r.1.contains("stop the server") {
            return r;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    cli(args)
}

fn cli(args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_gay-server")).args(args).output().unwrap();
    (out.status.success(), String::from_utf8_lossy(&out.stderr).into_owned())
}

#[test]
fn backup_and_restore() {
    let dir = app("db");
    let s = dir.to_str().unwrap();
    let copy = dir.join("copy.sqlite");
    let r = serve(&dir);
    for n in 0..5 {
        post(&r, &format!("/add/{n}"));
    }
    // A backup while the server runs (and writes: its WAL isn't folded in yet).
    let (ok, err) = cli(&["db", "backup", s, copy.to_str().unwrap()]);
    assert!(ok, "{err}");
    post(&r, "/add/5");
    assert_eq!(count(&r), 6);
    // Restoring under a running server is refused, and changes nothing.
    let (ok, err) = cli(&["db", "restore", s, copy.to_str().unwrap()]);
    assert!(!ok && err.contains("stop the server"), "{err}");
    assert_eq!(count(&r), 6);
    drop(r);
    let (ok, err) = restore_after_stop(&["db", "restore", s, copy.to_str().unwrap()]);
    assert!(ok, "{err}");
    assert!(dir.join(".data/app.sqlite.old").is_file());
    let r = serve(&dir);
    assert_eq!(count(&r), 5, "the backup's rows, not the 6th");
    drop(r);
    // The database it replaced is a whole one (its WAL folded in).
    let (ok, err) = restore_after_stop(&["db", "restore", s, dir.join(".data/app.sqlite.old").to_str().unwrap()]);
    assert!(ok, "{err}");
    let r = serve(&dir);
    assert_eq!(count(&r), 6);
    drop(r);
    // A backup over an old one replaces it.
    let (ok, err) = cli(&["db", "backup", s, copy.to_str().unwrap()]);
    assert!(ok, "{err}");
    assert!(!dir.join("copy.sqlite.part").exists());
    // --db names the file instead of app.yaml's.
    let other = dir.join("other.sqlite");
    let (ok, err) = cli(&["db", "restore", s, copy.to_str().unwrap(), "--db", other.to_str().unwrap()]);
    assert!(ok, "{err}");
    let r = start(&dir, Options { port: Some(0), quiet: true, db: Some(other), ..Options::default() }).unwrap();
    assert_eq!(count(&r), 6);
}

/// With GAY_SERVER_DATA, the database is there and not in the app's folder, for every command.
#[test]
fn data_outside_the_app() {
    let dir = app("data-dir");
    let s = dir.to_str().unwrap();
    let data = dir.with_extension("data");
    let _ = std::fs::remove_dir_all(&data);
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_gay-server")).args(args).env("GAY_SERVER_DATA", &data).output().unwrap();
        (out.status.success(), String::from_utf8_lossy(&out.stderr).into_owned())
    };
    // The export asks the app for its page, which opens the database.
    let out = dir.with_extension("site");
    let (_, err) = run(&["export", s, "--out", out.to_str().unwrap()]);
    assert!(data.join(".data/app.sqlite").is_file(), "{err}");
    assert!(!dir.join(".data").exists());
    let copy = data.join("copy.sqlite");
    let (ok, err) = run(&["db", "backup", s, copy.to_str().unwrap()]);
    assert!(ok, "{err}");
    let (_, err) = run(&["jobs", s]);
    assert!(!err.contains("no such database"), "{err}");
    // Without it, the app's folder has none.
    let (ok, err) = cli(&["db", "backup", s, copy.to_str().unwrap()]);
    assert!(!ok && err.contains("no such database"), "{err}");
    for d in [dir, data, out] {
        let _ = std::fs::remove_dir_all(d);
    }
}

#[test]
fn restore_checks_the_copy() {
    let dir = app("bad");
    let s = dir.to_str().unwrap();
    std::fs::write(dir.join("junk.sqlite"), b"not a database, just some bytes, long enough to look at".repeat(100)).unwrap();
    let (ok, err) = cli(&["db", "restore", s, dir.join("junk.sqlite").to_str().unwrap()]);
    assert!(!ok && err.contains("junk.sqlite"), "{err}");
    let (ok, err) = cli(&["db", "restore", s, dir.join("missing.sqlite").to_str().unwrap()]);
    assert!(!ok, "{err}");
    let (ok, err) = cli(&["db", "backup", s, dir.join("out.sqlite").to_str().unwrap()]);
    assert!(!ok && err.contains("no such database"), "{err}");
    assert!(!dir.join(".data/app.sqlite").exists(), "nothing made");
    let (ok, err) = cli(&["db", "copy", s, "x"]);
    assert!(!ok && err.contains("backup or restore"), "{err}");
}

/// Stops the server when the test ends, failed or not.
struct Kill(std::process::Child);

impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn json_log() {
    let dir = app("log");
    let mut child = Command::new(env!("CARGO_BIN_EXE_gay-server"))
        .args(["run", dir.to_str().unwrap(), "--port", "0", "--log", "json"])
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let _child = Kill(child);
    let mut next = || parse(&lines.next().unwrap().unwrap());
    // The server's own messages are JSON too: the migration, then where it listens.
    let mut first = next();
    while !first["msg"].as_str().unwrap().contains(" on http://") {
        first = next();
    }
    let addr = first["msg"].as_str().unwrap().rsplit("http://").next().unwrap().to_string();
    let get = |path: &str| {
        let _ = ureq::get(format!("http://{addr}{path}")).config().http_status_as_error(false).build().call().unwrap().body_mut().read_to_vec();
    };
    get("/hi?who=ann&token=secret");
    let l = next();
    assert_eq!((l["method"].as_str(), l["path"].as_str(), l["status"].as_u64()), (Some("GET"), Some("/hi"), Some(200)), "{l}");
    assert_eq!((l["asks"].as_u64(), l["bytes"].as_u64()), (Some(1), Some(3)), "{l}");
    assert_eq!(l["log"], serde_json::json!(["hello ann"]));
    assert!(l["ms"].as_f64().unwrap() >= 1.0, "{l}");
    let (time, id) = (l["time"].as_str().unwrap(), l["id"].as_str().unwrap());
    assert!(time.len() == 24 && time.ends_with('Z') && time.as_bytes()[10] == b'T', "{time}");
    assert!(!id.is_empty());
    get("/boom");
    let l = next();
    assert_eq!(l["status"].as_u64(), Some(500), "{l}");
    let log = l["log"].as_array().unwrap();
    assert_eq!(log[0], "about to fail");
    assert!(log[1].as_str().unwrap().starts_with("error: ") && log[1].as_str().unwrap().contains("nope"), "{l}");
    get("/nowhere");
    let l = next();
    assert_eq!((l["status"].as_u64(), l["asks"].as_u64(), l["log"].as_array().map(Vec::len)), (Some(404), Some(0), Some(0)), "{l}");
    assert_ne!(l["id"].as_str(), Some(id), "each request its own id");
    // A streamed reply: its line when the head goes (no bytes), then its
    // parts' lines on their own, with its id.
    // (The first part may be pulled before the request line is written.)
    get("/chunks");
    let all: Vec<Value> = std::iter::from_fn(|| Some(next())).take(4).collect();
    let l = all.iter().find(|l| l.get("status").is_some()).unwrap();
    assert_eq!((l["status"].as_u64(), l.get("bytes"), &l["log"]), (Some(200), None, &serde_json::json!([])), "{l}");
    let mut parts = Vec::new();
    for p in all.iter().filter(|p| p.get("status").is_none()) {
        assert_eq!(p["id"], l["id"], "{p}");
        parts.extend(p["log"].as_array().unwrap().iter().cloned());
    }
    assert_eq!(parts, ["part 0", "part 1", "part 2"].map(Value::from).to_vec());
}
