//! Reading the arguments of the table functions: a table value, checked,
//! its options map, column lists and text.

use crate::values::{Kind, number};
use gay_ys::eval::{R, err};
use gay_ys::map::Map;
use gay_ys::value::{Value, pr_str};
use std::collections::HashMap;

/// A table value's parts, checked, read in place.
pub(crate) struct T<'a> {
    pub(crate) columns: Vec<String>,
    pub(crate) kinds: Vec<Kind>,
    pub(crate) data: Vec<&'a gay_ys::Vector>,
    pub(crate) rows: usize,
}

fn bad_table<X>(f: &str, t: &Value) -> R<X> {
    err(format!(
        "{f}: want a table from table-csv or table-of, got {}",
        t.type_name()
    ))
}

pub(crate) fn table<'a>(f: &str, t: &'a Value) -> R<T<'a>> {
    let Value::Map(m) = t else {
        return bad_table(f, t);
    };
    let get = |k: &str| m.get(&Value::str(k));
    let (
        Some(Value::Vec(cols)),
        Some(Value::Vec(types)),
        Some(Value::Vec(data)),
        Some(Value::Int(rows)),
    ) = (get("columns"), get("types"), get("data"), get("rows"))
    else {
        return bad_table(f, t);
    };
    if cols.len() != types.len() || cols.len() != data.len() || *rows < 0 {
        return bad_table(f, t);
    }
    let rows = *rows as usize;
    let mut out = T {
        columns: Vec::with_capacity(cols.len()),
        kinds: Vec::with_capacity(cols.len()),
        data: Vec::with_capacity(cols.len()),
        rows,
    };
    for ((c, k), d) in cols.iter().zip(types.iter()).zip(data.iter()) {
        let (Value::Str(c), Value::Str(k), Value::Vec(d)) = (c, k, d) else {
            return bad_table(f, t);
        };
        let Some(k) = Kind::from_name(k) else {
            return err(format!("{f}: unknown column type {k}"));
        };
        if d.len() != rows {
            return err(format!(
                "{f}: column {c} has {} values, but the table has {rows} rows",
                d.len()
            ));
        }
        out.columns.push(c.to_string());
        out.kinds.push(k);
        out.data.push(d);
    }
    Ok(out)
}

impl T<'_> {
    /// A column by name or position.
    pub(crate) fn col(&self, f: &str, c: &Value) -> R<usize> {
        match c {
            Value::Int(i) if *i >= 0 && (*i as usize) < self.columns.len() => Ok(*i as usize),
            Value::Str(s) => match self.columns.iter().position(|n| **n == **s) {
                Some(i) => Ok(i),
                None => err(format!(
                    "{f}: no column {s:?} (the columns are {})",
                    self.columns.join(", ")
                )),
            },
            other => err(format!(
                "{f}: want a column name or position, got {}",
                pr_str(other)
            )),
        }
    }

    /// The rows an index vector names (every row for nil), checked.
    pub(crate) fn rows_of(&self, f: &str, idx: Option<&Value>) -> R<Vec<usize>> {
        match idx {
            None | Some(Value::Nil) => Ok((0..self.rows).collect()),
            Some(Value::Vec(v)) => v.iter().map(|i| self.row_index(f, i)).collect(),
            Some(Value::List(l)) => l.as_slice().iter().map(|i| self.row_index(f, i)).collect(),
            Some(other) => err(format!(
                "{f}: want an index vector (or nil for every row), got {}",
                other.type_name()
            )),
        }
    }

    pub(crate) fn row_index(&self, f: &str, i: &Value) -> R<usize> {
        match i {
            Value::Int(n) if *n >= 0 && (*n as usize) < self.rows => Ok(*n as usize),
            other => err(format!(
                "{f}: {} is not a row of this table ({} rows)",
                pr_str(other),
                self.rows
            )),
        }
    }

    /// One column's values in a plain vector, for random access by row.
    pub(crate) fn values(&self, c: usize) -> Vec<&Value> {
        self.data[c].iter().collect()
    }
}

pub(crate) fn make_table(columns: Vec<String>, kinds: Vec<Kind>, data: Vec<Vec<Value>>, rows: usize) -> Value {
    Value::map(Map::from_distinct(vec![
        (
            Value::str("columns"),
            Value::Vec(columns.iter().map(|c| Value::str(c)).collect()),
        ),
        (
            Value::str("types"),
            Value::Vec(kinds.iter().map(|k| Value::str(k.name())).collect()),
        ),
        (
            Value::str("data"),
            Value::Vec(
                data.into_iter()
                    .map(|d| Value::Vec(d.into_iter().collect()))
                    .collect(),
            ),
        ),
        (Value::str("rows"), Value::Int(rows as i64)),
    ]))
}

