//! Tables, a native plugin: read CSV text into columns, then filter, sort,
//! summarise, group and bin them in Rust, for data tools such as a data
//! explorer, a level-balance sheet or a leaderboard browser.
//!
//! ```yaml
//! t   =: table-csv(fs-text(in "f"))               # or table-of(env.data.items)
//! idx =: table-query(t {"where" [["pop" ">" 1000]] "sort" ["pop" "desc"]})
//! rows =: table-page(t idx 0 30)                    # 30 rows of display text
//! st  =: table-stats(t "pop" idx)                   # count, mean, median, top values...
//! bars =: table-group(t idx "region" {"value" "pop" "agg" "sum"})
//! ```
//!
//! A game asks for it with `requires: [table]`. A table is a plain YS map, so
//! it can go in the state, print, save and be read by YS:
//!
//! ```yaml
//! "columns" ["city" "pop" ...]     the column names, in order
//! "types"   ["text" "number" ...]  each column's type (below)
//! "data"    [[...] [...] ...]      one vector of values per column
//! "rows"    1234                   how many rows
//! ```
//!
//! A column is one of these types, worked out from its values:
//!
//! - `number`: every value is a number (ints stay ints when all are);
//! - `bool`: every value is `true` or `false`;
//! - `date`: every value is text that starts `YYYY-MM-DD` (kept as text,
//!   which sorts by date);
//! - `text`: anything else;
//! - `empty`: no values at all.
//!
//! A missing value (an empty CSV field, nil in a record) is nil in any column.
//!
//! The functions that pick rows answer an **index vector**, `[i ...]`, the row
//! numbers in order; the others take one (nil for every row), so a query is
//! worked out once and every view of it reuses it.
//!
//! Every function is pure: no clocks, files or randomness, sorts are stable,
//! sums run in row order, and the float maths is the same on every machine,
//! so lockstep peers, replays and the browser agree.

use gay_plugin::{NativeFunction, NativePlugin};

pub mod lint;
use std::cmp::Ordering;
use std::collections::HashMap;
use gay_ys::eval::{R, err};
use gay_ys::map::Map;
use gay_ys::value::{Value, pr_str};

/// The plugin, as `gay_ys_host::plugins` lists it.
pub struct Table;

static FUNCTIONS: &[NativeFunction] = &[
    NativeFunction {
        name: "table-csv",
        args: "text opts?",
        min_args: 1,
        doc: "CSV (or TSV) text as a table: columns typed number, bool, date or text. opts: sep, header, limit.",
        f: table_csv,
    },
    NativeFunction {
        name: "table-of",
        args: "data",
        min_args: 1,
        doc: "A table from records (a vector of maps), rows (a vector of vectors, the first one the names) or columns (a map of name to vector).",
        f: table_of,
    },
    NativeFunction {
        name: "table-query",
        args: "t q",
        min_args: 2,
        doc: "The index vector of the rows that pass q's where filters and search, in q's sort order.",
        f: table_query,
    },
    NativeFunction {
        name: "table-page",
        args: "t idx from n cols?",
        min_args: 4,
        doc: "n rows of idx from position from, each a vector of display strings (of cols, or every column).",
        f: table_page,
    },
    NativeFunction {
        name: "table-row",
        args: "t i",
        min_args: 2,
        doc: "Row i as a map of column name to value.",
        f: table_row,
    },
    NativeFunction {
        name: "table-column",
        args: "t col idx?",
        min_args: 2,
        doc: "The values of one column (a name or a position), for the rows in idx.",
        f: table_column,
    },
    NativeFunction {
        name: "table-stats",
        args: "t col idx?",
        min_args: 2,
        doc: "A column's summary over idx: count, missing, unique, min, max, top values; for numbers also sum, mean, std, median, q1, q3.",
        f: table_stats,
    },
    NativeFunction {
        name: "table-group",
        args: "t idx by opts?",
        min_args: 3,
        doc: "The rows grouped by a column: keys, counts and an aggregate (count, sum, mean, min, max, median) of opts value per group.",
        f: table_group,
    },
    NativeFunction {
        name: "table-hist",
        args: "t col idx opts?",
        min_args: 3,
        doc: "A histogram of a number column: bins equal-width bins from min to max, as edges and counts.",
        f: table_hist,
    },
    NativeFunction {
        name: "table-xy",
        args: "t idx x y opts?",
        min_args: 4,
        doc: "The points of two number columns, for a scatter or line chart: xs, ys, rows and their bounds; at most opts max points.",
        f: table_xy,
    },
    NativeFunction {
        name: "table-csv-out",
        args: "t idx cols?",
        min_args: 2,
        doc: "The rows in idx (and cols, or every column) as CSV text with a header line.",
        f: table_csv_out,
    },
    NativeFunction {
        name: "table-text",
        args: "v",
        min_args: 1,
        doc: "A value as table-page shows it: numbers to at most 4 decimals, nil as an empty string.",
        f: table_text,
    },
];

