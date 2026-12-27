//! Runtime values: the Clojure data types YS games use.
//!
//! Maps keep insertion order at every size (YS's `%` is an ordered map, and
//! one order everywhere keeps desktop and browser identical); see map.rs.
//! Sets keep insertion order too (an `IndexSet`), except a `sorted-set`,
//! which keeps its items in `compare` order as they are added.

use indexmap::IndexSet;
use std::cell::RefCell;
use std::fmt::Write as _;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use crate::eval::Function;

pub use crate::map::Map;
pub use crate::vector::Vector;

/// A set: an `IndexSet` (insertion order), or with `sorted` a sorted set,
/// whose items stay in `compare` order (see core.rs `set_insert`). Derefs to
/// the `IndexSet`, so reading it is the same either way.
#[derive(Clone, Debug, Default)]
pub struct Set {
    items: IndexSet<Value, BuildFx>,
    /// Made by `sorted-set`: `conj`/`into` insert in order, `empty` keeps it.
    pub sorted: bool,
}

impl Set {
    /// An empty set that keeps its items sorted.
    pub fn new_sorted() -> Set {
        Set { items: IndexSet::default(), sorted: true }
    }
}

impl std::ops::Deref for Set {
    type Target = IndexSet<Value, BuildFx>;
    fn deref(&self) -> &Self::Target {
        &self.items
    }
}

impl std::ops::DerefMut for Set {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.items
    }
}

impl FromIterator<Value> for Set {
    fn from_iter<I: IntoIterator<Item = Value>>(it: I) -> Set {
        Set { items: it.into_iter().collect(), sorted: false }
    }
}
/// What iterating a [`Set`] gives.
pub type SetIter<'a> = indexmap::set::Iter<'a, Value>;
pub type BuildFx = std::hash::BuildHasherDefault<FxHasher>;

/// A small fast deterministic hasher (FxHash): the same on every platform,
/// so nothing depends on a random seed.
#[derive(Default, Clone, Copy)]
pub struct FxHasher(u64);
impl Hasher for FxHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        let (chunks, rem) = bytes.as_chunks::<8>();
        for &c in chunks {
            self.write_u64(u64::from_le_bytes(c));
        }
        let mut last = 0u64;
        for (i, b) in rem.iter().enumerate() {
            last |= (*b as u64) << (8 * i);
        }
        self.write_u64(last ^ bytes.len() as u64);
    }
    fn write_u64(&mut self, i: u64) {
        self.0 = (self.0.rotate_left(5) ^ i).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
    fn write_u8(&mut self, i: u8) {
        self.write_u64(i as u64)
    }
    fn write_usize(&mut self, i: usize) {
        self.write_u64(i as u64)
    }
}

/// Items per leaf (chunk) of an imbl vector.
pub(crate) const VECTOR_CHUNK: usize = 64;
/// Bytes of one imbl vector chunk: 64 values plus its header, behind an Rc
/// (4128 by the allocator).
pub(crate) const VECTOR_CHUNK_BYTES: usize = VECTOR_CHUNK * std::mem::size_of::<Value>() + 32;
/// Bytes of one imbl vector branch node: 64 children (about 1.6 KB by the
/// allocator).
pub(crate) const VECTOR_NODE_BYTES: usize = VECTOR_CHUNK * 24 + 72;

/// Bytes of a small vector besides its slots: the Rc's two counts and the
/// `Vec` header (40, which the allocator rounds up to 48).
pub(crate) const SMALL_VECTOR_BYTES: usize = 48;

/// A seq: a shared vector seen from `start`. `rest` is O(1).
#[derive(Clone)]
pub struct List {
    pub items: Rc<Vec<Value>>,
    pub start: usize,
}
impl List {
    pub fn new(v: Vec<Value>) -> List {
        List {
            items: Rc::new(v),
            start: 0,
        }
    }
    pub fn as_slice(&self) -> &[Value] {
        &self.items[self.start..]
    }
}

pub struct Var {
    pub name: Rc<str>,
    pub value: RefCell<Value>,
    pub bound: std::cell::Cell<bool>,
    pub is_macro: std::cell::Cell<bool>,
}

