//! `--profile`: ysc's per-function profile (crates/gay-ys/src/profile.rs) as
//! the engine shows it, with places in the game's files and the prelude's
//! modules, and the table `run --profile` and `shot --profile` print.
//!
//! Also the files `--profile-out` (the JSON report), `--flame` (a flame
//! graph, SVG or folded stacks) and `--trace` (Chrome trace events, for
//! Perfetto) write from the call tree and the timeline.
//!
//! The profile itself (rows, call tree, report, folded stacks, flame graph,
//! trace events) is gay_ys_host::profile, which the browser uses too.

pub use gay_ys_host::profile::*;
use serde_json::{Map, Value};
use std::fmt::Write as _;
use std::path::PathBuf;

/// The profile files `run` and `shot` write when the run ends; any of
/// them turns the profiler on, as `--profile` does.
#[derive(Clone, Debug, Default)]
pub struct Opts {
    /// `--profile-out FILE.json`: the report ([`report`]).
    pub out: Option<PathBuf>,
    /// `--flame FILE.svg|FILE.folded`.
    pub flame: Option<PathBuf>,
    /// `--trace FILE.json`.
    pub trace: Option<PathBuf>,
}

impl Opts {
    pub fn any(&self) -> bool {
        self.out.is_some() || self.flame.is_some() || self.trace.is_some()
    }
}

/// Write the files `opts` asks for. `title` names the game.
pub fn write_files(
    opts: &Opts,
    title: &str,
    report: &Map<String, Value>,
    p: &Profile,
) -> anyhow::Result<()> {
    let ticks = p.ticks;
    use anyhow::Context;
    let write = |path: &PathBuf, text: &str| {
        if let Some(d) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(d).with_context(|| format!("creating {}", d.display()))?;
        }
        std::fs::write(path, text).with_context(|| format!("writing {}", path.display()))
    };
    if let Some(f) = &opts.out {
        write(f, &report_text(report))?;
        crate::note!("profile report: {}", f.display());
    }
    if let Some(f) = &opts.flame {
        let folded = f
            .extension()
            .is_some_and(|e| !e.eq_ignore_ascii_case("svg"));
        let text = if folded {
            p.folded()
        } else {
            p.flame_svg(&format!("{title}: flame graph"), ticks)
        };
        write(f, &text)?;
        crate::note!("flame graph: {}", f.display());
    }
    if let Some(f) = &opts.trace {
        write(f, &serde_json::to_string(&p.trace_json(title))?)?;
        let note = if p.dropped > 0 {
            format!(
                " (the last {} calls; {} earlier ones dropped)",
                p.calls.len(),
                p.dropped
            )
        } else {
            String::new()
        };
        crate::note!(
            "trace: {}{note}; open it at https://ui.perfetto.dev",
            f.display()
        );
    }
    Ok(())
}

/// The report as `--profile-out` writes it: the short keys first (`version`,
/// `ticks`, `gpu` ...), so the head of the file is the summary, then the
/// big sections (`frames`) pretty-printed and each list with one item per line, so `head`, `grep` and line-based tools see
/// whole rows.
pub fn report_text(report: &Map<String, Value>) -> String {
    // Short: fits a line (a sum, `gpu`); a section such as `frames` comes
    // after them, pretty-printed.
    let (lists, short): (Vec<_>, Vec<_>) = report
        .iter()
        .partition(|(_, v)| v.is_array() || v.to_string().len() > 200);
    let mut out = String::from("{\n");
    let n = report.len();
    let mut i = 0;
    let (lists, sections): (Vec<_>, Vec<_>) = lists.into_iter().partition(|(_, v)| v.is_array());
    for (k, v) in short.into_iter().chain(sections).chain(lists) {
        i += 1;
        let comma = if i < n { "," } else { "" };
        let key = Value::String(k.clone());
        match v.as_array() {
            Some(items) if !items.is_empty() => {
                let _ = writeln!(out, "{key}: [");
                for (j, item) in items.iter().enumerate() {
                    let c = if j + 1 < items.len() { "," } else { "" };
                    let _ = writeln!(out, "  {item}{c}");
                }
                let _ = writeln!(out, "]{comma}");
            }
            _ if v.to_string().len() > 200 => {
                let text = serde_json::to_string_pretty(v).unwrap_or_default();
                let _ = writeln!(out, "{key}: {text}{comma}");
            }
            _ => {
                let _ = writeln!(out, "{key}: {v}{comma}");
            }
        }
    }
    out.push_str("}\n");
    out
}

/// Line `line` of the prelude program (`!ys-0` and then the modules, see
/// game.rs) as (`prelude/<module>.ys`, line in it).
pub fn prelude_place(line: u32) -> Option<(String, u32)> {
    prelude_place_in(crate::game::PRELUDE_DOCS.iter().map(|(file, src, _)| (*file, src.lines().count() as u32)), line)
}

/// The GPU's share for `--profile`: (ms, frames) from `Gpu::gpu_time_take`,
/// or None when the adapter has no timestamp queries.
pub fn gpu_line(t: Option<(f64, u64)>) -> String {
    match t {
        Some((ms, frames)) if frames > 0 => {
            format!("gpu: {:.3} ms per frame over {frames} frames drawn", ms / frames as f64)
        }
        Some(_) => "gpu: no frames timed yet".into(),
        None => "gpu: not timed (this GPU or driver has no timestamp queries)".into(),
    }
}