impl NativePlugin for Table {
    fn name(&self) -> &'static str {
        "table"
    }

    fn description(&self) -> &'static str {
        "Tables: CSV parsing, filters, sorting, statistics, grouping and histograms in Rust (table-csv, table-query, table-stats, ...)."
    }

    fn version(&self) -> Option<&'static str> {
        Some(env!("CARGO_PKG_VERSION"))
    }

    fn license(&self) -> Option<&'static str> {
        Some(env!("CARGO_PKG_LICENSE"))
    }

    fn functions(&self) -> &'static [NativeFunction] {
        FUNCTIONS
    }

    fn rules(&self) -> &'static [gay_plugin::NativeRule] {
        lint::RULES
    }
}

/// The functions that take an options map: which argument (from 0) and
/// the keys it may have. Also read by the lint rule `table/unknown-option`.
pub const OPTIONS: &[(&str, usize, &[&str])] = &[
    ("table-csv", 1, &["sep", "header", "limit"]),
    (
        "table-query",
        1,
        &["where", "search", "sort", "rows", "limit"],
    ),
    (
        "table-group",
        3,
        &["value", "agg", "sort", "limit", "prefix"],
    ),
    ("table-hist", 3, &["bins", "min", "max"]),
    ("table-xy", 4, &["max", "sort"]),
];

fn options_of(f: &str) -> &'static [&'static str] {
    OPTIONS
        .iter()
        .find(|(n, ..)| *n == f)
        .map_or(&[], |(_, _, k)| k)
}

// ---------------------------------------------------------------- types

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Number,
    Bool,
    Date,
    Text,
    Empty,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Number => "number",
            Kind::Bool => "bool",
            Kind::Date => "date",
            Kind::Text => "text",
            Kind::Empty => "empty",
        }
    }

    fn from_name(s: &str) -> Option<Kind> {
        Some(match s {
            "number" => Kind::Number,
            "bool" => Kind::Bool,
            "date" => Kind::Date,
            "text" => Kind::Text,
            "empty" => Kind::Empty,
            _ => return None,
        })
    }
}

/// Does `s` start with an ISO date, `YYYY-MM-DD`, and nothing else or a
/// time after it (`T` or a space)?
pub fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() < 10 {
        return false;
    }
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    if !(digits(0..4) && b[4] == b'-' && digits(5..7) && b[7] == b'-' && digits(8..10)) {
        return false;
    }
    let month = (b[5] - b'0') * 10 + (b[6] - b'0');
    let day = (b[8] - b'0') * 10 + (b[9] - b'0');
    (1..=12).contains(&month)
        && (1..=31).contains(&day)
        && (b.len() == 10 || b[10] == b'T' || b[10] == b' ')
}

