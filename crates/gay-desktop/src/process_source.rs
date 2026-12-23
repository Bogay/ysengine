//! Process sources (#490): a source that is a program in a plugin's folder,
//! in any language, answering JSON lines on stdin and stdout. A released
//! engine runs one with nothing to compile.
//!
//! ```yaml
//! # plugins/tail/plugin.yaml
//! kind: source
//! run: [python3, tail.py]       # or {linux: bin/tail, macos: ..., windows: bin/tail.exe}
//! ops:
//!   lines: {kind: call, args: "{file n}", doc: "the last n lines of a file"}
//!   follow: {kind: stream, args: "{file}", doc: "each line added to a file"}
//! ```
//!
//! One JSON object per line each way:
//!
//! ```text
//! engine -> {"n":1,"call":"lines","args":{"file":"log.txt","n":5}}
//! source <- {"n":1,"ok":true,"value":["a","b"]}      or {"n":1,"ok":false,"error":"..."}
//! engine -> {"n":2,"open":"follow","id":"f","args":{"file":"log.txt"}}
//! source <- {"id":"f","event":"c"}                    (any number, any time)
//! source <- {"id":"f","error":"file gone"}            (the stream ends)
//! engine -> {"close":"f"}
//! ```
//!
//! - It starts the first time the game uses the source, in the plugin's
//!   folder, with an environment of `PATH`, `HOME`, `LANG` and
//!   `GAY_GAME_DIR` (the game's folder) only, and stops when the game ends
//!   (its stdin closes; one still running a second later is killed).
//! - What it writes on stderr goes to the engine's log, as `[source NAME] ...`.
//! - When it exits, its calls and streams fail; the next call starts it
//!   again, at most [`MAX_STARTS`] times a minute.
//! - A call waits at most [`CALL_TIMEOUT`] for its answer.
//! - Only programs in the game's own `plugins/` run, and `run:` names a
//!   program on PATH or one inside the plugin's folder (crates/gay-formats/src/plugin_manifest.rs
//!   `source_of`). Sandboxing is future work.

use crate::load::{load, SourceLine};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use gay_ys_host::plugins::source::{Events, Json, SourceBackend};

/// The most times a minute a source's program is started.
pub const MAX_STARTS: usize = 3;
/// How long a call waits for its answer.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(30);

/// A process source as the game's plugins declare it.
#[derive(Debug, Clone, PartialEq)]
pub struct Spec {
    pub name: String,
    /// The plugin's folder: where the program runs.
    pub dir: PathBuf,
    /// The game's folder (`GAY_GAME_DIR`).
    pub game: PathBuf,
    /// The program and its arguments (None: none for this platform).
    pub run: Option<Vec<String>>,
}

/// The process sources among the game's plugins: those of `plugins` (the
/// game's own `plugins/<name>/`) whose manifest (in `manifests`, (name,
/// text)) says `kind: source`.
pub fn specs(game: &std::path::Path, plugins: &[String], manifests: &[(String, String)]) -> HashMap<String, Spec> {
    let mut out = HashMap::new();
    // Absolute: the program runs in its own folder.
    let game = &std::fs::canonicalize(game).unwrap_or_else(|_| game.to_path_buf());
    for (name, text) in manifests {
        if !plugins.contains(name) {
            continue;
        }
        let dir = game.join("plugins").join(name);
        if !dir.join(crate::plugin_manifest::FILE).is_file() {
            continue; // a built-in plugin's manifest
        }
        let Ok(Value::Object(m)) = crate::plugin_manifest::parse(name, text) else { continue };
        if m.get("kind").and_then(Value::as_str) != Some(crate::plugin_manifest::SOURCE) {
            continue;
        }
        let file = format!("plugins/{name}/{}", crate::plugin_manifest::FILE);
        let Ok(s) = crate::plugin_manifest::source_of(&file, &m) else { continue };
        out.insert(name.clone(), Spec { name: name.clone(), dir, game: game.to_path_buf(), run: s.run });
    }
    out
}

/// A running program.
struct Running {
    child: Child,
    stdin: ChildStdin,
    /// Call answers by number; closed when its stdout closes.
    answers: Receiver<(u64, Result<Json, String>)>,
}

/// A source answered by a program ([`SourceBackend`]).
pub struct ProcessSource {
    spec: Spec,
    proc: Option<Running>,
    n: u64,
    starts: VecDeque<Instant>,
    /// Its open streams, shared with the thread that reads its stdout.
    streams: Arc<Mutex<HashMap<String, Events>>>,
}

impl ProcessSource {
    pub fn new(spec: Spec) -> ProcessSource {
        ProcessSource { spec, proc: None, n: 0, starts: VecDeque::new(), streams: Default::default() }
    }