/// The rows most self time first, `limit` of them, as a table; with `ticks`
/// > 0 the numbers are per tick.
pub fn table(rows: &[Row], ticks: u64, limit: usize) -> String {
    let per = ticks.max(1) as f64;
    let all_self: f64 = rows.iter().map(|r| r.self_ms).sum();
    let mut out = String::new();
    let unit = if ticks > 0 { " per tick" } else { "" };
    out.push_str(&format!(
        "profile: {ticks} ticks, {:.2} ms in YS functions{unit}\n",
        all_self / per
    ));
    out.push_str(&format!(
        "{:>9} {:>9} {:>6} {:>9}  {:<28} {}\n",
        "self ms", "total ms", "self%", "calls", "function", "defined at"
    ));
    for r in rows.iter().take(limit) {
        let place = if r.line > 0 { format!("{}:{}", r.file, r.line) } else { r.file.clone() };
        let pct = if all_self > 0.0 { 100.0 * r.self_ms / all_self } else { 0.0 };
        let calls = fmt_calls(r.calls as f64 / per);
        let name = match r.kernel_plain {
            None => r.name.clone(),
            Some(p) if p < 0.005 => format!("{} (kernel)", r.name),
            Some(p) => format!("{} (kernel, {:.0}% plain)", r.name, p * 100.0),
        };
        out.push_str(&format!(
            "{:>9.4} {:>9.4} {:>5.1}% {:>9}  {:<28} {}\n",
            r.self_ms / per,
            r.total_ms / per,
            pct,
            calls,
            name,
            place
        ));
    }
    if rows.len() > limit {
        out.push_str(&format!("... and {} more functions\n", rows.len() - limit));
    }
    out.push_str(&format!(
        "(times and calls{unit}; a function's self time includes the built-ins it calls)\n"
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rows_map_places_and_merge() {
        let json = json!([
            {"name": "update", "file": "ys", "line": 12, "calls": 2, "total-ms": 3.0, "self-ms": 1.0},
            {"name": "update", "file": "ys", "line": 12, "calls": 1, "total-ms": 1.0, "self-ms": 0.5},
            {"name": "engine-tick", "file": "ys-eval", "line": 3, "calls": 3, "total-ms": 5.0, "self-ms": 2.0},
        ]);
        let rows = rows(&json, |f, l| (f == "ys").then(|| ("main.ys".to_string(), l - 10)));
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].name.as_str(), rows[0].file.as_str(), rows[0].line), ("engine-tick", "engine", 0));
        assert_eq!((rows[1].file.as_str(), rows[1].line, rows[1].calls), ("main.ys", 2, 3));
        assert_eq!(rows[1].self_ms, 1.5);
        let t = table(&rows, 3, 1);
        assert!(t.contains("engine-tick"), "{t}");
        assert!(t.contains("... and 1 more"), "{t}");
    }

    #[test]
    fn report_file_puts_the_summary_first() {
        let v = json!({
            "functions": [{"name": "hit", "file": "ys", "line": 20, "calls": 4, "total-ms": 2.0, "self-ms": 2.0}],
            "stacks": [{"parent": null, "name": "hit", "file": "ys", "line": 20, "calls": 4, "total-ms": 2.0, "self-ms": 2.0}],
        });
        let p = Profile::from_json(&v, |f, l| (f == "ys").then(|| ("main.ys".to_string(), l)));
        let r = report(ReportBase { runtime: "ysc test".into(), profile: &p, gpu: Some(None) });
        assert_eq!(r["gpu"], json!({"timed": false}));
        // The file: the summary first, one function per line, and still JSON.
        let text = report_text(&r);
        let lines: Vec<&str> = text.lines().collect();
        // One summary key per line (in either key order: preserve_order or not).
        assert!(lines[1..6].contains(&"\"gpu\": {\"timed\":false},"), "{text}");
        assert!(lines[2..6].iter().all(|l| !l.contains('[')), "{text}");
        assert!(lines.iter().any(|l| l.starts_with("  {") && l.contains("\"name\":\"hit\"")), "{text}");
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), Value::Object(r.clone()));
        // A big section goes after the summary.
        let mut r = r;
        r.insert("frames".into(), json!({"ticks": vec![json!({"tick": 1, "tick-ms": 0.5}); 20]}));
        let text = report_text(&r);
        assert!(text.find("\"version\"").unwrap() < text.find("\"frames\"").unwrap(), "{text}");
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), Value::Object(r));
    }

    #[test]
    fn prelude_lines_name_modules() {
        let (first, src, _) = crate::game::PRELUDE_DOCS[0];
        assert_eq!(prelude_place(2), Some((format!("prelude/{first}"), 1)));
        let n = src.lines().count() as u32;
        let (second, _, _) = crate::game::PRELUDE_DOCS[1];
        assert_eq!(prelude_place(n + 2), Some((format!("prelude/{second}"), 1)));
        assert_eq!(prelude_place(1), None);
    }
}
