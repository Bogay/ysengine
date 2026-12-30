//! ysc's profile as the engine shows it: the rows and call tree of
//! `profile_take_all` with places in the game's files, the report
//! (`--profile-out`, the browser's profile.json), collapsed stacks, a flame
//! graph (SVG) and Chrome trace events. The desktop (crates/gay-core/src/profiler.rs,
//! which writes the files) and the browser (web/engine) use the same code.

use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::fmt::Write as _;

/// Calls `--trace` keeps on its timeline (the last ones).
pub const TRACE_CALLS: usize = 500_000;

/// One function's numbers (times in ms); in the report
/// `{"name" "file" "line" "calls" "total-ms" "self-ms"}`.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct Row {
    pub name: String,
    /// `main.ys`, `src/enemy.ys`, `prelude/30-input.ys` ..., or `engine`
    /// for the engine's own YS (the driver and the per-tick programs).
    pub file: String,
    /// 1-based; 0 when unknown.
    pub line: u32,
    pub calls: u64,
    pub total_ms: f64,
    pub self_ms: f64,
    /// For a `defkernel`: the part of its calls (0 to 1) that the plain function answered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kernel_plain: Option<f64>,
}

/// Rows from gay-ys-host's JSON rows, each runtime place (`file`, `line`)
/// mapped by `place` (None: the engine's own code). Rows that land on the
/// same function and place add up; most self time first.
pub fn rows(json: &Value, place: impl Fn(&str, u32) -> Option<(String, u32)>) -> Vec<Row> {
    merge(json.as_array().into_iter().flatten().map(|r| {
        let line = r["line"].as_u64().unwrap_or(0) as u32;
        let (file, line) = place(r["file"].as_str().unwrap_or(""), line).unwrap_or_else(|| ("engine".into(), 0));
        Row {
            name: r["name"].as_str().unwrap_or("?").to_string(),
            file,
            line,
            calls: r["calls"].as_u64().unwrap_or(0),
            total_ms: r["total-ms"].as_f64().unwrap_or(0.0),
            self_ms: r["self-ms"].as_f64().unwrap_or(0.0),
            kernel_plain: r["kernel-plain"].as_f64(),
        }
    }))
}

/// Add up the rows of the same function and place; most self time first.
pub fn merge(rows: impl IntoIterator<Item = Row>) -> Vec<Row> {
    let mut out: Vec<Row> = Vec::new();
    let mut index: HashMap<(String, String, u32), usize> = HashMap::new();
    for r in rows {
        match index.get(&(r.name.clone(), r.file.clone(), r.line)) {
            Some(&i) => {
                out[i].calls += r.calls;
                out[i].total_ms += r.total_ms;
                out[i].self_ms += r.self_ms;
            }
            None => {
                index.insert((r.name.clone(), r.file.clone(), r.line), out.len());
                out.push(r);
            }
        }
    }
    out.sort_by(|a, b| b.self_ms.total_cmp(&a.self_ms).then_with(|| a.name.cmp(&b.name)));
    out
}

/// One call path of the call tree: `parent` is an index into the same
/// list (parents first), None at the top. Times in ms.
#[derive(Clone, Debug, PartialEq)]
pub struct StackNode {
    pub parent: Option<usize>,
    pub name: String,
    pub file: String,
    pub line: u32,
    pub calls: u64,
    pub total_ms: f64,
    pub self_ms: f64,
}

impl StackNode {
    /// `name main.ys:12` (or the name alone when the place is unknown).
    pub fn label(&self) -> String {
        match (self.file.is_empty(), self.line) {
            (true, _) => self.name.clone(),
            (false, 0) => format!("{} {}", self.name, self.file),
            (false, l) => format!("{} {}:{l}", self.name, self.file),
        }
    }
}

/// Everything a profile take gives: the rows, the call tree, and the
/// timeline while tracing (`calls`: (node, start ms, length ms);
/// `spans`: (name, start ms, length ms), the ticks).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Profile {
    pub rows: Vec<Row>,
    pub stacks: Vec<StackNode>,
    pub calls: Vec<(usize, f64, f64)>,
    pub spans: Vec<(String, f64, f64)>,
    /// Calls the timeline left out (beyond its cap).
    pub dropped: u64,
    /// Ticks the profile covers (set by `Game::profile_take_all`).
    pub ticks: u64,
}