/// Infinite seqs. Only these are lazy: `(range)`, `iterate`, `repeat` and
/// `cycle`, and `map`, `filter`, `remove`, `keep`, `map-indexed`, `cons`,
/// `concat`, `drop` and `rest` over them. `first`, `nth`, `take`,
/// `take-while`, `some` ... consume them; finite seqs are eager.
pub enum Lazy {
    Range(i64, i64),
    Iterate(Value, Value),
    Repeat(Value),
    Cycle(Vec<Value>),
    /// (map f lazy)
    Map(Value, Rc<Lazy>),
    /// (map-indexed f lazy)
    MapIndexed(Value, Rc<Lazy>),
    /// (filter pred lazy) when true, (remove pred lazy) when false.
    Filter(Value, Rc<Lazy>, bool),
    /// (keep f lazy)
    Keep(Value, Rc<Lazy>),
    /// Finite items, then a lazy seq: cons and concat.
    Prefix(Vec<Value>, Rc<Lazy>),
    /// (drop n lazy)
    Drop(usize, Rc<Lazy>),
}

#[derive(Clone)]
pub enum Value {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(Rc<str>),
    Kw(Rc<str>),
    Sym(Rc<str>),
    List(List),
    Vec(Vector),
    Map(Rc<Map>),
    Set(Rc<Set>),
    Fn(Rc<Function>),
    Atom(Rc<RefCell<Value>>),
    Var(Rc<Var>),
    Regex(Rc<crate::core::Re>),
    Lazy(Rc<Lazy>),
    /// A form's position marker, never seen by games.
    Recur,
}

impl Value {
    pub fn str(s: &str) -> Value {
        Value::Str(Rc::from(s))
    }
    pub fn sym(s: &str) -> Value {
        Value::Sym(Rc::from(s))
    }
    pub fn kw(s: &str) -> Value {
        Value::Kw(Rc::from(s))
    }
    pub fn list(v: Vec<Value>) -> Value {
        Value::List(List::new(v))
    }
    pub fn vec(v: Vec<Value>) -> Value {
        Value::Vec(Vector::from_vec(v))
    }
    pub fn map(m: Map) -> Value {
        Value::Map(Rc::new(m))
    }
    pub fn truthy(&self) -> bool {
        !matches!(self, Value::Nil | Value::Bool(false))
    }
    pub fn is_nil(&self) -> bool {
        matches!(self, Value::Nil)
    }
    pub fn as_sym(&self) -> Option<&str> {
        match self {
            Value::Sym(s) => Some(s),
            _ => None,
        }
    }
    pub fn is_seqish(&self) -> bool {
        matches!(self, Value::List(_) | Value::Vec(_))
    }

