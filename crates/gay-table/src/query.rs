//! The functions that pick and show rows: filters, search and sorting, and
//! the pages, rows and columns of a table.

use crate::args::{T, col_list, ints, opt, opt_int, opt_str, opts, table, text_arg};
use crate::options_of;
use crate::values::{Key, Kind, cmp_key, compare, display, key_of, number, parse_bool, parse_number, value_has};
use gay_ys::eval::{R, err};
use gay_ys::map::Map;
use gay_ys::value::{Value, pr_str};
use std::cmp::Ordering;

#[derive(Clone, Copy, PartialEq)]
enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Contains,
    NotContains,
    Starts,
    Ends,
    Empty,
    NotEmpty,
    In,
}

const OPS: &str = "= != < <= > >= contains !contains starts ends empty !empty in";

fn op_of(s: &str) -> Option<Op> {
    Some(match s {
        "=" | "==" => Op::Eq,
        "!=" => Op::Ne,
        "<" => Op::Lt,
        "<=" => Op::Le,
        ">" => Op::Gt,
        ">=" => Op::Ge,
        "contains" => Op::Contains,
        "!contains" => Op::NotContains,
        "starts" => Op::Starts,
        "ends" => Op::Ends,
        "empty" => Op::Empty,
        "!empty" => Op::NotEmpty,
        "in" => Op::In,
        _ => return None,
    })
}

/// One filter, ready to test values of its column.
struct Filter {
    col: usize,
    op: Op,
    /// The value as the column's kind (a number for a number column).
    value: Value,
    /// The value's text, lower case, for the text tests.
    text: String,
    /// For `in`: each value, as the column's kind.
    set: Vec<Value>,
}

/// A filter value as a column of `kind` holds it: text that is a number
/// compares as one in a number column.
fn as_kind(kind: Kind, v: &Value) -> Value {
    match (kind, v) {
        (Kind::Number, Value::Str(s)) => parse_number(s).unwrap_or_else(|| v.clone()),
        (Kind::Bool, Value::Str(s)) => parse_bool(s).map_or_else(|| v.clone(), Value::Bool),
        _ => v.clone(),
    }
}

/// Two values the same for `=`: numbers by value, text ignoring case.
fn same(a: &Value, b: &Value) -> bool {
    match (number(a), number(b)) {
        (Some(x), Some(y)) => x == y,
        (None, None) => match (a, b) {
            (Value::Nil, Value::Nil) => true,
            (Value::Nil, _) | (_, Value::Nil) => false,
            (Value::Bool(x), Value::Bool(y)) => x == y,
            _ => display(a).to_lowercase() == display(b).to_lowercase(),
        },
        _ => false,
    }
}

impl Filter {
    fn keep(&self, v: &Value) -> bool {
        let missing = matches!(v, Value::Nil);
        match self.op {
            Op::Empty => missing,
            Op::NotEmpty => !missing,
            _ if missing => self.op == Op::Ne || self.op == Op::NotContains,
            Op::Eq => same(v, &self.value),
            Op::Ne => !same(v, &self.value),
            Op::In => self.set.iter().any(|s| same(v, s)),
            Op::Lt | Op::Le | Op::Gt | Op::Ge => {
                // Numbers only against numbers, text against text.
                if number(v).is_some() != number(&self.value).is_some()
                    || matches!(self.value, Value::Nil)
                {
                    return false;
                }
                let o = compare(v, &self.value);
                match self.op {
                    Op::Lt => o == Ordering::Less,
                    Op::Le => o != Ordering::Greater,
                    Op::Gt => o == Ordering::Greater,
                    _ => o != Ordering::Less,
                }
            }
            Op::Contains => value_has(v, &self.text),
            Op::NotContains => !value_has(v, &self.text),
            Op::Starts | Op::Ends => {
                let t = display(v).to_lowercase();
                if self.op == Op::Starts {
                    t.starts_with(&self.text)
                } else {
                    t.ends_with(&self.text)
                }
            }
        }
    }
}

