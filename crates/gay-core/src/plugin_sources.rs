//! `source` effects (#490): plugins that read the outside world.
//!
//! A game asks a plugin's source with an effect, and the answer comes in a
//! later input's `sources`, keyed by the effect's id, like an `http` answer:
//!
//! ```yaml
//! - {source: sysstat, call: sample, id: cpu}        # one answer
//! #   input.sources.cpu = {ok: true, value: ...}  or  {ok: false, error: "..."}
//! - {source: echo, open: count, id: n, args: {n: 3}} # a stream
//! #   inputs after: input.sources.n = {ok: true, events: [...]} (when there are some)
//! - {source: echo, close: n}
//! ```
//!
//! - `requires:` names the plugin. A source the game didn't require, or that
//!   this build doesn't have, answers `{ok: false, error: "no source NAME..."}`.
//! - A stream that fails or can't open answers `{ok: false, error, closed:
//!   true}` and sends nothing more.
//! - An answer, or a tick's events for one stream, is at most [`MAX_ANSWER`]
//!   bytes as JSON: a larger answer fails; a stream drops its oldest events
//!   and says how many in `dropped`. At most [`MAX_CALLS`] calls are out at once.
//!
//! Determinism: answers are input, so `--record` writes them and `replay`,
//! `movie` and `test` play them back without calling anything ([`Mode`]).
//! Only an interactive `run` (or a desktop bundle) calls sources. In `shot`
//! every call and stream answers at once with `off: true`, so a game falls
//! back to sample data; a `shot --input` plays the recording's answers
//! instead ([`Sources::replaying`]). Hosted and online games don't call them.
//!
//! The engine talks to sources only through `gay_plugin::source::SourceBackend`:
//! a compiled-in plugin's (`NativePlugin::source`) today. On the desktop each
//! source runs on a thread of its own, started the first time the game uses
//! it and stopped with the game; in the browser (web/engine) calls run on the
//! engine's worker between ticks. A restart closes every stream; a hot
//! reload keeps them.

use serde_json::{Map, Value, json};
use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{Receiver, Sender, channel};
use gay_ys_host::plugins::source::{Emit, Event, Events, SourceBackend};

/// The most bytes (as JSON) of an answer, or of one tick's events of a stream.
pub const MAX_ANSWER: usize = 256 << 10;
/// At most this many calls out at once; more fail at once.
pub const MAX_CALLS: usize = 16;

/// Is `e` a `source` effect? `{source: NAME, ...}`, or `{source: nil, close:
/// ID}` (the prelude's `source-close`, which needn't name the plugin).
pub fn is_effect(e: &Value) -> bool {
    match e.get("source") {
        Some(Value::String(_)) => true,
        Some(Value::Null) => e.get("close").is_some(),
        _ => false,
    }
}

/// A checked `source` effect.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    Call { source: String, op: String, id: String, args: Value },
    Open { source: String, op: String, id: String, args: Value },
    Close { id: String },
}

