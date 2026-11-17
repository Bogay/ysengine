// Ported from YAMLScript 0.3.7 (`yamlscript.ast` and `yamlscript.printer`),
// Copyright (c) 2022-2026 Ingy döt Net and contributors, MIT License.
// See NOTICE in this crate.

//! The AST that the builder, transformer and constructor pass along, and the
//! printer that turns it into Clojure text.
//!
//! Upstream these are plain Clojure data: maps such as `{:Sym foo}` or
//! `{:Lst [...]}` (with `:&`, `:!` and `:|?` keys on some), vectors of them,
//! and `nil`. The stages lean on that: a pair's key can be one node or a
//! vector of nodes, and `(:Sym x)` is simply nil for anything else. [`V`]
//! keeps that shape so the port can follow upstream line by line.

use crate::compose::Cond;
use std::rc::Rc;

/// A value: `nil`, a vector (or seq) of values, or one AST node.
#[derive(Clone, Debug, Default)]
pub enum V {
    #[default]
    Nil,
    L(Vec<V>),
    N(Rc<Node>),
}

/// One AST node map. `data` is the `:yamlscript/data` metadata, which `=`
/// ignores.
#[derive(Clone, Debug)]
pub struct Node {
    pub k: K,
    pub anchor: Option<String>,
    pub tag: Option<String>,
    pub cond: Option<Cond>,
    pub data: bool,
    /// The transformer rebuilds `xmap` and `dmap` nodes as hash maps, so
    /// with an anchor, `:&` becomes their first key, and later stages that
    /// dispatch on the first key no longer see the node type. Upstream's
    /// output for such nodes is odd (or an error); this flag reproduces it.
    pub anchor_first: bool,
    /// Already through `transform_node`; see there.
    pub done: bool,
}

impl PartialEq for Node {
    fn eq(&self, o: &Node) -> bool {
        self.k == o.k && self.anchor == o.anchor && self.tag == o.tag && self.cond == o.cond
    }
}

impl PartialEq for V {
    fn eq(&self, o: &V) -> bool {
        match (self, o) {
            (V::Nil, V::Nil) => true,
            (V::L(a), V::L(b)) => a == b,
            (V::N(a), V::N(b)) => a == b,
            _ => false,
        }
    }
}