/// A CSV field as a number, if it is one: an optional sign, digits with at
/// most one point, and an optional exponent. Not `inf`, `nan`, hex or `1_000`.
pub fn parse_number(s: &str) -> Option<Value> {
    let t = s.trim();
    let b = t.as_bytes();
    if b.is_empty() || b.len() > 64 {
        return None;
    }
    let mut i = usize::from(b[0] == b'+' || b[0] == b'-');
    let (mut digits, mut point, mut exp) = (0, false, false);
    while i < b.len() {
        match b[i] {
            b'0'..=b'9' => digits += 1,
            b'.' if !point && !exp => point = true,
            b'e' | b'E' if digits > 0 && !exp => {
                exp = true;
                if i + 1 < b.len() && (b[i + 1] == b'+' || b[i + 1] == b'-') {
                    i += 1;
                }
                if i + 1 >= b.len() {
                    return None;
                }
            }
            _ => return None,
        }
        i += 1;
    }
    if digits == 0 {
        return None;
    }
    if !point
        && !exp
        && let Ok(n) = t.trim_start_matches('+').parse::<i64>()
    {
        return Some(Value::Int(n));
    }
    t.parse::<f64>()
        .ok()
        .filter(|f| f.is_finite())
        .map(Value::Float)
}

fn parse_bool(s: &str) -> Option<bool> {
    let t = s.trim();
    if t.eq_ignore_ascii_case("true") {
        Some(true)
    } else if t.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

/// The type of a column of CSV fields (empty ones left out).
fn kind_of_fields<'a>(fields: impl Iterator<Item = &'a str> + Clone) -> Kind {
    let mut any = false;
    let (mut num, mut boolean, mut date) = (true, true, true);
    for f in fields {
        if f.trim().is_empty() {
            continue;
        }
        any = true;
        num = num && parse_number(f).is_some();
        boolean = boolean && parse_bool(f).is_some();
        date = date && is_date(f.trim());
        if !(num || boolean || date) {
            return Kind::Text;
        }
    }
    match () {
        _ if !any => Kind::Empty,
        _ if num => Kind::Number,
        _ if boolean => Kind::Bool,
        _ if date => Kind::Date,
        _ => Kind::Text,
    }
}

/// The type of a column of YS values (nils left out).
fn kind_of_values<'a>(vals: impl Iterator<Item = &'a Value>) -> Kind {
    let mut any = false;
    let (mut num, mut boolean, mut date) = (true, true, true);
    for v in vals {
        match v {
            Value::Nil => continue,
            Value::Int(_) | Value::Float(_) => (boolean, date) = (false, false),
            Value::Bool(_) => (num, date) = (false, false),
            Value::Str(s) => (num, boolean, date) = (false, false, date && is_date(s)),
            _ => return Kind::Text,
        }
        any = true;
        if !(num || boolean || date) {
            return Kind::Text;
        }
    }
    match () {
        _ if !any => Kind::Empty,
        _ if num => Kind::Number,
        _ if boolean => Kind::Bool,
        _ if date => Kind::Date,
        _ => Kind::Text,
    }
}

/// A value as the table shows it: whole numbers as they are, others to at
/// most 4 decimals without trailing zeros, nil as nothing.
pub fn display(v: &Value) -> String {
    match v {
        Value::Nil => String::new(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => float_text(*f),
        Value::Bool(b) => b.to_string(),
        Value::Str(s) => s.to_string(),
        other => pr_str(other),
    }
}

fn float_text(f: f64) -> String {
    if f.fract() == 0.0 && f.abs() < 1e15 {
        return format!("{f:.0}");
    }
    if f.abs() >= 1e15 || (f != 0.0 && f.abs() < 1e-4) {
        return format!("{f:e}");
    }
    let s = format!("{f:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" {
        "0".to_string()
    } else {
        s.to_string()
    }
}

/// A value as CSV writes it: numbers in full (they read back the same).
fn csv_text(v: &Value) -> String {
    match v {
        Value::Float(f) if f.fract() == 0.0 && f.abs() < 1e15 => format!("{f:.0}"),
        Value::Float(f) => format!("{f}"),
        other => display(other),
    }
}

fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Int(i) => Some(*i as f64),
        Value::Float(f) => Some(*f),
        _ => None,
    }
}