    /// Approximate heap bytes retained by this value, deduplicating shared `Rc`s via `seen`.
    ///
    /// Shared parts count once, so the sum over many versions of a state
    /// (time travel's kept states) is close to what they hold together. The
    /// imbl containers are counted by their real chunk sizes, which are much
    /// bigger than their items (`tests/retained.rs` checks the estimate
    /// against the allocator).
    pub fn retained_bytes(&self, seen: &mut std::collections::HashSet<usize>) -> usize {
        match self {
            Value::Nil | Value::Bool(_) | Value::Int(_) | Value::Float(_) | Value::Recur => 0,
            Value::Str(s) | Value::Kw(s) | Value::Sym(s) => {
                let ptr = Rc::as_ptr(s) as *const u8 as usize;
                if seen.insert(ptr) { s.len() + 16 } else { 0 }
            }
            Value::List(l) => {
                let ptr = Rc::as_ptr(&l.items) as usize;
                if seen.insert(ptr) {
                    let mut total = l.items.capacity() * std::mem::size_of::<Value>() + 16;
                    for item in l.items.iter() {
                        total += item.retained_bytes(seen);
                    }
                    total
                } else {
                    0
                }
            }
            Value::Vec(Vector::Small(items)) => {
                // A small vector is one allocation behind an Rc: the Vec
                // header, then its slots.
                if seen.insert(Rc::as_ptr(items) as usize) {
                    let mut total = SMALL_VECTOR_BYTES + items.capacity() * std::mem::size_of::<Value>();
                    for item in items.iter() {
                        total += item.retained_bytes(seen);
                    }
                    total
                } else {
                    0
                }
            }
            Value::Vec(Vector::Big(v)) => {
                // imbl keeps a big vector's items in shared chunks of
                // VECTOR_CHUNK items. Two versions of a vector share their
                // unchanged chunks, so each chunk counts once (by its
                // address).
                // A changed version of a long vector also copies the tree
                // nodes on the path to its new chunk (about two).
                // The Rc'd imbl vector itself (its root and sizes).
                let mut total = if seen.insert(Rc::as_ptr(v) as usize) {
                    16 + std::mem::size_of::<imbl::Vector<Value>>()
                } else {
                    0
                };
                let (mut leaves, mut new) = (0, false);
                for leaf in v.leaves() {
                    leaves += 1;
                    if seen.insert(leaf.as_ptr() as usize) {
                        new = true;
                        total += VECTOR_CHUNK_BYTES;
                        for item in leaf {
                            total += item.retained_bytes(seen);
                        }
                    }
                }
                if new && leaves > 1 {
                    total += 2 * VECTOR_NODE_BYTES;
                }
                total
            }
            Value::Map(m) => {
                let ptr = Rc::as_ptr(m) as usize;
                if seen.insert(ptr) {
                    std::mem::size_of::<Map>() + 16 + m.retained_bytes(seen)
                } else {
                    0
                }
            }
            Value::Set(s) => {
                let ptr = Rc::as_ptr(s) as usize;
                if seen.insert(ptr) {
                    // The Rc'd IndexSet, its entries (a value and its
                    // hash) and its index table (a slot and a control
                    // byte per entry, plus a group of control bytes).
                    let mut total = 16
                        + std::mem::size_of::<Set>()
                        + s.capacity() * (std::mem::size_of::<Value>() + 8)
                        + s.capacity() * 9
                        + 16;
                    for item in s.iter() {
                        total += item.retained_bytes(seen);
                    }
                    total
                } else {
                    0
                }
            }
            Value::Atom(a) => {
                let ptr = Rc::as_ptr(a) as usize;
                if seen.insert(ptr) {
                    std::mem::size_of::<RefCell<Value>>() + 16 + a.borrow().retained_bytes(seen)
                } else {
                    0
                }
            }
            Value::Fn(_) | Value::Var(_) | Value::Regex(_) | Value::Lazy(_) => 0,
        }
    }
    /// True when `self` and `old` hold the same heap node, or are scalars
    /// with nothing on the heap: keeping both costs nothing extra.
    pub fn shares_node(&self, old: &Value) -> bool {
        use Value::*;
        match (self, old) {
            (Nil | Bool(_) | Int(_) | Float(_) | Recur, _) => true,
            (Str(a), Str(b)) | (Kw(a), Kw(b)) | (Sym(a), Sym(b)) => Rc::ptr_eq(a, b),
            (List(a), List(b)) => Rc::ptr_eq(&a.items, &b.items),
            (Vec(a), Vec(b)) => a.ptr_eq(b),
            (Map(a), Map(b)) => Rc::ptr_eq(a, b),
            (Set(a), Set(b)) => Rc::ptr_eq(a, b),
            (Atom(a), Atom(b)) => Rc::ptr_eq(a, b),
            (Fn(_) | Var(_) | Regex(_) | Lazy(_), _) => true,
            _ => false,
        }
    }

    /// Approximate heap bytes that `self` retains on top of `old`, for a new
    /// version of a value kept next to the previous one (time travel). Nodes
    /// shared with `old` cost nothing; changed maps and vectors are walked
    /// in step with their old versions, and only the persistent-tree nodes a
    /// change copies are counted. Nodes found twice are counted once via `seen`.
    pub fn retained_bytes_over(&self, old: &Value, seen: &mut std::collections::HashSet<usize>) -> usize {
        if self.shares_node(old) {
            return 0;
        }
        match (self, old) {
            (Value::Map(a), Value::Map(b)) => {
                let ptr = Rc::as_ptr(a) as usize;
                if seen.insert(ptr) {
                    std::mem::size_of::<Map>() + 16 + a.retained_bytes_over(b, seen)
                } else {
                    0
                }
            }
            (Value::Vec(Vector::Big(a)), Value::Vec(Vector::Big(b))) => vector_bytes_over(a, b, seen),
            _ => self.retained_bytes(seen),
        }
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Nil => "nil",
            Value::Bool(_) => "boolean",
            Value::Int(_) => "int",
            Value::Float(_) => "float",
            Value::Str(_) => "string",
            Value::Kw(_) => "keyword",
            Value::Sym(_) => "symbol",
            Value::List(_) => "seq",
            Value::Vec(_) => "vector",
            Value::Map(_) => "map",
            Value::Set(_) => "set",
            Value::Fn(_) => "function",
            Value::Atom(_) => "atom",
            Value::Var(_) => "var",
            Value::Regex(_) => "regex",
            Value::Lazy(_) => "lazy-seq",
            Value::Recur => "recur",
        }
    }
}

