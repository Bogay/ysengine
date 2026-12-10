//! The profiler: per-function call counts and self/total time.
//!
//! Off by default. A runtime turns it on with [`crate::Runtime::profile`];
//! while it is off, a call pays one thread-local flag check (see
//! `eval::hook_enter`). It times YS functions (closures: everything `defn`
//! and `fn` make, in the game and in the prelude). Time spent in a native
//! (`map`, `assoc-in`, `+` ...) counts as self time of the YS function that
//! called it.
//!
//! Total time counts a recursive function once per outermost call, so a
//! function's total never exceeds the time the program ran.
//!
//! Besides the per-function rows it keeps a call tree: one node per call
//! path (`update` > `move` > `collide`), for flame graphs. With
//! [`Profiler::trace`] on it also records each call's start and length
//! (the last `cap` calls), for a timeline such as Perfetto's.

use crate::eval::{FnProto, Pos};
use std::collections::HashMap;
use std::rc::Rc;

/// One function's numbers so far.
struct Stat {
    /// Kept so the key (the proto's address) is not reused while counted.
    proto: Rc<FnProto>,
    calls: u64,
    total: f64,
    self_ms: f64,
    /// Calls of it now running (recursion), so total counts the outermost.
    active: u32,
}

/// A call now running.
struct Active {
    key: usize,
    /// Its node in the call tree.
    node: u32,
    start: f64,
    /// Time spent in YS functions it called.
    child: f64,
}

/// One call path in the call tree. Node 0 is the root (no function).
struct Node {
    parent: u32,
    key: usize,
    calls: u64,
    total: f64,
    self_ms: f64,
    /// (function key, node) of the paths one call deeper.
    kids: Vec<(usize, u32)>,
}

impl Node {
    fn new(parent: u32, key: usize) -> Node {
        Node {
            parent,
            key,
            calls: 0,
            total: 0.0,
            self_ms: 0.0,
            kids: Vec::new(),
        }
    }
}

/// The calls recorded for a timeline, the last `cap` of them.
struct Trace {
    cap: usize,
    calls: std::collections::VecDeque<(u32, f64, f64)>,
    spans: std::collections::VecDeque<TraceSpan>,
    dropped: u64,
}

pub struct Profiler {
    stats: HashMap<usize, Stat>,
    stack: Vec<Active>,
    nodes: Vec<Node>,
    trace: Option<Trace>,
}

impl Default for Profiler {
    fn default() -> Self {
        Profiler {
            stats: HashMap::new(),
            stack: Vec::new(),
            nodes: vec![Node::new(0, 0)],
            trace: None,
        }
    }
}

/// One call path of the call tree (see [`Profile::stacks`]).
#[derive(Clone, Debug, PartialEq)]
pub struct StackNode {
    /// The node one call up (an index into the same list), None at the top.
    pub parent: Option<usize>,
    pub name: String,
    pub file: String,
    pub line: u32,
    /// Calls along this path.
    pub calls: u64,
    /// Time in these calls, counting each call (a recursive call is its own
    /// node, inside its caller's).
    pub total_ms: f64,
    /// `total_ms` minus the time in the YS functions they called.
    pub self_ms: f64,
}

/// One call on the timeline: its node in [`Profile::stacks`], when it
/// started and how long it took (ms on the profiler's clock).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TraceCall {
    pub node: usize,
    pub start_ms: f64,
    pub dur_ms: f64,
}

/// A span the host marked on the timeline (a tick, a frame).
#[derive(Clone, Debug, PartialEq)]
pub struct TraceSpan {
    pub name: String,
    pub start_ms: f64,
    pub dur_ms: f64,
}

/// Everything the profiler counted since it started or was last taken.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Profile {
    /// One row per function, most self time first.
    pub rows: Vec<ProfileRow>,
    /// The call tree, parents before their children.
    pub stacks: Vec<StackNode>,
    /// The calls recorded for the timeline (empty unless tracing), by start.
    pub calls: Vec<TraceCall>,
    pub spans: Vec<TraceSpan>,
    /// Calls the timeline dropped (beyond its cap), oldest first.
    pub dropped: u64,
}