fn id_of(v: Option<&Value>, or: &str) -> String {
    match v {
        None | Some(Value::Null) => or.to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

/// The id an effect is answered under: its `id` (a string as it is,
/// anything else as JSON text), else the op's name.
pub fn effect_id(e: &Value) -> String {
    let op = ["call", "open", "close"].iter().find_map(|k| e.get(*k).and_then(Value::as_str)).unwrap_or("source");
    if e.get("close").is_some() { id_of(e.get("close"), op) } else { id_of(e.get("id"), op) }
}

/// An answer that failed.
pub fn failed(msg: impl Into<String>) -> Value {
    json!({"ok": false, "error": msg.into()})
}

/// A stream's last answer: it failed and is closed.
fn closed(msg: impl Into<String>) -> Value {
    json!({"ok": false, "error": msg.into(), "closed": true})
}

/// Check a `source` effect: what it asks, or the id and answer it gets now.
pub fn check(e: &Value) -> Result<Ask, (String, Value)> {
    let id = effect_id(e);
    let bad = |msg: String| Err((id.clone(), failed(msg)));
    let source = e.get("source").and_then(Value::as_str).unwrap_or("");
    let kinds: Vec<&str> = ["call", "open", "close"].into_iter().filter(|k| e.get(*k).is_some()).collect();
    if kinds.len() != 1 {
        return bad("a source effect has one of call, open or close: {source: NAME, call: OP, id: ID}".into());
    }
    if kinds[0] == "close" {
        return match e.get("close") {
            Some(Value::Null) => bad("close wants the id of the stream to close".into()),
            _ => Ok(Ask::Close { id }),
        };
    }
    if source.is_empty() {
        return bad(format!("{} wants the plugin's name: {{source: NAME, {}: OP}}", kinds[0], kinds[0]));
    }
    let Some(op) = e.get(kinds[0]).and_then(Value::as_str).filter(|o| !o.is_empty()) else {
        return bad(format!("{} wants the operation's name, got {}", kinds[0], e[kinds[0]]));
    };
    let args = e.get("args").cloned().unwrap_or(Value::Null);
    let (source, op) = (source.to_string(), op.to_string());
    Ok(if kinds[0] == "call" { Ask::Call { source, op, id, args } } else { Ask::Open { source, op, id, args } })
}

/// How a game's sources behave in this process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// An interactive run: call them.
    Live,
    /// `shot`: answer every call and stream at once, `{ok: false, off: true}`.
    Off,
    /// A replay, a test or a hosted game: drop the effects; recorded inputs
    /// (or the test's) bring the answers, if any.
    Quiet,
}

/// What a source's worker is asked to do.
enum Cmd {
    Call { tag: u64, id: String, op: String, args: Value },
    Open { tag: u64, id: String, op: String, args: Value },
    Close { id: String },
}

/// Do one command on a backend; answers go to `tx`.
fn run(b: &mut dyn SourceBackend, cmd: Cmd, tx: &Sender<Event>) {
    match cmd {
        Cmd::Call { tag, id, op, args } => {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| b.call(&op, &args)))
                .unwrap_or_else(|_| Err(format!("the source crashed in {op}")));
            let _ = tx.send(Event { tag, id, what: Emit::Answer(r) });
        }
        Cmd::Open { tag, id, op, args } => {
            let out = Events::new(tag, id.clone(), tx.clone());
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| b.open(&id, &op, &args, out)))
                .unwrap_or_else(|_| Err(format!("the source crashed opening {op}")));
            if let Err(e) = r {
                let _ = tx.send(Event { tag, id, what: Emit::Fail(e) });
            }
        }
        Cmd::Close { id } => {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| b.close(&id)));
        }
    }
}

/// One source in use: on the desktop, a thread that owns its backend.
#[cfg(not(target_arch = "wasm32"))]
struct Worker {
    cmds: Sender<Cmd>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Worker {
    fn start(name: &str, mut backend: Box<dyn SourceBackend>, tx: Sender<Event>) -> Worker {
        let (cmds, rx) = channel::<Cmd>();
        let spawned = std::thread::Builder::new().name(format!("source {name}")).spawn(move || {
            use std::sync::mpsc::RecvTimeoutError;
            loop {
                match rx.recv_timeout(std::time::Duration::from_millis(10)) {
                    Ok(cmd) => run(&mut *backend, cmd, &tx),
                    Err(RecvTimeoutError::Timeout) => {
                        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| backend.poll()));
                    }
                    // The game ended: drop the backend, which ends its streams.
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        });
        if let Err(e) = spawned {
            crate::note!("[source] {name}: no thread: {e}");
        }
        Worker { cmds }
    }

    /// Hand it a command; false when its thread is gone.
    fn send(&mut self, cmd: Cmd) -> bool {
        self.cmds.send(cmd).is_ok()
    }

    fn poll(&mut self) {}
}

/// One source in use: in the browser, its backend, run between ticks.
#[cfg(target_arch = "wasm32")]
struct Worker {
    backend: Box<dyn SourceBackend>,
    tx: Sender<Event>,
}

#[cfg(target_arch = "wasm32")]
impl Worker {
    fn start(_name: &str, backend: Box<dyn SourceBackend>, tx: Sender<Event>) -> Worker {
        Worker { backend, tx }
    }

    fn send(&mut self, cmd: Cmd) -> bool {
        run(&mut *self.backend, cmd, &self.tx);
        true
    }

    fn poll(&mut self) {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.backend.poll()));
    }
}

