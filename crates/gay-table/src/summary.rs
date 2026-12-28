//! The functions that summarise rows: column statistics, groups, histograms
//! and the points for a chart.

use crate::args::{T, ints, map, opt, opt_bool, opt_int, opt_num, opt_str, opts, table};
use crate::options_of;
use crate::values::{Kind, compare, display, number};
use gay_ys::eval::{R, err};
use gay_ys::value::Value;
use std::cmp::Ordering;
use std::collections::HashMap;

/// The value at fraction `q` of sorted numbers, between the two nearest
/// (as numpy's default and a spreadsheet's QUARTILE.INC do).
fn quantile(sorted: &[f64], q: f64) -> f64 {
    let pos = q * (sorted.len() - 1) as f64;
    let (lo, hi) = (pos.floor() as usize, pos.ceil() as usize);
    sorted[lo] + (sorted[hi] - sorted[lo]) * (pos - lo as f64)
}

fn num_value(f: f64) -> Value {
    if f.fract() == 0.0 && f.abs() < 9e15 {
        Value::Int(f as i64)
    } else {
        Value::Float(f)
    }
}

/// Counts of each distinct value, most first, then by the value's order.
fn counts<'a>(vals: impl Iterator<Item = &'a Value>) -> Vec<(&'a Value, usize)> {
    let mut by: HashMap<String, (usize, &'a Value)> = HashMap::new();
    for v in vals {
        // One key per value as `same` sees it: numbers by value, text by case.
        let k = match number(v) {
            Some(x) => format!("n{}", x),
            None => format!("t{}", display(v).to_lowercase()),
        };
        by.entry(k).or_insert((0, v)).0 += 1;
    }
    let mut out: Vec<(&Value, usize)> = by.into_values().map(|(n, v)| (v, n)).collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| compare(a.0, b.0)));
    out
}

pub(crate) fn table_stats(a: &[Value]) -> R<Value> {
    const F: &str = "table-stats";
    let t = table(F, &a[0])?;
    let c = t.col(F, &a[1])?;
    let rows = t.rows_of(F, a.get(2))?;
    let vals = t.values(c);
    let present: Vec<&Value> = rows
        .iter()
        .map(|&r| vals[r])
        .filter(|v| !matches!(v, Value::Nil))
        .collect();
    let cs = counts(present.iter().copied());
    let mut out = vec![
        ("column", Value::str(&t.columns[c])),
        ("type", Value::str(t.kinds[c].name())),
        ("rows", Value::Int(rows.len() as i64)),
        ("count", Value::Int(present.len() as i64)),
        ("missing", Value::Int((rows.len() - present.len()) as i64)),
        ("unique", Value::Int(cs.len() as i64)),
        (
            "top",
            Value::Vec(
                cs.iter()
                    .take(5)
                    .map(|(v, n)| Value::vec(vec![(*v).clone(), Value::Int(*n as i64)]))
                    .collect(),
            ),
        ),
    ];
    let min = present.iter().copied().min_by(|a, b| compare(a, b));
    let max = present.iter().copied().max_by(|a, b| compare(a, b));
    out.push(("min", min.cloned().unwrap_or(Value::Nil)));
    out.push(("max", max.cloned().unwrap_or(Value::Nil)));
    // A number column's figures. A table edited by hand (assoc on its data)
    // can hold text in a number column: only the numbers count.
    let mut xs: Vec<f64> = present.iter().filter_map(|v| number(v)).collect();
    if t.kinds[c] == Kind::Number && !xs.is_empty() {
        let n = xs.len() as f64;
        let sum: f64 = xs.iter().sum();
        let mean = sum / n;
        let var = xs.iter().map(|x| (x - mean) * (x - mean)).sum::<f64>()
            / if xs.len() > 1 { n - 1.0 } else { 1.0 };
        xs.sort_by(f64::total_cmp);
        out.push(("sum", num_value(sum)));
        out.push(("mean", Value::Float(mean)));
        out.push(("std", Value::Float(var.sqrt())));
        out.push(("median", num_value(quantile(&xs, 0.5))));
        out.push(("q1", num_value(quantile(&xs, 0.25))));
        out.push(("q3", num_value(quantile(&xs, 0.75))));
    }
    Ok(map(out))
}

#[derive(Clone, Copy, PartialEq)]
enum Agg {
    Count,
    Sum,
    Mean,
    Min,
    Max,
    Median,
}

fn agg_of(f: &str, s: Option<&str>) -> R<Agg> {
    Ok(match s.unwrap_or("count") {
        "count" => Agg::Count,
        "sum" => Agg::Sum,
        "mean" => Agg::Mean,
        "min" => Agg::Min,
        "max" => Agg::Max,
        "median" => Agg::Median,
        other => {
            return err(format!(
                "{f}: unknown agg {other:?} (count, sum, mean, min, max or median)"
            ));
        }
    })
}

