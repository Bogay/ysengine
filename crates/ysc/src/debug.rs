//! The debugger: breakpoints on source lines, and a recording of the code
//! that ran after one was hit, to step through.
//!
//! The engine runs a game one call at a time (a tick, a redraw), and the
//! browser can't block a call halfway to wait for a click. So instead of
//! pausing inside a call, the debugger records it: from the first stop that
//! hits a breakpoint (or the first stop in the user's code, when asked to
//! break at the next call) it keeps every stop to the end of the call, each
//! with the locals of its function and the call stack. The call then
//! finishes as usual, and stepping (over, into, out, on to the next
//! breakpoint) moves through the recording: see `ysc-host`'s debug session.
//!
//! A stop is a line of code starting to run: the first call expression on a
//! line, or the first one again when the code comes back to the start of a
//! line (the next round of a loop). Lines without a call never stop: the
//! host moves a breakpoint on one to the next line that has a call
//! (`Runtime::call_lines`).
//!
//! A local the code has used for the last time may show nil: the compiler
//! moves a value out of its slot at its last use (parameters show the value
//! the function was called with instead).
//!
//! Off by default. While it is off a call expression pays one thread-local
//! flag check. On, every call is tracked (for the call stack) and each call
//! expression looks at its position, so code runs a few times slower.

use crate::eval::{FnProto, Pos};
use crate::value::Value;
use std::collections::HashSet;
use std::rc::Rc;

/// The most stops one recording keeps; past it the recording is cut off.
pub const MAX_STOPS: usize = 50_000;

/// What the debugger watches for: set with [`crate::Runtime::debug`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Watch {
    /// (file, 1-based line) as the runtime loaded them.
    pub breakpoints: Vec<(String, u32)>,
    /// Record from the first stop in the user's code in the next call.
    pub break_next: bool,
    /// The user's code: (file, first line, last line). Stops elsewhere (the
    /// engine's driver, the prelude) are recorded but `break_next` doesn't
    /// start on them. Empty: everything is the user's.
    pub user: Vec<(String, u32, u32)>,
}

/// A function call in a recording.
#[derive(Clone, Debug)]
pub struct FrameInfo {
    pub name: Rc<str>,
    /// Where the function is written (a runtime position).
    pub def_pos: u32,
    /// Where it was called from (a runtime position; 0 when unknown).
    pub call_pos: u32,
    /// The frame it was called from.
    pub parent: Option<u32>,
    pub args: Vec<Value>,
}

#[derive(Clone, Debug)]
pub enum StopKind {
    /// A line starts to run.
    Line,
    /// The function returns this.
    Return(Value),
}

/// One stop in a recording.
#[derive(Clone, Debug)]
pub struct Stop {
    /// A runtime position (its file, line, column and function).
    pub pos: u32,
    /// The frame it is in (an index into `Recording::frames`); None at top
    /// level, outside any function.
    pub frame: Option<u32>,
    /// How many calls deep (calls running when the recording started count).
    pub depth: u32,
    pub kind: StopKind,
    /// The locals in scope and what the function captured, by name.
    pub locals: Vec<(Rc<str>, Value)>,
    /// A breakpoint is on this line.
    pub hit: bool,
    /// It is in the user's code (see `Watch::user`).
    pub user: bool,
}

/// What ran from the stop that started recording to the end of the call.
#[derive(Clone, Debug, Default)]
pub struct Recording {
    pub stops: Vec<Stop>,
    pub frames: Vec<FrameInfo>,
    /// More stops ran than `MAX_STOPS`; the rest are missing.
    pub truncated: bool,
}

/// A call now running.
struct Live {
    proto: Rc<FnProto>,
    call_pos: u32,
    args: Vec<Value>,
    /// Its frame in the recording, once recording.
    id: Option<u32>,
    /// The last call position seen in it: (file, line, column).
    last: (u32, u32, u32),
    /// Its latest stop in the recording (an index into `Recording::stops`).
    last_stop: Option<usize>,
}

/// `Watch` with file ids: (file count, breakpoints, user ranges).
type Resolved = (usize, HashSet<(u32, u32)>, Vec<(u32, u32, u32)>);

#[derive(Default)]
pub struct Debugger {
    watch: Watch,
    /// `watch` with file ids, for the file count it was worked out for.
    resolved: Option<Resolved>,
    stack: Vec<Live>,
    /// The last position seen outside any function.
    top_last: (u32, u32, u32),
    rec: Option<Recording>,
}

impl Debugger {
    pub fn new(watch: Watch) -> Debugger {
        Debugger {
            watch,
            ..Default::default()
        }
    }

    pub fn watch(&self) -> &Watch {
        &self.watch
    }

    pub fn set_watch(&mut self, watch: Watch) {
        self.watch = watch;
        self.resolved = None;
    }

    /// The recording of the last call, if one started; the next starts afresh.
    pub fn take(&mut self) -> Option<Recording> {
        self.stack.clear();
        self.top_last = (0, 0, 0);
        self.rec.take()
    }

    pub(crate) fn enter(&mut self, proto: &Rc<FnProto>, args: &[Value], call_pos: u32) {
        let mut live = Live {
            proto: proto.clone(),
            call_pos,
            args: args.to_vec(),
            id: None,
            last: (0, 0, 0),
            last_stop: None,
        };
        // Past the cut-off a recording keeps no more frames either.
        if self.rec.as_ref().is_some_and(|r| !r.truncated) {
            let parent = self.stack.last().and_then(|l| l.id);
            live.id = Some(self.add_frame(&live, parent));
        }
        self.stack.push(live);
    }

