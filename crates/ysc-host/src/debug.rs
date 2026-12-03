//! The debugger as the engine and the editor use it: breakpoints on lines
//! of the game's files, and stepping through the recording of the call that
//! hit one (see `ysc::debug` for why it records instead of pausing).
//!
//! After a call (a tick) that hit a breakpoint the game is *paused*: the
//! engine stops ticking it (`Instance::debug_paused`) while the user steps
//! through what that call did. Stepping past the end of the recording, or
//! continuing with no breakpoint left in it, resumes the game; a step (not a
//! continue) also stops at the start of the next tick, so stepping goes on
//! from one tick to the next.
//!
//! Everything is JSON, so the desktop engine and the browser (web/engine) do
//! the same thing. The engine passes `places`, which tells runtime lines
//! (the joined program "ys", the "prelude") from the game's own files.

use serde_json::{Value as Json, json};
use ysc::debug::{Recording, StopKind, Watch};
use ysc::value::{Value, pr_str, to_json};

/// How long a value's preview may be, in characters.
const PREVIEW: usize = 160;

/// A part of a runtime file that is one of the game's files (or a prelude
/// module): runtime lines `start .. start + len` are the file's lines
/// `header + 1 ..` (as game.rs's SourceMap).
#[derive(Clone, Debug, PartialEq)]
struct Place {
    runtime: String,
    name: String,
    start: u32,
    len: u32,
    header: u32,
}

/// A debug session: on while it exists.
#[derive(Default)]
pub struct Session {
    places: Vec<Place>,
    /// Breakpoints as the user set them: (file, line) in the game's files.
    breakpoints: Vec<(String, u32)>,
    rec: Option<Recording>,
    cursor: usize,
}

impl Session {
    /// The runtime (file, line) of a line of one of the game's files.
    fn to_runtime(&self, file: &str, line: u32) -> Option<(String, u32)> {
        if self.places.is_empty() {
            return Some((file.to_string(), line));
        }
        let p = self.places.iter().find(|p| p.name == file)?;
        let n = (line as i64) - 1 - p.header as i64 + p.start as i64;
        (n >= p.start as i64 && n < (p.start + p.len) as i64).then(|| (p.runtime.clone(), n as u32))
    }

    /// The game file and line of a runtime (file, line): ("engine", 0) for
    /// the engine's own code.
    pub fn to_game(&self, file: &str, line: u32) -> (String, u32) {
        if self.places.is_empty() {
            return (file.to_string(), line);
        }
        match self
            .places
            .iter()
            .find(|p| p.runtime == file && line >= p.start && line < p.start + p.len)
        {
            Some(p) => (p.name.clone(), line - p.start + 1 + p.header),
            // The prelude, when its modules are not given (the browser).
            None if file == "prelude" => (file.to_string(), line),
            None => ("engine".to_string(), 0),
        }
    }

    /// Where a breakpoint on a line of the game's files stops, as a runtime
    /// (file, line): the line itself when it has a call, else the next line
    /// in the same file that has one (a comment, a blank line, a `defn` or
    /// `cond:` header stop on the code after them). None when no line from
    /// there to the end of the file can stop.
    fn stops_at(&self, rt: &ysc::Runtime, file: &str, line: u32) -> Option<(String, u32)> {
        // A line of the file's header (`!ys-0`) goes to its first line.
        let first = self
            .places
            .iter()
            .find(|p| p.name == file && line <= p.header)
            .map(|p| p.header + 1);
        let (rf, rl) = self.to_runtime(file, first.unwrap_or(line))?;
        let lines = rt.call_lines(&rf);
        // Nothing known about the file (not loaded yet): as it is.
        if lines.is_empty() {
            return Some((rf, rl));
        }
        let end = match self.places.iter().find(|p| p.name == file) {
            Some(p) => p.start + p.len,
            None => u32::MAX,
        };
        let at = lines.into_iter().find(|&l| l >= rl)?;
        (at < end).then_some((rf, at))
    }

    fn watch(&self, rt: &ysc::Runtime, break_next: bool) -> Watch {
        Watch {
            breakpoints: self
                .breakpoints
                .iter()
                .filter_map(|(f, l)| self.stops_at(rt, f, *l))
                .collect(),
            break_next,
            user: self
                .places
                .iter()
                .filter(|p| !p.name.starts_with("prelude/"))
                .map(|p| (p.runtime.clone(), p.start, p.start + p.len - 1))
                .collect(),
        }
    }