    /// Is the program running? (Notices one that exited.)
    fn alive(&mut self) -> bool {
        if let Some(p) = &mut self.proc
            && !matches!(p.child.try_wait(), Ok(None))
        {
            self.proc = None;
        }
        self.proc.is_some()
    }

    /// Start the program unless it runs.
    fn start(&mut self) -> Result<(), String> {
        if self.alive() {
            return Ok(());
        }
        let name = &self.spec.name;
        let Some(run) = &self.spec.run else {
            return Err(format!("source {name} has no program for {} in its run:", std::env::consts::OS));
        };
        let now = Instant::now();
        while self.starts.front().is_some_and(|t| now.duration_since(*t) > Duration::from_secs(60)) {
            self.starts.pop_front();
        }
        if self.starts.len() >= MAX_STARTS {
            return Err(format!("source {name} stopped {MAX_STARTS} times in a minute; it starts again after a while"));
        }
        self.starts.push_back(now);
        let prog = &run[0];
        // A program in the folder (bin/tail, tail.py), else one on PATH.
        let local = self.spec.dir.join(prog);
        let in_folder = prog.contains(['/', '\\']) || local.is_file();
        let path = if in_folder { local } else { PathBuf::from(prog) };
        // One in the folder stays there after symlinks are followed too.
        if in_folder {
            let real = std::fs::canonicalize(&path).map_err(|e| format!("source {name}: starting {}: {e}", run.join(" ")))?;
            let dir = std::fs::canonicalize(&self.spec.dir).unwrap_or_else(|_| self.spec.dir.clone());
            if !real.starts_with(&dir) {
                return Err(format!("source {name}: {prog} leads outside plugins/{name} (to {}); run: names a program in the folder or on PATH", real.display()));
            }
        }
        let mut cmd = Command::new(&path);
        cmd.args(&run[1..]).current_dir(&self.spec.dir).env_clear();
        let mut keep = vec!["PATH", "HOME", "LANG"];
        if cfg!(windows) {
            keep.extend(["SYSTEMROOT", "USERPROFILE", "TEMP", "TMP", "PATHEXT"]);
        }
        for k in keep {
            if let Some(v) = std::env::var_os(k) {
                cmd.env(k, v);
            }
        }
        cmd.env("GAY_GAME_DIR", &self.spec.game);
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| format!("source {name}: starting {}: {e}", run.join(" ")))?;
        eprintln!("[source] {name}: running {} in plugins/{name}", run.join(" "));
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let stderr = child.stderr.take().ok_or("no stderr")?;
        let (tx, answers) = channel();
        let streams = self.streams.clone();
        let who = name.clone();
        std::thread::Builder::new()
            .name(format!("source {name} out"))
            .spawn(move || {
                let mut out = BufReader::new(stdout);
                loop {
                    let mut bytes = Vec::new();
                    match (&mut out).take(crate::load::MAX_SOURCE_LINE as u64 + 1).read_until(b'\n', &mut bytes) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {}
                    }
                    if !bytes.ends_with(b"\n") && bytes.len() > crate::load::MAX_SOURCE_LINE {
                        gay_formats::note!("[source {who}] a line longer than {} KB: the program is stopped", crate::load::MAX_SOURCE_LINE >> 10);
                        break;
                    }
                    let Ok(line) = String::from_utf8(bytes) else {
                        gay_formats::note!("[source {who}] a line that isn't UTF-8: skipped");
                        continue;
                    };
                    if line.trim().is_empty() {
                        continue;
                    }
                    let m = match load::<SourceLine>(&line) {
                        Ok(SourceLine(m)) => m,
                        Err(e) => {
                            eprintln!("[source {who}] {e}: {}", line.trim_end().chars().take(120).collect::<String>());
                            continue;
                        }
                    };
                    if let Some(n) = m.get("n").and_then(Value::as_u64) {
                        let r = if m.get("ok").and_then(Value::as_bool) == Some(false) || m.get("error").is_some() {
                            Err(m.get("error").map(|e| e.as_str().map_or_else(|| e.to_string(), str::to_string)).unwrap_or_else(|| "failed".into()))
                        } else {
                            Ok(m.get("value").cloned().unwrap_or(Value::Null))
                        };
                        if tx.send((n, r)).is_err() {
                            break;
                        }
                    } else if let Some(id) = m.get("id").map(|i| i.as_str().map_or_else(|| i.to_string(), str::to_string)) {
                        let mut s = streams.lock().unwrap_or_else(|e| e.into_inner());
                        if let Some(e) = m.get("error") {
                            if let Some(out) = s.remove(&id) {
                                out.fail(e.as_str().map_or_else(|| e.to_string(), str::to_string));
                            }
                        } else if let (Some(out), Some(ev)) = (s.get(&id), m.get("event")) {
                            out.emit(ev.clone());
                        }
                    } else {
                        eprintln!("[source {who}] a line with neither n nor id: {}", line.trim_end().chars().take(120).collect::<String>());
                    }
                }
                // It exited (or closed its stdout): its streams end.
                for (_, out) in streams.lock().unwrap_or_else(|e| e.into_inner()).drain() {
                    out.fail(format!("source {who} stopped"));
                }
            })
            .map_err(|e| e.to_string())?;
        let who = name.clone();
        let _ = std::thread::Builder::new().name(format!("source {name} err")).spawn(move || {
            for line in BufReader::new(stderr).lines() {
                let Ok(line) = line else { break };
                eprintln!("[source {who}] {line}");
            }
        });
        self.proc = Some(Running { child, stdin, answers });
        Ok(())
    }

    /// Write one line to the program.
    fn send(&mut self, v: Value) -> Result<(), String> {
        let name = self.spec.name.clone();
        let p = self.proc.as_mut().ok_or_else(|| format!("source {name} is not running"))?;
        writeln!(p.stdin, "{v}").and_then(|_| p.stdin.flush()).map_err(|e| {
            self.stop();
            format!("source {name} stopped: {e}")
        })
    }

    /// Stop the program: closing its stdin asks it to; one still running a
    /// second later is killed, off this thread.
    fn stop(&mut self) {
        if let Some(Running { mut child, stdin, .. }) = self.proc.take() {
            drop(stdin);
            std::thread::spawn(move || {
                for _ in 0..100 {
                    if matches!(child.try_wait(), Ok(Some(_))) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                let _ = child.kill();
                let _ = child.wait();
            });
        }
    }
}