impl PartialEq for Value {
    fn eq(&self, other: &Value) -> bool {
        use Value::*;
        match (self, other) {
            (Nil, Nil) => true,
            (Bool(a), Bool(b)) => a == b,
            (Int(a), Int(b)) => a == b,
            (Float(a), Float(b)) => a == b,
            (Str(a), Str(b)) => Rc::ptr_eq(a, b) || a == b,
            (Kw(a), Kw(b)) => Rc::ptr_eq(a, b) || a == b,
            (Sym(a), Sym(b)) => Rc::ptr_eq(a, b) || a == b,
            (Map(a), Map(b)) => {
                Rc::ptr_eq(a, b)
                    || (a.len() == b.len() && a.iter().all(|(k, v)| b.get(k) == Some(v)))
            }
            (Set(a), Set(b)) => a.len() == b.len() && a.iter().all(|k| b.contains(k)),
            (Fn(a), Fn(b)) => Rc::ptr_eq(a, b),
            (Atom(a), Atom(b)) => Rc::ptr_eq(a, b),
            (Var(a), Var(b)) => Rc::ptr_eq(a, b),
            (Vec(a), Vec(b)) => a.ptr_eq(b) || a == b,
            (List(a), List(b)) => a.as_slice() == b.as_slice(),
            (Vec(a), List(b)) | (List(b), Vec(a)) => {
                a.len() == b.as_slice().len() && a.iter().zip(b.as_slice()).all(|(x, y)| x == y)
            }
            _ => false,
        }
    }
}
impl Eq for Value {}

/// A map entry's share of its map's hash, which is the sum of them (so the
/// order of the entries doesn't matter and one changed entry costs O(1)).
/// The sum needs every share well mixed: FxHasher's last step is a
/// multiplication, so for two entries with small whole numbers the plain
/// hashes of `{a 1, b 0}` and `{a 0, b 1}` added up to the same number, as did
/// most states that are flags, and the desync check and every map or set
/// keyed by such maps took them for each other.
pub(crate) fn entry_hash(k: &Value, v: &Value) -> u64 {
    let mut hh = FxHasher::default();
    k.hash(&mut hh);
    v.hash(&mut hh);
    mix(hh.finish())
}

/// The 64-bit finalizer of MurmurHash3: each bit of the input changes about
/// half the bits of the output, which a hash that is added to others needs.
pub fn mix(mut x: u64) -> u64 {
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
    x ^= x >> 33;
    x = x.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    x ^ (x >> 33)
}

impl Hash for Value {
    fn hash<H: Hasher>(&self, h: &mut H) {
        use Value::*;
        match self {
            Nil => h.write_u8(0),
            Bool(b) => h.write_u8(1 + *b as u8),
            Int(i) => {
                h.write_u8(3);
                h.write_u64(*i as u64)
            }
            Float(f) => {
                h.write_u8(4);
                h.write_u64(if *f == 0.0 { 0 } else { f.to_bits() })
            }
            Str(s) => {
                h.write_u8(5);
                s.hash(h)
            }
            Kw(s) => {
                h.write_u8(6);
                s.hash(h)
            }
            Sym(s) => {
                h.write_u8(7);
                s.hash(h)
            }
            Vec(v) => {
                h.write_u8(8);
                for x in v {
                    x.hash(h)
                }
            }
            List(l) => {
                h.write_u8(8);
                for x in l.as_slice() {
                    x.hash(h)
                }
            }
            Map(m) => {
                h.write_u8(9);
                h.write_u64(m.structural_hash())
            }
            Set(s) => {
                let mut acc = 0u64;
                for k in s.iter() {
                    let mut hh = FxHasher::default();
                    k.hash(&mut hh);
                    acc = acc.wrapping_add(mix(hh.finish()));
                }
                h.write_u8(10);
                h.write_u64(acc)
            }
            Fn(f) => h.write_usize(Rc::as_ptr(f) as *const u8 as usize),
            Atom(a) => h.write_usize(Rc::as_ptr(a) as *const u8 as usize),
            Var(a) => h.write_usize(Rc::as_ptr(a) as *const u8 as usize),
            Regex(r) => r.source().hash(h),
            Lazy(l) => h.write_usize(Rc::as_ptr(l) as *const u8 as usize),
            Recur => h.write_u8(99),
        }
    }
}