/// The aggregate of a group's numbers (`n` rows in it): nil when it has no
/// numbers, except for a count.
fn aggregate(agg: Agg, n: usize, xs: &mut [f64]) -> Value {
    if agg == Agg::Count {
        return Value::Int(n as i64);
    }
    if xs.is_empty() {
        return Value::Nil;
    }
    match agg {
        Agg::Sum => num_value(xs.iter().sum()),
        Agg::Mean => Value::Float(xs.iter().sum::<f64>() / xs.len() as f64),
        Agg::Min => num_value(xs.iter().copied().fold(f64::INFINITY, f64::min)),
        Agg::Max => num_value(xs.iter().copied().fold(f64::NEG_INFINITY, f64::max)),
        _ => {
            xs.sort_by(f64::total_cmp);
            num_value(quantile(xs, 0.5))
        }
    }
}

pub(crate) fn table_group(a: &[Value]) -> R<Value> {
    const F: &str = "table-group";
    let t = table(F, &a[0])?;
    let rows = t.rows_of(F, a.get(1))?;
    let by = t.col(F, &a[2])?;
    let o = opts(F, a.get(3), options_of("table-group"))?;
    let agg = agg_of(F, opt_str(F, o, "agg")?)?;
    let value = match opt(o, "value") {
        Some(v) => Some(t.col(F, v)?),
        None if agg != Agg::Count => {
            return err(format!(
                "{F}: agg needs a value column ({{\"value\" \"col\"}})"
            ));
        }
        None => None,
    };
    let prefix = match opt(o, "prefix") {
        None => None,
        Some(_) => Some(opt_int(F, o, "prefix", 0, 1)? as usize),
    };
    let limit = match opt(o, "limit") {
        None => None,
        Some(_) => Some(opt_int(F, o, "limit", 0, 1)? as usize),
    };
    let keyed = matches!(t.kinds[by], Kind::Number | Kind::Date | Kind::Bool) || prefix.is_some();
    let sort = opt_str(F, o, "sort")?.unwrap_or(if keyed { "key" } else { "value" });
    if !["key", "value", "count"].contains(&sort) {
        return err(format!(
            "{F}: sort must be \"key\", \"value\" or \"count\", got {sort:?}"
        ));
    }
    let byv = t.values(by);
    let vv = value.map(|c| t.values(c));
    // The groups, in the order their first row comes.
    let mut slot: HashMap<String, usize> = HashMap::new();
    let mut groups: Vec<(Value, Vec<usize>)> = Vec::new();
    for &r in &rows {
        let k = match (byv[r], prefix) {
            (Value::Nil, _) => Value::Nil,
            (v, Some(p)) => Value::str(&display(v).chars().take(p).collect::<String>()),
            (v, None) => v.clone(),
        };
        let id = match number(&k) {
            Some(x) => format!("n{x}"),
            None if matches!(k, Value::Nil) => "nil".to_string(),
            None => format!("t{}", display(&k).to_lowercase()),
        };
        let g = *slot.entry(id).or_insert_with(|| {
            groups.push((k, vec![]));
            groups.len() - 1
        });
        groups[g].1.push(r);
    }
    let nums = |rs: &[usize]| -> Vec<f64> {
        vv.as_ref()
            .map(|vv| rs.iter().filter_map(|&r| number(vv[r])).collect())
            .unwrap_or_default()
    };
    // Each group: its key, its rows (in idx order) and its aggregate.
    type Group = (Value, Vec<usize>, Value);
    let mut out: Vec<Group> = groups
        .into_iter()
        .map(|(k, rs)| {
            let v = aggregate(agg, rs.len(), &mut nums(&rs));
            (k, rs, v)
        })
        .collect();
    match sort {
        "key" => out.sort_by(|a, b| compare(&a.0, &b.0)),
        "count" => out.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| compare(&a.0, &b.0))),
        // Biggest first, groups without a value (nil) last.
        _ => out.sort_by(|a, b| match (&a.2, &b.2) {
            (Value::Nil, Value::Nil) => compare(&a.0, &b.0),
            (Value::Nil, _) => Ordering::Greater,
            (_, Value::Nil) => Ordering::Less,
            _ => compare(&b.2, &a.2).then_with(|| compare(&a.0, &b.0)),
        }),
    }
    let mut other = Value::Nil;
    if let Some(n) = limit.filter(|&n| out.len() > n) {
        let rest = out.split_off(n);
        // The rest's rows in idx order, so its sum adds up as one group's would.
        let mut rest_rows: Vec<usize> = rest.iter().flat_map(|g| g.1.iter().copied()).collect();
        let pos: HashMap<usize, usize> = rows.iter().enumerate().map(|(p, &r)| (r, p)).collect();
        rest_rows.sort_by_key(|r| pos[r]);
        other = map(vec![
            ("groups", Value::Int(rest.len() as i64)),
            ("count", Value::Int(rest_rows.len() as i64)),
            (
                "value",
                aggregate(agg, rest_rows.len(), &mut nums(&rest_rows)),
            ),
        ]);
    }
    let (mut keys, mut cnts, mut vals) = (Vec::new(), Vec::new(), Vec::new());
    for (k, rs, v) in out {
        keys.push(if matches!(k, Value::Nil) {
            Value::Nil
        } else {
            Value::str(&display(&k))
        });
        cnts.push(Value::Int(rs.len() as i64));
        vals.push(v);
    }
    Ok(map(vec![
        ("keys", Value::vec(keys)),
        ("counts", Value::vec(cnts)),
        ("values", Value::vec(vals)),
        ("other", other),
    ]))
}