fn filter(f: &str, t: &T, i: usize, w: &Value) -> R<Filter> {
    let parts: Vec<Value> = match w {
        Value::Vec(v) => v.iter().cloned().collect(),
        Value::List(l) => l.as_slice().to_vec(),
        other => {
            return err(format!(
                "{f}: where {i} must be [column op value], got {}",
                pr_str(other)
            ));
        }
    };
    if parts.len() < 2 || parts.len() > 3 {
        return err(format!(
            "{f}: where {i} must be [column op value], got {}",
            pr_str(w)
        ));
    }
    let col = t.col(f, &parts[0])?;
    let op_text = text_arg(f, "an op", &parts[1])?;
    let Some(op) = op_of(op_text) else {
        return err(format!("{f}: unknown op {op_text:?} (the ops are {OPS})"));
    };
    let value = parts.get(2).cloned().unwrap_or(Value::Nil);
    if parts.len() == 2 && !matches!(op, Op::Empty | Op::NotEmpty) {
        return err(format!(
            "{f}: where {i} ({op_text}) needs a value: [column op value]"
        ));
    }
    let kind = t.kinds[col];
    let set = match (op, &value) {
        (Op::In, Value::Vec(v)) => v.iter().map(|x| as_kind(kind, x)).collect(),
        (Op::In, Value::List(l)) => l.as_slice().iter().map(|x| as_kind(kind, x)).collect(),
        (Op::In, other) => {
            return err(format!(
                "{f}: where {i} (in) wants a vector of values, got {}",
                pr_str(other)
            ));
        }
        _ => vec![],
    };
    Ok(Filter {
        col,
        op,
        text: display(&value).to_lowercase(),
        value: as_kind(kind, &value),
        set,
    })
}

/// The sort keys of a query: `["col" "desc"]`, or a vector of those, or a
/// bare column name.
fn sorts(f: &str, t: &T, s: &Value) -> R<Vec<(usize, bool)>> {
    let one = |v: &Value| -> R<(usize, bool)> {
        match v {
            Value::Str(_) | Value::Int(_) => Ok((t.col(f, v)?, false)),
            Value::Vec(p) if (1..=2).contains(&p.len()) => {
                let desc = match p.get(1) {
                    None => false,
                    Some(Value::Str(d)) if &**d == "asc" => false,
                    Some(Value::Str(d)) if &**d == "desc" => true,
                    Some(other) => {
                        return err(format!(
                            "{f}: sort direction must be \"asc\" or \"desc\", got {}",
                            pr_str(other)
                        ));
                    }
                };
                Ok((t.col(f, &p[0])?, desc))
            }
            other => err(format!(
                "{f}: sort wants [column \"asc\"/\"desc\"], got {}",
                pr_str(other)
            )),
        }
    };
    match s {
        Value::Nil => Ok(vec![]),
        Value::Vec(v) if v.iter().all(|x| matches!(x, Value::Vec(_))) && !v.is_empty() => {
            v.iter().map(one).collect()
        }
        other => Ok(vec![one(other)?]),
    }
}

