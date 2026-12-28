//! Tables from CSV text, records, rows and columns, and back out as CSV or
//! display text.

use crate::args::{col_list, make_table, opt_bool, opt_int, opt_str, opts, table, text_arg, unique_names};
use crate::options_of;
use crate::values::{Kind, csv_text, display, kind_of_fields, kind_of_values, parse_bool, parse_number};
use gay_ys::eval::{R, err};
use gay_ys::map::Map;
use gay_ys::value::{Value, pr_str};
use std::collections::HashMap;

/// The delimiter of CSV text: the one of `, ; tab |` that the first line
/// has most of (a comma when it has none).
fn sniff(text: &str) -> u8 {
    let mut first = String::new();
    let mut quoted = false;
    for ch in text.chars() {
        match ch {
            '"' => quoted = !quoted,
            '\n' if !quoted => break,
            _ if !quoted => first.push(ch),
            _ => {}
        }
    }
    let mut best = (0, b',');
    for d in *b",\t;|" {
        let n = first.bytes().filter(|&b| b == d).count();
        if n > best.0 {
            best = (n, d);
        }
    }
    best.1
}

/// The rows of CSV text, as records of fields: ragged rows are kept as
/// they are, blank lines are left out.
pub fn read_csv(text: &str, sep: u8, limit: usize) -> Result<Vec<csv::StringRecord>, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut rd = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .delimiter(sep)
        .from_reader(text.as_bytes());
    let mut out = Vec::new();
    let mut rec = csv::StringRecord::new();
    while out.len() < limit {
        match rd.read_record(&mut rec) {
            Ok(false) => break,
            Ok(true) if rec.len() == 1 && rec.get(0).is_some_and(|f| f.trim().is_empty()) => {} // a blank line
            Ok(true) => out.push(rec.clone()),
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(out)
}

/// A column of fields as values of its kind.
fn column_of_fields<'a>(kind: Kind, fields: impl Iterator<Item = &'a str>) -> Vec<Value> {
    fields
        .map(|f| match f {
            s if s.trim().is_empty() => Value::Nil,
            s => match kind {
                Kind::Number => parse_number(s).unwrap_or(Value::Nil),
                Kind::Bool => parse_bool(s).map_or(Value::Nil, Value::Bool),
                Kind::Date => Value::str(s.trim()),
                Kind::Text | Kind::Empty => Value::str(s),
            },
        })
        .collect()
}

/// The table of records of fields, the first one the names when `header`.
pub fn table_of_fields(rows: Vec<csv::StringRecord>, header: bool) -> Value {
    let width = rows.iter().map(csv::StringRecord::len).max().unwrap_or(0);
    let (names, rows) = match rows.split_first() {
        Some((h, rest)) if header => (h.iter().map(str::to_string).collect::<Vec<_>>(), rest),
        _ => (vec![], &rows[..]),
    };
    let names = unique_names(
        (0..width)
            .map(|i| names.get(i).cloned().unwrap_or_default())
            .collect(),
    );
    let mut kinds = Vec::with_capacity(width);
    let mut data = Vec::with_capacity(width);
    for c in 0..width {
        let kind = kind_of_fields(rows.iter().map(|r| r.get(c).unwrap_or("")));
        data.push(column_of_fields(
            kind,
            rows.iter().map(|r| r.get(c).unwrap_or("")),
        ));
        kinds.push(kind);
    }
    make_table(names, kinds, data, rows.len())
}

pub(crate) fn table_csv(a: &[Value]) -> R<Value> {
    const F: &str = "table-csv";
    let text = text_arg(F, "the CSV", &a[0])?;
    let o = opts(F, a.get(1), options_of("table-csv"))?;
    let sep = match opt_str(F, o, "sep")? {
        None => sniff(text),
        Some("\\t" | "tab") => b'\t',
        Some(s) if s.len() == 1 && s.is_ascii() && s != "\"" && s != "\n" && s != "\r" => {
            s.as_bytes()[0]
        }
        Some(s) => {
            return err(format!(
                "{F}: sep must be one character such as \",\" or \"\\t\", got {s:?}"
            ));
        }
    };
    let header = opt_bool(F, o, "header", true)?;
    let limit = opt_int(F, o, "limit", i64::MAX, 0)? as usize;
    let rows = match read_csv(text, sep, limit.saturating_add(usize::from(header))) {
        Ok(r) => r,
        Err(e) => return err(format!("{F}: {e}")),
    };
    Ok(table_of_fields(rows, header))
}

pub(crate) fn table_of(a: &[Value]) -> R<Value> {
    const F: &str = "table-of";
    let items: Vec<&Value> = match &a[0] {
        Value::Nil => vec![],
        Value::Vec(v) => v.iter().collect(),
        Value::List(l) => l.as_slice().iter().collect(),
        Value::Map(m) => return table_of_columns(F, m),
        other => {
            return err(format!(
                "{F}: want records (a vector of maps), rows (a vector of vectors) or columns (a map of vectors), got {}",
                other.type_name()
            ));
        }
    };
    match items.first() {
        None => Ok(make_table(vec![], vec![], vec![], 0)),
        Some(Value::Map(_)) => table_of_records(F, &items),
        Some(Value::Vec(_) | Value::List(_)) => table_of_rows(F, &items),
        Some(other) => err(format!(
            "{F}: row 0 is a {}, not a map or a vector",
            other.type_name()
        )),
    }
}