/// One row of a profile: a function and its numbers since the profile
/// started (or was last taken). Times are in milliseconds.
#[derive(Clone, Debug, PartialEq)]
pub struct ProfileRow {
    /// The function's name; an anonymous `fn` is `outer/fn` after the
    /// function it is written in.
    pub name: String,
    /// Where it is defined (the file the runtime loaded it as, 1-based line;
    /// "" and 0 when unknown).
    pub file: String,
    pub line: u32,
    pub calls: u64,
    /// Time from call to return, counting a recursive function's
    /// outermost calls only.
    pub total_ms: f64,
    /// `total_ms` minus the time in the YS functions it called.
    pub self_ms: f64,
}

impl Profiler {
    pub(crate) fn enter(&mut self, proto: &Rc<FnProto>, now: f64) {
        let key = Rc::as_ptr(proto) as usize;
        let st = self.stats.entry(key).or_insert_with(|| Stat {
            proto: proto.clone(),
            calls: 0,
            total: 0.0,
            self_ms: 0.0,
            active: 0,
        });
        st.calls += 1;
        st.active += 1;
        let parent = self.stack.last().map_or(0, |a| a.node);
        let node = self.child(parent, key);
        self.nodes[node as usize].calls += 1;
        self.stack.push(Active {
            key,
            node,
            start: now,
            child: 0.0,
        });
    }

    /// The node for calling `key` from `parent`, made when new.
    fn child(&mut self, parent: u32, key: usize) -> u32 {
        if let Some(&(_, n)) = self.nodes[parent as usize]
            .kids
            .iter()
            .find(|(k, _)| *k == key)
        {
            return n;
        }
        let n = self.nodes.len() as u32;
        self.nodes.push(Node::new(parent, key));
        self.nodes[parent as usize].kids.push((key, n));
        n
    }

    /// Record each call's start and length too, keeping the last `cap`
    /// (0: stop recording and forget them).
    pub fn trace(&mut self, cap: usize) {
        self.trace = (cap > 0).then(|| Trace {
            cap,
            calls: Default::default(),
            spans: Default::default(),
            dropped: 0,
        });
    }

    pub fn tracing(&self) -> bool {
        self.trace.is_some()
    }

    /// Mark a span on the timeline (a tick) from `start` to `end` ms.
    pub fn span(&mut self, name: String, start: f64, end: f64) {
        if let Some(t) = &mut self.trace {
            if t.spans.len() >= t.cap {
                t.spans.pop_front();
            }
            t.spans.push_back(TraceSpan {
                name,
                start_ms: start,
                dur_ms: (end - start).max(0.0),
            });
        }
    }

    pub(crate) fn exit(&mut self, now: f64) {
        let Some(a) = self.stack.pop() else {
            return;
        };
        let took = (now - a.start).max(0.0);
        let node = &mut self.nodes[a.node as usize];
        node.total += took;
        node.self_ms += (took - a.child).max(0.0);
        if let Some(t) = &mut self.trace {
            if t.calls.len() >= t.cap {
                t.calls.pop_front();
                t.dropped += 1;
            }
            t.calls.push_back((a.node, a.start, took));
        }
        if let Some(st) = self.stats.get_mut(&a.key) {
            st.active = st.active.saturating_sub(1);
            st.self_ms += (took - a.child).max(0.0);
            if st.active == 0 {
                st.total += took;
            }
        }
        if let Some(parent) = self.stack.last_mut() {
            parent.child += took;
        }
    }