impl Profile {
    /// From gay-ys-host's `profile_take_all` JSON, each runtime place mapped
    /// by `place` (None: the engine's own code) as in [`rows`].
    pub fn from_json(v: &Value, place: impl Fn(&str, u32) -> Option<(String, u32)>) -> Profile {
        let rows = rows(&v["functions"], &place);
        let stacks = v["stacks"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|n| {
                let line = n["line"].as_u64().unwrap_or(0) as u32;
                let (file, line) = place(n["file"].as_str().unwrap_or(""), line)
                    .unwrap_or_else(|| ("engine".into(), 0));
                StackNode {
                    parent: n["parent"].as_u64().map(|p| p as usize),
                    name: n["name"].as_str().unwrap_or("?").to_string(),
                    file,
                    line,
                    calls: n["calls"].as_u64().unwrap_or(0),
                    total_ms: n["total-ms"].as_f64().unwrap_or(0.0),
                    self_ms: n["self-ms"].as_f64().unwrap_or(0.0),
                }
            })
            .collect();
        let triple = |c: &Value| {
            (
                c[0].clone(),
                c[1].as_f64().unwrap_or(0.0),
                c[2].as_f64().unwrap_or(0.0),
            )
        };
        let calls = v["calls"]
            .as_array()
            .into_iter()
            .flatten()
            .map(triple)
            .filter_map(|(n, a, b)| Some((n.as_u64()? as usize, a, b)))
            .collect();
        let spans = v["spans"]
            .as_array()
            .into_iter()
            .flatten()
            .map(triple)
            .map(|(n, a, b)| (n.as_str().unwrap_or("").to_string(), a, b))
            .collect();
        let mut p = Profile {
            rows: Vec::new(),
            stacks: Vec::new(),
            calls,
            spans,
            dropped: v["dropped"].as_u64().unwrap_or(0),
            ticks: 0,
        };
        // Two runtime places can land on one place in the game's files
        // (code loaded again, as a hot reload does), so the timeline's
        // calls move with their nodes.
        let moved = p.add_stacks(stacks, &mut HashMap::new());
        p.calls.retain_mut(|c| match moved.get(c.0) {
            Some(&m) => {
                c.0 = m;
                true
            }
            None => false,
        });
        p.rows = rows;
        p
    }

    /// Add `later` (counted after this one, as after a full restart) to it.
    pub fn merge(mut self, later: Profile) -> Profile {
        self.rows = merge(std::mem::take(&mut self.rows).into_iter().chain(later.rows));
        let mut index = HashMap::new();
        let old = std::mem::take(&mut self.stacks);
        self.add_stacks(old, &mut index);
        let n = self.add_stacks(later.stacks, &mut index);
        self.calls
            .extend(later.calls.into_iter().map(|(i, a, b)| (n[i], a, b)));
        self.spans.extend(later.spans);
        self.dropped += later.dropped;
        self.ticks += later.ticks;
        self
    }

    /// Add nodes (parents first), adding up the ones on the same path;
    /// answers where each went.
    fn add_stacks(
        &mut self,
        nodes: Vec<StackNode>,
        index: &mut HashMap<(Option<usize>, String, String, u32), usize>,
    ) -> Vec<usize> {
        let mut moved = Vec::with_capacity(nodes.len());
        for mut n in nodes {
            n.parent = n.parent.and_then(|p| moved.get(p).copied());
            let key = (n.parent, n.name.clone(), n.file.clone(), n.line);
            match index.get(&key) {
                Some(&i) => {
                    let m: &mut StackNode = &mut self.stacks[i];
                    m.calls += n.calls;
                    m.total_ms += n.total_ms;
                    m.self_ms += n.self_ms;
                    moved.push(i);
                }
                None => {
                    index.insert(key, self.stacks.len());
                    moved.push(self.stacks.len());
                    self.stacks.push(n);
                }
            }
        }
        moved
    }

    /// The call path of node `i`, outermost first.
    fn path(&self, i: usize) -> Vec<usize> {
        let mut out = vec![i];
        let mut at = self.stacks[i].parent;
        while let Some(p) = at {
            out.push(p);
            at = self.stacks[p].parent;
        }
        out.reverse();
        out
    }