/// Names for the columns: blank ones become `column N`, repeats get ` 2`, ` 3`.
pub(crate) fn unique_names(names: Vec<String>) -> Vec<String> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut out = Vec::with_capacity(names.len());
    for (i, n) in names.into_iter().enumerate() {
        let n = n.trim().to_string();
        let base = if n.is_empty() {
            format!("column {}", i + 1)
        } else {
            n
        };
        let mut name = base.clone();
        let mut k = 1;
        while seen.contains_key(&name) {
            k += 1;
            name = format!("{base} {k}");
        }
        seen.insert(name.clone(), 1);
        out.push(name);
    }
    out
}

// ---------------------------------------------------------------- opts

/// An options map, with the keys a function takes: any other key is an
/// error, so a misspelled option doesn't go unnoticed.
pub(crate) fn opts<'a>(f: &str, v: Option<&'a Value>, known: &[&str]) -> R<Option<&'a Map>> {
    match v {
        None | Some(Value::Nil) => Ok(None),
        Some(Value::Map(m)) => {
            for k in m.keys() {
                let ok = matches!(k, Value::Str(s) if known.contains(&&**s));
                if !ok {
                    return err(format!(
                        "{f}: unknown option {} (it takes {})",
                        pr_str(k),
                        known.join(", ")
                    ));
                }
            }
            Ok(Some(m))
        }
        Some(other) => err(format!(
            "{f}: want an options map, got {}",
            other.type_name()
        )),
    }
}

pub(crate) fn opt<'a>(m: Option<&'a Map>, k: &str) -> Option<&'a Value> {
    m.and_then(|m| m.get(&Value::str(k)))
        .filter(|v| !matches!(v, Value::Nil))
}

pub(crate) fn opt_int(f: &str, m: Option<&Map>, k: &str, default: i64, min: i64) -> R<i64> {
    match opt(m, k) {
        None => Ok(default),
        Some(Value::Int(i)) if *i >= min => Ok(*i),
        Some(Value::Float(x)) if x.fract() == 0.0 && *x >= min as f64 && *x < 9e15 => Ok(*x as i64),
        Some(other) => err(format!(
            "{f}: {k} must be a whole number of at least {min}, got {}",
            pr_str(other)
        )),
    }
}

pub(crate) fn opt_str<'a>(f: &str, m: Option<&'a Map>, k: &str) -> R<Option<&'a str>> {
    match opt(m, k) {
        None => Ok(None),
        Some(Value::Str(s)) => Ok(Some(s)),
        Some(other) => err(format!("{f}: {k} must be text, got {}", pr_str(other))),
    }
}

pub(crate) fn opt_bool(f: &str, m: Option<&Map>, k: &str, default: bool) -> R<bool> {
    match opt(m, k) {
        None => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(other) => err(format!(
            "{f}: {k} must be true or false, got {}",
            pr_str(other)
        )),
    }
}

pub(crate) fn ints(v: impl Iterator<Item = usize>) -> Value {
    Value::Vec(v.map(|i| Value::Int(i as i64)).collect())
}

pub(crate) fn map(pairs: Vec<(&str, Value)>) -> Value {
    Value::map(Map::from_distinct(
        pairs.into_iter().map(|(k, v)| (Value::str(k), v)).collect(),
    ))
}

pub(crate) fn text_arg<'a>(f: &str, what: &str, v: &'a Value) -> R<&'a str> {
    match v {
        Value::Str(s) => Ok(s),
        other => err(format!(
            "{f}: {what} must be text, got {}",
            other.type_name()
        )),
    }
}

pub(crate) fn col_list(f: &str, t: &T, v: Option<&Value>) -> R<Vec<usize>> {
    match v {
        None | Some(Value::Nil) => Ok((0..t.columns.len()).collect()),
        Some(Value::Vec(cs)) => cs.iter().map(|c| t.col(f, c)).collect(),
        Some(other) => err(format!(
            "{f}: cols wants a vector of column names, got {}",
            other.type_name()
        )),
    }
}

pub(crate) fn opt_num(f: &str, m: Option<&Map>, k: &str) -> R<Option<f64>> {
    match opt(m, k) {
        None => Ok(None),
        Some(v) => match number(v) {
            Some(x) if x.is_finite() => Ok(Some(x)),
            _ => err(format!("{f}: {k} must be a number, got {}", pr_str(v))),
        },
    }
}