impl SourceBackend for ProcessSource {
    fn call(&mut self, op: &str, args: &Json) -> Result<Json, String> {
        self.start()?;
        self.n += 1;
        let n = self.n;
        self.send(json!({"n": n, "call": op, "args": args}))?;
        let name = self.spec.name.clone();
        let deadline = Instant::now() + CALL_TIMEOUT;
        loop {
            let p = self.proc.as_mut().ok_or_else(|| format!("source {name} stopped"))?;
            match p.answers.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok((m, r)) if m == n => return r,
                Ok(_) => continue, // a late answer to a call that timed out
                Err(RecvTimeoutError::Timeout) => return Err(format!("source {name} didn't answer {op} in {} s", CALL_TIMEOUT.as_secs())),
                Err(RecvTimeoutError::Disconnected) => {
                    // Its stdout closed (or a line was too long): it may still run.
                    self.stop();
                    return Err(format!("source {name} stopped before answering {op}"));
                }
            }
        }
    }

    fn open(&mut self, id: &str, op: &str, args: &Json, out: Events) -> Result<(), String> {
        self.start()?;
        self.n += 1;
        self.streams.lock().unwrap_or_else(|e| e.into_inner()).insert(id.to_string(), out);
        let sent = self.send(json!({"n": self.n, "open": op, "id": id, "args": args}));
        if sent.is_err() {
            self.streams.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
        }
        sent
    }

    fn close(&mut self, id: &str) {
        if self.streams.lock().unwrap_or_else(|e| e.into_inner()).remove(id).is_some() && self.alive() {
            let _ = self.send(json!({"close": id}));
        }
    }
}

impl Drop for ProcessSource {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gay_ys_host::plugins::source::{Emit, Event};

    /// A source in Python: `echo` answers its args, `fail` fails, `die`
    /// exits; the stream `count` sends 1..n then fails "done".
    const PY: &str = r#"
import json, sys
for line in sys.stdin:
    m = json.loads(line)
    if "call" in m:
        if m["call"] == "echo":
            print(json.dumps({"n": m["n"], "ok": True, "value": m["args"]}), flush=True)
        elif m["call"] == "env":
            import os
            print(json.dumps({"n": m["n"], "ok": True, "value": sorted(os.environ)}), flush=True)
        elif m["call"] == "die":
            sys.exit(3)
        elif m["call"] == "bytes":
            sys.stdout.buffer.write(b"\xff\xfe not utf-8\n")
            print(json.dumps({"n": m["n"], "ok": True, "value": 2}), flush=True)
        elif m["call"] == "huge":
            sys.stdout.write("x" * (1 << 21))
            sys.stdout.flush()
            sys.stdin.readline()  # still running: the engine stops it
        elif m["call"] == "noise":
            print("not json", flush=True)
            print(json.dumps({"n": m["n"], "ok": True, "value": 1}), flush=True)
        else:
            print(json.dumps({"n": m["n"], "ok": False, "error": "no " + m["call"]}), flush=True)
    elif "open" in m:
        for i in range(1, m["args"]["n"] + 1):
            print(json.dumps({"id": m["id"], "event": i}), flush=True)
        print(json.dumps({"id": m["id"], "error": "done"}), flush=True)
"#;

