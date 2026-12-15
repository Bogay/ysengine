//! Sources (#490): plugins that read the outside world (`/proc`, a serial
//! port, a command's output).
//!
//! A game never calls a source in the middle of `update`. It asks with a
//! `source` effect, and the answer comes in a later input's `sources`, as an
//! `http` answer does: `--record` writes it, and `replay`, `shot`, `movie`
//! and `test` never call a source (docs/plugins.md, "Sources"). The engine
//! (crates/gay/src/packages/plugin_sources.rs) runs the effects; a plugin only implements
//! [`SourceBackend`], which is the same whatever provides it: a compiled-in
//! crate ([`crate::NativePlugin::source`]), a program that answers JSON lines,
//! or later a WebAssembly component.
//!
//! Values are `serde_json` values, as the input is: a backend runs off the
//! game's thread (ysc values are `Rc` and can't cross threads).

pub use serde_json::Value as Json;
use std::sync::mpsc::Sender;

/// Something that answers a source's calls and streams. On the desktop each
/// source has a thread of its own, made the first time a game uses it and
/// dropped when the game ends; in the browser its methods run on the
/// engine's worker between ticks.
pub trait SourceBackend: Send {
    /// A call: one answer. Blocking is fine on the desktop (it holds up only
    /// this source's other calls); in the browser keep it quick.
    fn call(&mut self, op: &str, args: &Json) -> Result<Json, String>;

    /// Start the stream `id` of operation `op`. Its events go to `out`, from
    /// here, from [`SourceBackend::poll`] or from a thread of the backend's
    /// own, until [`SourceBackend::close`] or [`Events::fail`]. An error here
    /// answers the stream at once as closed.
    fn open(&mut self, id: &str, op: &str, args: &Json, out: Events) -> Result<(), String> {
        let _ = (id, args, out);
        Err(format!("{op} is not a stream"))
    }

    /// Stop the stream `id`: send nothing more for it.
    fn close(&mut self, id: &str) {
        let _ = id;
    }

    /// Called often (on the desktop about every 10 ms when no call is
    /// waiting; in the browser once between ticks), for a backend that sends
    /// stream events without a thread of its own.
    fn poll(&mut self) {}
}

/// Is an operation one answer or a stream?
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceOpKind {
    /// `{source: p, call: op, id: x}`: one answer.
    Call,
    /// `{source: p, open: op, id: x}`: events until closed.
    Stream,
}

impl SourceOpKind {
    /// `call` or `stream`, as the docs and `plugin-info` say it.
    pub fn name(self) -> &'static str {
        match self {
            SourceOpKind::Call => "call",
            SourceOpKind::Stream => "stream",
        }
    }
}

/// One operation a source answers, for the docs, `plugin-info` and the lint.
pub struct SourceOp {
    pub name: &'static str,
    pub kind: SourceOpKind,
    /// Its `args` as the docs show them: `{port}`, or "" for none.
    pub args: &'static str,
    /// One line on what it answers.
    pub doc: &'static str,
}

/// What a backend sends the engine, tagged with the call or stream it is for.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    /// The engine's number for the call or stream (a restart or a reopened id
    /// gets a new one, so late events of an old one are dropped).
    pub tag: u64,
    pub id: String,
    pub what: Emit,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Emit {
    /// One of a stream's events.
    Event(Json),
    /// The stream failed and is closed.
    Fail(String),
    /// A call's answer (the engine sends these itself).
    Answer(Result<Json, String>),
}

/// Where a stream's events go: give it to a thread, clone it, keep it until
/// the stream is closed.
#[derive(Clone, Debug)]
pub struct Events {
    tag: u64,
    id: String,
    tx: Sender<Event>,
}

impl Events {
    /// The engine makes these.
    pub fn new(tag: u64, id: impl Into<String>, tx: Sender<Event>) -> Events {
        Events { tag, id: id.into(), tx }
    }

    /// The stream's id, as the game named it.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Send one event. False when nobody listens any more (the game ended):
    /// a backend's thread can stop then.
    pub fn emit(&self, event: Json) -> bool {
        self.tx.send(Event { tag: self.tag, id: self.id.clone(), what: Emit::Event(event) }).is_ok()
    }

    /// End the stream with an error; the game sees `{ok: false, error,
    /// closed: true}`.
    pub fn fail(&self, error: impl Into<String>) {
        let _ = self.tx.send(Event { tag: self.tag, id: self.id.clone(), what: Emit::Fail(error.into()) });
    }
}

/// A source for tests (`echo`, behind the `echo` feature): `echo` answers its
/// args, `fail` fails with them, and the stream `count` sends 1, 2, ... up to
/// `args.n` (default 3), one each poll.
#[cfg(feature = "echo")]
pub mod echo {
    use super::*;
    use crate::{NativeFunction, NativePlugin};

    pub struct Echo;

    static OPS: &[SourceOp] = &[
        SourceOp { name: "echo", kind: SourceOpKind::Call, args: "any", doc: "answers its args" },
        SourceOp { name: "fail", kind: SourceOpKind::Call, args: "message", doc: "fails with its args as the error" },
        SourceOp { name: "count", kind: SourceOpKind::Stream, args: "{n}", doc: "sends 1, 2, ... n (default 3), one between ticks" },
    ];

    impl NativePlugin for Echo {
        fn name(&self) -> &'static str {
            "echo"
        }
        fn description(&self) -> &'static str {
            "A source for tests: echo, fail and the stream count."
        }
        fn functions(&self) -> &'static [NativeFunction] {
            &[]
        }
        fn version(&self) -> Option<&'static str> {
            Some(env!("CARGO_PKG_VERSION"))
        }
        fn license(&self) -> Option<&'static str> {
            Some(env!("CARGO_PKG_LICENSE"))
        }
        fn source(&self) -> Option<Box<dyn SourceBackend>> {
            Some(Box::new(Backend::default()))
        }
        fn source_ops(&self) -> &'static [SourceOp] {
            OPS
        }
    }

    #[derive(Default)]
    pub struct Backend {
        /// Open counts: their sink, the next number and the last.
        counts: Vec<(Events, u64, u64)>,
    }

    impl SourceBackend for Backend {
        fn call(&mut self, op: &str, args: &Json) -> Result<Json, String> {
            match op {
                "echo" => Ok(args.clone()),
                "fail" => Err(args.as_str().map_or_else(|| args.to_string(), str::to_string)),
                _ => Err(format!("echo has no call {op}")),
            }
        }

        fn open(&mut self, _id: &str, op: &str, args: &Json, out: Events) -> Result<(), String> {
            if op != "count" {
                return Err(format!("echo has no stream {op}"));
            }
            let n = args.get("n").and_then(Json::as_u64).unwrap_or(3);
            self.counts.push((out, 1, n));
            Ok(())
        }

        fn close(&mut self, id: &str) {
            self.counts.retain(|(e, _, _)| e.id() != id);
        }

        fn poll(&mut self) {
            for (out, next, last) in &mut self.counts {
                if *next <= *last {
                    out.emit(Json::from(*next));
                    *next += 1;
                }
            }
        }
    }
}
