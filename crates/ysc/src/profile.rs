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
    start: f64,
    /// Time spent in YS functions it called.
    child: f64,
}

#[derive(Default)]
pub struct Profiler {
    stats: HashMap<usize, Stat>,
    stack: Vec<Active>,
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
        self.stack.push(Active {
            key,
            start: now,
            child: 0.0,
        });
    }

    pub(crate) fn exit(&mut self, now: f64) {
        let Some(a) = self.stack.pop() else {
            return;
        };
        let took = (now - a.start).max(0.0);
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
    pub(crate) fn take(&mut self, positions: &[Pos], files: &[Rc<str>]) -> Vec<ProfileRow> {
        let mut rows: Vec<ProfileRow> = Vec::new();
        let mut index: HashMap<(String, String, u32), usize> = HashMap::new();
        for st in self.stats.values_mut() {
            if st.calls == 0 && st.self_ms == 0.0 && st.total == 0.0 {
                continue;
            }
            let (name, file, line) = describe(&st.proto, positions, files);
            let i = *index
                .entry((name.clone(), file.clone(), line))
                .or_insert_with(|| {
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
        rows.sort_by(|a, b| {
            b.self_ms
                .total_cmp(&a.self_ms)
                .then_with(|| a.name.cmp(&b.name))
        });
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
            files
                .get(p.file as usize)
                .map_or(String::new(), |f| f.to_string()),
            p.line,
        ),
        None => (name, String::new(), 0),
    }
}