/// Floats print the way Glojure prints them: shortest round-trip digits,
/// never an exponent, and ".0" on whole numbers.
pub fn fmt_float(f: f64, out: &mut String) {
    if f.is_nan() {
        out.push_str("NaN");
    } else if f.is_infinite() {
        out.push_str(if f > 0.0 { "+Inf" } else { "-Inf" });
    } else if f == 0.0 {
        // Glojure prints -0.0 as 0.0 too.
        out.push_str("0.0");
    } else {
        let s = format!("{f}");
        out.push_str(&s);
        if !s.contains('.') {
            out.push_str(".0");
        }
    }
}

/// `pr-str` (readable) or `str` (strings raw) printing.
pub fn print(v: &Value, readable: bool, out: &mut String) {
    match v {
        Value::Nil => {
            if readable {
                out.push_str("nil")
            }
        }
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(i) => {
            let _ = write!(out, "{i}");
        }
        Value::Float(f) => fmt_float(*f, out),
        Value::Str(s) => {
            if readable {
                out.push('"');
                for c in s.chars() {
                    match c {
                        '"' => out.push_str("\\\""),
                        '\\' => out.push_str("\\\\"),
                        '\n' => out.push_str("\\n"),
                        '\t' => out.push_str("\\t"),
                        '\r' => out.push_str("\\r"),
                        c => out.push(c),
                    }
                }
                out.push('"');
            } else {
                out.push_str(s)
            }
        }
        Value::Kw(s) => {
            out.push(':');
            out.push_str(s)
        }
        Value::Sym(s) => out.push_str(s),
        Value::List(l) => print_seq(l.as_slice().iter(), "(", ")", out),
        Value::Lazy(_) => out.push_str("(...)"),
        Value::Vec(v) => print_seq(v.iter(), "[", "]", out),
        Value::Set(s) => print_seq(s.iter(), "#{", "}", out),
        Value::Map(m) => {
            out.push('{');
            for (i, (k, v)) in m.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                print(k, true, out);
                out.push(' ');
                print(v, true, out);
            }
            out.push('}');
        }
        Value::Fn(f) => {
            let _ = write!(out, "#function[{}]", f.name());
        }
        Value::Atom(a) => {
            // An atom can hold itself ((reset! a a)): print that inner one
            // without its value instead of recursing forever.
            thread_local! {
                static PRINTING: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
            }
            let ptr = Rc::as_ptr(a) as usize;
            if PRINTING.with(|p| p.borrow().contains(&ptr)) {
                out.push_str("#atom[...]");
                return;
            }
            PRINTING.with(|p| p.borrow_mut().push(ptr));
            out.push_str("#atom[");
            print(&a.borrow(), true, out);
            out.push(']');
            PRINTING.with(|p| p.borrow_mut().pop());
        }
        Value::Var(v) => {
            let _ = write!(out, "#'{}", v.name);
        }
        Value::Regex(r) => {
            if readable {
                let _ = write!(out, "#\"{}\"", r.source());
            } else {
                out.push_str(r.source());
            }
        }
        Value::Recur => out.push_str("#recur"),
    }
}

fn print_seq<'a>(it: impl Iterator<Item = &'a Value>, open: &str, close: &str, out: &mut String) {
    out.push_str(open);
    for (i, x) in it.enumerate() {
        if i > 0 {
            out.push(' ');
        }
        print(x, true, out);
    }
    out.push_str(close);
}

pub fn pr_str(v: &Value) -> String {
    let mut s = String::new();
    print(v, true, &mut s);
    s
}