    fn python() -> bool {
        Command::new("python3").arg("--version").output().is_ok()
    }

    fn source(tag: &str) -> ProcessSource {
        let dir = std::env::temp_dir().join(format!("gay-procsrc-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("t.py"), PY).unwrap();
        ProcessSource::new(Spec { name: "t".into(), dir: dir.clone(), game: dir, run: Some(vec!["python3".into(), "t.py".into()]) })
    }

    #[test]
    fn calls_and_restarts() {
        if !python() {
            gay_test_skip::skip("python3", "no python3");
            return;
        }
        let mut s = source("calls");
        assert_eq!(s.call("echo", &json!({"x": 1})), Ok(json!({"x": 1})));
        assert_eq!(s.call("nope", &Value::Null), Err("no nope".into()));
        assert_eq!(s.call("noise", &Value::Null), Ok(json!(1)), "a bad line is logged and skipped");
        assert_eq!(s.call("bytes", &Value::Null), Ok(json!(2)), "so is one that isn't UTF-8");
        // Only these reach it (Python itself may add LC_CTYPE), not cargo's.
        let env = s.call("env", &Value::Null).unwrap();
        let env: Vec<&str> = env.as_array().unwrap().iter().filter_map(Value::as_str).collect();
        assert!(env.contains(&"GAY_GAME_DIR") && env.contains(&"PATH"), "{env:?}");
        assert!(env.iter().all(|k| ["PATH", "HOME", "LANG", "GAY_GAME_DIR", "LC_CTYPE"].contains(k)), "{env:?}");
        assert!(s.call("die", &Value::Null).unwrap_err().contains("stopped"));
        // Started again (its second start), then a third time.
        assert_eq!(s.call("echo", &json!(2)), Ok(json!(2)));
        assert!(s.call("die", &Value::Null).is_err());
        assert_eq!(s.call("echo", &json!(3)), Ok(json!(3)));
        assert!(s.call("die", &Value::Null).is_err());
        // A fourth start in a minute is refused.
        assert!(s.call("echo", &json!(4)).unwrap_err().contains("3 times in a minute"));
    }

    #[test]
    fn streams_send_events_until_the_program_ends_them() {
        if !python() {
            gay_test_skip::skip("python3", "no python3");
            return;
        }
        let mut s = source("streams");
        let (tx, rx) = channel::<Event>();
        s.open("c", "count", &json!({"n": 2}), Events::new(7, "c", tx)).unwrap();
        let got: Vec<Emit> = (0..3).map(|_| rx.recv_timeout(Duration::from_secs(5)).unwrap().what).collect();
        assert_eq!(got, [Emit::Event(json!(1)), Emit::Event(json!(2)), Emit::Fail("done".into())]);
    }

    #[test]
    fn a_line_too_long_stops_the_program() {
        if !python() {
            gay_test_skip::skip("python3", "no python3");
            return;
        }
        let mut s = source("huge");
        assert!(s.call("huge", &Value::Null).unwrap_err().contains("stopped before answering"));
        assert_eq!(s.call("echo", &json!(1)), Ok(json!(1)), "and the next call starts it again");
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_out_of_the_folder_is_refused() {
        let dir = std::env::temp_dir().join(format!("gay-procsrc-link-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        let _ = std::fs::remove_file(dir.join("bin/sh"));
        std::os::unix::fs::symlink("/bin/sh", dir.join("bin/sh")).unwrap();
        let mut s = ProcessSource::new(Spec { name: "x".into(), dir: dir.clone(), game: dir, run: Some(vec!["bin/sh".into()]) });
        assert!(s.call("a", &Value::Null).unwrap_err().contains("leads outside plugins/x"));
    }

    #[test]
    fn a_missing_program_or_platform_fails_the_call() {
        let mut s = ProcessSource::new(Spec { name: "x".into(), dir: std::env::temp_dir(), game: std::env::temp_dir(), run: Some(vec!["gay-no-such-program".into()]) });
        assert!(s.call("a", &Value::Null).unwrap_err().contains("starting gay-no-such-program"));
        let mut s = ProcessSource::new(Spec { name: "x".into(), dir: std::env::temp_dir(), game: std::env::temp_dir(), run: None });
        assert!(s.call("a", &Value::Null).unwrap_err().contains("no program for"));
    }
}