    /// Collapsed stacks, one line per path with self time:
    /// `outer main.ys:3;inner main.ys:9 1234` (microseconds), the format
    /// speedscope, inferno and flamegraph.pl read.
    pub fn folded(&self) -> String {
        let labels: Vec<String> = self
            .stacks
            .iter()
            .map(|n| n.label().replace(';', ":"))
            .collect();
        let mut out = String::new();
        for (i, n) in self.stacks.iter().enumerate() {
            let us = (n.self_ms * 1000.0).round() as u64;
            if us == 0 {
                continue;
            }
            let path: Vec<&str> = self
                .path(i)
                .into_iter()
                .map(|j| labels[j].as_str())
                .collect();
            let _ = writeln!(out, "{} {us}", path.join(";"));
        }
        out
    }

    /// A flame graph as a standalone SVG: the outermost calls at the
    /// bottom, each box as wide as its total time; hovering a box shows its
    /// numbers.
    pub fn flame_svg(&self, title: &str, ticks: u64) -> String {
        const W: f64 = 1200.0;
        const ROW: f64 = 17.0;
        const PAD: f64 = 10.0;
        const TOP: f64 = 46.0;
        let mut kids: Vec<Vec<usize>> = vec![Vec::new(); self.stacks.len()];
        let mut roots = Vec::new();
        for (i, n) in self.stacks.iter().enumerate() {
            match n.parent {
                Some(p) => kids[p].push(i),
                None => roots.push(i),
            }
        }
        let by_label = |v: &mut Vec<usize>| {
            v.sort_by(|&a, &b| self.stacks[a].label().cmp(&self.stacks[b].label()));
        };
        by_label(&mut roots);
        kids.iter_mut().for_each(by_label);
        let all: f64 = roots.iter().map(|&r| self.stacks[r].total_ms).sum();
        let depth = (0..self.stacks.len())
            .map(|i| self.path(i).len())
            .max()
            .unwrap_or(0);
        let h = TOP + (depth as f64 + 1.0) * ROW + PAD * 2.0;
        let scale = if all > 0.0 {
            (W - 2.0 * PAD) / all
        } else {
            0.0
        };
        let per = ticks.max(1) as f64;
        let mut boxes = String::new();
        // (node, x, depth); the root row is the whole profile.
        let mut todo: Vec<(usize, f64, usize)> = Vec::new();
        let mut x = PAD;
        for &r in &roots {
            todo.push((r, x, 1));
            x += self.stacks[r].total_ms * scale;
        }
        let base = h - PAD - ROW;
        let _ = writeln!(
            boxes,
            "<g><title>all: {:.3} ms in YS functions{}</title><rect x=\"{PAD}\" y=\"{base}\" width=\"{:.2}\" height=\"{}\" fill=\"#c8c8d0\" rx=\"2\"/><text x=\"{}\" y=\"{}\">all</text></g>",
            all / per,
            if ticks > 0 { " per tick" } else { "" },
            W - 2.0 * PAD,
            ROW - 1.0,
            PAD + 3.0,
            base + 12.0
        );
        while let Some((i, x, d)) = todo.pop() {
            let n = &self.stacks[i];
            let w = n.total_ms * scale;
            if w < 0.3 {
                continue;
            }
            let y = base - d as f64 * ROW;
            let label = n.label();
            let pct = if all > 0.0 {
                100.0 * n.total_ms / all
            } else {
                0.0
            };
            let chars = ((w - 6.0) / 7.0).floor().max(0.0) as usize;
            let text = esc(&if chars >= label.chars().count() {
                label.clone()
            } else if chars > 2 {
                label.chars().take(chars - 2).collect::<String>() + ".."
            } else {
                String::new()
            });
            let label = esc(&label);
            let _ = write!(
                boxes,
                "<g><title>{label}\n{:.4} ms total, {:.4} ms self, {} calls{} ({pct:.1}%)</title><rect x=\"{x:.2}\" y=\"{y}\" width=\"{w:.2}\" height=\"{}\" fill=\"{}\" rx=\"2\"/><text x=\"{:.2}\" y=\"{}\">{text}</text></g>\n",
                n.total_ms / per,
                n.self_ms / per,
                fmt_calls(n.calls as f64 / per),
                if ticks > 0 { " per tick" } else { "" },
                ROW - 1.0,
                color(&n.name, &n.file),
                x + 3.0,
                y + 12.0
            );
            let mut cx = x;
            for &k in &kids[i] {
                todo.push((k, cx, d + 1));
                cx += self.stacks[k].total_ms * scale;
            }
        }
        format!(
            "<?xml version=\"1.0\" standalone=\"no\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{W}\" height=\"{h}\" viewBox=\"0 0 {W} {h}\" font-family=\"monospace\" font-size=\"12\">\n<rect width=\"100%\" height=\"100%\" fill=\"#f8f8f4\"/>\n<text x=\"{PAD}\" y=\"22\" font-size=\"16\">{}</text>\n<text x=\"{PAD}\" y=\"38\" fill=\"#555\">{}: box width is total time, outermost calls at the bottom; hover a box for its numbers</text>\n{boxes}</svg>\n",
            esc(title),
            if ticks > 0 {
                format!(
                    "{ticks} ticks, {:.3} ms in YS functions per tick",
                    all / per
                )
            } else {
                format!("{all:.3} ms in YS functions")
            },
        )
    }