fn number_column(f: &str, t: &T, c: usize) -> R<()> {
    if t.kinds[c] != Kind::Number && t.kinds[c] != Kind::Empty {
        return err(format!(
            "{f}: column {} is {}, not number",
            t.columns[c],
            t.kinds[c].name()
        ));
    }
    Ok(())
}

pub(crate) fn table_hist(a: &[Value]) -> R<Value> {
    const F: &str = "table-hist";
    let t = table(F, &a[0])?;
    let c = t.col(F, &a[1])?;
    number_column(F, &t, c)?;
    let rows = t.rows_of(F, a.get(2))?;
    let o = opts(F, a.get(3), options_of("table-hist"))?;
    let bins = opt_int(F, o, "bins", 20, 1)?.min(10_000) as usize;
    let vals = t.values(c);
    let xs: Vec<f64> = rows.iter().filter_map(|&r| number(vals[r])).collect();
    let lo =
        opt_num(F, o, "min")?.unwrap_or_else(|| xs.iter().copied().fold(f64::INFINITY, f64::min));
    let hi = opt_num(F, o, "max")?
        .unwrap_or_else(|| xs.iter().copied().fold(f64::NEG_INFINITY, f64::max));
    if xs.is_empty() || !lo.is_finite() || !hi.is_finite() {
        return Ok(map(vec![
            ("edges", Value::vec(vec![])),
            ("counts", Value::vec(vec![])),
            ("min", Value::Nil),
            ("max", Value::Nil),
            ("outside", Value::Int(0)),
        ]));
    }
    let (lo, hi, bins) = if hi > lo { (lo, hi, bins) } else { (lo, lo, 1) };
    let width = if hi > lo {
        (hi - lo) / bins as f64
    } else {
        1.0
    };
    let mut counts = vec![0i64; bins];
    let mut outside = 0;
    for x in xs {
        if x < lo || x > hi {
            outside += 1;
            continue;
        }
        let b = if hi > lo {
            (((x - lo) / width).floor() as usize).min(bins - 1)
        } else {
            0
        };
        counts[b] += 1;
    }
    let edges: Vec<Value> = (0..=bins)
        .map(|i| {
            if i == bins {
                num_value(if hi > lo { hi } else { lo + 1.0 })
            } else {
                num_value(lo + width * i as f64)
            }
        })
        .collect();
    Ok(map(vec![
        ("edges", Value::vec(edges)),
        (
            "counts",
            Value::Vec(counts.into_iter().map(Value::Int).collect()),
        ),
        ("min", num_value(lo)),
        ("max", num_value(hi)),
        ("outside", Value::Int(outside)),
    ]))
}

pub(crate) fn table_xy(a: &[Value]) -> R<Value> {
    const F: &str = "table-xy";
    let t = table(F, &a[0])?;
    let rows = t.rows_of(F, a.get(1))?;
    let (x, y) = (t.col(F, &a[2])?, t.col(F, &a[3])?);
    number_column(F, &t, x)?;
    number_column(F, &t, y)?;
    let o = opts(F, a.get(4), options_of("table-xy"))?;
    let most = opt_int(F, o, "max", 5000, 1)? as usize;
    let (xv, yv) = (t.values(x), t.values(y));
    let mut pts: Vec<(f64, f64, usize)> = rows
        .iter()
        .filter_map(|&r| Some((number(xv[r])?, number(yv[r])?, r)))
        .collect();
    if opt_bool(F, o, "sort", false)? {
        pts.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.2.cmp(&b.2)));
    }
    let total = pts.len();
    if pts.len() > most {
        // Evenly spaced, always keeping the first and the last.
        let n = pts.len();
        pts = (0..most)
            .map(|i| {
                pts[if most == 1 {
                    0
                } else {
                    i * (n - 1) / (most - 1)
                }]
            })
            .collect();
    }
    let fold = |f: fn(f64, f64) -> f64, init: f64, g: fn(&(f64, f64, usize)) -> f64| {
        pts.iter().map(g).fold(init, f)
    };
    let bounds = |v: f64| {
        if v.is_finite() {
            num_value(v)
        } else {
            Value::Nil
        }
    };
    Ok(map(vec![
        (
            "xs",
            Value::Vec(pts.iter().map(|p| num_value(p.0)).collect()),
        ),
        (
            "ys",
            Value::Vec(pts.iter().map(|p| num_value(p.1)).collect()),
        ),
        ("rows", ints(pts.iter().map(|p| p.2))),
        ("total", Value::Int(total as i64)),
        ("min-x", bounds(fold(f64::min, f64::INFINITY, |p| p.0))),
        ("max-x", bounds(fold(f64::max, f64::NEG_INFINITY, |p| p.0))),
        ("min-y", bounds(fold(f64::min, f64::INFINITY, |p| p.1))),
        ("max-y", bounds(fold(f64::max, f64::NEG_INFINITY, |p| p.1))),
    ]))
}