/// An open stream's events for the next input.
struct Stream {
    source: String,
    tag: u64,
    events: VecDeque<(Value, usize)>,
    bytes: usize,
    dropped: u64,
}

/// Makes a backend for a source's name (None: no such source).
pub type Backends = Box<dyn Fn(&str) -> Option<Box<dyn SourceBackend>>>;

/// The sources of one game: their workers, the calls out and the answers.
pub struct Sources {
    pub mode: Mode,
    /// The names the game's config `requires:`: the only sources it may use.
    pub allowed: Vec<String>,
    /// Where backends come from: the game's process sources
    /// (crates/gay-desktop/src/process_source.rs) on the desktop, then the compiled-in plugins'.
    pub backends: Backends,
    /// Sources this engine can't run that only the desktop's can (a
    /// program, in the browser): their effects say so.
    pub desktop_only: Vec<String>,
    /// Why no source runs here at all (a sandboxed game), if so.
    pub off: Option<String>,
    workers: HashMap<String, Worker>,
    /// Calls out: tag -> id.
    calls: HashMap<u64, String>,
    streams: HashMap<String, Stream>,
    /// Answers for the next input.
    ready: Map<String, Value>,
    /// Effects from before the run turned live (init runs before the
    /// engine sets the mode): run once it is, dropped at the next update
    /// if it never does ([`Sources::settle`]).
    pending: Vec<Value>,
    next_tag: u64,
    tx: Sender<Event>,
    rx: Receiver<Event>,
}

impl Default for Sources {
    fn default() -> Self {
        let (tx, rx) = channel();
        Sources {
            mode: Mode::Quiet,
            allowed: Vec::new(),
            desktop_only: Vec::new(),
            off: None,
            backends: Box::new(gay_ys_host::plugins::source_backend),
            workers: HashMap::new(),
            calls: HashMap::new(),
            streams: HashMap::new(),
            ready: Map::new(),
            pending: Vec::new(),
            next_tag: 0,
            tx,
            rx,
        }
    }
}

/// The names in config `requires:`.
pub fn required(config: &Value) -> Vec<String> {
    config.get("requires").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(|n| crate::plugin_manifest::short_name(n).to_string()).collect()).unwrap_or_default()
}

impl Sources {
    /// A restart: forget the calls out and close every stream. The sources
    /// keep running.
    pub fn reset(&mut self) {
        for (id, s) in std::mem::take(&mut self.streams) {
            if let Some(w) = self.workers.get_mut(&s.source) {
                w.send(Cmd::Close { id });
            }
        }
        self.calls.clear();
        self.ready.clear();
        self.pending.clear();
    }

    /// Before an update: when not live, forget the effects no input will
    /// answer (a replay, a test, a hosted game).
    pub fn settle(&mut self) {
        if self.mode != Mode::Live {
            self.pending.clear();
        }
    }

    /// A `shot` (or `bench --gpu`) on a recording: its inputs bring the
    /// answers, so no effect answers `off` (init's already did, so those
    /// go too). An `off` answer at a tick where the run got none, or got its
    /// stream's events, would play the recording differently.
    pub fn replaying(&mut self) {
        self.mode = Mode::Quiet;
        self.ready.clear();
    }

    /// Sources that behave as `mode` says.
    pub fn new(mode: Mode) -> Sources {
        Sources { mode, ..Default::default() }
    }

    /// Calls sent and not answered yet.
    #[cfg(test)]
    pub fn out(&self) -> usize {
        self.calls.len()
    }

    /// Are calls out whose answers haven't come in yet? (`edit --cmd`
    /// waits for them.) Pumps.
    pub fn calls_out(&mut self) -> bool {
        self.pump();
        !self.calls.is_empty() && self.ready.is_empty()
    }

    /// Take the `source` effects out of fx and run them (see [`Mode`]).
    /// Returns the other effects.
    pub fn take(&mut self, fx: Vec<Value>) -> Vec<Value> {
        let (asks, rest): (Vec<Value>, Vec<Value>) = fx.into_iter().partition(is_effect);
        for e in &asks {
            self.effect(e);
        }
        rest
    }