/// The text two runtimes must agree on for a state: maps with their keys
/// sorted, vectors and seqs alike, floats as shortest digits (so equal text
/// means equal bits). The libys side computes the same text in Clojure
/// (spike/harness/canon.clj).
pub fn canon(v: &Value, out: &mut String) {
    match v {
        Value::Map(m) => {
            let mut es: Vec<(String, &Value)> = m
                .iter()
                .map(|(k, v)| {
                    let mut s = String::new();
                    canon(k, &mut s);
                    (s, v)
                })
                .collect();
            es.sort_by(|a, b| a.0.cmp(&b.0));
            out.push('{');
            for (k, v) in es {
                out.push_str(&k);
                out.push(' ');
                canon(v, out);
                out.push(',');
            }
            out.push('}');
        }
        Value::Set(s) => {
            let mut es: Vec<String> = s
                .iter()
                .map(|k| {
                    let mut s = String::new();
                    canon(k, &mut s);
                    s
                })
                .collect();
            es.sort();
            out.push_str("#{");
            for k in es {
                out.push_str(&k);
                out.push(',');
            }
            out.push('}');
        }
        Value::Vec(v) => {
            out.push('[');
            for x in v {
                canon(x, out);
                out.push(',');
            }
            out.push(']');
        }
        Value::List(l) => {
            out.push('[');
            for x in l.as_slice() {
                canon(x, out);
                out.push(',');
            }
            out.push(']');
        }
        Value::Fn(_) => out.push_str("#fn"),
        Value::Atom(_) => out.push_str("#atom"),
        other => print(other, true, out),
    }
}

/// The key of a map that keeps its keys' order through JSON, which sorts
/// them (the engine's serde_json has no `preserve_order`): `{ORDERED [k1 v1
/// k2 v2 ...]}` becomes the map with those keys in that order. An `fs` read
/// with `"ordered" true` answers with these (crates/gay-formats/src/load.rs).
pub const ORDERED: &str = "\u{0}ordered";

pub fn from_json(j: &serde_json::Value) -> Value {
    use serde_json::Value as J;
    match j {
        J::Null => Value::Nil,
        J::Bool(b) => Value::Bool(*b),
        J::Number(n) => {
            if let Some(i) = n.as_i64() {
                Value::Int(i)
            } else {
                Value::Float(n.as_f64().unwrap_or(0.0))
            }
        }
        J::String(s) => Value::str(s),
        J::Array(a) => Value::vec(a.iter().map(from_json).collect()),
        J::Object(o) if o.len() == 1 && o.get(ORDERED).is_some_and(|p| p.as_array().is_some_and(|p| p.len() % 2 == 0)) => {
            let pairs = o[ORDERED].as_array().map(Vec::as_slice).unwrap_or(&[]);
            let mut m = Map::default();
            for kv in pairs.chunks(2) {
                m.insert(from_json(&kv[0]), from_json(&kv[1]));
            }
            Value::map(m)
        }
        J::Object(o) => {
            let mut m = Map::default();
            for (k, v) in o {
                m.insert(Value::str(k), from_json(v));
            }
            Value::map(m)
        }
    }
}

pub fn to_json(v: &Value) -> serde_json::Value {
    to_json_with(v, &|_| serde_json::Value::Null)
}

/// [`to_json`], with `other` saying what a value JSON has no form for (an
/// atom, a function) becomes: a host that handed the program such a value
/// knows it again here.
pub fn to_json_with(v: &Value, other: &dyn Fn(&Value) -> serde_json::Value) -> serde_json::Value {
    use serde_json::Value as J;
    match v {
        Value::Nil => J::Null,
        Value::Bool(b) => J::Bool(*b),
        Value::Int(i) => J::from(*i),
        Value::Float(f) => serde_json::Number::from_f64(*f)
            .map(J::Number)
            .unwrap_or(J::Null),
        Value::Str(s) | Value::Kw(s) | Value::Sym(s) => J::String(s.to_string()),
        Value::Vec(x) => J::Array(x.iter().map(|x| to_json_with(x, other)).collect()),
        Value::List(l) => J::Array(l.as_slice().iter().map(|x| to_json_with(x, other)).collect()),
        Value::Set(s) => J::Array(s.iter().map(|x| to_json_with(x, other)).collect()),
        Value::Map(m) => {
            let mut o = serde_json::Map::new();
            for (k, v) in m.iter() {
                let key = match k {
                    Value::Str(s) | Value::Kw(s) | Value::Sym(s) => s.to_string(),
                    other => {
                        let mut s = String::new();
                        print(other, false, &mut s);
                        s
                    }
                };
                o.insert(key, to_json_with(v, other));
            }
            J::Object(o)
        }
        v => other(v),
    }
}

impl std::fmt::Debug for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&pr_str(self))
    }
}

// ---------------------------------------------------------------- drop

/// How deep a value's drop recurses before the rest waits in `DEFERRED`.
/// Dropping a value nested 10,000 deep (`nth(iterate(vector []) 10000)`)
/// would otherwise overflow the native stack: the browser's is about 1 MB.
const DROP_DEPTH: u32 = 128;