    /// The timeline as Chrome trace events (JSON), which Perfetto
    /// (ui.perfetto.dev) and chrome://tracing open: one slice per tick and
    /// per YS call, times in microseconds from the first.
    pub fn trace_json(&self, title: &str) -> Value {
        let t0 = self
            .calls
            .iter()
            .map(|c| c.1)
            .chain(self.spans.iter().map(|s| s.1))
            .fold(f64::INFINITY, f64::min);
        let t0 = if t0.is_finite() { t0 } else { 0.0 };
        let us = |ms: f64| ((ms - t0) * 1000.0 * 1000.0).round() / 1000.0;
        let dur = |ms: f64| (ms * 1000.0 * 1000.0).round() / 1000.0;
        // (start, length, depth: ticks -1 and calls from 0, event)
        let mut slices: Vec<(f64, f64, i64, Value)> =
            Vec::with_capacity(self.calls.len() + self.spans.len());
        for (name, start, d) in &self.spans {
            slices.push((*start, *d, -1, json!({"name": name, "cat": "tick", "ph": "X", "ts": us(*start), "dur": dur(*d), "pid": 1, "tid": 1})));
        }
        let mut depth = vec![0i64; self.stacks.len()];
        for (i, n) in self.stacks.iter().enumerate() {
            depth[i] = n.parent.map_or(0, |p| depth[p] + 1);
        }
        for &(i, start, d) in &self.calls {
            let Some(n) = self.stacks.get(i) else {
                continue;
            };
            let at = if n.line > 0 {
                format!("{}:{}", n.file, n.line)
            } else {
                n.file.clone()
            };
            slices.push((
                start,
                d,
                depth[i],
                json!({"name": n.name, "cat": "ys", "ph": "X", "ts": us(start), "dur": dur(d), "pid": 1, "tid": 1, "args": {"at": at}}),
            ));
        }
        // Outer slices before the ones inside them (a call as long as its
        // caller on a coarse clock: the shallower first).
        slices.sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then(b.1.total_cmp(&a.1))
                .then(a.2.cmp(&b.2))
        });
        let mut events = vec![
            json!({"name": "process_name", "ph": "M", "pid": 1, "args": {"name": title}}),
            json!({"name": "thread_name", "ph": "M", "pid": 1, "tid": 1, "args": {"name": "YS"}}),
        ];
        events.extend(slices.into_iter().map(|s| s.3));
        json!({"traceEvents": events, "displayTimeUnit": "ms", "otherData": {"dropped-calls": self.dropped}})
    }
}

/// What the report holds besides the sections later code adds.
pub struct ReportBase<'a> {
    /// `ysc 0.2.0`.
    pub runtime: String,
    pub profile: &'a Profile,
    /// `Gpu::gpu_time_take`: (ms, frames), None when the GPU has no
    /// timestamp queries; the outer None when nothing was drawn.
    pub gpu: Option<Option<(f64, u64)>>,
}