    fn effect(&mut self, e: &Value) {
        let ask = match check(e) {
            Ok(a) => a,
            Err((id, a)) => {
                crate::note!("[source] {id}: {}", a["error"].as_str().unwrap_or(""));
                if self.mode != Mode::Quiet {
                    self.ready.insert(id, a);
                }
                return;
            }
        };
        match self.mode {
            Mode::Quiet => {
                self.pending.push(e.clone());
                return;
            }
            Mode::Off => {
                if let Ask::Call { id, .. } | Ask::Open { id, .. } = ask {
                    let mut a = failed("sources are off in shot");
                    a["off"] = true.into();
                    self.ready.insert(id, a);
                }
                return;
            }
            Mode::Live => {}
        }
        match ask {
            Ask::Close { id } => {
                if let Some(s) = self.streams.remove(&id)
                    && let Some(w) = self.workers.get_mut(&s.source)
                {
                    w.send(Cmd::Close { id });
                }
            }
            Ask::Call { source, op, id, args } => {
                if self.calls.len() >= MAX_CALLS {
                    self.ready.insert(id, failed(format!("more than {MAX_CALLS} source calls out at once")));
                    return;
                }
                let tag = self.tag();
                match self.send(&source, Cmd::Call { tag, id: id.clone(), op, args }) {
                    Ok(()) => {
                        self.calls.insert(tag, id);
                    }
                    Err(why) => {
                        self.ready.insert(id, failed(why));
                    }
                }
            }
            Ask::Open { source, op, id, args } => {
                if self.streams.contains_key(&id) {
                    self.ready.insert(id.clone(), failed(format!("stream {id} is already open (close it first)")));
                    return;
                }
                let tag = self.tag();
                // The stream is known before its worker runs the open (in
                // the browser that is now, and it may send events at once).
                self.streams.insert(id.clone(), Stream { source: source.clone(), tag, events: VecDeque::new(), bytes: 0, dropped: 0 });
                if let Err(why) = self.send(&source, Cmd::Open { tag, id: id.clone(), op, args }) {
                    self.streams.remove(&id);
                    self.ready.insert(id, closed(why));
                }
            }
        }
    }

    fn tag(&mut self) -> u64 {
        self.next_tag += 1;
        self.next_tag
    }

    /// Hand a command to the source's worker, starting it the first time.
    fn send(&mut self, source: &str, cmd: Cmd) -> Result<(), String> {
        if !self.allowed.iter().any(|a| a == source) {
            return Err(format!("no source {source} (name it in config requires:)"));
        }
        if let Some(why) = &self.off {
            return Err(format!("source {source}: {why}"));
        }
        if !self.workers.contains_key(source) {
            let Some(b) = (self.backends)(source) else {
                if self.desktop_only.iter().any(|d| d == source) {
                    return Err(format!("source {source} runs a program, which only the desktop engine does (not the browser)"));
                }
                return Err(format!("no source {source} in this engine"));
            };
            crate::note!("[source] started {source}");
            self.workers.insert(source.to_string(), Worker::start(source, b, self.tx.clone()));
        }
        let w = self.workers.get_mut(source).expect("just made");
        if w.send(cmd) {
            Ok(())
        } else {
            // Its thread is gone: the next use starts it again.
            self.workers.remove(source);
            Err(format!("source {source} stopped"))
        }
    }

    /// Collect what the sources sent.
    pub fn pump(&mut self) {
        if self.mode == Mode::Live && !self.pending.is_empty() {
            for e in std::mem::take(&mut self.pending) {
                self.effect(&e);
            }
        }
        for w in self.workers.values_mut() {
            w.poll();
        }
        while let Ok(ev) = self.rx.try_recv() {
            match ev.what {
                Emit::Answer(r) => {
                    if self.calls.remove(&ev.tag).is_none() {
                        continue; // from before a restart
                    }
                    let a = match r {
                        Ok(v) => json!({"ok": true, "value": v}),
                        Err(e) => failed(e),
                    };
                    let a = if json_len(&a) > MAX_ANSWER { failed(format!("the answer is larger than {} KB", MAX_ANSWER >> 10)) } else { a };
                    self.ready.insert(ev.id, a);
                }
                Emit::Event(v) => {
                    let Some(s) = self.streams.get_mut(&ev.id).filter(|s| s.tag == ev.tag) else { continue };
                    let n = json_len(&v);
                    if n > MAX_ANSWER {
                        s.dropped += 1;
                        continue;
                    }
                    s.bytes += n;
                    s.events.push_back((v, n));
                    while s.bytes > MAX_ANSWER {
                        let (_, m) = s.events.pop_front().expect("bytes > 0");
                        s.bytes -= m;
                        s.dropped += 1;
                    }
                }
                Emit::Fail(e) => {
                    if !self.streams.get(&ev.id).is_some_and(|s| s.tag == ev.tag) {
                        continue;
                    }
                    let s = self.streams.remove(&ev.id).expect("checked");
                    let mut a = closed(e);
                    if !s.events.is_empty() {
                        a["events"] = s.events.into_iter().map(|(v, _)| v).collect();
                    }
                    if s.dropped > 0 {
                        a["dropped"] = s.dropped.into();
                    }
                    self.ready.insert(ev.id, a);
                }
            }
        }
    }