/// A reference step (`yamlscript.references/parse-reference`).
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Call(String),
    Last,
    Lookup(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ref {
    pub source: String,
    /// `stream`, `root`, `container` or `alias`.
    pub kind: &'static str,
    pub name: Option<String>,
    pub level: usize,
    pub offset: Option<i64>,
    pub steps: Vec<Step>,
    pub snapshot: bool,
}

/// A dotted or mixed assignment (`{:Assign {...}}`).
#[derive(Clone, Debug, PartialEq)]
pub struct Assign {
    /// Raw targets before `transform-assign`, or `{:root :steps}` pairs after.
    pub targets: Vec<Target>,
    pub operator: Option<V>,
    pub condition: Option<V>,
    pub updaters: Option<V>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Raw(V),
    Root { root: V, steps: Option<V> },
}

#[derive(Clone, Debug, PartialEq)]
pub enum K {
    Lst(Vec<V>),
    Vec(Vec<V>),
    Set(Vec<V>),
    Map(Vec<V>),
    Tup(Vec<V>),
    Splat(V),
    Spc(String),
    Sym(String),
    /// `{:Sym [sym default]}`: a `name=` argument with its default.
    SymD(String, V),
    QSym(String),
    Qts(String),
    Chr(String),
    Int(i64),
    /// Any other number literal, as upstream's printer prints it.
    Num(String),
    Flt(Option<f64>),
    Str(String),
    /// A keyword, without the colon.
    Key(String),
    Tok(String),
    Rgx(String),
    Bln(bool),
    Nil,
    Clj(String),
    XMap(Vec<V>),
    FMap(Vec<V>),
    DMap(Vec<V>),
    Dot(Vec<V>),
    Ref(Ref),
    /// `:Ali` (code and data mode aliases).
    Ali(String),
    /// `:ali` (bare mode aliases).
    BareAli(String),
    Form(V),
    Assign(Box<Assign>),
    /// A node map with no type key: what an empty value with an anchor,
    /// tag or condition builds to. It prints as nothing.
    Empty,
}

impl K {
    pub fn v(self) -> V {
        V::N(Rc::new(Node {
            k: self,
            anchor: None,
            tag: None,
            cond: None,
            data: false,
            anchor_first: false,
            done: false,
        }))
    }
}

// Constructors, named after `yamlscript.ast`.

pub fn lst(v: Vec<V>) -> V {
    K::Lst(v).v()
}
pub fn vect(v: Vec<V>) -> V {
    K::Vec(v).v()
}
pub fn sym(s: impl Into<String>) -> V {
    K::Sym(s.into()).v()
}
pub fn qsym(s: impl Into<String>) -> V {
    K::QSym(s.into()).v()
}
pub fn qts(s: impl Into<String>) -> V {
    K::Qts(s.into()).v()
}
pub fn string(s: impl Into<String>) -> V {
    K::Str(s.into()).v()
}
pub fn key(s: impl Into<String>) -> V {
    K::Key(s.into()).v()
}
pub fn int(n: i64) -> V {
    K::Int(n).v()
}
pub fn nil() -> V {
    K::Nil.v()
}

/// `(Form list)`: a single map form as is, otherwise a list.
pub fn form(list: Vec<V>) -> V {
    if list.len() == 1 && matches!(list[0], V::N(_)) {
        return list.into_iter().next().unwrap();
    }
    lst(list)
}

/// `(MapNode list)`: an ordered map; a repeated key keeps its first place and
/// takes the last value (`array-map`).
pub fn map_node(list: Vec<V>) -> Result<V, String> {
    if list.len() % 2 != 0 {
        return Err("Odd number of elements in map".into());
    }
    let mut out: Vec<V> = Vec::with_capacity(list.len());
    let mut it = list.into_iter();
    while let (Some(k), Some(v)) = (it.next(), it.next()) {
        match (0..out.len()).step_by(2).find(|&i| out[i] == k) {
            Some(i) => out[i + 1] = v,
            None => {
                out.push(k);
                out.push(v);
            }
        }
    }
    Ok(K::Map(out).v())
}

/// `ast/operators`.
pub fn operator(op: &V) -> Option<V> {
    let s = op.sym_plain()?;
    let to = match s {
        "." => "_dot_",
        ".." => "rng",
        "..." => "range",
        "+" => "add+",
        "-" => "sub+",
        "*" => "mul+",
        "/" => "div+",
        "//" => "quot",
        "!=" => "not=",
        "<" => "lt",
        ">" => "gt",
        "<=" => "le",
        ">=" => "ge",
        "||" => "or",
        "&&" => "and",
        "|||" => "or?",
        "&&&" => "and?",
        "%" => "rem",
        "%%" => "mod",
        "**" => "pow",
        _ => return None,
    };
    Some(sym(to))
}

impl V {
    pub fn node(&self) -> Option<&Node> {
        match self {
            V::N(n) => Some(n),
            _ => None,
        }
    }

    pub fn node_mut(&mut self) -> Option<&mut Node> {
        match self {
            V::N(n) => Some(Rc::make_mut(n)),
            _ => None,
        }
    }

    pub fn kind(&self) -> Option<&K> {
        self.node().map(|n| &n.k)
    }

    pub fn is_nil(&self) -> bool {
        matches!(self, V::Nil)
    }

    pub fn is_list(&self) -> bool {
        matches!(self, V::L(_))
    }

    pub fn items(&self) -> Option<&Vec<V>> {
        match self {
            V::L(v) => Some(v),
            _ => None,
        }
    }

    /// Clojure's `count`.
    pub fn count(&self) -> usize {
        match self {
            V::Nil => 0,
            V::L(v) => v.len(),
            V::N(n) => 1 + n.anchor.is_some() as usize + n.tag.is_some() as usize + n.cond.is_some() as usize,
        }
    }

    /// `(:Sym x)` when it is a plain symbol (not `name=` with a default).
    pub fn sym_plain(&self) -> Option<&str> {
        match self.kind() {
            Some(K::Sym(s)) => Some(s),
            _ => None,
        }
    }

    /// `(:Sym x)`, truthy for `name=` symbols too.
    pub fn is_sym(&self) -> bool {
        matches!(self.kind(), Some(K::Sym(_) | K::SymD(..)))
    }

    /// `(str (:Sym x))`.
    pub fn sym_str(&self) -> String {
        match self.kind() {
            Some(K::Sym(s)) => s.clone(),
            Some(K::SymD(s, d)) => format!("[{s} {}]", d.pr()),
            _ => String::new(),
        }
    }

    /// `(= {:Sym 'name} x)`.
    pub fn is_sym_named(&self, name: &str) -> bool {
        match self {
            V::N(n) => {
                matches!(&n.k, K::Sym(s) if s == name) && n.anchor.is_none() && n.tag.is_none() && n.cond.is_none()
            }
            _ => false,
        }
    }

    pub fn lst(&self) -> Option<&Vec<V>> {
        match self.kind() {
            Some(K::Lst(v)) => Some(v),
            _ => None,
        }
    }

    pub fn vec_items(&self) -> Option<&Vec<V>> {
        match self.kind() {
            Some(K::Vec(v)) => Some(v),
            _ => None,
        }
    }

    pub fn xmap(&self) -> Option<&Vec<V>> {
        match self.kind() {
            Some(K::XMap(v)) => Some(v),
            _ => None,
        }
    }

    pub fn fmap(&self) -> Option<&Vec<V>> {
        match self.kind() {
            Some(K::FMap(v)) => Some(v),
            _ => None,
        }
    }

    pub fn dmap(&self) -> Option<&Vec<V>> {
        match self.kind() {
            Some(K::DMap(v)) => Some(v),
            _ => None,
        }
    }

    pub fn str_val(&self) -> Option<&str> {
        match self.kind() {
            Some(K::Str(s)) => Some(s),
            _ => None,
        }
    }

    pub fn key_val(&self) -> Option<&str> {
        match self.kind() {
            Some(K::Key(s)) => Some(s),
            _ => None,
        }
    }

    pub fn cond(&self) -> Option<Cond> {
        self.node().and_then(|n| n.cond)
    }

    pub fn tag(&self) -> Option<&str> {
        self.node().and_then(|n| n.tag.as_deref())
    }

    pub fn data(&self) -> bool {
        self.node().is_some_and(|n| n.data)
    }

    pub fn with_data(mut self, data: bool) -> V {
        if let Some(n) = self.node_mut() {
            n.data = data;
        }
        self
    }

    /// `(get-in x [i])` on a vector.
    pub fn nth(&self, i: usize) -> Option<&V> {
        match self {
            V::L(v) => v.get(i),
            _ => None,
        }
    }

    /// A rough `pr-str`, for error messages.
    /// `(str x)` of the AST value as Clojure prints it: node maps as
    /// `{:Sym a, :& "x"}`, vectors as `[...]`. Upstream shows this text in
    /// some error messages and, for odd input, in the code itself.
    pub fn pr(&self) -> String {
        match self {
            V::Nil => "nil".into(),
            V::L(v) => format!("[{}]", v.iter().map(V::pr).collect::<Vec<_>>().join(" ")),
            V::N(n) => {
                let mut e = if n.k == K::Empty { vec![] } else { vec![n.k.pr()] };
                if let Some(a) = &n.anchor {
                    let at = if n.anchor_first { 0 } else { e.len() };
                    e.insert(at, format!(":& {}", pr_str(a)));
                }
                if let Some(t) = &n.tag {
                    e.push(format!(":! {}", pr_str(t)));
                }
                match n.cond {
                    Some(Cond::Truey) => e.push(":|? :truey".into()),
                    Some(Cond::Some) => e.push(":|? :some".into()),
                    None => {}
                }
                format!("{{{}}}", e.join(", "))
            }
        }
    }
}

/// Clojure's `pr-str` of a string.
pub fn pr_str(s: &str) -> String {
    format!("\"{}\"", pr_string(s))
}

fn pr_all(v: &[V]) -> String {
    format!("[{}]", v.iter().map(V::pr).collect::<Vec<_>>().join(" "))
}

fn pr_opt(v: &Option<V>) -> String {
    v.as_ref().map_or("nil".into(), V::pr)
}

impl K {
    /// The `:Key value` entry of a node map, as Clojure prints it.
    fn pr(&self) -> String {
        match self {
            K::Lst(v) => format!(":Lst {}", pr_all(v)),
            K::Vec(v) => format!(":Vec {}", pr_all(v)),
            K::Set(v) => format!(":Set {}", pr_all(v)),
            K::Map(v) => format!(":Map {}", pr_all(v)),
            K::Tup(v) => format!(":Tup {}", pr_all(v)),
            K::XMap(v) => format!(":xmap {}", pr_all(v)),
            K::FMap(v) => format!(":fmap {}", pr_all(v)),
            // A seq once the transformer has run, which is when it shows.
            K::DMap(v) => format!(":dmap ({})", v.iter().map(V::pr).collect::<Vec<_>>().join(" ")),
            K::Dot(v) => format!(":dot {}", pr_all(v)),
            K::Splat(x) => format!(":Splat {}", x.pr()),
            K::Form(x) => format!(":form {}", x.pr()),
            K::Spc(s) => format!(":Spc {}", pr_str(s)),
            K::Sym(s) => format!(":Sym {s}"),
            K::SymD(s, d) => format!(":Sym [{s} {}]", d.pr()),
            K::QSym(s) => format!(":QSym {s}"),
            K::Qts(s) => format!(":Qts {s}"),
            K::Chr(s) => format!(":Chr {s}"),
            K::Int(i) => format!(":Int {i}"),
            K::Num(s) => format!(":Num {s}"),
            K::Flt(f) => format!(":Flt {}", f.map_or("nil".into(), format_float)),
            K::Str(s) => format!(":Str {}", pr_str(s)),
            K::Key(s) => format!(":Key :{s}"),
            K::Tok(s) => format!(":Tok {s}"),
            K::Rgx(s) => format!(":Rgx {}", pr_str(s)),
            K::Bln(b) => format!(":Bln {b}"),
            K::Nil => ":Nil nil".into(),
            K::Clj(s) => format!(":Clj {}", pr_str(s)),
            K::Ali(s) => format!(":Ali {}", pr_str(s)),
            K::BareAli(s) => format!(":ali {}", pr_str(s)),
            K::Ref(r) => {
                let steps: Vec<String> = r
                    .steps
                    .iter()
                    .map(|s| match s {
                        Step::Call(c) => format!("[:call {c}]"),
                        Step::Last => "[:last]".into(),
                        Step::Lookup(l) => format!("[:lookup {}]", pr_str(l)),
                    })
                    .collect();
                format!(
                    ":Ref {{:source {}, :kind :{}, :name {}, :level {}, :offset {}, :steps [{}]{}}}",
                    pr_str(&r.source),
                    r.kind,
                    r.name.as_deref().map_or("nil".into(), pr_str),
                    r.level,
                    r.offset.map_or("nil".into(), |o| o.to_string()),
                    steps.join(" "),
                    if r.snapshot { ", :snapshot true" } else { "" }
                )
            }
            K::Empty => String::new(),
            K::Assign(a) => {
                let targets: Vec<String> = a
                    .targets
                    .iter()
                    .map(|t| match t {
                        Target::Raw(v) => v.pr(),
                        Target::Root { root, steps } => format!("{{:root {}, :steps {}}}", root.pr(), pr_opt(steps)),
                    })
                    .collect();
                format!(
                    ":Assign {{:targets [{}], :operator {}, :condition {}}}",
                    targets.join(" "),
                    pr_opt(&a.operator),
                    pr_opt(&a.condition)
                )
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Numbers, as Glojure reads and prints them.
// ---------------------------------------------------------------------------

/// `(str double)` in Glojure.
pub fn format_float(v: f64) -> String {
    if v.is_infinite() {
        return if v > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    if v.is_nan() {
        return "NaN".into();
    }
    // Go's int64(v) is the minimum int64 when out of range.
    let i = if (-9.223372036854776e18..9.223372036854776e18).contains(&v) { v as i64 } else { i64::MIN };
    if v == i as f64 {
        return format!("{i}.0");
    }
    format!("{v}")
}

/// `(Num s)`: plain integers that fit become `Int`, the rest are read as
/// Clojure numbers (`read-string`) and printed as `pr-str` would.
pub fn num(s: &str) -> Result<V, String> {
    let small = s.len() <= 18
        && (s == "0" || (s.starts_with(|c: char| ('1'..='9').contains(&c)) && s.bytes().all(|b| b.is_ascii_digit())));
    if small {
        return Ok(int(s.parse().unwrap()));
    }
    Ok(K::Num(read_number(s)?).v())
}

fn big_digits(neg: bool, digits: &str) -> String {
    let d = digits.trim_start_matches('0');
    let d = if d.is_empty() { "0" } else { d };
    if neg && d != "0" { format!("-{d}") } else { d.to_string() }
}

/// An integer text (sign and decimal digits) as Glojure prints the value:
/// a long when it fits, else a BigInt with `N`.
fn int_text(neg: bool, digits: &str) -> String {
    let t = big_digits(neg, digits);
    if t.parse::<i64>().is_ok() { t } else { format!("{t}N") }
}

fn radix_value(digits: &str, radix: u32) -> Option<(bool, String)> {
    // Arbitrary precision: repeated multiply-add on decimal digit vectors.
    let mut acc: Vec<u32> = vec![0]; // little-endian base-10 digits
    for c in digits.chars() {
        let d = c.to_digit(radix)?;
        let mut carry = d;
        for x in acc.iter_mut() {
            let v = *x * radix + carry;
            *x = v % 10;
            carry = v / 10;
        }
        while carry > 0 {
            acc.push(carry % 10);
            carry /= 10;
        }
    }
    Some((false, acc.iter().rev().map(|d| char::from_digit(*d, 10).unwrap()).collect()))
}

fn gcd(a: u128, b: u128) -> u128 {
    if b == 0 { a } else { gcd(b, a % b) }
}

fn read_number(s: &str) -> Result<String, String> {
    let invalid = || Err(format!("<unknown-file>:1:1: invalid number: {s}"));
    match s {
        "##Inf" => return Ok("##Inf".into()),
        "##-Inf" => return Ok("##-Inf".into()),
        "##NaN" => return Ok("##NaN".into()),
        _ => {}
    }
    let (neg, body) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    if let Some(m) = s.strip_suffix('M') {
        // Glojure's BigDecimal keeps the text: sign, leading zeros and
        // exponent as written, with trailing zeros (and a bare dot) dropped
        // when there is a dot.
        let t = if m.contains('.') { m.trim_end_matches('0').trim_end_matches('.') } else { m };
        return Ok(format!("{t}M"));
    }
    if let Some(n) = body.strip_suffix('N') {
        let (_, d) = if let Some(h) = n.strip_prefix("0x").or_else(|| n.strip_prefix("0X")) {
            radix_value(h, 16).ok_or(())
        } else {
            Ok((false, n.to_string()))
        }
        .or_else(|_| invalid().map(|x: String| (false, x)))?;
        return Ok(format!("{}N", big_digits(neg, &d)));
    }
    if let Some(h) = body.strip_prefix("0x").or_else(|| body.strip_prefix("0X")) {
        let Some((_, d)) = radix_value(h, 16) else { return invalid() };
        return Ok(int_text(neg, &d));
    }
    if let Some((r, digits)) = body.split_once(['r', 'R']) {
        if let Ok(radix) = r.parse::<u32>() {
            if (2..=36).contains(&radix) {
                let Some((_, d)) = radix_value(digits, radix) else { return invalid() };
                return Ok(int_text(neg, &d));
            }
        }
        return invalid();
    }
    if let Some((a, b)) = body.split_once('/') {
        let (Ok(a), Ok(b)) = (a.parse::<u128>(), b.parse::<u128>()) else { return invalid() };
        if b == 0 {
            return Err("Divide by zero".into());
        }
        let g = gcd(a, b).max(1);
        let (a, b) = (a / g, b / g);
        let sign = if neg && a != 0 { "-" } else { "" };
        if b == 1 {
            return Ok(int_text(neg, &a.to_string()));
        }
        return Ok(format!("{sign}{a}/{b}"));
    }
    if body.bytes().all(|b| b.is_ascii_digit()) && !body.is_empty() {
        if body.len() > 1 && body.starts_with('0') {
            let Some((_, d)) = radix_value(&body[1..], 8) else { return invalid() };
            return Ok(int_text(neg, &d));
        }
        return Ok(int_text(neg, body));
    }
    match s.parse::<f64>() {
        Ok(v) if v.is_finite() => Ok(format_float(v)),
        _ => invalid(),
    }
}

/// `(Flt s)`: YAML floats, with `.inf` and `.nan` spellings. Out of range
/// values are `nil` (Go's ParseFloat fails), which prints as nothing.
pub fn flt(s: &str) -> V {
    let lower = s.to_ascii_lowercase();
    let v = match lower.trim_start_matches(['+', '-']) {
        ".inf" => Some(if s.starts_with('-') { f64::NEG_INFINITY } else { f64::INFINITY }),
        ".nan" => Some(f64::NAN),
        _ => s.parse::<f64>().ok().filter(|v| v.is_finite()),
    };
    K::Flt(v).v()
}

// ---------------------------------------------------------------------------
// Glojure's hash-map order, for maps that grow past 8 entries.
// ---------------------------------------------------------------------------

/// The hash Glojure gives a symbol.
pub fn symbol_hash(s: &str) -> u32 {
    let (ns, name) = match s.find('/') {
        Some(i) if s != "/" && i != 0 => (&s[..i], &s[i + 1..]),
        _ => ("", s),
    };
    let mut h: u32 = 2166136261;
    for b in ns.bytes().chain(std::iter::once(b'/')).chain(name.bytes()) {
        h ^= b as u32;
        h = h.wrapping_mul(16777619);
    }
    h ^ 0x9e3779b9
}

/// The order `keys` gives for a map built by `assoc`ing `keys` in turn:
/// insertion order up to 8 entries, then the hash trie's order.
pub fn glojure_key_order(keys: Vec<String>, hash: impl Fn(&str) -> u32) -> Vec<String> {
    if keys.len() <= 8 {
        return keys;
    }
    let chunks = |h: u32| -> [u32; 7] { std::array::from_fn(|i| (h >> (5 * i)) & 31) };
    let mut keyed: Vec<([u32; 7], usize, String)> =
        keys.into_iter().enumerate().map(|(i, k)| (chunks(hash(&k)), i, k)).collect();
    keyed.sort();
    keyed.into_iter().map(|(_, _, k)| k).collect()
}

// ---------------------------------------------------------------------------
// The printer (`yamlscript.printer`).
// ---------------------------------------------------------------------------

fn pr_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

fn pr_regex(s: &str) -> String {
    // Glojure has no possessive quantifiers: upstream drops the `+`.
    let s = crate::re::POSSESSIVE.replace_all(s, "$1");
    let s = crate::re::POSSESSIVE_BRACE.replace_all(&s, "$1");
    s.replace('"', "\\\"")
}

/// Whether Glojure's `symbol` takes this text (`ast/Sym` calls it on
/// everything but `.`, `//`, `<=` and `>=`): no empty namespace or name, and
/// neither may contain `::` or end with `:`. Upstream fails as it builds the
/// node; checking here, as the node prints, gives the same message.
fn glojure_symbol_ok(s: &str) -> bool {
    if matches!(s, "/" | "." | "//" | "<=" | ">=") {
        return true;
    }
    let part_ok = |p: &str| !p.is_empty() && !p.contains("::") && !p.ends_with(':');
    match s.split_once('/') {
        Some((ns, name)) => part_ok(ns) && part_ok(name),
        None => part_ok(s),
    }
}

fn pr_symbol(s: &str) -> Result<String, String> {
    if !glojure_symbol_ok(s) {
        return Err(format!("invalid symbol: {s}"));
    }
    Ok(match s {
        "ERR" => "*err*",
        "IN" => "*in*",
        "NS" => "*ns*",
        "OUT" => "*out*",
        "=~" => "=--",
        "!~" => "!--",
        "=~~" => "=---",
        "!~~" => "!---",
        "==" => "=",
        "===" => "==",
        "=" => return Err("Operator '=' is not allowed in YS.\nUse '==' for equality comparison.".into()),
        s => s,
    }
    .to_string())
}

fn join(items: &[V], sep: &str) -> Result<String, String> {
    let parts: Result<Vec<String>, String> = items.iter().map(print_node).collect();
    Ok(parts?.join(sep))
}

/// `print-node`.
pub fn print_node(v: &V) -> Result<String, String> {
    let n = match v {
        V::Nil => return Ok(String::new()),
        V::L(_) => return Err(format!("Unknown AST node type:{}", v.pr())),
        V::N(n) => n,
    };
    Ok(match &n.k {
        K::Lst(v) => format!("({})", join(v, " ")?),
        K::Vec(v) => format!("[{}]", join(v, " ")?),
        K::Set(v) => format!("#{{{}}}", join(v, " ")?),
        K::Map(v) => {
            let mut parts = Vec::new();
            for pair in v.chunks(2) {
                let b = pair.get(1).map(print_node).transpose()?.unwrap_or_default();
                parts.push(format!("{} {b}", print_node(&pair[0])?));
            }
            format!("(% {})", parts.join(", "))
        }
        K::Str(s) => format!("\"{}\"", pr_string(s)),
        K::Rgx(s) => format!("#\"{}\"", pr_regex(s)),
        K::Chr(s) => format!("\\{s}"),
        K::QSym(s) | K::Qts(s) => format!("'{s}"),
        K::Spc(s) => s.replace("::", "."),
        K::Sym(s) => pr_symbol(s)?,
        K::SymD(..) => pr_symbol(&v.sym_str())?,
        K::Tok(s) => s.clone(),
        K::Tup(v) => join(v, "")?,
        K::Key(s) => format!(":{s}"),
        K::Int(i) => i.to_string(),
        K::Flt(f) => match f {
            None => String::new(),
            Some(f) => match format_float(*f).as_str() {
                "Infinity" => "##Inf".into(),
                "-Infinity" => "##-Inf".into(),
                "NaN" => "##NaN".into(),
                s => s.to_string(),
            },
        },
        K::Num(s) => s.clone(),
        K::Bln(b) => b.to_string(),
        K::Clj(s) => s.clone(),
        K::Nil => "nil".into(),
        K::Empty => String::new(),
        _ => return Err(format!("Unknown AST node type:{}", v.pr())),
    })
}