/// The profile as one JSON object for tools and agents (`--profile-out`,
/// `{cmd: profile, report: true}`). Keys are kebab-case with the unit in
/// the name; times are totals over the run (divide by `ticks` for per
/// tick). Other sections (`frames`, `memory`) are inserted by the caller.
///
/// - `version` (1), `runtime`, `ticks`, `ys-ms` (self time of every YS
///   function: the time in YS)
/// - `functions`: `[{name, file, line, calls, total-ms, self-ms}]`, all of
///   them, most self time first (a `defkernel` has `kernel-plain` too, the part of its calls
///   that ran as the plain function)
/// - `stacks`: the call tree, `[{id, parent, name, file, line, calls,
///   total-ms, self-ms}]`, parents first (`parent` is an `id`, null at the
///   top)
/// - `gpu`: `{timed, frames, ms-per-frame}` (`timed` false: the GPU has no
///   timestamp queries), null when nothing was drawn
pub fn report(b: ReportBase) -> Map<String, Value> {
    let p = b.profile;
    let mut m = Map::new();
    m.insert("version".into(), json!(1));
    m.insert("runtime".into(), json!(b.runtime));
    m.insert("ticks".into(), json!(p.ticks));
    m.insert(
        "ys-ms".into(),
        json!(p.rows.iter().map(|r| r.self_ms).sum::<f64>()),
    );
    m.insert(
        "functions".into(),
        json!(p.rows),
    );
    m.insert(
        "stacks".into(),
        Value::Array(
            p.stacks
                .iter()
                .enumerate()
                .map(|(i, n)| {
                    json!({
                        "id": i, "parent": n.parent, "name": n.name, "file": n.file, "line": n.line,
                        "calls": n.calls, "total-ms": n.total_ms, "self-ms": n.self_ms,
                    })
                })
                .collect(),
        ),
    );
    m.insert(
        "gpu".into(),
        match b.gpu {
            None => Value::Null,
            Some(None) => json!({"timed": false}),
            Some(Some((ms, frames))) => json!({
                "timed": true, "frames": frames,
                "ms-per-frame": if frames > 0 { json!(ms / frames as f64) } else { Value::Null },
            }),
        },
    );
    m
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Calls per tick: `3`, or `2.5`.
pub fn fmt_calls(c: f64) -> String {
    if c.fract() == 0.0 {
        format!("{c:.0}")
    } else {
        format!("{c:.1}")
    }
}

/// A warm color per function (the same name always gets the same one);
/// the prelude's and the engine's own functions are paler.
fn color(name: &str, file: &str) -> String {
    let h = name
        .bytes()
        .fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
    let (r, g, b) = (205 + (h % 50), 80 + ((h >> 8) % 120), 40 + ((h >> 16) % 50));
    if file.starts_with("prelude/") || file == "engine" {
        format!("rgb({},{},{})", (r + 255) / 2, (g + 255) / 2, (b + 255) / 2)
    } else {
        format!("rgb({r},{g},{b})")
    }
}

/// Line `line` of the prelude program (`!ys-0` and then the modules, in
/// load order: `(file name, lines)`) as (`prelude/<module>.ys`, line in it).
pub fn prelude_place_in<'a>(modules: impl IntoIterator<Item = (&'a str, u32)>, line: u32) -> Option<(String, u32)> {
    // Line 1 is the `!ys-0` header.
    let mut n = line.checked_sub(1)?;
    for (file, lines) in modules {
        if n >= 1 && n <= lines {
            return Some((format!("prelude/{file}"), n));
        }
        n = n.checked_sub(lines)?;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Profile {
        let v = json!({
            "functions": [
                {"name": "update", "file": "ys", "line": 12, "calls": 2, "total-ms": 3.0, "self-ms": 1.0},
                {"name": "hit", "file": "ys", "line": 20, "calls": 4, "total-ms": 2.0, "self-ms": 2.0},
            ],
            "stacks": [
                {"parent": null, "name": "update", "file": "ys", "line": 12, "calls": 2, "total-ms": 3.0, "self-ms": 1.0},
                {"parent": 0, "name": "hit", "file": "ys", "line": 20, "calls": 4, "total-ms": 2.0, "self-ms": 2.0},
            ],
            "calls": [[1, 10.5, 0.5], [0, 10.0, 1.5]],
            "spans": [["tick 1", 9.9, 1.7]],
            "dropped": 3,
        });
        let mut p = Profile::from_json(&v, |f, l| (f == "ys").then(|| ("main.ys".to_string(), l)));
        p.ticks = 2;
        p
    }

    #[test]
    fn folded_stacks_and_flame_svg() {
        let p = sample();
        assert_eq!(
            p.folded(),
            "update main.ys:12 1000\nupdate main.ys:12;hit main.ys:20 2000\n"
        );
        let svg = p.flame_svg("Pong <test>: flame graph", 2);
        assert!(svg.starts_with("<?xml"), "{svg}");
        assert!(
            svg.contains("Pong &lt;test&gt;"),
            "titles are escaped: {svg}"
        );
        assert!(svg.contains("hit main.ys:20"), "{svg}");
        // Per tick: hit is 1 ms total and 2 calls a tick.
        assert!(
            svg.contains("1.0000 ms total, 1.0000 ms self, 2 calls per tick"),
            "{svg}"
        );
    }

    #[test]
    fn trace_events_are_relative_and_nested_outer_first() {
        let t = sample().trace_json("Pong");
        let ev = t["traceEvents"].as_array().unwrap();
        assert_eq!(ev[0]["ph"], "M");
        let slices: Vec<(&str, f64, f64)> = ev
            .iter()
            .filter(|e| e["ph"] == "X")
            .map(|e| {
                (
                    e["name"].as_str().unwrap(),
                    e["ts"].as_f64().unwrap(),
                    e["dur"].as_f64().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            slices,
            [
                ("tick 1", 0.0, 1700.0),
                ("update", 100.0, 1500.0),
                ("hit", 600.0, 500.0)
            ]
        );
        assert_eq!(ev.last().unwrap()["args"]["at"], "main.ys:20");
        assert_eq!(t["otherData"]["dropped-calls"], 3);
    }

    #[test]
    fn merge_adds_up_paths_and_moves_the_timeline() {
        let p = sample().merge(sample());
        assert_eq!(p.stacks.len(), 2);
        assert_eq!((p.stacks[1].calls, p.stacks[1].parent), (8, Some(0)));
        assert_eq!(p.calls.len(), 4);
        assert!(p.calls.iter().all(|c| c.0 < 2));
        assert_eq!((p.rows.len(), p.ticks, p.dropped), (2, 4, 6));
    }

    #[test]
    fn calls_follow_nodes_that_land_on_one_place() {
        // update loaded twice (a hot reload): two runtime nodes, one place.
        let v = json!({
            "stacks": [
                {"parent": null, "name": "update", "file": "ys", "line": 12, "calls": 1, "total-ms": 1.0, "self-ms": 0.5},
                {"parent": null, "name": "update", "file": "ys", "line": 30, "calls": 1, "total-ms": 1.0, "self-ms": 0.5},
                {"parent": 1, "name": "hit", "file": "ys", "line": 40, "calls": 1, "total-ms": 0.5, "self-ms": 0.5},
            ],
            "calls": [[0, 1.0, 1.0], [1, 5.0, 1.0], [2, 5.2, 0.5]],
        });
        let p = Profile::from_json(&v, |_, _| Some(("main.ys".to_string(), 12)));
        assert_eq!(p.stacks.len(), 2);
        assert_eq!(p.stacks[1].name, "hit");
        let names: Vec<&str> = p.calls.iter().map(|c| p.stacks[c.0].name.as_str()).collect();
        assert_eq!(names, ["update", "update", "hit"]);
    }

    #[test]
    fn report_has_every_function_and_the_tree() {
        let p = sample();
        let r = report(ReportBase { runtime: "ysc test".into(), profile: &p, gpu: Some(Some((3.0, 2))) });
        assert_eq!(r["version"], 1);
        assert_eq!(r["ticks"], 2);
        assert_eq!(r["ys-ms"], 3.0);
        assert_eq!(r["functions"].as_array().unwrap().len(), 2);
        assert_eq!(r["stacks"][1]["parent"], 0);
        assert_eq!(r["stacks"][1]["id"], 1);
        assert_eq!(r["gpu"]["ms-per-frame"], 1.5);
        let r = report(ReportBase { runtime: "ysc test".into(), profile: &p, gpu: Some(None) });
        assert_eq!(r["gpu"], json!({"timed": false}));
    }

    #[test]
    fn prelude_lines_name_modules() {
        let m = [("00-core.ys", 3), ("10-math.ys", 5)];
        assert_eq!(prelude_place_in(m, 2), Some(("prelude/00-core.ys".to_string(), 1)));
        assert_eq!(prelude_place_in(m, 4), Some(("prelude/00-core.ys".to_string(), 3)));
        assert_eq!(prelude_place_in(m, 5), Some(("prelude/10-math.ys".to_string(), 1)));
        assert_eq!(prelude_place_in(m, 1), None);
        assert_eq!(prelude_place_in(m, 10), None);
    }
}