    pub(crate) fn returned(&mut self, v: &Value) {
        let Some(top) = self.stack.last() else { return };
        let (Some(id), Some(rec)) = (top.id, self.rec.as_mut()) else {
            return;
        };
        if rec.stops.len() >= MAX_STOPS {
            rec.truncated = true;
            return;
        }
        // The return stop sits where the function last was.
        let last = top.last_stop.map(|i| &rec.stops[i]);
        let pos = last.map_or(rec.frames[id as usize].def_pos, |s| s.pos);
        let user = last.is_some_and(|s| s.user);
        rec.stops.push(Stop {
            pos,
            frame: Some(id),
            depth: self.stack.len() as u32,
            kind: StopKind::Return(v.clone()),
            locals: Vec::new(),
            hit: false,
            user,
        });
    }

    pub(crate) fn exit(&mut self) {
        self.stack.pop();
    }

    fn add_frame(&mut self, live: &Live, parent: Option<u32>) -> u32 {
        let rec = self.rec.as_mut().expect("recording");
        rec.frames.push(FrameInfo {
            name: live.proto.name.clone(),
            def_pos: live.proto.pos,
            call_pos: live.call_pos,
            parent,
            args: live.args.clone(),
        });
        rec.frames.len() as u32 - 1
    }

    fn resolve(&mut self, files: &[Rc<str>]) {
        if self.resolved.as_ref().is_some_and(|r| r.0 == files.len()) {
            return;
        }
        let id = |name: &str| files.iter().position(|f| &**f == name).map(|i| i as u32);
        let bps = self
            .watch
            .breakpoints
            .iter()
            .filter_map(|(f, l)| Some((id(f)?, *l)))
            .collect();
        let user = self
            .watch
            .user
            .iter()
            .filter_map(|(f, a, b)| Some((id(f)?, *a, *b)))
            .collect();
        self.resolved = Some((files.len(), bps, user));
    }

    /// A call expression at `pos` is about to run, in a frame with these
    /// `locals` (name, slot) in scope.
    pub(crate) fn at(
        &mut self,
        pos: u32,
        positions: &[Pos],
        files: &[Rc<str>],
        locals: Option<&[(Rc<str>, u32)]>,
        frame: &[Value],
        up: &[Value],
    ) {
        let Some(p) = positions
            .get(pos as usize)
            .filter(|p| pos > 0 && p.line > 0)
        else {
            return;
        };
        let here = (p.file, p.line, p.col);
        let last = match self.stack.last_mut() {
            Some(l) => &mut l.last,
            None => &mut self.top_last,
        };
        let new_line = (last.0, last.1) != (here.0, here.1) || here.2 < last.2;
        *last = here;
        if !new_line {
            return;
        }
        self.resolve(files);
        let (_, bps, user_ranges) = self.resolved.as_ref().unwrap();
        let hit = bps.contains(&(here.0, here.1));
        let user = user_ranges.is_empty()
            || user_ranges
                .iter()
                .any(|&(f, a, b)| f == here.0 && here.1 >= a && here.1 <= b);
        if self.rec.is_none() {
            if !(hit || (self.watch.break_next && user)) {
                return;
            }
            // Start recording: the calls running now become its frames.
            self.watch.break_next = false;
            self.rec = Some(Recording::default());
            let mut parent = None;
            for i in 0..self.stack.len() {
                let live = &self.stack[i];
                let snapshot = Live {
                    proto: live.proto.clone(),
                    call_pos: live.call_pos,
                    args: live.args.clone(),
                    id: None,
                    last: live.last,
                    last_stop: None,
                };
                let id = self.add_frame(&snapshot, parent);
                self.stack[i].id = Some(id);
                parent = Some(id);
            }
        }
        let depth = self.stack.len() as u32;
        let top = self.stack.last();
        let rec = self.rec.as_mut().unwrap();
        if rec.stops.len() >= MAX_STOPS {
            rec.truncated = true;
            return;
        }
        let mut seen: Vec<(Rc<str>, Value)> = Vec::new();
        let mut add = |name: &Rc<str>, v: &Value| {
            if hidden(name) || top.is_some_and(|t| t.proto.name == *name) {
                return;
            }
            match seen.iter_mut().find(|(n, _)| n == name) {
                Some(old) => old.1 = v.clone(),
                None => seen.push((name.clone(), v.clone())),
            }
        };
        if let Some(t) = top {
            for (n, v) in t.proto.capture_names.iter().zip(up) {
                add(n, v);
            }
        }
        for (n, slot) in locals.unwrap_or(&[]) {
            if let Some(v) = frame.get(*slot as usize) {
                // The compiler moves a local out of the frame at its last
                // use: a parameter shows what it was called with then.
                let arg = top
                    .and_then(|t| t.args.get(*slot as usize))
                    .filter(|_| v.is_nil());
                add(n, arg.unwrap_or(v));
            }
        }
        rec.stops.push(Stop {
            pos,
            frame: top.and_then(|t| t.id),
            depth,
            kind: StopKind::Line,
            locals: seen,
            hit,
            user,
        });
        let at = rec.stops.len() - 1;
        if let Some(t) = self.stack.last_mut() {
            t.last_stop = Some(at);
        }
    }
}

/// Names the compiler or macros made (`p__12`, `vec__3`, `map__7`), which
/// the debugger leaves out of the locals.
fn hidden(name: &str) -> bool {
    name.contains("__") || name.starts_with("_")
}