/// The order of two values in one column: nil after everything, numbers by
/// value, false before true, text by its lower case and then its bytes.
fn compare(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::Nil, Value::Nil) => Ordering::Equal,
        (Value::Nil, _) => Ordering::Greater,
        (_, Value::Nil) => Ordering::Less,
        _ => match (number(a), number(b)) {
            (Some(x), Some(y)) => x.total_cmp(&y),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            _ => match (a, b) {
                (Value::Bool(x), Value::Bool(y)) => x.cmp(y),
                _ => {
                    let (x, y) = (display(a), display(b));
                    x.to_lowercase()
                        .cmp(&y.to_lowercase())
                        .then_with(|| x.cmp(&y))
                }
            },
        },
    }
}

/// A value's sort key, worked out once a row so a sort doesn't lower-case
/// text on every comparison. Ordered as [`compare`] orders the values.
enum Key {
    Num(f64),
    Bool(bool),
    Text(String, std::rc::Rc<str>),
    Nil,
}

fn key_of(v: &Value) -> Key {
    match v {
        Value::Nil => Key::Nil,
        Value::Int(i) => Key::Num(*i as f64),
        Value::Float(f) => Key::Num(*f),
        Value::Bool(b) => Key::Bool(*b),
        Value::Str(s) => Key::Text(s.to_lowercase(), s.clone()),
        other => {
            let t = display(other);
            Key::Text(t.to_lowercase(), std::rc::Rc::from(t.as_str()))
        }
    }
}

fn cmp_key(a: &Key, b: &Key) -> Ordering {
    match (a, b) {
        (Key::Nil, Key::Nil) => Ordering::Equal,
        (Key::Nil, _) => Ordering::Greater,
        (_, Key::Nil) => Ordering::Less,
        (Key::Num(x), Key::Num(y)) => x.total_cmp(y),
        (Key::Num(_), _) => Ordering::Less,
        (_, Key::Num(_)) => Ordering::Greater,
        (Key::Bool(x), Key::Bool(y)) => x.cmp(y),
        (Key::Bool(_), _) => Ordering::Less,
        (_, Key::Bool(_)) => Ordering::Greater,
        (Key::Text(a, x), Key::Text(b, y)) => a.cmp(b).then_with(|| x.cmp(y)),
    }
}

/// Does `hay` hold `needle` (already lower case), ignoring case? Without
/// making a lower-case copy when both are ASCII.
fn contains_ci(hay: &str, needle: &str) -> bool {
    if hay.is_ascii() && needle.is_ascii() {
        let (h, n) = (hay.as_bytes(), needle.as_bytes());
        n.is_empty()
            || h.windows(n.len())
                .any(|w| w.iter().zip(n).all(|(a, b)| a.to_ascii_lowercase() == *b))
    } else {
        hay.to_lowercase().contains(needle)
    }
}

/// Does a value's text hold `needle` (lower case)?
fn value_has(v: &Value, needle: &str) -> bool {
    match v {
        Value::Nil => false,
        Value::Str(s) => contains_ci(s, needle),
        // A number's text is digits, a sign, a point and maybe an exponent:
        // no need to write it out to look for anything else.
        Value::Int(_) | Value::Float(_)
            if !needle
                .bytes()
                .all(|b| b.is_ascii_digit() || b"+-.e".contains(&b)) =>
        {
            false
        }
        other => contains_ci(&display(other), needle),
    }
}

// ---------------------------------------------------------------- the table

/// A table value's parts, checked, read in place.
struct T<'a> {
    columns: Vec<String>,
    kinds: Vec<Kind>,
    data: Vec<&'a gay_ys::Vector>,
    rows: usize,
}

fn bad_table<X>(f: &str, t: &Value) -> R<X> {
    err(format!(
        "{f}: want a table from table-csv or table-of, got {}",
        t.type_name()
    ))
}

