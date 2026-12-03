//! `--profile`: ysc's per-function profile (crates/ysc/src/profile.rs) as
//! the engine shows it, with places in the game's files and the prelude's
//! modules, and the table `run --profile` and `shot --profile` print.

use serde_json::{Value, json};
use std::collections::HashMap;

/// One function's numbers (times in ms).
#[derive(Clone, Debug, PartialEq)]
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
}

impl Row {
    /// `{"name", "file", "line", "calls", "total-ms", "self-ms"}`.
    pub fn to_json(&self) -> Value {
        json!({
            "name": self.name, "file": self.file, "line": self.line, "calls": self.calls,
            "total-ms": self.total_ms, "self-ms": self.self_ms,
        })
    }
}

/// Rows from ysc-host's JSON rows, each runtime place (`file`, `line`)
/// mapped by `place` (None: the engine's own code). Rows that land on the
/// same function and place add up; most self time first.
pub fn rows(json: &Value, place: impl Fn(&str, u32) -> Option<(String, u32)>) -> Vec<Row> {
    merge(json.as_array().into_iter().flatten().map(|r| {
        let line = r["line"].as_u64().unwrap_or(0) as u32;
        let (file, line) =
            place(r["file"].as_str().unwrap_or(""), line).unwrap_or_else(|| ("engine".into(), 0));
        Row {
            name: r["name"].as_str().unwrap_or("?").to_string(),
            file,
            line,
            calls: r["calls"].as_u64().unwrap_or(0),
            total_ms: r["total-ms"].as_f64().unwrap_or(0.0),
            self_ms: r["self-ms"].as_f64().unwrap_or(0.0),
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
    out.sort_by(|a, b| {
        b.self_ms
            .total_cmp(&a.self_ms)
            .then_with(|| a.name.cmp(&b.name))
    });
    out
}

/// Line `line` of the prelude program (`!ys-0` and then the modules, see
/// game.rs) as (`prelude/<module>.ys`, line in it).
pub fn prelude_place(line: u32) -> Option<(String, u32)> {
    // Line 1 is the `!ys-0` header.
    let mut n = line.checked_sub(1)?;
    for (file, src, _) in crate::game::PRELUDE_DOCS {
        let lines = src.lines().count() as u32;
        if n >= 1 && n <= lines {
            return Some((format!("prelude/{file}"), n));
        }
        n = n.checked_sub(lines)?;
    }
    None
}

/// The GPU's share for `--profile`: (ms, frames) from `Gpu::gpu_time_take`,
/// or None when the adapter has no timestamp queries.
pub fn gpu_line(t: Option<(f64, u64)>) -> String {
    match t {
        Some((ms, frames)) if frames > 0 => {
            format!(
                "gpu: {:.3} ms per frame over {frames} frames drawn",
                ms / frames as f64
            )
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
        let place = if r.line > 0 {
            format!("{}:{}", r.file, r.line)
        } else {
            r.file.clone()
        };
        let pct = if all_self > 0.0 {
            100.0 * r.self_ms / all_self
        } else {
            0.0
        };
        let calls = r.calls as f64 / per;
        let calls = if calls.fract() == 0.0 {
            format!("{calls:.0}")
        } else {
            format!("{calls:.1}")
        };
        out.push_str(&format!(
            "{:>9.4} {:>9.4} {:>5.1}% {:>9}  {:<28} {}\n",
            r.self_ms / per,
            r.total_ms / per,
            pct,
            calls,
            r.name,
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

    #[test]
    fn rows_map_places_and_merge() {
        let json = json!([
            {"name": "update", "file": "ys", "line": 12, "calls": 2, "total-ms": 3.0, "self-ms": 1.0},
            {"name": "update", "file": "ys", "line": 12, "calls": 1, "total-ms": 1.0, "self-ms": 0.5},
            {"name": "engine-tick", "file": "ys-eval", "line": 3, "calls": 3, "total-ms": 5.0, "self-ms": 2.0},
        ]);
        let rows = rows(&json, |f, l| {
            (f == "ys").then(|| ("main.ys".to_string(), l - 10))
        });
        assert_eq!(rows.len(), 2);
        assert_eq!(
            (rows[0].name.as_str(), rows[0].file.as_str(), rows[0].line),
            ("engine-tick", "engine", 0)
        );
        assert_eq!(
            (rows[1].file.as_str(), rows[1].line, rows[1].calls),
            ("main.ys", 2, 3)
        );
        assert_eq!(rows[1].self_ms, 1.5);
        let t = table(&rows, 3, 1);
        assert!(t.contains("engine-tick"), "{t}");
        assert!(t.contains("... and 1 more"), "{t}");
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