thread_local! {
    static DROPPING: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static DEFERRED: RefCell<std::vec::Vec<Value>> = const { RefCell::new(std::vec::Vec::new()) };
}

impl Drop for Value {
    #[inline]
    fn drop(&mut self) {
        // Most values are scalars: keep their drop free of a call.
        if matches!(self, Value::Vec(_) | Value::List(_) | Value::Map(_) | Value::Set(_)) {
            self.drop_nested();
        }
    }
}

impl Value {
    /// Drop a collection's items, deferring the ones too deep (see `DROP_DEPTH`).
    #[inline(never)]
    fn drop_nested(&mut self) {
        // Only collections this value alone holds can nest further.
        let heavy = match self {
            Value::Vec(v) => !v.is_empty(),
            Value::List(l) => Rc::strong_count(&l.items) == 1 && !l.items.is_empty(),
            Value::Map(m) => Rc::strong_count(m) == 1 && !m.is_empty(),
            Value::Set(s) => Rc::strong_count(s) == 1 && !s.is_empty(),
            _ => false,
        };
        if !heavy {
            return;
        }
        let Ok(depth) = DROPPING.try_with(|d| d.get()) else {
            return; // thread teardown: drop as usual
        };
        // In thread teardown DEFERRED may be gone already (a thread-local
        // Runtime dropped after it): then drop here, as usual.
        if depth >= DROP_DEPTH && DEFERRED.try_with(|_| ()).is_ok() {
            // Too deep: leave it for the outermost drop to finish.
            let v = std::mem::replace(self, Value::Nil);
            DEFERRED.with(|q| q.borrow_mut().push(v));
            return;
        }
        DROPPING.with(|d| d.set(depth + 1));
        self.drop_items();
        if depth == 0 {
            // The outermost drop: finish what went too deep, iteratively.
            while let Some(mut v) = DEFERRED.try_with(|q| q.borrow_mut().pop()).ok().flatten() {
                v.drop_items();
            }
        }
        DROPPING.with(|d| d.set(depth));
    }

    /// Drop the items of this collection (it stays, empty).
    fn drop_items(&mut self) {
        match self {
            Value::Vec(v) => drop(std::mem::take(v)),
            Value::List(l) => {
                if let Some(items) = Rc::get_mut(&mut l.items) {
                    drop(std::mem::take(items));
                }
            }
            Value::Map(m) => {
                if let Some(m) = Rc::get_mut(m) {
                    drop(std::mem::take(m));
                }
            }
            Value::Set(s) => {
                if let Some(s) = Rc::get_mut(s) {
                    drop(std::mem::take(s));
                }
            }
            _ => {}
        }
    }
}

/// Bytes a new version of a vector adds on top of `old`: the leaves (chunks)
/// it does not share with `old`, the values in them that are new, and the
/// branch nodes an update copies on the way to them. Leaves are told apart
/// by address, like [`Value::retained_bytes`] does.
fn vector_bytes_over(
    new: &imbl::Vector<Value>,
    old: &imbl::Vector<Value>,
    seen: &mut std::collections::HashSet<usize>,
) -> usize {
    let old_leaves: std::collections::HashSet<usize> = old.leaves().map(|l| l.as_ptr() as usize).collect();
    let (mut total, mut copied, mut at) = (0, 0, 0);
    for leaf in new.leaves() {
        let ptr = leaf.as_ptr() as usize;
        if !old_leaves.contains(&ptr) && seen.insert(ptr) {
            copied += 1;
            total += VECTOR_CHUNK_BYTES;
            for (j, item) in leaf.iter().enumerate() {
                total += match old.get(at + j) {
                    Some(o) => item.retained_bytes_over(o, seen),
                    None => item.retained_bytes(seen),
                };
            }
        }
        at += leaf.len();
    }
    if copied > 0 {
        // The path from the root to the first copied leaf, then about one
        // more bottom branch per further leaf (as many as there are).
        let n = new.len();
        let mut levels = 0;
        if n > 4 * VECTOR_CHUNK {
            levels = 1;
            while VECTOR_CHUNK.pow(levels + 1) < n {
                levels += 1;
            }
        }
        if levels > 0 {
            let more = (copied - 1).min(n / (VECTOR_CHUNK * VECTOR_CHUNK));
            total += (levels as usize + more) * VECTOR_NODE_BYTES;
        }
    }
    total
}