fn table<'a>(f: &str, t: &'a Value) -> R<T<'a>> {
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
    fn col(&self, f: &str, c: &Value) -> R<usize> {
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
    fn rows_of(&self, f: &str, idx: Option<&Value>) -> R<Vec<usize>> {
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

    fn row_index(&self, f: &str, i: &Value) -> R<usize> {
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
    fn values(&self, c: usize) -> Vec<&Value> {
        self.data[c].iter().collect()
    }
}

fn make_table(columns: Vec<String>, kinds: Vec<Kind>, data: Vec<Vec<Value>>, rows: usize) -> Value {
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
fn unique_names(names: Vec<String>) -> Vec<String> {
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
fn opts<'a>(f: &str, v: Option<&'a Value>, known: &[&str]) -> R<Option<&'a Map>> {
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

fn opt<'a>(m: Option<&'a Map>, k: &str) -> Option<&'a Value> {
    m.and_then(|m| m.get(&Value::str(k)))
        .filter(|v| !matches!(v, Value::Nil))
}

fn opt_int(f: &str, m: Option<&Map>, k: &str, default: i64, min: i64) -> R<i64> {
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

fn opt_str<'a>(f: &str, m: Option<&'a Map>, k: &str) -> R<Option<&'a str>> {
    match opt(m, k) {
        None => Ok(None),
        Some(Value::Str(s)) => Ok(Some(s)),
        Some(other) => err(format!("{f}: {k} must be text, got {}", pr_str(other))),
    }
}

fn opt_bool(f: &str, m: Option<&Map>, k: &str, default: bool) -> R<bool> {
    match opt(m, k) {
        None => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(other) => err(format!(
            "{f}: {k} must be true or false, got {}",
            pr_str(other)
        )),
    }
}

fn ints(v: impl Iterator<Item = usize>) -> Value {
    Value::Vec(v.map(|i| Value::Int(i as i64)).collect())
}

fn map(pairs: Vec<(&str, Value)>) -> Value {
    Value::map(Map::from_distinct(
        pairs.into_iter().map(|(k, v)| (Value::str(k), v)).collect(),
    ))
}

fn text_arg<'a>(f: &str, what: &str, v: &'a Value) -> R<&'a str> {
    match v {
        Value::Str(s) => Ok(s),
        other => err(format!(
            "{f}: {what} must be text, got {}",
            other.type_name()
        )),
    }
}

// ---------------------------------------------------------------- reading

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