    pub fn paused(&self) -> bool {
        self.rec.is_some()
    }
}

/// A preview of a value: its printed form, cut short.
pub fn preview(v: &Value) -> String {
    let s = pr_str(v);
    if s.chars().count() <= PREVIEW {
        return s;
    }
    let mut cut: String = s.chars().take(PREVIEW).collect();
    cut.push('…');
    cut
}

impl crate::Instance {
    /// Turn the debugger on (or change it), or off with `"on": false`. `cfg` is
    /// `{"on": bool, "breakpoints": [{"file", "line"}], "break-next": bool,
    /// "places": [[runtime-file, file, start, len, header]]}`; keys left out
    /// keep their values. Answers the state (`debug_state`).
    pub fn debug(&mut self, cfg: &Json) -> Json {
        let on = cfg.get("on").and_then(Json::as_bool).unwrap_or(true);
        if !on {
            self.debug = None;
            self.rt.debug(None);
            return self.debug_state();
        }
        let fresh = self.debug.is_none();
        let s = self.debug.get_or_insert_with(Session::default);
        if let Some(ps) = cfg.get("places").and_then(Json::as_array) {
            s.places = ps
                .iter()
                .filter_map(|p| {
                    let p = p.as_array()?;
                    let num = |i: usize| p.get(i).and_then(Json::as_u64).map(|n| n as u32);
                    Some(Place {
                        runtime: p.first()?.as_str()?.to_string(),
                        name: p.get(1)?.as_str()?.to_string(),
                        start: num(2)?,
                        len: num(3)?,
                        header: num(4).unwrap_or(0),
                    })
                })
                .collect();
        }
        if let Some(bs) = cfg.get("breakpoints").and_then(Json::as_array) {
            s.breakpoints = bs
                .iter()
                .filter_map(|b| {
                    Some((
                        b.get("file")?.as_str()?.to_string(),
                        b.get("line")?.as_u64()? as u32,
                    ))
                })
                .collect();
            s.breakpoints.sort();
            s.breakpoints.dedup();
        }
        let break_next = match cfg.get("break-next").and_then(Json::as_bool) {
            Some(b) => b,
            None => self.rt.debug_watching().is_some_and(|w| w.break_next),
        };
        let watch = s.watch(&self.rt, break_next);
        if fresh {
            self.rt.debug(Some(watch));
        } else {
            self.rt.debug_watch(watch);
        }
        self.debug_state()
    }

    /// Is the game paused in the debugger (a recording to step through)?
    pub fn debug_paused(&self) -> bool {
        self.debug.as_ref().is_some_and(Session::paused)
    }

    /// After a load: the breakpoints move to the lines that now stop.
    pub(crate) fn debug_reloaded(&mut self) {
        if let Some(s) = &self.debug {
            let break_next = self.rt.debug_watching().is_some_and(|w| w.break_next);
            let w = s.watch(&self.rt, break_next);
            self.rt.debug_watch(w);
        }
    }

    /// After a call: keep the recording it made, if any (the game pauses).
    /// While already paused, a call the engine still makes (a redraw after a
    /// reload, a state request) keeps the recording being stepped through.
    pub(crate) fn debug_after_call(&mut self) {
        if let Some(s) = self.debug.as_mut()
            && let Some(rec) = self.rt.debug_take()
            && !rec.stops.is_empty()
            && s.rec.is_none()
        {
            s.rec = Some(rec);
            s.cursor = 0;
        }
    }