    /// The rows so far, one per function name and place (code loaded again,
    /// as a hot reload does, adds to the same row), most self time first.
    /// Resets the numbers; calls now running keep being timed.
    pub(crate) fn take(&mut self, positions: &[Pos], files: &[Rc<str>]) -> Profile {
        let (stacks, map) = self.take_stacks(positions, files);
        let (calls, spans, dropped) = match &mut self.trace {
            Some(t) => {
                let mut calls: Vec<TraceCall> = t
                    .calls
                    .drain(..)
                    .filter_map(|(n, start_ms, dur_ms)| {
                        Some(TraceCall {
                            node: map[n as usize]?,
                            start_ms,
                            dur_ms,
                        })
                    })
                    .collect();
                calls.sort_by(|a, b| {
                    a.start_ms
                        .total_cmp(&b.start_ms)
                        .then(b.dur_ms.total_cmp(&a.dur_ms))
                });
                // Once calls were dropped, the ticks before the first one
                // kept would show empty.
                let from = match (t.dropped, calls.first()) {
                    (0, _) | (_, None) => f64::NEG_INFINITY,
                    (_, Some(c)) => c.start_ms,
                };
                (
                    calls,
                    t.spans
                        .drain(..)
                        .filter(|s| s.start_ms + s.dur_ms >= from)
                        .collect(),
                    std::mem::take(&mut t.dropped),
                )
            }
            None => (Vec::new(), Vec::new(), 0),
        };
        let rows = self.take_rows(positions, files);
        Profile {
            rows,
            stacks,
            calls,
            spans,
            dropped,
        }
    }

    /// The call tree as rows (parents first), and where each node went
    /// (None: the root). Starts a new tree that holds only the calls now
    /// running.
    fn take_stacks(
        &mut self,
        positions: &[Pos],
        files: &[Rc<str>],
    ) -> (Vec<StackNode>, Vec<Option<usize>>) {
        let mut out = Vec::new();
        let mut map: Vec<Option<usize>> = vec![None; self.nodes.len()];
        // Nodes are made after their parents, so parents come first.
        for (i, n) in self.nodes.iter().enumerate().skip(1) {
            let Some(st) = self.stats.get(&n.key) else {
                continue;
            };
            let (name, file, line) = describe(&st.proto, positions, files);
            map[i] = Some(out.len());
            out.push(StackNode {
                parent: map[n.parent as usize],
                name,
                file,
                line,
                calls: n.calls,
                total_ms: n.total,
                self_ms: n.self_ms,
            });
        }
        // A new tree with the path of the calls now running.
        let mut nodes = vec![Node::new(0, 0)];
        let mut parent = 0u32;
        for a in &mut self.stack {
            let n = nodes.len() as u32;
            nodes.push(Node::new(parent, a.key));
            nodes[parent as usize].kids.push((a.key, n));
            a.node = n;
            parent = n;
        }
        self.nodes = nodes;
        (out, map)
    }

    fn take_rows(&mut self, positions: &[Pos], files: &[Rc<str>]) -> Vec<ProfileRow> {
        let mut rows: Vec<ProfileRow> = Vec::new();
        let mut index: HashMap<(String, String, u32), usize> = HashMap::new();
        for st in self.stats.values_mut() {
            if st.calls == 0 && st.self_ms == 0.0 && st.total == 0.0 {
                continue;
            }
            let (name, file, line) = describe(&st.proto, positions, files);
            let i = *index.entry((name.clone(), file.clone(), line)).or_insert_with(|| {
                rows.push(ProfileRow {
                    name,
                    file,
                    line,
                    calls: 0,
                    total_ms: 0.0,
                    self_ms: 0.0,
                });
                rows.len() - 1
            });
            rows[i].calls += st.calls;
            rows[i].total_ms += st.total;
            rows[i].self_ms += st.self_ms;
            st.calls = 0;
            st.total = 0.0;
            st.self_ms = 0.0;
        }
        // Forget the functions not running now (a reload's old code can go).
        self.stats.retain(|_, st| st.active > 0);
        rows.sort_by(|a, b| b.self_ms.total_cmp(&a.self_ms).then_with(|| a.name.cmp(&b.name)));
        rows
    }
}

/// A function's display name and where it is defined.
fn describe(proto: &FnProto, positions: &[Pos], files: &[Rc<str>]) -> (String, String, u32) {
    let pos = positions.get(proto.pos as usize).filter(|_| proto.pos > 0);
    let name = match pos {
        Some(p) if &*proto.name == "fn" && !p.func.is_empty() => format!("{}/fn", p.func),
        _ => proto.name.to_string(),
    };
    match pos {
        Some(p) => (
            name,
            files.get(p.file as usize).map_or(String::new(), |f| f.to_string()),
            p.line,
        ),
        None => (name, String::new(), 0),
    }
}