fn table_csv(a: &[Value]) -> R<Value> {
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

fn table_of(a: &[Value]) -> R<Value> {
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

// ---------------------------------------------------------------- queries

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

fn table_query(a: &[Value]) -> R<Value> {
    const F: &str = "table-query";
    let t = table(F, &a[0])?;
    let o = opts(F, a.get(1), options_of("table-query"))?;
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

fn col_list(f: &str, t: &T, v: Option<&Value>) -> R<Vec<usize>> {
    match v {
        None | Some(Value::Nil) => Ok((0..t.columns.len()).collect()),
        Some(Value::Vec(cs)) => cs.iter().map(|c| t.col(f, c)).collect(),
        Some(other) => err(format!(
            "{f}: cols wants a vector of column names, got {}",
            other.type_name()
        )),
    }
}

fn table_page(a: &[Value]) -> R<Value> {
    const F: &str = "table-page";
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

fn table_row(a: &[Value]) -> R<Value> {
    const F: &str = "table-row";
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

fn table_column(a: &[Value]) -> R<Value> {
    const F: &str = "table-column";
    let t = table(F, &a[0])?;
    let c = t.col(F, &a[1])?;
    let rows = t.rows_of(F, a.get(2))?;
    let vals = t.values(c);
    Ok(Value::Vec(rows.iter().map(|&r| vals[r].clone()).collect()))
}

// ---------------------------------------------------------------- summaries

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

fn table_stats(a: &[Value]) -> R<Value> {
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

fn table_group(a: &[Value]) -> R<Value> {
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

fn opt_num(f: &str, m: Option<&Map>, k: &str) -> R<Option<f64>> {
    match opt(m, k) {
        None => Ok(None),
        Some(v) => match number(v) {
            Some(x) if x.is_finite() => Ok(Some(x)),
            _ => err(format!("{f}: {k} must be a number, got {}", pr_str(v))),
        },
    }
}

fn table_hist(a: &[Value]) -> R<Value> {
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

fn table_xy(a: &[Value]) -> R<Value> {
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

fn table_csv_out(a: &[Value]) -> R<Value> {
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

fn table_text(a: &[Value]) -> R<Value> {
    Ok(Value::str(&display(&a[0])))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(x: &str) -> Value {
        Value::str(x)
    }

    fn csv(text: &str) -> Value {
        table_csv(&[s(text)]).ok().unwrap()
    }

    fn get<'a>(m: &'a Value, k: &str) -> &'a Value {
        let Value::Map(m) = m else {
            panic!("not a map: {}", pr_str(m))
        };
        m.get(&s(k)).unwrap_or_else(|| panic!("no {k}"))
    }

    fn idx(v: &Value) -> Vec<i64> {
        let Value::Vec(v) = v else { panic!() };
        v.iter()
            .map(|x| if let Value::Int(i) = x { *i } else { panic!() })
            .collect()
    }

    const CITIES: &str = "city,pop,coast,founded\nAster,1200,true,1820-05-01\nbrill,800,false,1901-01-01\nCove,,true,1700-12-31\n\"Dun, The\",2500.5,false,\n";

    #[test]
    fn types_are_worked_out() {
        let t = csv(CITIES);
        assert_eq!(
            pr_str(get(&t, "types")),
            "[\"text\" \"number\" \"bool\" \"date\"]"
        );
        assert_eq!(get(&t, "rows"), &Value::Int(4));
        let row = table_row(&[t.clone(), Value::Int(3)]).ok().unwrap();
        assert_eq!(get(&row, "city"), &s("Dun, The"));
        assert_eq!(get(&row, "pop"), &Value::Float(2500.5));
        assert_eq!(get(&row, "founded"), &Value::Nil);
        let row = table_row(&[t, Value::Int(0)]).ok().unwrap();
        assert_eq!(get(&row, "pop"), &Value::Int(1200));
    }

    #[test]
    fn separators_and_headers() {
        let t = csv("a;b\n1;x\n2;y\n");
        assert_eq!(pr_str(get(&t, "columns")), "[\"a\" \"b\"]");
        let t = table_csv(&[s("1\t2\n3\t4\n"), map(vec![("header", Value::Bool(false))])])
            .ok()
            .unwrap();
        assert_eq!(pr_str(get(&t, "columns")), "[\"column 1\" \"column 2\"]");
        assert_eq!(get(&t, "rows"), &Value::Int(2));
        let t = csv("x,x,\n1,2,3,4\n");
        assert_eq!(
            pr_str(get(&t, "columns")),
            "[\"x\" \"x 2\" \"column 3\" \"column 4\"]"
        );
        assert!(table_csv(&[s("a"), map(vec![("bogus", Value::Int(1))])]).is_err());
    }

    #[test]
    fn numbers_parse_strictly() {
        for bad in [
            "inf", "NaN", "1_000", "0x10", "1.2.3", "e5", "-", "1e", "1,5",
        ] {
            assert!(parse_number(bad).is_none(), "{bad}");
        }
        assert_eq!(parse_number("+7"), Some(Value::Int(7)));
        assert_eq!(parse_number("1e3"), Some(Value::Float(1000.0)));
        assert_eq!(parse_number(" -2.5 "), Some(Value::Float(-2.5)));
        assert_eq!(
            parse_number("99999999999999999999"),
            Some(Value::Float(1e20))
        );
    }

    #[test]
    fn query_filters_sorts_and_searches() {
        let t = csv(CITIES);
        let q = |q: Value| idx(&table_query(&[t.clone(), q]).ok().unwrap());
        let w = |c: &str, op: &str, v: Value| Value::vec(vec![s(c), s(op), v]);
        assert_eq!(
            q(map(vec![(
                "where",
                Value::vec(vec![w("pop", ">", Value::Int(1000))])
            )])),
            vec![0, 3]
        );
        assert_eq!(
            q(map(vec![(
                "where",
                Value::vec(vec![w("pop", ">", s("1000"))])
            )])),
            vec![0, 3]
        );
        assert_eq!(
            q(map(vec![(
                "where",
                Value::vec(vec![w("city", "=", s("BRILL"))])
            )])),
            vec![1]
        );
        assert_eq!(
            q(map(vec![(
                "where",
                Value::vec(vec![Value::vec(vec![s("pop"), s("empty")])])
            )])),
            vec![2]
        );
        assert_eq!(
            q(map(vec![(
                "where",
                Value::vec(vec![w("coast", "=", s("true"))])
            )])),
            vec![0, 2]
        );
        assert_eq!(
            q(map(vec![(
                "where",
                Value::vec(vec![w(
                    "city",
                    "in",
                    Value::vec(vec![s("cove"), s("aster")])
                )])
            )])),
            vec![0, 2]
        );
        assert_eq!(q(map(vec![("search", s("dun"))])), vec![3]);
        assert_eq!(
            q(map(vec![("sort", Value::vec(vec![s("pop"), s("desc")]))])),
            vec![3, 0, 1, 2]
        );
        assert_eq!(q(map(vec![("sort", s("city"))])), vec![0, 1, 2, 3]);
        assert_eq!(
            q(map(vec![("sort", s("founded")), ("limit", Value::Int(2))])),
            vec![2, 0]
        );
        assert!(
            table_query(&[
                t.clone(),
                map(vec![(
                    "where",
                    Value::vec(vec![w("nope", "=", Value::Int(1))])
                )])
            ])
            .is_err()
        );
        assert!(
            table_query(&[
                t,
                map(vec![(
                    "where",
                    Value::vec(vec![w("pop", "~", Value::Int(1))])
                )])
            ])
            .is_err()
        );
    }

    #[test]
    fn stats_group_hist() {
        let t = csv("k,v\na,1\nb,2\na,3\nc,\na,10\n");
        let st = table_stats(&[t.clone(), s("v")]).ok().unwrap();
        assert_eq!(get(&st, "count"), &Value::Int(4));
        assert_eq!(get(&st, "missing"), &Value::Int(1));
        assert_eq!(get(&st, "median"), &Value::Float(2.5));
        assert_eq!(get(&st, "sum"), &Value::Int(16));
        let st = table_stats(&[t.clone(), s("k")]).ok().unwrap();
        assert_eq!(pr_str(get(&st, "top")), "[[\"a\" 3] [\"b\" 1] [\"c\" 1]]");
        let g = table_group(&[
            t.clone(),
            Value::Nil,
            s("k"),
            map(vec![("value", s("v")), ("agg", s("sum"))]),
        ])
        .ok()
        .unwrap();
        assert_eq!(pr_str(get(&g, "keys")), "[\"a\" \"b\" \"c\"]");
        assert_eq!(pr_str(get(&g, "values")), "[14 2 nil]");
        let g = table_group(&[
            t.clone(),
            Value::Nil,
            s("k"),
            map(vec![("limit", Value::Int(1))]),
        ])
        .ok()
        .unwrap();
        assert_eq!(pr_str(get(&g, "keys")), "[\"a\"]");
        assert_eq!(
            pr_str(get(&g, "other")),
            "{\"groups\" 2, \"count\" 2, \"value\" 2}"
        );
        let h = table_hist(&[
            t.clone(),
            s("v"),
            Value::Nil,
            map(vec![("bins", Value::Int(3))]),
        ])
        .ok()
        .unwrap();
        assert_eq!(pr_str(get(&h, "counts")), "[3 0 1]");
        assert_eq!(pr_str(get(&h, "edges")), "[1 4 7 10]");
        assert!(table_hist(&[t, s("k"), Value::Nil]).is_err());
    }

    #[test]
    fn group_by_month_prefix() {
        let t = csv("d,v\n2025-01-03,1\n2025-02-01,2\n2025-01-20,3\n");
        let g = table_group(&[
            t,
            Value::Nil,
            s("d"),
            map(vec![
                ("prefix", Value::Int(7)),
                ("value", s("v")),
                ("agg", s("mean")),
            ]),
        ])
        .ok()
        .unwrap();
        assert_eq!(pr_str(get(&g, "keys")), "[\"2025-01\" \"2025-02\"]");
        assert_eq!(pr_str(get(&g, "values")), "[2.0 2.0]");
    }

    #[test]
    fn records_rows_and_columns() {
        let recs = Value::vec(vec![
            map(vec![("name", s("a")), ("n", Value::Int(1))]),
            map(vec![
                ("name", s("b")),
                ("n", Value::Float(2.5)),
                ("extra", Value::vec(vec![Value::Int(1)])),
            ]),
        ]);
        let t = table_of(&[recs]).ok().unwrap();
        assert_eq!(pr_str(get(&t, "columns")), "[\"name\" \"n\" \"extra\"]");
        assert_eq!(pr_str(get(&t, "types")), "[\"text\" \"number\" \"text\"]");
        assert_eq!(get(&t, "rows"), &Value::Int(2));
        let rows = Value::vec(vec![
            Value::vec(vec![s("a"), s("b")]),
            Value::vec(vec![Value::Int(1), s("x")]),
            Value::vec(vec![Value::Int(2)]),
        ]);
        let t = table_of(&[rows]).ok().unwrap();
        assert_eq!(pr_str(get(&t, "data")), "[[1 2] [\"x\" nil]]");
        let mixed = Value::vec(vec![
            map(vec![("v", Value::Int(1))]),
            map(vec![("v", s("two"))]),
        ]);
        let t = table_of(&[mixed]).ok().unwrap();
        assert_eq!(pr_str(get(&t, "data")), "[[\"1\" \"two\"]]");
    }

    #[test]
    fn page_xy_and_csv_out() {
        let t = csv(CITIES);
        let p = table_page(&[
            t.clone(),
            Value::vec(vec![Value::Int(3), Value::Int(2)]),
            Value::Int(0),
            Value::Int(5),
            Value::vec(vec![s("city"), s("pop")]),
        ])
        .ok()
        .unwrap();
        assert_eq!(pr_str(&p), "[[\"Dun, The\" \"2500.5\"] [\"Cove\" \"\"]]");
        let xy = table_xy(&[
            t.clone(),
            Value::Nil,
            s("pop"),
            s("pop"),
            map(vec![("sort", Value::Bool(true))]),
        ])
        .ok()
        .unwrap();
        assert_eq!(pr_str(get(&xy, "rows")), "[1 0 3]");
        let out = table_csv_out(&[t.clone(), Value::vec(vec![Value::Int(3)])])
            .ok()
            .unwrap();
        assert_eq!(
            out,
            s("city,pop,coast,founded\n\"Dun, The\",2500.5,false,\n")
        );
        let back = csv(&display(
            &table_csv_out(&[t.clone(), Value::Nil]).ok().unwrap(),
        ));
        assert_eq!(pr_str(get(&back, "data")), pr_str(get(&t, "data")));
    }

    #[test]
    fn stats_of_a_number_column_edited_to_text() {
        // A game set a cell of a number column to text: no panic, no NaN.
        let t = csv("n\n1\n2\n");
        let Value::Map(m) = &t else { unreachable!() };
        let mut m = (**m).clone();
        m.insert(
            s("data"),
            Value::vec(vec![Value::vec(vec![s("x"), s("y")])]),
        );
        let st = table_stats(&[Value::map(m), s("n")]).ok().unwrap();
        assert_eq!(get(&st, "count"), &Value::Int(2));
        let Value::Map(st) = &st else { unreachable!() };
        assert!(st.get(&s("mean")).is_none());
    }

    #[test]
    fn display_rounds() {
        assert_eq!(float_text(2.0), "2");
        assert_eq!(float_text(0.1 + 0.2), "0.3");
        assert_eq!(float_text(-0.00001), "-1e-5");
        assert_eq!(float_text(1.23456), "1.2346");
        assert!(
            is_date("2025-12-03")
                && is_date("2025-12-03T10:00")
                && !is_date("2025-13-01")
                && !is_date("2025-1-01")
        );
    }
}