    /// Is something waiting for the next input? Pumps.
    pub fn waiting(&mut self) -> bool {
        self.pump();
        !self.ready.is_empty() || self.streams.values().any(|s| !s.events.is_empty() || s.dropped > 0)
    }

    /// Put the answers and events into input.sources. An input that already
    /// has sources (a replay, a test) keeps its own.
    pub fn answer(&mut self, input: &mut Value) {
        if !self.waiting() || !input.is_object() {
            return;
        }
        let mut all = std::mem::take(&mut self.ready);
        for (id, s) in &mut self.streams {
            if s.events.is_empty() && s.dropped == 0 {
                continue;
            }
            let mut a = json!({"ok": true, "events": s.events.drain(..).map(|(v, _)| v).collect::<Vec<_>>()});
            if s.dropped > 0 {
                a["dropped"] = std::mem::take(&mut s.dropped).into();
            }
            s.bytes = 0;
            all.insert(id.clone(), a);
        }
        if input.get("sources").is_none() {
            input["sources"] = Value::Object(all);
        }
    }
}

/// The length of v as JSON text.
fn json_len(v: &Value) -> usize {
    serde_json::to_vec(v).map_or(usize::MAX, |b| b.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gay_ys_host::plugins::source::Json;

    /// A source for these tests: `echo` answers its args, `slow` waits for
    /// `args` ms first, `boom` panics, `big` answers `args` bytes of text;
    /// the stream `count` sends 1..=n on open, and `bad` fails to open.
    struct Test;

    impl SourceBackend for Test {
        fn call(&mut self, op: &str, args: &Json) -> Result<Json, String> {
            match op {
                "echo" => Ok(args.clone()),
                "slow" => {
                    std::thread::sleep(std::time::Duration::from_millis(args.as_u64().unwrap_or(0)));
                    Ok(Json::Null)
                }
                "boom" => panic!("boom"),
                "big" => Ok("x".repeat(args.as_u64().unwrap_or(0) as usize).into()),
                _ => Err(format!("no op {op}")),
            }
        }
        fn open(&mut self, _id: &str, op: &str, args: &Json, out: Events) -> Result<(), String> {
            match op {
                "count" => {
                    for i in 1..=args["n"].as_u64().unwrap_or(3) {
                        out.emit(i.into());
                    }
                    if args["fail"].as_bool() == Some(true) {
                        out.fail("gone");
                    }
                    Ok(())
                }
                "chunks" => {
                    let s = "y".repeat(100 << 10);
                    for _ in 0..args.as_u64().unwrap_or(0) {
                        out.emit(s.clone().into());
                    }
                    Ok(())
                }
                _ => Err(format!("cannot open {op}")),
            }
        }
    }

    fn live() -> Sources {
        let mut s = Sources { mode: Mode::Live, allowed: vec!["t".into()], backends: Box::new(|n| (n == "t").then(|| Box::new(Test) as Box<dyn SourceBackend>)), ..Default::default() };
        s.allowed.push("other".into());
        s
    }

    /// The next input's sources, waiting up to a second for them.
    fn next(s: &mut Sources) -> Value {
        for _ in 0..200 {
            if s.waiting() {
                let mut input = json!({});
                s.answer(&mut input);
                return input["sources"].clone();
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        Value::Null
    }

    /// Take in messages until `done`, for up to two seconds. next() answers as soon as one
    /// message is there, and a busy machine may not have sent the rest yet.
    fn pump_until(s: &mut Sources, done: impl Fn(&Sources) -> bool) {
        for _ in 0..400 {
            s.pump();
            if done(s) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the messages don't arrive");
    }

    #[test]
    fn checks_effects() {
        assert!(is_effect(&json!({"source": "t", "call": "a"})));
        assert!(is_effect(&json!({"source": null, "close": "a"})));
        assert!(!is_effect(&json!({"source": null})));
        assert!(!is_effect(&json!({"sound": "a"})));
        assert_eq!(check(&json!({"source": "t", "call": "a", "id": "x", "args": [1]})), Ok(Ask::Call { source: "t".into(), op: "a".into(), id: "x".into(), args: json!([1]) }));
        assert_eq!(check(&json!({"source": "t", "open": "a"})), Ok(Ask::Open { source: "t".into(), op: "a".into(), id: "a".into(), args: Value::Null }));
        assert_eq!(check(&json!({"source": null, "close": "k"})), Ok(Ask::Close { id: "k".into() }));
        assert_eq!(check(&json!({"source": "t", "call": "a", "id": 3})).unwrap(), Ask::Call { source: "t".into(), op: "a".into(), id: "3".into(), args: Value::Null });
        let err = |e: Value| check(&e).unwrap_err().1["error"].as_str().unwrap().to_string();
        assert!(err(json!({"source": "t"})).contains("one of call, open or close"));
        assert!(err(json!({"source": "t", "call": "a", "open": "b"})).contains("one of"));
        assert!(err(json!({"source": "", "call": "a"})).contains("plugin's name"));
        assert!(err(json!({"source": "t", "call": 3})).contains("operation's name"));
        assert_eq!(check(&json!({"source": "t", "call": 3})).unwrap_err().0, "source");
    }

    #[test]
    fn calls_answer_in_a_later_input() {
        let mut s = live();
        let rest = s.take(vec![json!({"source": "t", "call": "echo", "id": "a", "args": {"x": 1}}), json!({"sound": "hit"})]);
        assert_eq!(rest, [json!({"sound": "hit"})]);
        assert_eq!(next(&mut s), json!({"a": {"ok": true, "value": {"x": 1}}}));
        assert_eq!(s.out(), 0);
        s.take(vec![json!({"source": "t", "call": "nope", "id": "b"})]);
        assert_eq!(next(&mut s), json!({"b": {"ok": false, "error": "no op nope"}}));
        s.take(vec![json!({"source": "t", "call": "boom", "id": "c"})]);
        assert_eq!(next(&mut s), json!({"c": {"ok": false, "error": "the source crashed in boom"}}));
        // It still answers after a panic.
        s.take(vec![json!({"source": "t", "call": "echo", "id": "d"})]);
        assert_eq!(next(&mut s)["d"]["ok"], true);
    }

    #[test]
    fn unknown_and_unrequired_sources_fail() {
        let mut s = live();
        s.take(vec![json!({"source": "nope", "call": "x", "id": "a"}), json!({"source": "other", "call": "x", "id": "b"}), json!({"source": "other", "open": "x", "id": "c"})]);
        let got = next(&mut s);
        assert_eq!(got["a"]["error"], "no source nope (name it in config requires:)");
        assert_eq!(got["b"]["error"], "no source other in this engine");
        assert_eq!(got["c"]["closed"], true);
    }

    #[test]
    fn streams_send_events_until_closed_or_failed() {
        let mut s = live();
        s.take(vec![json!({"source": "t", "open": "count", "id": "n", "args": {"n": 3}})]);
        pump_until(&mut s, |s| s.streams.get("n").is_some_and(|n| n.events.len() == 3));
        assert_eq!(next(&mut s), json!({"n": {"ok": true, "events": [1, 2, 3]}}));
        assert!(!s.waiting(), "nothing more");
        // An id is one stream at a time.
        s.take(vec![json!({"source": "t", "open": "count", "id": "n"})]);
        assert!(next(&mut s)["n"]["error"].as_str().unwrap().contains("already open"));
        s.take(vec![json!({"source": null, "close": "n"})]);
        s.take(vec![json!({"source": "t", "open": "count", "id": "n", "args": {"n": 1, "fail": true}})]);
        pump_until(&mut s, |s| !s.streams.contains_key("n"));
        assert_eq!(next(&mut s), json!({"n": {"ok": false, "error": "gone", "closed": true, "events": [1]}}));
        s.take(vec![json!({"source": "t", "open": "bad", "id": "b"})]);
        assert_eq!(next(&mut s), json!({"b": {"ok": false, "error": "cannot open bad", "closed": true}}));
    }

    #[test]
    fn large_answers_fail_and_streams_drop_their_oldest() {
        let mut s = live();
        s.take(vec![json!({"source": "t", "call": "big", "id": "a", "args": MAX_ANSWER})]);
        assert!(next(&mut s)["a"]["error"].as_str().unwrap().contains("larger than 256 KB"));
        s.take(vec![json!({"source": "t", "open": "chunks", "id": "c", "args": 5})]);
        pump_until(&mut s, |s| s.streams.get("c").is_some_and(|c| c.events.len() as u64 + c.dropped == 5));
        let got = next(&mut s);
        assert_eq!(got["c"]["events"].as_array().unwrap().len(), 2, "two 100 KB events fit in 256 KB");
        assert_eq!(got["c"]["dropped"], 3);
    }

    #[test]
    fn calls_out_are_capped() {
        let mut s = live();
        let fx = (0..MAX_CALLS + 1).map(|i| json!({"source": "t", "call": "slow", "id": i, "args": 50})).collect();
        s.take(fx);
        assert_eq!(s.out(), MAX_CALLS);
        let first = next(&mut s);
        assert!(first[MAX_CALLS.to_string()]["error"].as_str().unwrap().contains("more than 16"), "{first}");
    }

    #[test]
    fn a_restart_forgets_calls_and_closes_streams() {
        let mut s = live();
        s.take(vec![json!({"source": "t", "call": "slow", "id": "a", "args": 30}), json!({"source": "t", "open": "count", "id": "n"})]);
        s.reset();
        std::thread::sleep(std::time::Duration::from_millis(60));
        assert!(!s.waiting(), "the late answer and events are dropped");
        assert_eq!(s.out(), 0);
    }

    #[test]
    fn a_shot_on_a_recording_answers_nothing_off() {
        let mut s = Sources { mode: Mode::Off, ..live() };
        s.take(vec![json!({"source": "t", "call": "echo", "id": "a"})]); // init's
        s.replaying();
        s.take(vec![json!({"source": "t", "open": "count", "id": "n"})]);
        s.settle();
        let mut input = json!({"tick": 1});
        s.answer(&mut input);
        assert_eq!(input, json!({"tick": 1}), "the recorded input stays as it was");
        assert!(s.workers.is_empty());
    }

    #[test]
    fn modes_other_than_live_never_call() {
        let mut s = Sources { mode: Mode::Off, ..live() };
        s.take(vec![json!({"source": "t", "call": "echo", "id": "a"}), json!({"source": "t", "open": "count", "id": "n"}), json!({"source": null, "close": "n"})]);
        let mut input = json!({});
        s.answer(&mut input);
        assert_eq!(input["sources"]["a"], json!({"ok": false, "error": "sources are off in shot", "off": true}));
        assert_eq!(input["sources"]["n"]["off"], true);
        assert!(s.workers.is_empty());
        let mut s = Sources { mode: Mode::Quiet, ..live() };
        s.take(vec![json!({"source": "t", "call": "echo", "id": "a"})]);
        assert!(!s.waiting());
        assert!(s.workers.is_empty());
        s.settle();
        // init's effects wait for the run to turn live.
        s.take(vec![json!({"source": "t", "call": "echo", "id": "b"})]);
        s.mode = Mode::Live;
        assert_eq!(next(&mut s), json!({"b": {"ok": true, "value": null}}), "a is gone: settled while quiet");
        // A recorded input keeps its own answers.
        let mut s = live();
        s.take(vec![json!({"source": "t", "call": "echo", "id": "a"})]);
        std::thread::sleep(std::time::Duration::from_millis(50));
        let mut input = json!({"sources": {"a": {"ok": true, "value": "recorded"}}});
        s.answer(&mut input);
        assert_eq!(input["sources"]["a"]["value"], "recorded");
    }
}