/// A value that goes into a column as it is: scalars, with anything else as
/// its printed text.
fn cell_value(v: &Value) -> Value {
    match v {
        Value::Nil | Value::Bool(_) | Value::Int(_) | Value::Str(_) => v.clone(),
        Value::Float(f) if f.is_finite() => v.clone(),
        Value::Float(_) => Value::Nil,
        Value::Kw(k) => Value::Str(k.clone()),
        other => Value::str(&pr_str(other)),
    }
}

fn finish(names: Vec<String>, cols: Vec<Vec<Value>>, rows: usize) -> Value {
    let kinds: Vec<Kind> = cols.iter().map(|c| kind_of_values(c.iter())).collect();
    // A column that mixes types is text: every value becomes its text, so
    // it sorts and filters one way.
    let cols = cols
        .into_iter()
        .zip(&kinds)
        .map(|(c, k)| {
            if *k == Kind::Text {
                c.into_iter()
                    .map(|v| {
                        if matches!(v, Value::Nil | Value::Str(_)) {
                            v
                        } else {
                            Value::str(&display(&v))
                        }
                    })
                    .collect()
            } else {
                c
            }
        })
        .collect();
    make_table(unique_names(names), kinds, cols, rows)
}

fn key_name(k: &Value) -> String {
    match k {
        Value::Str(s) | Value::Kw(s) => s.to_string(),
        other => pr_str(other),
    }
}

fn table_of_records(f: &str, items: &[&Value]) -> R<Value> {
    let mut names: Vec<String> = Vec::new();
    let mut slot: HashMap<String, usize> = HashMap::new();
    let mut cols: Vec<Vec<Value>> = Vec::new();
    for (r, it) in items.iter().enumerate() {
        let Value::Map(m) = it else {
            return err(format!(
                "{f}: row {r} is a {}, not a map like row 0",
                it.type_name()
            ));
        };
        for (k, v) in m.iter() {
            let name = key_name(k);
            let c = match slot.get(&name) {
                Some(c) => *c,
                None => {
                    slot.insert(name.clone(), names.len());
                    names.push(name);
                    cols.push(vec![Value::Nil; r]);
                    names.len() - 1
                }
            };
            cols[c].push(cell_value(v));
        }
        for c in cols.iter_mut() {
            if c.len() < r + 1 {
                c.push(Value::Nil);
            }
        }
    }
    Ok(finish(names, cols, items.len()))
}

fn table_of_rows(f: &str, items: &[&Value]) -> R<Value> {
    let row = |r: usize, v: &Value| -> R<Vec<Value>> {
        match v {
            Value::Vec(x) => Ok(x.iter().cloned().collect()),
            Value::List(l) => Ok(l.as_slice().to_vec()),
            other => err(format!(
                "{f}: row {r} is a {}, not a vector like row 0",
                other.type_name()
            )),
        }
    };
    let names: Vec<String> = row(0, items[0])?.iter().map(display).collect();
    let body: Vec<Vec<Value>> = items[1..]
        .iter()
        .enumerate()
        .map(|(r, v)| row(r + 1, v))
        .collect::<R<_>>()?;
    let width = body
        .iter()
        .map(Vec::len)
        .chain([names.len()])
        .max()
        .unwrap_or(0);
    let cols = (0..width)
        .map(|c| {
            body.iter()
                .map(|r| r.get(c).map_or(Value::Nil, cell_value))
                .collect()
        })
        .collect();
    let names = (0..width)
        .map(|i| names.get(i).cloned().unwrap_or_default())
        .collect();
    Ok(finish(names, cols, body.len()))
}

fn table_of_columns(f: &str, m: &Map) -> R<Value> {
    let mut names = Vec::new();
    let mut cols = Vec::new();
    for (k, v) in m.iter() {
        let vals: Vec<Value> = match v {
            Value::Vec(x) => x.iter().map(cell_value).collect(),
            Value::List(l) => l.as_slice().iter().map(cell_value).collect(),
            other => {
                return err(format!(
                    "{f}: column {} is a {}, not a vector",
                    key_name(k),
                    other.type_name()
                ));
            }
        };
        names.push(key_name(k));
        cols.push(vals);
    }
    let rows = cols.iter().map(Vec::len).max().unwrap_or(0);
    for c in cols.iter_mut() {
        c.resize(rows, Value::Nil);
    }
    Ok(finish(names, cols, rows))
}

pub(crate) fn table_csv_out(a: &[Value]) -> R<Value> {
    const F: &str = "table-csv-out";
    let t = table(F, &a[0])?;
    let rows = t.rows_of(F, a.get(1))?;
    let cols = col_list(F, &t, a.get(2))?;
    let mut w = csv::WriterBuilder::new()
        .terminator(csv::Terminator::Any(b'\n'))
        .from_writer(Vec::new());
    let io = |e: csv::Error| err::<()>(format!("{F}: {e}")).unwrap_err();
    w.write_record(cols.iter().map(|&c| t.columns[c].as_str()))
        .map_err(io)?;
    let vals: Vec<Vec<&Value>> = cols.iter().map(|&c| t.values(c)).collect();
    for r in rows {
        w.write_record(vals.iter().map(|v| csv_text(v[r])))
            .map_err(io)?;
    }
    let bytes = w
        .into_inner()
        .map_err(|e| err::<()>(format!("{F}: {e}")).unwrap_err())?;
    Ok(Value::str(&String::from_utf8_lossy(&bytes)))
}

pub(crate) fn table_text(a: &[Value]) -> R<Value> {
    Ok(Value::str(&display(&a[0])))
}