    /// Move through the recording: "into" (the next stop), "over" (the next
    /// in this function or the one it returns to), "out" (the next in the
    /// function it returns to), "back" (the stop before, stepping over calls) or "continue" (the
    /// next breakpoint). Past the end the game resumes (and, except on
    /// "continue", stops at the start of the next tick). Answers the state.
    pub fn debug_step(&mut self, how: &str) -> Json {
        let Some(s) = self.debug.as_mut() else {
            return self.debug_state();
        };
        let Some(rec) = &s.rec else {
            // Not paused: "pause" stops at the start of the next tick.
            if how != "continue" {
                let w = s.watch(&self.rt, true);
                self.rt.debug_watch(w);
            }
            return self.debug_state();
        };
        let cur = &rec.stops[s.cursor];
        let mine = rec.stops.iter().any(|st| st.user);
        let ok = |i: usize| !mine || rec.stops[i].user;
        let n = rec.stops.len();
        let next = match how {
            "into" => (s.cursor + 1..n).find(|&i| ok(i)),
            "over" => (s.cursor + 1..n).find(|&i| ok(i) && rec.stops[i].depth <= cur.depth),
            "out" => (s.cursor + 1..n).find(|&i| ok(i) && rec.stops[i].depth < cur.depth),
            "back" => (0..s.cursor)
                .rev()
                .find(|&i| ok(i) && rec.stops[i].depth <= cur.depth)
                .or(Some(s.cursor)),
            "first" => (0..n).find(|&i| ok(i)),
            "continue" => (s.cursor + 1..n).find(|&i| rec.stops[i].hit),
            _ => Some(s.cursor),
        };
        match next {
            Some(i) => s.cursor = i,
            None => {
                s.rec = None;
                s.cursor = 0;
                let w = s.watch(&self.rt, how != "continue");
                self.rt.debug_watch(w);
            }
        }
        self.debug_state()
    }

    /// `{"on", "paused", "breakpoints": [{"file", "line", "at"}], "stop"}`, where
    /// `stop` (while paused) is `{"index", "count", "truncated", "file",
    /// "line", "col", "func", "kind": "line"|"return", "value" (a return's),
    /// "hit", "locals": [{"name", "value"}], "stack": [{"name", "file",
    /// "line"}]}` with the innermost call first; values are previews.
    pub fn debug_state(&self) -> Json {
        let Some(s) = &self.debug else {
            return json!({"on": false, "paused": false});
        };
        // "at": the line it stops on (see `Session::stops_at`); null when
        // it can't stop.
        let bps: Vec<Json> = s
            .breakpoints
            .iter()
            .map(|(f, l)| {
                let at = s
                    .stops_at(&self.rt, f, *l)
                    .map(|(rf, rl)| s.to_game(&rf, rl).1);
                json!({"file": f, "line": l, "at": at})
            })
            .collect();
        let mut out = json!({"on": true, "paused": s.paused(), "breakpoints": bps});
        let Some(rec) = &s.rec else {
            return out;
        };
        let stop = &rec.stops[s.cursor];
        let at = self.rt.place(stop.pos);
        let (file, line) = s.to_game(&at.file, at.line);
        let mut stack = Vec::new();
        let mut frame = stop.frame;
        let mut where_ = (file.clone(), line);
        while let Some(f) = frame {
            let fi = &rec.frames[f as usize];
            stack.push(json!({"name": &*fi.name, "file": where_.0, "line": where_.1}));
            let call = self.rt.place(fi.call_pos);
            where_ = s.to_game(&call.file, call.line);
            frame = fi.parent;
        }
        let locals: Vec<Json> = stop
            .locals
            .iter()
            .map(|(n, v)| json!({"name": &**n, "value": preview(v)}))
            .collect();
        let mut st = json!({
            "index": s.cursor, "depth": stop.depth, "count": rec.stops.len(), "truncated": rec.truncated,
            "file": file, "line": line, "col": at.col, "func": at.func,
            "kind": match stop.kind { StopKind::Line => "line", StopKind::Return(_) => "return" },
            "hit": stop.hit, "locals": locals, "stack": stack,
        });
        if let StopKind::Return(v) = &stop.kind {
            st["value"] = json!(preview(v));
        }
        out["stop"] = st;
        out
    }

    /// A local at the current stop (or "%return", what the function
    /// returns), followed down `path` (keys and indexes), as JSON.
    pub fn debug_value(&self, name: &str, path: &Json) -> Option<Json> {
        let s = self.debug.as_ref()?;
        let rec = s.rec.as_ref()?;
        let stop = &rec.stops[s.cursor];
        let mut v = match (&stop.kind, name) {
            (StopKind::Return(v), "%return") => v.clone(),
            _ => stop.locals.iter().find(|(n, _)| &**n == name)?.1.clone(),
        };
        for k in path.as_array().into_iter().flatten() {
            let key = match k {
                Json::String(s) => Value::str(s),
                Json::Number(n) => Value::Int(n.as_i64()?),
                _ => return None,
            };
            let mut next = ysc::core::get3(&v, &key, Value::Nil);
            if next.is_nil()
                && let Json::String(s) = k
            {
                next = ysc::core::get3(&v, &Value::kw(s), Value::Nil);
            }
            v = next;
        }
        Some(to_json(&v))
    }
}