pub(crate) fn table_query(a: &[Value]) -> R<Value> {
    const F: &str = "table/query";
    let t = table(F, &a[0])?;
    let o = opts(F, a.get(1), options_of("table/query"))?;
    let mut rows = t.rows_of(F, opt(o, "rows"))?;
    let filters: Vec<Filter> = match opt(o, "where") {
        None => vec![],
        Some(Value::Vec(v)) => v
            .iter()
            .enumerate()
            .map(|(i, w)| filter(F, &t, i, w))
            .collect::<R<_>>()?,
        Some(other) => {
            return err(format!(
                "{F}: where wants a vector of [column op value], got {}",
                other.type_name()
            ));
        }
    };
    let cols: Vec<Vec<&Value>> = (0..t.columns.len()).map(|c| t.values(c)).collect();
    if !filters.is_empty() {
        rows.retain(|&r| filters.iter().all(|fl| fl.keep(cols[fl.col][r])));
    }
    if let Some(s) = opt_str(F, o, "search")? {
        let s = s.trim().to_lowercase();
        if !s.is_empty() {
            rows.retain(|&r| cols.iter().any(|c| value_has(c[r], &s)));
        }
    }
    let keys = sorts(F, &t, opt(o, "sort").unwrap_or(&Value::Nil))?;
    if !keys.is_empty() {
        // Each sort column's keys, by row (only the rows being sorted).
        let sort_keys: Vec<Vec<Key>> = keys
            .iter()
            .map(|&(c, _)| {
                let mut k: Vec<Key> = (0..t.rows).map(|_| Key::Nil).collect();
                for &r in &rows {
                    k[r] = key_of(cols[c][r]);
                }
                k
            })
            .collect();
        rows.sort_by(|&x, &y| {
            for (k, &(_, desc)) in sort_keys.iter().zip(&keys) {
                let (a, b) = (&k[x], &k[y]);
                let o = match (a, b) {
                    // Missing values last whichever way.
                    (Key::Nil, _) | (_, Key::Nil) => cmp_key(a, b),
                    _ if desc => cmp_key(b, a),
                    _ => cmp_key(a, b),
                };
                if o != Ordering::Equal {
                    return o;
                }
            }
            Ordering::Equal
        });
    }
    if opt(o, "limit").is_some() {
        rows.truncate(opt_int(F, o, "limit", 0, 0)? as usize);
    }
    Ok(ints(rows.into_iter()))
}

pub(crate) fn table_page(a: &[Value]) -> R<Value> {
    const F: &str = "table/page";
    let t = table(F, &a[0])?;
    let from = match &a[2] {
        Value::Int(i) => (*i).max(0) as usize,
        other => {
            return err(format!(
                "{F}: from must be a whole number, got {}",
                pr_str(other)
            ));
        }
    };
    let n = match &a[3] {
        Value::Int(i) => (*i).max(0) as usize,
        other => {
            return err(format!(
                "{F}: n must be a whole number, got {}",
                pr_str(other)
            ));
        }
    };
    let cols = col_list(F, &t, a.get(4))?;
    // Only the rows on the page are looked at, so a page of a big table
    // costs no more than one of a small one.
    let rows: Vec<usize> = match a.get(1) {
        None | Some(Value::Nil) => {
            (from.min(t.rows)..(from.saturating_add(n)).min(t.rows)).collect()
        }
        Some(Value::Vec(v)) => v
            .iter()
            .skip(from)
            .take(n)
            .map(|i| t.row_index(F, i))
            .collect::<R<_>>()?,
        other => t
            .rows_of(F, other)?
            .into_iter()
            .skip(from)
            .take(n)
            .collect(),
    };
    Ok(Value::Vec(
        rows.iter()
            .map(|&r| {
                Value::Vec(
                    cols.iter()
                        .map(|&c| Value::str(&display(t.data[c].get(r).unwrap_or(&Value::Nil))))
                        .collect(),
                )
            })
            .collect(),
    ))
}

pub(crate) fn table_row(a: &[Value]) -> R<Value> {
    const F: &str = "table/row";
    let t = table(F, &a[0])?;
    let r = t.row_index(F, &a[1])?;
    Ok(Value::map(Map::from_distinct(
        t.columns
            .iter()
            .zip(&t.data)
            .map(|(c, d)| (Value::str(c), d.get(r).cloned().unwrap_or(Value::Nil)))
            .collect(),
    )))
}

pub(crate) fn table_column(a: &[Value]) -> R<Value> {
    const F: &str = "table/column";
    let t = table(F, &a[0])?;
    let c = t.col(F, &a[1])?;
    let rows = t.rows_of(F, a.get(2))?;
    let vals = t.values(c);
    Ok(Value::Vec(rows.iter().map(|&r| vals[r].clone()).collect()))
}
