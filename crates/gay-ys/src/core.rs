//! Built-in functions: the parts of clojure.core, clojure.string,
//! clojure.math and ys.std that YS games and the prelude use.

use crate::eval::{
    BoundKind, Flow, Function, R, call, call_mut, def, def_native, def_native_mut, err, ex_info,
    find_var,
};
use crate::value::{Lazy, List, Map, Set, Value, Vector, fmt_float, pr_str, print};
use std::cell::RefCell;
use std::rc::Rc;

// ---------------------------------------------------------------- helpers

fn arg(a: &[Value], i: usize) -> Value {
    a.get(i).cloned().unwrap_or(Value::Nil)
}

fn int(v: &Value) -> R<i64> {
    match v {
        Value::Int(i) => Ok(*i),
        Value::Float(f) => Ok(*f as i64),
        other => err(format!("expected a number, got {}", other.type_name())),
    }
}

fn flt(v: &Value) -> R<f64> {
    match v {
        Value::Int(i) => Ok(*i as f64),
        Value::Float(f) => Ok(*f),
        Value::Nil => err("expected a number, got nil"),
        other => err(format!(
            "expected a number, got {} ({})",
            other.type_name(),
            pr_str(other)
        )),
    }
}

/// Every item of a seqable, materialized.
pub fn seq_vec(v: &Value) -> R<Vec<Value>> {
    Ok(match v {
        Value::Nil => vec![],
        Value::Vec(x) => x.iter().cloned().collect(),
        Value::List(l) => l.as_slice().to_vec(),
        Value::Map(m) => m
            .iter()
            .map(|(k, v)| Value::vec(vec![k.clone(), v.clone()]))
            .collect(),
        Value::Set(s) => s.iter().cloned().collect(),
        Value::Str(s) => s.chars().map(|c| Value::str(&c.to_string())).collect(),
        Value::Lazy(_) => return err("this infinite seq needs take or take-while first"),
        other => {
            return err(format!(
                "don't know how to make a seq from a {}",
                other.type_name()
            ));
        }
    })
}

fn for_each(v: &Value, mut f: impl FnMut(Value) -> R<bool>) -> R<()> {
    match v {
        Value::Nil => {}
        Value::Vec(x) => {
            for i in x {
                if !f(i.clone())? {
                    break;
                }
            }
        }
        Value::List(l) => {
            for i in l.as_slice() {
                if !f(i.clone())? {
                    break;
                }
            }
        }
        Value::Set(s) => {
            for i in s.iter() {
                if !f(i.clone())? {
                    break;
                }
            }
        }
        Value::Lazy(lz) => {
            let mut it = LazyIter::new(lz);
            loop {
                let x = it.next_item()?;
                if !f(x)? {
                    break;
                }
            }
        }
        other => {
            for i in seq_vec(other)? {
                if !f(i)? {
                    break;
                }
            }
        }
    }
    Ok(())
}

/// Walks an infinite seq (`Lazy`): `next` always has an item.
pub struct LazyIter {
    it: It,
}

enum It {
    Range(i64, i64),
    Iterate(Value, Value, bool),
    Repeat(Value),
    Cycle(Vec<Value>, usize),
    Map(Value, Box<It>),
    MapIndexed(Value, Box<It>, i64),
    Filter(Value, Box<It>, bool),
    Keep(Value, Box<It>),
    Prefix(Vec<Value>, usize, Box<It>),
    Drop(usize, Box<It>),
}

fn it_of(lz: &Lazy) -> It {
    match lz {
        Lazy::Range(s, st) => It::Range(*s, *st),
        Lazy::Iterate(f, x) => It::Iterate(f.clone(), x.clone(), true),
        Lazy::Repeat(x) => It::Repeat(x.clone()),
        Lazy::Cycle(xs) => It::Cycle(xs.clone(), 0),
        Lazy::Map(f, l) => It::Map(f.clone(), Box::new(it_of(l))),
        Lazy::MapIndexed(f, l) => It::MapIndexed(f.clone(), Box::new(it_of(l)), 0),
        Lazy::Filter(p, l, keep) => It::Filter(p.clone(), Box::new(it_of(l)), *keep),
        Lazy::Keep(f, l) => It::Keep(f.clone(), Box::new(it_of(l))),
        Lazy::Prefix(v, l) => It::Prefix(v.clone(), 0, Box::new(it_of(l))),
        Lazy::Drop(n, l) => It::Drop(*n, Box::new(it_of(l))),
    }
}

impl It {
    fn next(&mut self) -> R<Value> {
        crate::eval::spend()?;
        Ok(match self {
            It::Range(i, st) => {
                let v = Value::Int(*i);
                *i += *st;
                v
            }
            It::Iterate(f, x, first) => {
                if *first {
                    *first = false;
                } else {
                    *x = call(f, std::slice::from_ref(x))?;
                }
                x.clone()
            }
            It::Repeat(x) => x.clone(),
            It::Cycle(xs, i) => {
                let v = xs[*i % xs.len()].clone();
                *i += 1;
                v
            }
            It::Map(f, inner) => {
                let x = inner.next()?;
                call(f, &[x])?
            }
            It::MapIndexed(f, inner, i) => {
                let x = inner.next()?;
                *i += 1;
                call(f, &[Value::Int(*i - 1), x])?
            }
            It::Filter(p, inner, keep) => loop {
                let x = inner.next()?;
                if call(p, std::slice::from_ref(&x))?.truthy() == *keep {
                    break x;
                }
            },
            It::Keep(f, inner) => loop {
                let r = call(f, &[inner.next()?])?;
                if !r.is_nil() {
                    break r;
                }
            },
            It::Prefix(v, i, inner) => {
                if *i < v.len() {
                    *i += 1;
                    v[*i - 1].clone()
                } else {
                    inner.next()?
                }
            }
            It::Drop(n, inner) => {
                while *n > 0 {
                    inner.next()?;
                    *n -= 1;
                }
                inner.next()?
            }
        })
    }
}

impl LazyIter {
    pub fn new(lz: &Lazy) -> Self {
        LazyIter { it: it_of(lz) }
    }
    pub fn next_item(&mut self) -> R<Value> {
        self.it.next()
    }
}

fn lazy(l: Lazy) -> Value {
    Value::Lazy(Rc::new(l))
}

fn seq_out(v: Vec<Value>) -> Value {
    if v.is_empty() {
        Value::list(vec![])
    } else {
        Value::list(v)
    }
}

pub fn get3(m: &Value, k: &Value, d: Value) -> Value {
    match m {
        Value::Map(mm) => mm.get(k).cloned().unwrap_or(d),
        Value::Set(s) => match set_find(s, k) {
            Some(i) => s[i].clone(),
            None => d,
        },
        Value::Vec(v) => match k {
            Value::Int(i) if *i >= 0 && (*i as usize) < v.len() => v[*i as usize].clone(),
            _ => d,
        },
        Value::Str(s) => match k {
            Value::Int(i) if *i >= 0 && s.is_ascii() => s
                .get(*i as usize..*i as usize + 1)
                .map(Value::str)
                .unwrap_or(d),
            Value::Int(i) if *i >= 0 => s
                .chars()
                .nth(*i as usize)
                .map(|c| Value::str(&c.to_string()))
                .unwrap_or(d),
            _ => d,
        },
        _ => d,
    }
}

fn contains(m: &Value, k: &Value) -> bool {
    match m {
        Value::Map(mm) => mm.contains_key(k),
        Value::Set(s) => set_find(s, k).is_some(),
        Value::Vec(v) => matches!(k, Value::Int(i) if *i >= 0 && (*i as usize) < v.len()),
        Value::Str(s) => matches!(k, Value::Int(i) if *i >= 0 && (*i as usize) < s.chars().count()),
        _ => false,
    }
}

/// The byte offset of character `i` of `s` (`s.len()` for `i` == its
/// character count), or None past the end. ASCII text (most code and data)
/// is indexed directly; other text is walked only up to `i`, never copied.
pub(crate) fn char_byte(s: &str, i: usize) -> Option<usize> {
    if s.is_ascii() {
        return (i <= s.len()).then_some(i);
    }
    match s.char_indices().nth(i) {
        Some((b, _)) => Some(b),
        None => (s.chars().count() == i).then_some(s.len()),
    }
}

fn count(v: &Value) -> R<i64> {
    Ok(match v {
        Value::Nil => 0,
        Value::Vec(x) => x.len() as i64,
        Value::List(l) => l.as_slice().len() as i64,
        Value::Map(m) => m.len() as i64,
        Value::Set(s) => s.len() as i64,
        Value::Str(s) => s.chars().count() as i64,
        other => return err(format!("count not supported on {}", other.type_name())),
    })
}

pub fn assoc_mut(m: &mut Value, k: Value, v: Value) -> R<()> {
    match m {
        Value::Nil => {
            let mut mm = Map::default();
            mm.insert(k, v);
            *m = Value::map(mm);
            Ok(())
        }
        Value::Map(mm) => {
            Rc::make_mut(mm).insert(k, v);
            Ok(())
        }
        Value::Vec(x) => {
            let i = int(&k)?;
            if i >= 0 && (i as usize) < x.len() {
                x.set(i as usize, v);
            } else if i as usize == x.len() {
                x.push_back(v);
            } else {
                return err("assoc index out of bounds");
            }
            Ok(())
        }
        other => err(format!("expected a map or vector, got {}", other.type_name())),
    }
}

pub fn assoc(m: &Value, k: Value, v: Value) -> R<Value> {
    let mut out = m.clone();
    assoc_mut(&mut out, k, v)?;
    Ok(out)
}

fn dissoc_mut(m: &mut Value, ks: &[Value]) -> R<()> {
    match m {
        Value::Nil => Ok(()),
        Value::Map(mm) => {
            if !ks.iter().any(|k| mm.contains_key(k)) {
                return Ok(());
            }
            let inner = Rc::make_mut(mm);
            for k in ks {
                inner.remove(k);
            }
            Ok(())
        }
        other => err(format!("can't dissoc on a {}", other.type_name())),
    }
}

fn dissoc(m: &Value, ks: &[Value]) -> R<Value> {
    let mut out = m.clone();
    dissoc_mut(&mut out, ks)?;
    Ok(out)
}

pub fn conj_mut(c: &mut Value, x: Value) -> R<()> {
    match c {
        Value::Nil => *c = Value::list(vec![x]),
        Value::Vec(v) => v.push_back(x),
        Value::List(l) => {
            let mut v = Vec::with_capacity(l.as_slice().len() + 1);
            v.push(x);
            v.extend_from_slice(l.as_slice());
            *c = Value::list(v);
        }
        Value::Set(s) => set_insert(Rc::make_mut(s), x)?,
        Value::Map(mm) => match &x {
            Value::Vec(kv) if kv.len() == 2 => {
                Rc::make_mut(mm).insert(kv[0].clone(), kv[1].clone());
            }
            Value::Map(m2) => {
                let inner = Rc::make_mut(mm);
                for (k, v) in m2.iter() {
                    inner.insert(k.clone(), v.clone());
                }
            }
            Value::Nil => {}
            _ => return err("conj on a map takes [k v] pairs"),
        },
        other => return err(format!("can't conj on a {}", other.type_name())),
    }
    Ok(())
}

pub fn conj1(c: &Value, x: Value) -> R<Value> {
    let mut out = c.clone();
    conj_mut(&mut out, x)?;
    Ok(out)
}

pub fn ex_message(v: &Value) -> String {
    match v {
        Value::Map(m) => match m.get(&Value::kw("__ex-message")) {
            Some(Value::Str(s)) => s.to_string(),
            _ => pr_str(v),
        },
        Value::Str(s) => s.to_string(),
        other => pr_str(other),
    }
}

fn to_str(v: &Value) -> String {
    let mut s = String::new();
    print(v, false, &mut s);
    s
}

// ---------------------------------------------------------------- numbers

#[derive(Clone, Copy)]
enum Op {
    Add,
    Sub,
    Mul,
}

fn arith(op: Op, a: &Value, b: &Value) -> R<Value> {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => {
            let r = match op {
                Op::Add => x.checked_add(*y),
                Op::Sub => x.checked_sub(*y),
                Op::Mul => x.checked_mul(*y),
            };
            r.map(Value::Int)
                .map_or_else(|| err("integer overflow"), Ok)
        }
        _ => {
            let (x, y) = (flt(a)?, flt(b)?);
            Ok(Value::Float(match op {
                Op::Add => x + y,
                Op::Sub => x - y,
                Op::Mul => x * y,
            }))
        }
    }
}

fn divide(a: &Value, b: &Value) -> R<Value> {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => {
            if *y == 0 {
                return err("divide by zero");
            }
            if x % y == 0 {
                Ok(Value::Int(x / y))
            } else {
                // Clojure makes a ratio; YS's div turns it into a double.
                Ok(Value::Float(*x as f64 / *y as f64))
            }
        }
        _ => {
            // Glojure throws on a float divide by zero too.
            let d = flt(b)?;
            if d == 0.0 {
                return err("divide by zero");
            }
            Ok(Value::Float(flt(a)? / d))
        }
    }
}

// ---------------------------------------------------------------- 4x4 matrices

// The prelude's m4-mul and m4-compose (crates/gay/src/prelude/68-3d.ys) call these
// (#550): posing a model part by part with them in YS
// cost about 100 µs a part. They do the same arithmetic in the same order
// as the YS definitions, so the results are the same to the bit: a cell of
// whole numbers stays an integer, and a nil or a missing element is an
// error, as it is in YS.

/// A matrix element: a whole number or a double, as `arith` keeps them.
#[derive(Clone, Copy)]
enum M4n {
    I(i64),
    F(f64),
}

impl M4n {
    fn of(v: Option<&Value>) -> R<M4n> {
        match v {
            Some(Value::Int(i)) => Ok(M4n::I(*i)),
            Some(Value::Float(f)) => Ok(M4n::F(*f)),
            Some(other) => flt(other).map(M4n::F),
            None => err("expected a number, got nil"),
        }
    }
    fn f(self) -> f64 {
        match self {
            M4n::I(i) => i as f64,
            M4n::F(f) => f,
        }
    }
    fn op(self, op: Op, b: M4n) -> R<M4n> {
        match (self, b) {
            (M4n::I(x), M4n::I(y)) => match op {
                Op::Add => x.checked_add(y),
                Op::Sub => x.checked_sub(y),
                Op::Mul => x.checked_mul(y),
            }
            .map(M4n::I)
            .map_or_else(|| err("integer overflow"), Ok),
            (a, b) => Ok(M4n::F(match op {
                Op::Add => a.f() + b.f(),
                Op::Sub => a.f() - b.f(),
                Op::Mul => a.f() * b.f(),
            })),
        }
    }
    fn add(self, b: M4n) -> R<M4n> {
        self.op(Op::Add, b)
    }
    fn sub(self, b: M4n) -> R<M4n> {
        self.op(Op::Sub, b)
    }
    fn mul(self, b: M4n) -> R<M4n> {
        self.op(Op::Mul, b)
    }
    fn value(self) -> Value {
        match self {
            M4n::I(i) => Value::Int(i),
            M4n::F(f) => Value::Float(f),
        }
    }
}

type M4 = [M4n; 16];

/// `(+ a b ...)`: summed from 0, as the `+` native does.
fn m4_sum(xs: &[M4n]) -> R<M4n> {
    let mut acc = M4n::I(0);
    for x in xs {
        acc = acc.add(*x)?;
    }
    Ok(acc)
}

/// a * b, cell (r, c) = a(r,0) b(0,c) + ... + a(r,3) b(3,c), as m4-impl-cell.
fn m4_mul(a: &M4, b: &M4) -> R<M4> {
    let mut m = [M4n::I(0); 16];
    for c in 0..4 {
        for r in 0..4 {
            let k = c * 4;
            m[k + r] = m4_sum(&[
                a[r].mul(b[k])?,
                a[4 + r].mul(b[k + 1])?,
                a[8 + r].mul(b[k + 2])?,
                a[12 + r].mul(b[k + 3])?,
            ])?;
        }
    }
    Ok(m)
}

/// The first 16 elements of a matrix, read as `get(m i)` reads them.
fn m4_of(v: &Value) -> R<M4> {
    let mut m = [M4n::I(0); 16];
    for (i, x) in m.iter_mut().enumerate() {
        *x = M4n::of(match v {
            Value::Vec(xs) => xs.get(i),
            _ => None,
        })?;
    }
    Ok(m)
}

fn m4_value(m: &M4) -> Value {
    Value::vec(m.iter().map(|x| x.value()).collect())
}

/// The i-th item of a vector or list, as `v.i` reads it (nil past the end).
fn m4_nth(items: &[Value], i: usize) -> R<M4n> {
    M4n::of(items.get(i))
}

fn m4_ints(xs: [i64; 16]) -> M4 {
    xs.map(M4n::I)
}

const M4_IDENTITY: [i64; 16] = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];

/// `(c, s, 0 - s)` of an angle, as m4-rot-x/y/z work them out.
fn m4_cs(a: M4n) -> R<(M4n, M4n, M4n)> {
    let (c, s) = (M4n::F(libm::cos(a.f())), M4n::F(libm::sin(a.f())));
    Ok((c, s, M4n::I(0).sub(s)?))
}

fn m4_rot_x(a: M4n) -> R<M4> {
    let (c, s, ns) = m4_cs(a)?;
    let (o, z) = (M4n::I(1), M4n::I(0));
    Ok([o, z, z, z, z, c, s, z, z, ns, c, z, z, z, z, o])
}

fn m4_rot_y(a: M4n) -> R<M4> {
    let (c, s, ns) = m4_cs(a)?;
    let (o, z) = (M4n::I(1), M4n::I(0));
    Ok([c, z, ns, z, z, o, z, z, s, z, c, z, z, z, z, o])
}

fn m4_rot_z(a: M4n) -> R<M4> {
    let (c, s, ns) = m4_cs(a)?;
    let (o, z) = (M4n::I(1), M4n::I(0));
    Ok([c, s, z, z, ns, c, z, z, z, z, o, z, z, z, z, o])
}

/// m4-from-quat, with quat-norm first.
fn m4_from_quat(q: &[Value]) -> R<M4> {
    let q = [m4_nth(q, 0)?, m4_nth(q, 1)?, m4_nth(q, 2)?, m4_nth(q, 3)?];
    let [a, b, c, d] = q.map(|v| v.mul(v));
    let l = m4_sum(&[a?, b?, c?, d?])?.f().sqrt();
    let [x, y, z, w] = if l == 0.0 {
        [M4n::I(0), M4n::I(0), M4n::I(0), M4n::I(1)]
    } else {
        let d = |v: M4n| match divide(&v.value(), &Value::Float(l))? {
            Value::Float(f) => Ok(M4n::F(f)),
            Value::Int(i) => Ok(M4n::I(i)),
            _ => err("expected a number"),
        };
        [d(q[0])?, d(q[1])?, d(q[2])?, d(q[3])?]
    };
    let (one, two, zero) = (M4n::I(1), M4n::I(2), M4n::I(0));
    let sum2 = |a: M4n, b: M4n| m4_sum(&[a, b]);
    // 1 - 2 * (a + b), and 2 * (a +/- b), as the YS spells each cell.
    let diag = |a: M4n, b: M4n, c: M4n, d: M4n| one.sub(two.mul(sum2(a.mul(b)?, c.mul(d)?)?)?);
    let plus = |a: M4n, b: M4n, c: M4n, d: M4n| two.mul(sum2(a.mul(b)?, c.mul(d)?)?);
    let minus = |a: M4n, b: M4n, c: M4n, d: M4n| two.mul(a.mul(b)?.sub(c.mul(d)?)?);
    #[rustfmt::skip]
    let m = [
        diag(y, y, z, z)?, plus(x, y, z, w)?, minus(x, z, y, w)?, zero,
        minus(x, y, z, w)?, diag(x, x, z, z)?, plus(y, z, x, w)?, zero,
        plus(x, z, y, w)?, minus(y, z, x, w)?, diag(x, x, y, y)?, zero,
        zero, zero, zero, one,
    ];
    Ok(m)
}

/// m4-rot: a yaw, [x y z] (Ry * Rx * Rz) or a quaternion; nil is the identity.
fn m4_rot(rot: &Value) -> R<M4> {
    match rot {
        Value::Nil => Ok(m4_ints(M4_IDENTITY)),
        Value::Int(_) | Value::Float(_) => m4_rot_y(M4n::of(Some(rot))?),
        _ => {
            let r = seq_vec(rot)?;
            if r.len() == 4 {
                m4_from_quat(&r)
            } else {
                let (x, y, z) = (m4_nth(&r, 0)?, m4_nth(&r, 1)?, m4_nth(&r, 2)?);
                m4_mul(&m4_rot_y(y)?, &m4_mul(&m4_rot_x(x)?, &m4_rot_z(z)?)?)
            }
        }
    }
}

/// `gay.m4/mul`: the prelude's m4-mul(a b).
fn m4_mul_native(a: &[Value]) -> R<Value> {
    Ok(m4_value(&m4_mul(&m4_of(&a[0])?, &m4_of(&a[1])?)?))
}

/// `gay.m4/compose`: the prelude's m4-compose(pos rot scale), T * (R * S).
fn m4_compose_native(a: &[Value]) -> R<Value> {
    let pos = seq_vec(&a[0])?;
    let mut t = m4_ints(M4_IDENTITY);
    for i in 0..3 {
        t[12 + i] = m4_nth(&pos, i)?;
    }
    let s = match &a[2] {
        k @ (Value::Int(_) | Value::Float(_)) => {
            let k = M4n::of(Some(k))?;
            [k, k, k]
        }
        k => {
            let k = seq_vec(k)?;
            [m4_nth(&k, 0)?, m4_nth(&k, 1)?, m4_nth(&k, 2)?]
        }
    };
    let (o, z) = (M4n::I(1), M4n::I(0));
    let s = [s[0], z, z, z, z, s[1], z, z, z, z, s[2], z, z, z, z, o];
    Ok(m4_value(&m4_mul(&t, &m4_mul(&m4_rot(&a[1])?, &s)?)?))
}

fn cmp_num(a: &Value, b: &Value) -> R<std::cmp::Ordering> {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => Ok(x.cmp(y)),
        _ => flt(a)?
            .partial_cmp(&flt(b)?)
            .map_or_else(|| Ok(std::cmp::Ordering::Less), Ok),
    }
}

/// Add x to a set: at the end of an ordinary set (insertion order), or in
/// `compare` order in a sorted one, as Clojure's sorted sets keep it.
fn set_insert(s: &mut Set, x: Value) -> R<()> {
    if !s.sorted {
        s.insert(x);
        return Ok(());
    }
    // Binary search; an item that compares equal is already there (so, as
    // in Clojure, 1 and 1.0 are one item of a sorted set).
    let (mut lo, mut hi) = (0, s.len());
    while lo < hi {
        let mid = (lo + hi) / 2;
        match compare(&s[mid], &x)? {
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid,
            std::cmp::Ordering::Equal => return Ok(()),
        }
    }
    s.shift_insert(lo, x);
    Ok(())
}

/// Where x is in a set. A sorted set also finds an item that compares equal
/// (1.0 finds 1), as Clojure's does; an x that doesn't compare with the
/// items isn't there.
fn set_find(s: &Set, x: &Value) -> Option<usize> {
    if let Some(i) = s.get_index_of(x) {
        return Some(i);
    }
    if !s.sorted {
        return None;
    }
    let (mut lo, mut hi) = (0, s.len());
    while lo < hi {
        let mid = (lo + hi) / 2;
        match compare(&s[mid], x).ok()? {
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid,
            std::cmp::Ordering::Equal => return Some(mid),
        }
    }
    None
}

fn compare(a: &Value, b: &Value) -> R<std::cmp::Ordering> {
    use std::cmp::Ordering::*;
    Ok(match (a, b) {
        (Value::Nil, Value::Nil) => Equal,
        (Value::Nil, _) => Less,
        (_, Value::Nil) => Greater,
        (Value::Int(_) | Value::Float(_), Value::Int(_) | Value::Float(_)) => cmp_num(a, b)?,
        (Value::Str(x), Value::Str(y))
        | (Value::Kw(x), Value::Kw(y))
        | (Value::Sym(x), Value::Sym(y)) => x.cmp(y),
        (Value::Bool(x), Value::Bool(y)) => x.cmp(y),
        (Value::Vec(x), Value::Vec(y)) => {
            if x.len() != y.len() {
                x.len().cmp(&y.len())
            } else {
                for (p, q) in x.iter().zip(y.iter()) {
                    let c = compare(p, q)?;
                    if c != Equal {
                        return Ok(c);
                    }
                }
                Equal
            }
        }
        _ => {
            return err(format!(
                "can't compare {} with {}",
                a.type_name(),
                b.type_name()
            ));
        }
    })
}

fn chain(a: &[Value], ok: fn(std::cmp::Ordering) -> bool) -> R<Value> {
    for w in a.windows(2) {
        if !ok(cmp_num(&w[0], &w[1])?) {
            return Ok(Value::Bool(false));
        }
    }
    Ok(Value::Bool(true))
}

fn modulo(a: &Value, b: &Value) -> R<Value> {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => {
            if *y == 0 {
                return err("divide by zero");
            }
            let m = x % y;
            Ok(Value::Int(if m != 0 && ((m < 0) != (*y < 0)) {
                m + y
            } else {
                m
            }))
        }
        _ => {
            let (x, y) = (flt(a)?, flt(b)?);
            let m = x % y;
            Ok(Value::Float(if m != 0.0 && ((m < 0.0) != (y < 0.0)) {
                m + y
            } else {
                m
            }))
        }
    }
}

// ---------------------------------------------------------------- seqs

fn map_fn(a: &[Value]) -> R<Value> {
    let f = &a[0];
    if let (2, Value::Lazy(l)) = (a.len(), &a[1]) {
        return Ok(lazy(Lazy::Map(f.clone(), l.clone())));
    }
    if a.len() == 2 {
        let mut out = Vec::new();
        for_each_finite(&a[1], |x| {
            out.push(call(f, &[x])?);
            Ok(true)
        })?;
        return Ok(seq_out(out));
    }
    // With several colls the shortest finite one sets the length.
    let mut limit = None;
    for c in &a[1..] {
        if !matches!(c, Value::Lazy(_)) {
            let n = count(c)? as usize;
            limit = Some(limit.map_or(n, |m: usize| m.min(n)));
        }
    }
    let colls: Vec<Vec<Value>> = a[1..]
        .iter()
        .map(|c| take_finite(c, limit))
        .collect::<R<_>>()?;
    let n = colls.iter().map(Vec::len).min().unwrap_or(0);
    let mut out = Vec::with_capacity(n);
    let mut args = Vec::with_capacity(colls.len());
    for i in 0..n {
        args.clear();
        for c in &colls {
            args.push(c[i].clone());
        }
        out.push(call_mut(f, &mut args)?);
    }
    Ok(seq_out(out))
}

fn mapv_fn(a: &[Value]) -> R<Value> {
    let f = &a[0];
    if a.len() == 2 {
        let mut out = Vector::new();
        for_each_finite(&a[1], |x| {
            let mut arg = x;
            out.push_back(call_mut(f, std::slice::from_mut(&mut arg))?);
            Ok(true)
        })?;
        return Ok(Value::Vec(out));
    }
    let mut limit = None;
    for c in &a[1..] {
        if !matches!(c, Value::Lazy(_)) {
            let n = count(c)? as usize;
            limit = Some(limit.map_or(n, |m: usize| m.min(n)));
        }
    }
    let colls: Vec<Vec<Value>> = a[1..]
        .iter()
        .map(|c| take_finite(c, limit))
        .collect::<R<_>>()?;
    let n = colls.iter().map(Vec::len).min().unwrap_or(0);
    let mut out = Vector::new();
    let mut args = Vec::with_capacity(colls.len());
    for i in 0..n {
        args.clear();
        for c in &colls {
            args.push(c[i].clone());
        }
        out.push_back(call_mut(f, &mut args)?);
    }
    Ok(Value::Vec(out))
}

fn for_each_finite(v: &Value, f: impl FnMut(Value) -> R<bool>) -> R<()> {
    if matches!(v, Value::Lazy(_)) {
        return err("this infinite seq needs take or take-while first");
    }
    for_each(v, f)
}

/// Items of a coll; infinite ones only when `limit` is given.
fn take_finite(v: &Value, limit: Option<usize>) -> R<Vec<Value>> {
    if let Value::Lazy(lz) = v {
        let Some(n) = limit else {
            return err("this infinite seq needs take first");
        };
        let mut it = LazyIter::new(lz);
        return (0..n).map(|_| it.next_item()).collect();
    }
    let mut v = seq_vec(v)?;
    if let Some(n) = limit {
        v.truncate(n);
    }
    Ok(v)
}

fn sort_values(v: &mut [Value], cmp: Option<&Value>) -> R<()> {
    let mut e: Option<Flow> = None;
    v.sort_by(|a, b| {
        if e.is_some() {
            return std::cmp::Ordering::Equal;
        }
        let r = match cmp {
            None => compare(a, b),
            Some(f) => call(f, &[a.clone(), b.clone()]).and_then(|r| match r {
                Value::Int(i) => Ok(i.cmp(&0)),
                Value::Bool(true) => Ok(std::cmp::Ordering::Less),
                Value::Bool(false) => {
                    // a boolean comparator: (f b a) decides Greater vs Equal
                    match call(f, &[b.clone(), a.clone()]) {
                        Ok(x) if x.truthy() => Ok(std::cmp::Ordering::Greater),
                        Ok(_) => Ok(std::cmp::Ordering::Equal),
                        Err(e) => Err(e),
                    }
                }
                other => {
                    flt(&other).map(|f| f.partial_cmp(&0.0).unwrap_or(std::cmp::Ordering::Equal))
                }
            }),
        };
        match r {
            Ok(o) => o,
            Err(x) => {
                e = Some(x);
                std::cmp::Ordering::Equal
            }
        }
    });
    match e {
        Some(x) => Err(x),
        None => Ok(()),
    }
}

fn get_in(m: &Value, path: &Value, d: Value) -> R<Value> {
    let mut cur = m.clone();
    for k in seq_vec(path)? {
        if !contains(&cur, &k) {
            return Ok(d);
        }
        cur = get3(&cur, &k, Value::Nil);
    }
    Ok(cur)
}

fn assoc_in(m: &Value, path: &[Value], v: Value) -> R<Value> {
    // Clojure's (assoc-in m [] v) is (assoc m nil v).
    if path.is_empty() {
        return assoc(m, Value::Nil, v);
    }
    if path.len() == 1 {
        return assoc(m, path[0].clone(), v);
    }
    let inner = get3(m, &path[0], Value::Nil);
    assoc(m, path[0].clone(), assoc_in(&inner, &path[1..], v)?)
}

fn update_in(m: &Value, path: &[Value], f: &Value, extra: &[Value]) -> R<Value> {
    // As Clojure's: an empty path updates the nil key.
    if path.is_empty() {
        return update_in(m, &[Value::Nil], f, extra);
    }
    let inner = get3(m, &path[0], Value::Nil);
    let nv = if path.len() == 1 {
        let mut args = vec![inner];
        args.extend_from_slice(extra);
        call(f, &args)?
    } else {
        update_in(&inner, &path[1..], f, extra)?
    };
    assoc(m, path[0].clone(), nv)
}

fn into_mut(mut out: Value, from: &Value) -> R<Value> {
    // Fast paths for vectors, maps, sets and lists.
    match (&mut out, from) {
        (Value::Vec(v), Value::Vec(src)) => {
            v.append(src.clone());
            return Ok(out);
        }
        (Value::Vec(v), _) => {
            for_each_finite(from, |x| {
                v.push_back(x);
                Ok(true)
            })?;
            return Ok(out);
        }
        (Value::Map(m), Value::Map(m2)) => {
            let mm = Rc::make_mut(m);
            for (k, v) in m2.iter() {
                mm.insert(k.clone(), v.clone());
            }
            return Ok(out);
        }
        (Value::Map(m), _) => {
            let mm = Rc::make_mut(m);
            let mut bad = false;
            for_each_finite(from, |x| {
                match &x {
                    Value::Vec(kv) if kv.len() == 2 => {
                        mm.insert(kv[0].clone(), kv[1].clone());
                    }
                    Value::Map(m2) => {
                        for (k, v) in m2.iter() {
                            mm.insert(k.clone(), v.clone());
                        }
                    }
                    _ => bad = true,
                }
                Ok(true)
            })?;
            if bad {
                return err("into a map takes [k v] pairs");
            }
            return Ok(out);
        }
        (Value::Set(s), _) => {
            let ss = Rc::make_mut(s);
            for_each_finite(from, |x| {
                set_insert(ss, x)?;
                Ok(true)
            })?;
            return Ok(out);
        }
        (Value::List(l), _) => {
            let mut prefix = Vec::new();
            for_each_finite(from, |x| {
                prefix.push(x);
                Ok(true)
            })?;
            prefix.reverse();
            prefix.extend_from_slice(l.as_slice());
            return Ok(Value::list(prefix));
        }
        _ => {}
    }
    for x in seq_vec(from)? {
        conj_mut(&mut out, x)?;
    }
    Ok(out)
}

fn regex_of(v: &Value) -> R<Rc<Re>> {
    match v {
        Value::Regex(r) => Ok(r.clone()),
        Value::Str(s) => {
            // Games split on the same few strings every frame: compile each once.
            thread_local! {
                static CACHE: RefCell<std::collections::HashMap<Rc<str>, Rc<Re>>> = RefCell::new(Default::default());
            }
            if let Some(r) = CACHE.with(|c| c.borrow().get(&**s).cloned()) {
                return Ok(r);
            }
            let r = compile_regex(s).map(Rc::new).map_or_else(err, Ok)?;
            CACHE.with(|c| {
                let mut c = c.borrow_mut();
                if c.len() > 256 {
                    c.clear();
                }
                c.insert(s.clone(), r.clone());
            });
            Ok(r)
        }
        _ => err("expected a regex"),
    }
}

/// A compiled regex and the RE2 text it was written as, which is what
/// printing and hashing show (the text `regex` compiles is translated).
pub struct Re {
    re: regex::Regex,
    src: Box<str>,
}

impl Re {
    /// The pattern as the program wrote it.
    pub fn source(&self) -> &str {
        &self.src
    }
}

impl std::ops::Deref for Re {
    type Target = regex::Regex;
    fn deref(&self) -> &regex::Regex {
        &self.re
    }
}

/// A regex in RE2 syntax (Go's, which Glojure uses), compiled by Rust's
/// `regex`. Where the two read the same text differently, the text is
/// translated so it matches what it matches on libys:
/// - `\Q...\E` quoting (`regex` lacks it) is escaped;
/// - `\d \w \s` and their negations are ASCII-only in Go but Unicode in
///   `regex`, and `\s` has no `\v`: they become explicit ASCII classes;
///   `\b \B` become `regex`'s ASCII word boundaries;
/// - in a class, `[` (not `[:alpha:]`), `&` and `~` are plain characters in
///   Go but nesting and set operators in `regex`: they are escaped;
/// - `\p{..}` takes Go's names only (see [`unicode_class`]).
pub fn compile_regex(src: &str) -> Result<Re, String> {
    let pat = go_to_rust_regex(src).map_err(|e| format!("bad regex {src:?}: {e}"))?;
    regex::Regex::new(&pat)
        .map(|re| Re { re, src: src.into() })
        .map_err(|e| format!("bad regex {src:?}: {e}"))
}

fn go_to_rust_regex(src: &str) -> Result<String, String> {
    let cs: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len() + 8);
    let mut i = 0;
    let mut in_class = false;
    // Right after `[` or `[^`, where `]` is a plain character.
    let mut class_start = false;
    while i < cs.len() {
        let c = cs[i];
        if c == '\\' && i + 1 < cs.len() {
            let d = cs[i + 1];
            i += 2;
            class_start = false;
            match d {
                'Q' => {
                    let rest: String = cs[i..].iter().collect();
                    let end = rest.find("\\E").unwrap_or(rest.len());
                    out.push_str(&regex::escape(&rest[..end]));
                    i += rest[..end].chars().count() + if end < rest.len() { 2 } else { 0 };
                }
                'd' | 'D' | 'w' | 'W' | 's' | 'S' => {
                    let set = match d.to_ascii_lowercase() {
                        'd' => "0-9",
                        'w' => "0-9A-Za-z_",
                        _ => "\\t\\n\\f\\r\\x20",
                    };
                    match (d.is_ascii_uppercase(), in_class) {
                        (false, true) => out.push_str(set),
                        (false, false) => out.push_str(&format!("[{set}]")),
                        (true, _) => out.push_str(&format!("[^{set}]")),
                    }
                }
                'b' | 'B' if !in_class => {
                    out.push_str(if d == 'b' { "(?-u:\\b)" } else { "(?-u:\\B)" });
                }
                'p' | 'P' => {
                    // `\pL` or `\p{Name}`, with `^` after `{` negating it as `\P` does.
                    let (name, len) = match cs.get(i) {
                        Some('{') => match cs[i..].iter().position(|&c| c == '}') {
                            Some(end) => (cs[i + 1..i + end].iter().collect::<String>(), end + 1),
                            None => return Err(format!("unclosed \\{d}{{")),
                        },
                        Some(&c) => (c.to_string(), 1),
                        None => return Err(format!("\\{d} without a class name")),
                    };
                    i += len;
                    let (neg, name) = match name.strip_prefix('^') {
                        Some(n) => (d == 'p', n),
                        None => (d == 'P', name.as_str()),
                    };
                    out.push_str(&unicode_class(name, neg, in_class)?);
                }
                _ => {
                    out.push('\\');
                    out.push(d);
                }
            }
            continue;
        }
        i += 1;
        if !in_class {
            out.push(c);
            if c == '[' {
                in_class = true;
                class_start = true;
                if cs.get(i) == Some(&'^') {
                    out.push('^');
                    i += 1;
                }
            }
            continue;
        }
        match c {
            ']' if !class_start => {
                in_class = false;
                out.push(']');
            }
            '[' if cs.get(i) == Some(&':') => {
                // A POSIX class such as [:alpha:], which `regex` reads the same.
                out.push('[');
                while i < cs.len() {
                    out.push(cs[i]);
                    i += 1;
                    if cs[i - 1] == ']' {
                        break;
                    }
                }
            }
            '[' | '&' | '~' => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
        class_start = false;
    }
    Ok(out)
}

/// `\p{name}` (`\P{name}` when `neg`) as `regex` reads it. Go knows only
/// `Any`, the general categories and the scripts, by their exact names
/// (`\p{greek}` and `\p{Grek}` are errors there), and its `\p{Greek}` is
/// the Script property, not `regex`'s Script_Extensions guess for a bare
/// name: so the name is checked and the property spelled out.
fn unicode_class(name: &str, neg: bool, in_class: bool) -> Result<String, String> {
    use crate::unicode_names::{GENERAL_CATEGORIES, SCRIPTS};
    let p = if neg { 'P' } else { 'p' };
    // regex has no surrogates (no &str holds one): Go's \p{Cs} matches
    // nothing in a string, and its C is Cc, Cf and Co, without the
    // unassigned code points regex's \p{C} has (Cn, which Go doesn't name).
    let set = match name {
        "C" => Some("\\p{Cc}\\p{Cf}\\p{Co}"),
        "Cs" => Some(""),
        _ => None,
    };
    if let Some(set) = set {
        return Ok(match (neg, set) {
            (false, "") => "[^\\x00-\\x{10FFFF}]".to_string(),
            (true, "") => "[\\x00-\\x{10FFFF}]".to_string(),
            (false, set) if in_class => set.to_string(),
            (false, set) => format!("[{set}]"),
            (true, set) => format!("[^{set}]"),
        });
    }
    if name == "Any" || GENERAL_CATEGORIES.contains(&name) {
        return Ok(format!("\\{p}{{{name}}}"));
    }
    if SCRIPTS.contains(&name) {
        return Ok(format!("\\{p}{{sc={name}}}"));
    }
    let loose = |s: &str| s.replace(['_', ' ', '-'], "").to_ascii_lowercase();
    let like = std::iter::once(&"Any")
        .chain(GENERAL_CATEGORIES)
        .chain(SCRIPTS)
        .find(|n| loose(n) == loose(name));
    Err(match like {
        Some(n) => format!(
            "unknown Unicode class \\{p}{{{name}}}: names are case-sensitive, did you mean \\{p}{{{n}}}?"
        ),
        None => format!(
            "unknown Unicode class \\{p}{{{name}}}: use a general category (L, Lu, N, ...) or a script (Greek, Han, ...)"
        ),
    })
}

/// Go's regexp.Split, which Glojure's clojure.string/split uses: trailing
/// empty strings stay, an empty match right after a match is skipped, and
/// n > 0 gives at most n parts (n == 0: none, n < 0: all).
fn go_split(re: &regex::Regex, s: &str, n: i64) -> Vec<Value> {
    if n == 0 {
        return vec![];
    }
    if !re.as_str().is_empty() && s.is_empty() {
        return vec![Value::str("")];
    }
    let mut out = Vec::new();
    let (mut beg, mut end) = (0usize, 0usize);
    let mut prev_end: Option<usize> = None;
    for m in re.find_iter(s) {
        if m.start() == m.end() && prev_end == Some(m.start()) {
            continue;
        }
        prev_end = Some(m.end());
        if n > 0 && out.len() as i64 == n - 1 {
            break;
        }
        end = m.start();
        if m.end() != 0 {
            out.push(Value::str(&s[beg..end]));
        }
        beg = m.end();
    }
    if end != s.len() {
        out.push(Value::str(&s[beg..]));
    }
    out
}

/// clojure.string/split-lines in Glojure: split on \n or \r\n, keeping a
/// trailing empty line.
fn split_lines(s: &str) -> Vec<Value> {
    thread_local! {
        static NL: Rc<regex::Regex> = Rc::new(regex::Regex::new("\r?\n").unwrap());
    }
    NL.with(|re| go_split(re, s, -1))
}

/// clojure.string/replace (limit usize::MAX) and replace-first (limit 1):
/// match a string or a regex; replace with a string (`$1` for a regex's
/// groups) or a function of the match (#464), as Clojure's do.
fn string_replace(a: &[Value], limit: usize) -> R<Value> {
    let s = to_str(&a[0]);
    let f = matches!(&a[2], Value::Fn(_)).then(|| a[2].clone());
    match &a[1] {
        Value::Regex(re) => {
            if let Some(f) = f {
                let mut out = String::with_capacity(s.len());
                let mut last = 0;
                for c in re.captures_iter(&s).take(limit) {
                    let m = c.get(0).unwrap();
                    out.push_str(&s[last..m.start()]);
                    out.push_str(&to_str(&call(&f, &[re_groups(&c)])?));
                    last = m.end();
                }
                out.push_str(&s[last..]);
                Ok(Value::str(&out))
            } else {
                let rep = to_str(&a[2]);
                Ok(Value::str(&re.replacen(&s, limit, rep.as_str())))
            }
        }
        x => {
            let pat = to_str(x);
            let rep = match f {
                Some(f) => to_str(&call(&f, &[Value::str(&pat)])?),
                None => to_str(&a[2]),
            };
            Ok(Value::str(&s.replacen(pat.as_str(), &rep, limit)))
        }
    }
}

fn re_groups(c: &regex::Captures) -> Value {
    if c.len() == 1 {
        Value::str(c.get(0).unwrap().as_str())
    } else {
        Value::vec(
            c.iter()
                .map(|m| m.map(|m| Value::str(m.as_str())).unwrap_or(Value::Nil))
                .collect(),
        )
    }
}

fn format_str(fmt: &str, args: &[Value]) -> R<Value> {
    // %s %d %f %.Nf %x %% only
    let mut out = String::new();
    let mut it = fmt.chars().peekable();
    let mut ai = 0;
    while let Some(c) = it.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let mut spec = String::new();
        while let Some(&n) = it.peek() {
            spec.push(n);
            it.next();
            if n.is_ascii_alphabetic() || n == '%' {
                break;
            }
        }
        let conv = spec.chars().last().unwrap_or('s');
        let flags = &spec[..spec.len().saturating_sub(1)];
        if conv == '%' {
            out.push('%');
            continue;
        }
        let a = arg(args, ai);
        ai += 1;
        let (width, prec) = match flags.split_once('.') {
            Some((w, p)) => (
                w.trim_start_matches('0').parse::<usize>().ok(),
                p.parse::<usize>().ok(),
            ),
            None => (
                flags
                    .trim_start_matches('0')
                    .trim_start_matches('-')
                    .parse::<usize>()
                    .ok(),
                None,
            ),
        };
        let zero = flags.starts_with('0');
        let body = match conv {
            'd' => format!("{}", int(&a)?),
            'f' => format!("{:.*}", prec.unwrap_or(6), flt(&a)?),
            'x' => format!("{:x}", int(&a)?),
            'X' => format!("{:X}", int(&a)?),
            _ => to_str(&a),
        };
        let body = match width {
            Some(w) if body.len() < w => {
                if flags.starts_with('-') {
                    format!("{body:<w$}")
                } else if zero {
                    let neg = body.starts_with('-');
                    let digits = body.trim_start_matches('-');
                    format!(
                        "{}{:0>width$}",
                        if neg { "-" } else { "" },
                        digits,
                        width = w - neg as usize
                    )
                } else {
                    format!("{body:>w$}")
                }
            }
            _ => body,
        };
        out.push_str(&body);
    }
    Ok(Value::str(&out))
}

fn bound(inner: Value, args: Vec<Value>, k: BoundKind) -> Value {
    Value::Fn(Rc::new(Function::Bound(inner, args, k)))
}

fn sequential(v: &Value) -> bool {
    matches!(v, Value::Vec(_) | Value::List(_) | Value::Lazy(_))
}

fn seqable(v: &Value) -> bool {
    matches!(
        v,
        Value::Vec(_)
            | Value::List(_)
            | Value::Map(_)
            | Value::Set(_)
            | Value::Str(_)
            | Value::Nil
            | Value::Lazy(_)
    )
}

// ---------------------------------------------------------------- install

/// The fewest arguments a native takes: a call with fewer is a "wrong number
/// of args" error, as in Clojure, instead of an index panic. Natives not
/// listed take any number. crates/gay-ys/tests/natives.rs calls every native
/// with few, many and odd arguments, so a new one that needs more shows up
/// there.
pub fn min_args(name: &str) -> u8 {
    match name {
        "-" | "/" | "Integer/parseInt" | "abs" | "add+" | "alter-var-root" | "assoc" | "atom" |
        "bit-not" | "blank?" | "boolean" | "boolean?" | "butlast" | "call" | "char" |
        "clojure.math/abs" | "clojure.math/acos" | "clojure.math/asin" | "clojure.math/atan" |
        "clojure.math/cbrt" | "clojure.math/ceil" | "clojure.math/cos" | "clojure.math/cosh" |
        "clojure.math/expm1" | "clojure.math/log1p" | "clojure.math/signum" | "clojure.math/sinh" |
        "clojure.math/tanh" | "clojure.math/to-degrees" | "clojure.math/to-radians" | "memoize" |
        "clojure.math/exp" | "clojure.math/floor" | "clojure.math/log" | "clojure.math/log10" |
        "clojure.math/rint" | "clojure.math/round" | "clojure.math/sin" | "clojure.math/sqrt" |
        "clojure.math/tan" | "clojure.string/blank?" | "clojure.string/capitalize" |
        "clojure.string/join" | "clojure.string/lower-case" | "clojure.string/split-lines" |
        "clojure.string/trim" | "clojure.string/triml" | "clojure.string/trimr" |
        "clojure.string/upper-case" | "coll?" | "complement" | "constantly" | "count" |
        "create-ns" | "cycle" | "dec" | "dec+" | "deref" | "destructure-map" | "disj" | "dissoc" |
        "distinct" | "div" | "div+" | "doall" | "double" | "double?" | "drop-last" | "empty" |
        "empty?" | "eval" | "even?" | "ex-data" | "ex-info" | "ex-message" | "false?" | "find-ns" |
        "first" | "flatten" | "float" | "float?" | "floor" | "fn?" | "fnil" | "format" |
        "frequencies" | "hash" | "identity" | "ifn?" | "inc" | "inc+" | "int" | "int?" |
        "integer?" | "join" | "key" | "keys" | "keyword" | "keyword?" | "last" | "len" | "lines" |
        "list*" | "list?" | "load-string" | "long" | "map?" | "mapv" | "max" | "merge-with" |
        "min" | "mul+" | "name" | "neg?" | "next" | "nil?" | "not" | "not-empty" | "num" |
        "number?" | "odd?" | "parse-double" | "parse-long" | "partial" | "peek" | "pop" | "pos?" |
        "put" | "re-pattern" | "read-string" | "reduced" | "regex?" | "repeat" | "replace" |
        "resolve" | "rest" | "reverse" | "round" | "second" | "seq" | "seq?" | "seqable?" |
        "sequential?" | "set" | "set?" | "some?" | "sort" | "sqrt" | "string?" | "sub" | "sub+" |
        "sum" | "symbol" | "symbol?" | "to-num" | "to-str" | "to-vec" | "trim" | "true?" | "type" |
        "val" | "vals" | "var?" | "vec" | "vector?" | "words" | "ys.v0.json/dump" |
        "ys.v0.json/load" | "zero?" => 1,
        "+map" | "+nth" | "alias" | "apply" | "bit-shift-left" | "bit-shift-right" |
        "clojure.math/atan2" | "clojure.math/floor-div" | "clojure.math/floor-mod" |
        "clojure.math/hypot" | "clojure.math/pow" | "clojure.string/ends-with?" |
        "clojure.string/includes?" | "clojure.string/index-of" | "clojure.string/last-index-of" |
        "clojure.string/split" | "clojure.string/starts-with?" | "compare" | "cons" | "contains?" |
        "drop" | "drop-while" | "every?" | "filter" | "filterv" | "find" | "get" | "get+" |
        "get-in" | "group-by" | "identical?" | "intern" | "interpose" | "iterate" | "keep" |
        "keep-indexed" | "map" | "map-indexed" | "mapcat" | "max-key" | "min-key" | "mod" |
        "not-any?" | "ns-resolve" | "nth" | "nthnext" | "partition" | "partition-all" |
        "partition-by" | "pow" |
        "quot" | "re-find" | "re-matches" | "re-seq" | "reduce" | "reductions" | "rem" | "remove" |
        "reset!" | "run!" | "select-keys" | "some" | "sort-by" | "subs" | "subvec" | "swap!" | "take" |
        "take-last" | "take-while" | "unsigned-bit-shift-right" | "update-keys" | "update-vals" |
        "zipmap" | "gay.m4/mul" => 2,
        "assoc-in" | "gay.m4/compose" | "clojure.string/replace" | "clojure.string/replace-first" | "reduce-kv" | "tree-seq" | "update" | "update-in" => 3,
        _ => 0,
    }
}

macro_rules! native {
    ($name:expr, |$a:ident| $body:expr) => {{
        fn f($a: &[Value]) -> R<Value> {
            #[allow(unused_imports)]
            use super::core::*;
            $body
        }
        def_native($name, f);
    }};
}

macro_rules! native_mut {
    ($name:expr, |$a:ident| $body:expr) => {{
        fn f($a: &mut [Value]) -> R<Value> {
            #[allow(unused_imports)]
            use super::core::*;
            $body
        }
        def_native_mut($name, f);
    }};
}

pub fn install() {
    crate::eval::env().installing.set(true);
    crate::eval::env()
        .namespaces
        .borrow_mut()
        .extend(["main".to_string(), "clojure.core".to_string()]);
    // ----- numbers
    native!("+", |a| {
        let mut acc = Value::Int(0);
        for x in a {
            acc = arith(Op::Add, &acc, x)?;
        }
        Ok(acc)
    });
    native!("*", |a| {
        let mut acc = Value::Int(1);
        for x in a {
            acc = arith(Op::Mul, &acc, x)?;
        }
        Ok(acc)
    });
    native!("-", |a| {
        if a.len() == 1 {
            return arith(Op::Sub, &Value::Int(0), &a[0]);
        }
        let mut acc = a[0].clone();
        for x in &a[1..] {
            acc = arith(Op::Sub, &acc, x)?;
        }
        Ok(acc)
    });
    native!("/", |a| {
        if a.len() == 1 {
            return divide(&Value::Int(1), &a[0]);
        }
        let mut acc = a[0].clone();
        for x in &a[1..] {
            acc = divide(&acc, x)?;
        }
        Ok(acc)
    });
    for n in ["add", "add+"] {
        let _ = n;
    }
    native!("add", |a| {
        let mut acc = Value::Int(0);
        for x in a {
            acc = arith(Op::Add, &acc, x)?;
        }
        Ok(acc)
    });
    native!("sub", |a| {
        let mut acc = a[0].clone();
        for x in &a[1..] {
            acc = arith(Op::Sub, &acc, x)?;
        }
        Ok(acc)
    });
    native!("mul", |a| {
        let mut acc = Value::Int(1);
        for x in a {
            acc = arith(Op::Mul, &acc, x)?;
        }
        Ok(acc)
    });
    native!("div", |a| {
        let mut acc = a[0].clone();
        for x in &a[1..] {
            acc = divide(&acc, x)?;
        }
        Ok(acc)
    });
    native!("add+", |a| {
        let mut acc = a[0].clone();
        for y in &a[1..] {
            acc = match (&acc, y) {
                (Value::Int(_) | Value::Float(_), _) => arith(Op::Add, &acc, &to_num(y)?)?,
                (Value::Str(s), _) => Value::str(&format!("{}{}", s, to_str(y))),
                (Value::Map(_), Value::Map(m2)) => {
                    let mut out = acc.clone();
                    for (k, v) in m2.iter() {
                        out = assoc(&out, k.clone(), v.clone())?;
                    }
                    out
                }
                (Value::Vec(v), _) => {
                    let mut v = v.clone();
                    if sequential(y) || matches!(y, Value::Set(_)) {
                        for x in seq_vec(y)? {
                            v.push_back(x);
                        }
                    } else {
                        v.push_back(y.clone());
                    }
                    Value::Vec(v)
                }
                (Value::Nil, _) => return err("Can't add+ to a nil value"),
                _ => return err(format!("add+ not supported on {}", acc.type_name())),
            };
        }
        Ok(acc)
    });
    native!("sub+", |a| {
        let mut acc = a[0].clone();
        for y in &a[1..] {
            acc = match &acc {
                Value::Int(_) | Value::Float(_) => arith(Op::Sub, &acc, &to_num(y)?)?,
                Value::Str(s) => Value::str(&s.replace(&to_str(y), "")),
                Value::Map(_) => dissoc(&acc, std::slice::from_ref(y))?,
                Value::Vec(v) => Value::Vec(v.iter().filter(|x| *x != y).cloned().collect()),
                Value::Nil => return err("Can't sub+ to a nil value"),
                _ => return err(format!("sub+ not supported on {}", acc.type_name())),
            };
        }
        Ok(acc)
    });
    native!("mul+", |a| {
        let mut acc = a[0].clone();
        for y in &a[1..] {
            acc = match (&acc, y) {
                (Value::Str(s), Value::Int(n)) | (Value::Int(n), Value::Str(s)) => {
                    let n = (*n).max(0) as usize;
                    crate::eval::reserve(n, s.len())?;
                    Value::str(&s.repeat(n))
                }
                (Value::Nil, _) => return err("Can't mul+ to a nil value"),
                _ => arith(Op::Mul, &to_num(&acc)?, &to_num(y)?)?,
            };
        }
        Ok(acc)
    });
    native!("div+", |a| {
        let mut acc = to_num(&a[0])?;
        for x in &a[1..] {
            acc = divide(&acc, &to_num(x)?)?;
        }
        Ok(acc)
    });
    native!("inc", |a| arith(Op::Add, &a[0], &Value::Int(1)));
    native!("dec", |a| arith(Op::Sub, &a[0], &Value::Int(1)));
    native!("inc+", |a| arith(Op::Add, &a[0], &Value::Int(1)));
    native!("dec+", |a| arith(Op::Sub, &a[0], &Value::Int(1)));
    native!("quot", |a| match (&a[0], &a[1]) {
        (Value::Int(x), Value::Int(y)) => {
            if *y == 0 {
                err("divide by zero")
            } else {
                Ok(Value::Int(x / y))
            }
        }
        _ => Ok(Value::Float((flt(&a[0])? / flt(&a[1])?).trunc())),
    });
    native!("rem", |a| match (&a[0], &a[1]) {
        (Value::Int(x), Value::Int(y)) => {
            if *y == 0 {
                err("divide by zero")
            } else {
                Ok(Value::Int(x % y))
            }
        }
        _ => Ok(Value::Float(flt(&a[0])? % flt(&a[1])?)),
    });
    native!("mod", |a| modulo(&a[0], &a[1]));
    native!("abs", |a| match &a[0] {
        Value::Int(i) => Ok(Value::Int(i.abs())),
        x => Ok(Value::Float(flt(x)?.abs())),
    });
    native!("max", |a| {
        let mut best = a[0].clone();
        for x in &a[1..] {
            if cmp_num(x, &best)?.is_ge() {
                best = x.clone();
            }
        }
        Ok(best)
    });
    native!("min", |a| {
        let mut best = a[0].clone();
        for x in &a[1..] {
            if cmp_num(x, &best)?.is_le() {
                best = x.clone();
            }
        }
        Ok(best)
    });
    native!("int", |a| match &a[0] {
        Value::Str(s) if s.chars().count() == 1 => Ok(Value::Int(s.chars().next().unwrap() as i64)),
        x => Ok(Value::Int(int(x)?)),
    });
    native!("long", |a| Ok(Value::Int(int(&a[0])?)));
    native!("double", |a| Ok(Value::Float(flt(&a[0])?)));
    native!("float", |a| Ok(Value::Float(flt(&a[0])?)));
    native!("num", |a| Ok(a[0].clone()));
    native!("<", |a| chain(a, |o| o.is_lt()));
    native!(">", |a| chain(a, |o| o.is_gt()));
    native!("<=", |a| chain(a, |o| o.is_le()));
    native!(">=", |a| chain(a, |o| o.is_ge()));
    native!("lt", |a| chain(a, |o| o.is_lt()));
    native!("gt", |a| chain(a, |o| o.is_gt()));
    native!("le", |a| chain(a, |o| o.is_le()));
    native!("ge", |a| chain(a, |o| o.is_ge()));
    native!("==", |a| chain(a, |o| o.is_eq()));
    native!("=", |a| Ok(Value::Bool(a.windows(2).all(|w| w[0] == w[1]))));
    native!("eq", |a| Ok(Value::Bool(
        a.windows(2).all(|w| w[0] == w[1])
    )));
    native!("not=", |a| Ok(Value::Bool(
        !a.windows(2).all(|w| w[0] == w[1])
    )));
    native!("ne", |a| Ok(Value::Bool(
        !a.windows(2).all(|w| w[0] == w[1])
    )));
    native!("compare", |a| Ok(Value::Int(compare(&a[0], &a[1])? as i64)));
    native!("zero?", |a| Ok(Value::Bool(flt(&a[0])? == 0.0)));
    native!("pos?", |a| Ok(Value::Bool(flt(&a[0])? > 0.0)));
    native!("neg?", |a| Ok(Value::Bool(flt(&a[0])? < 0.0)));
    native!("even?", |a| Ok(Value::Bool(int(&a[0])? % 2 == 0)));
    native!("odd?", |a| Ok(Value::Bool(int(&a[0])? % 2 != 0)));
    native!("bit-and", |a| Ok(Value::Int(
        a.iter()
            .map(int)
            .collect::<R<Vec<_>>>()?
            .into_iter()
            .fold(-1, |x, y| x & y)
    )));
    native!("bit-or", |a| Ok(Value::Int(
        a.iter()
            .map(int)
            .collect::<R<Vec<_>>>()?
            .into_iter()
            .fold(0, |x, y| x | y)
    )));
    native!("bit-xor", |a| Ok(Value::Int(
        a.iter()
            .map(int)
            .collect::<R<Vec<_>>>()?
            .into_iter()
            .fold(0, |x, y| x ^ y)
    )));
    native!("bit-not", |a| Ok(Value::Int(!int(&a[0])?)));
    native!("bit-shift-left", |a| Ok(Value::Int(
        int(&a[0])?.wrapping_shl(int(&a[1])? as u32)
    )));
    native!("bit-shift-right", |a| Ok(Value::Int(
        // The JVM's shifts use the count's low 6 bits.
        int(&a[0])?.wrapping_shr(int(&a[1])? as u32)
    )));
    native!("unsigned-bit-shift-right", |a| Ok(Value::Int(
        (int(&a[0])? as u64).wrapping_shr(int(&a[1])? as u32) as i64
    )));
    // clojure.math: IEEE-exact ones only differ by platform libm for the
    // transcendental ones (sin, cos, ...), which is why the prelude has det-*.
    native!("clojure.math/floor", |a| Ok(Value::Float(
        flt(&a[0])?.floor()
    )));
    native!("clojure.math/ceil", |a| Ok(Value::Float(
        flt(&a[0])?.ceil()
    )));
    native!("clojure.math/sqrt", |a| Ok(Value::Float(
        flt(&a[0])?.sqrt()
    )));
    native!("clojure.math/round", |a| Ok(Value::Int(
        (flt(&a[0])? + 0.5).floor() as i64
    )));
    native!("clojure.math/rint", |a| Ok(Value::Float(
        flt(&a[0])?.round_ties_even()
    )));
    native!("clojure.math/sin", |a| Ok(Value::Float(libm::sin(flt(
        &a[0]
    )?))));
    native!("clojure.math/cos", |a| Ok(Value::Float(libm::cos(flt(
        &a[0]
    )?))));
    native!("clojure.math/tan", |a| Ok(Value::Float(libm::tan(flt(
        &a[0]
    )?))));
    native!("clojure.math/atan", |a| Ok(Value::Float(libm::atan(flt(
        &a[0]
    )?))));
    native!("clojure.math/atan2", |a| Ok(Value::Float(libm::atan2(
        flt(&a[0])?,
        flt(&a[1])?
    ))));
    native!("clojure.math/log", |a| Ok(Value::Float(libm::log(flt(
        &a[0]
    )?))));
    native!("clojure.math/log10", |a| Ok(Value::Float(libm::log10(
        flt(&a[0])?
    ))));
    native!("clojure.math/exp", |a| Ok(Value::Float(libm::exp(flt(
        &a[0]
    )?))));
    native!("clojure.math/pow", |a| Ok(Value::Float(libm::pow(
        flt(&a[0])?,
        flt(&a[1])?
    ))));
    native!("clojure.math/abs", |a| Ok(Value::Float(flt(&a[0])?.abs())));
    // The rest of clojure.math that takes and gives doubles (#473).
    native!("clojure.math/asin", |a| Ok(Value::Float(libm::asin(flt(&a[0])?))));
    native!("clojure.math/acos", |a| Ok(Value::Float(libm::acos(flt(&a[0])?))));
    native!("clojure.math/sinh", |a| Ok(Value::Float(libm::sinh(flt(&a[0])?))));
    native!("clojure.math/cosh", |a| Ok(Value::Float(libm::cosh(flt(&a[0])?))));
    native!("clojure.math/tanh", |a| Ok(Value::Float(libm::tanh(flt(&a[0])?))));
    native!("clojure.math/cbrt", |a| Ok(Value::Float(libm::cbrt(flt(&a[0])?))));
    native!("clojure.math/expm1", |a| Ok(Value::Float(libm::expm1(flt(&a[0])?))));
    native!("clojure.math/log1p", |a| Ok(Value::Float(libm::log1p(flt(&a[0])?))));
    native!("clojure.math/hypot", |a| Ok(Value::Float(libm::hypot(
        flt(&a[0])?,
        flt(&a[1])?
    ))));
    native!("clojure.math/signum", |a| {
        let x = flt(&a[0])?;
        Ok(Value::Float(if x == 0.0 || x.is_nan() { x } else { x.signum() }))
    });
    native!("clojure.math/to-degrees", |a| Ok(Value::Float(flt(&a[0])?.to_degrees())));
    native!("clojure.math/to-radians", |a| Ok(Value::Float(flt(&a[0])?.to_radians())));
    native!("clojure.math/floor-div", |a| {
        let (x, y) = (int(&a[0])?, int(&a[1])?);
        if y == 0 {
            return err("Divide by zero");
        }
        Ok(Value::Int(x.wrapping_div(y) - i64::from((x.wrapping_rem(y) != 0) && ((x < 0) != (y < 0)))))
    });
    native!("clojure.math/floor-mod", |a| {
        let (x, y) = (int(&a[0])?, int(&a[1])?);
        if y == 0 {
            return err("Divide by zero");
        }
        let r = x.wrapping_rem(y);
        Ok(Value::Int(if r != 0 && ((r < 0) != (y < 0)) { r + y } else { r }))
    });
    native!("floor", |a| Ok(Value::Float(flt(&a[0])?.floor())));
    native!("round", |a| Ok(Value::Int(
        (flt(&a[0])? + 0.5).floor() as i64
    )));
    native!("sqrt", |a| Ok(Value::Float(flt(&a[0])?.sqrt())));
    native!("pow", |a| match (&a[0], &a[1]) {
        (Value::Int(x), Value::Int(y)) if *y >= 0 => {
            // libm, not std's powf, so desktop and wasm agree.
            let f = libm::pow(*x as f64, *y as f64);
            Ok(if f < i64::MAX as f64 {
                Value::Int(f as i64)
            } else {
                Value::Float(f)
            })
        }
        _ => Ok(Value::Float(libm::pow(flt(&a[0])?, flt(&a[1])?))),
    });
    native!("parse-double", |a| Ok(match &a[0] {
        Value::Str(s) => s
            .trim()
            .parse::<f64>()
            .map(Value::Float)
            .unwrap_or(Value::Nil),
        _ => Value::Nil,
    }));
    native!("parse-long", |a| Ok(match &a[0] {
        Value::Str(s) => s
            .trim()
            .parse::<i64>()
            .map(Value::Int)
            .unwrap_or(Value::Nil),
        _ => Value::Nil,
    }));
    native!("Integer/parseInt", |a| match &a[0] {
        Value::Str(s) => {
            let radix = if a.len() > 1 { int(&a[1])? } else { 10 };
            if !(2..=36).contains(&radix) {
                return err(format!("parseInt: radix {radix} out of range (2 to 36)"));
            }
            let radix = radix as u32;
            i64::from_str_radix(s, radix)
                .map(Value::Int)
                .map_or_else(|_| err(format!("not a number: {s}")), Ok)
        }
        _ => err("parseInt takes a string"),
    });

    // The prelude's m4-mul and m4-compose are these (crates/gay/src/prelude/68-3d.ys).
    def_native("gay.m4/mul", m4_mul_native);
    def_native("gay.m4/compose", m4_compose_native);

    // ----- predicates
    native!("nil?", |a| Ok(Value::Bool(a[0].is_nil())));
    native!("some?", |a| Ok(Value::Bool(!a[0].is_nil())));
    native!("true?", |a| Ok(Value::Bool(matches!(
        a[0],
        Value::Bool(true)
    ))));
    native!("false?", |a| Ok(Value::Bool(matches!(
        a[0],
        Value::Bool(false)
    ))));
    native!("not", |a| Ok(Value::Bool(!a[0].truthy())));
    native!("boolean", |a| Ok(Value::Bool(a[0].truthy())));
    native!("map?", |a| Ok(Value::Bool(matches!(a[0], Value::Map(_)))));
    native!("vector?", |a| Ok(Value::Bool(matches!(
        a[0],
        Value::Vec(_)
    ))));
    native!("set?", |a| Ok(Value::Bool(matches!(a[0], Value::Set(_)))));
    native!("seq?", |a| Ok(Value::Bool(matches!(
        a[0],
        Value::List(_) | Value::Lazy(_)
    ))));
    native!("list?", |a| Ok(Value::Bool(matches!(a[0], Value::List(_)))));
    native!("sequential?", |a| Ok(Value::Bool(sequential(&a[0]))));
    native!("seqable?", |a| Ok(Value::Bool(seqable(&a[0]))));
    native!("coll?", |a| Ok(Value::Bool(matches!(
        a[0],
        Value::Vec(_) | Value::List(_) | Value::Map(_) | Value::Set(_) | Value::Lazy(_)
    ))));
    native!("string?", |a| Ok(Value::Bool(matches!(
        a[0],
        Value::Str(_)
    ))));
    native!("keyword?", |a| Ok(Value::Bool(matches!(
        a[0],
        Value::Kw(_)
    ))));
    native!("symbol?", |a| Ok(Value::Bool(matches!(
        a[0],
        Value::Sym(_)
    ))));
    native!("number?", |a| Ok(Value::Bool(matches!(
        a[0],
        Value::Int(_) | Value::Float(_)
    ))));
    native!("integer?", |a| Ok(Value::Bool(matches!(
        a[0],
        Value::Int(_)
    ))));
    native!("int?", |a| Ok(Value::Bool(matches!(a[0], Value::Int(_)))));
    native!("float?", |a| Ok(Value::Bool(matches!(
        a[0],
        Value::Float(_)
    ))));
    native!("double?", |a| Ok(Value::Bool(matches!(
        a[0],
        Value::Float(_)
    ))));
    native!("boolean?", |a| Ok(Value::Bool(matches!(
        a[0],
        Value::Bool(_)
    ))));
    native!("fn?", |a| Ok(Value::Bool(matches!(a[0], Value::Fn(_)))));
    native!("ifn?", |a| Ok(Value::Bool(matches!(
        a[0],
        Value::Fn(_) | Value::Kw(_) | Value::Map(_) | Value::Set(_) | Value::Vec(_) | Value::Var(_)
    ))));
    native!("var?", |a| Ok(Value::Bool(matches!(a[0], Value::Var(_)))));
    native!("regex?", |a| Ok(Value::Bool(matches!(
        a[0],
        Value::Regex(_)
    ))));
    native!("identical?", |a| Ok(Value::Bool(match (&a[0], &a[1]) {
        (Value::Map(x), Value::Map(y)) => Rc::ptr_eq(x, y),
        (Value::Fn(x), Value::Fn(y)) => Rc::ptr_eq(x, y),
        (x, y) => x == y,
    })));
    native!("empty?", |a| Ok(Value::Bool(match &a[0] {
        Value::Lazy(_) => false,
        x => count(x)? == 0,
    })));
    native!("not-empty", |a| Ok(if count(&a[0])? == 0 {
        Value::Nil
    } else {
        a[0].clone()
    }));
    native!("contains?", |a| Ok(Value::Bool(contains(&a[0], &a[1]))));

    // ----- collections
    native!("get", |a| Ok(get3(&a[0], &a[1], arg(a, 2))));
    native!("get+", |a| {
        let (c, k) = (&a[0], &a[1]);
        Ok(match c {
            Value::Map(m) => {
                if let Value::Sym(s) = k {
                    if let Some(v) = m.get(k) {
                        v.clone()
                    } else if let Some(v) = m.get(&Value::Str(s.clone())) {
                        v.clone()
                    } else {
                        m.get(&Value::Kw(s.clone())).cloned().unwrap_or(Value::Nil)
                    }
                } else if let Some(v) = m.get(k) {
                    v.clone()
                } else {
                    m.get(&Value::str(&to_str(k)))
                        .cloned()
                        .unwrap_or(Value::Nil)
                }
            }
            Value::Set(s) => {
                if let Some(i) = set_find(s, k) {
                    s[i].clone()
                } else if let Value::Sym(n) = k {
                    let st = Value::Str(n.clone());
                    if s.contains(&st) { st } else { Value::Nil }
                } else {
                    Value::Nil
                }
            }
            Value::Nil => Value::Nil,
            Value::Vec(_) | Value::List(_) | Value::Str(_) => match k {
                Value::Int(_) => nth(c, k, Some(Value::Nil))?,
                Value::Sym(s) if &**s == "$" => last(c)?,
                _ => Value::Nil,
            },
            _ => Value::Nil,
        })
    });
    native!("get-in", |a| get_in(&a[0], &a[1], arg(a, 2)));
    native_mut!("assoc", |a| {
        let mut m = std::mem::replace(&mut a[0], Value::Nil);
        for kv in a[1..].chunks_mut(2) {
            let k = std::mem::replace(&mut kv[0], Value::Nil);
            let v = if kv.len() > 1 {
                std::mem::replace(&mut kv[1], Value::Nil)
            } else {
                Value::Nil
            };
            assoc_mut(&mut m, k, v)?;
        }
        Ok(m)
    });
    native_mut!("put", |a| {
        let mut m = std::mem::replace(&mut a[0], Value::Nil);
        for kv in a[1..].chunks_mut(2) {
            let k = std::mem::replace(&mut kv[0], Value::Nil);
            let v = if kv.len() > 1 {
                std::mem::replace(&mut kv[1], Value::Nil)
            } else {
                Value::Nil
            };
            assoc_mut(&mut m, k, v)?;
        }
        Ok(m)
    });
    native!("assoc-in", |a| assoc_in(
        &a[0],
        &seq_vec(&a[1])?,
        a[2].clone()
    ));
    native_mut!("dissoc", |a| {
        let (head, rest) = a.split_first_mut().unwrap();
        let mut m = std::mem::replace(head, Value::Nil);
        dissoc_mut(&mut m, rest)?;
        Ok(m)
    });
    native!("update", |a| update_in(
        &a[0],
        std::slice::from_ref(&a[1]),
        &a[2],
        &a[3..]
    ));
    native!("update-in", |a| update_in(
        &a[0],
        &seq_vec(&a[1])?,
        &a[2],
        &a[3..]
    ));
    native_mut!("merge", |a| {
        let mut out = Value::Nil;
        for m in a.iter_mut() {
            match m {
                Value::Nil => {}
                Value::Map(m2) => {
                    if out.is_nil() {
                        out = std::mem::replace(m, Value::Nil);
                        continue;
                    }
                    let Value::Map(om) = &mut out else {
                        unreachable!()
                    };
                    let mm = Rc::make_mut(om);
                    for (k, v) in m2.iter() {
                        mm.insert(k.clone(), v.clone());
                    }
                }
                other => return err(format!("expected a map, got {}", other.type_name())),
            }
        }
        Ok(out)
    });
    native_mut!("merge-with", |a| {
        let (f, maps) = a.split_first_mut().unwrap();
        let mut out = Value::Nil;
        for m in maps.iter_mut() {
            if let Value::Map(m2) = m {
                if out.is_nil() {
                    out = std::mem::replace(m, Value::Nil);
                    continue;
                }
                for (k, v) in m2.iter() {
                    let nv = match &out {
                        Value::Map(om) if om.contains_key(k) => {
                            let mut call_args =
                                [om.get(k).cloned().unwrap_or(Value::Nil), v.clone()];
                            call_mut(f, &mut call_args)?
                        }
                        _ => v.clone(),
                    };
                    assoc_mut(&mut out, k.clone(), nv)?;
                }
            }
        }
        Ok(out)
    });
    native!("select-keys", |a| {
        let mut m = Map::default();
        for k in seq_vec(&a[1])? {
            if let Value::Map(src) = &a[0]
                && let Some(v) = src.get(&k)
            {
                m.insert(k, v.clone());
            }
        }
        Ok(Value::map(m))
    });
    native!("keys", |a| Ok(match &a[0] {
        Value::Map(m) if !m.is_empty() => Value::list(m.keys().cloned().collect()),
        _ => Value::Nil,
    }));
    native!("vals", |a| Ok(match &a[0] {
        Value::Map(m) if !m.is_empty() => Value::list(m.values().cloned().collect()),
        _ => Value::Nil,
    }));
    native!("key", |a| Ok(get3(&a[0], &Value::Int(0), Value::Nil)));
    native!("val", |a| Ok(get3(&a[0], &Value::Int(1), Value::Nil)));
    native!("zipmap", |a| {
        let (ks, vs) = (
            seq_vec(&a[0])?,
            take_finite(&a[1], Some(count(&a[0])? as usize))?,
        );
        let mut m = Map::default();
        for (k, v) in ks.into_iter().zip(vs) {
            m.insert(k, v);
        }
        Ok(Value::map(m))
    });
    native!("count", |a| Ok(Value::Int(count(&a[0])?)));
    native!("len", |a| Ok(Value::Int(count(&a[0])?)));
    native!("nth", |a| nth(&a[0], &a[1], a.get(2).cloned()));
    native!(
        "+nth",
        |a| if seqable(&a[1]) && !matches!(a[1], Value::Nil) {
            nth(&a[1], &a[0], None)
        } else {
            nth(&a[0], &a[1], None)
        }
    );
    native!("first", |a| first(&a[0]));
    native!("second", |a| nth(&a[0], &Value::Int(1), Some(Value::Nil)));
    native!("last", |a| last(&a[0]));
    native!("peek", |a| Ok(match &a[0] {
        Value::Vec(v) => v.last().cloned().unwrap_or(Value::Nil),
        x => first(x)?,
    }));
    native!("pop", |a| Ok(match &a[0] {
        Value::Vec(v) => {
            if v.is_empty() {
                return err("can't pop an empty vector");
            }
            let mut v = v.clone();
            v.pop_back();
            Value::Vec(v)
        }
        x => rest(x)?,
    }));
    native!("rest", |a| rest(&a[0]));
    native!("next", |a| {
        let r = rest(&a[0])?;
        Ok(if count(&r)? == 0 { Value::Nil } else { r })
    });
    native!("nthnext", |a| {
        let mut r = a[0].clone();
        for _ in 0..int(&a[1])? {
            r = rest(&r)?;
        }
        Ok(if matches!(r, Value::Lazy(_)) || count(&r)? > 0 {
            r
        } else {
            Value::Nil
        })
    });
    native!("butlast", |a| {
        let mut v = seq_vec(&a[0])?;
        v.pop();
        Ok(if v.is_empty() {
            Value::Nil
        } else {
            Value::list(v)
        })
    });
    native!("seq", |a| Ok(match &a[0] {
        Value::Lazy(_) => a[0].clone(),
        Value::List(l) if !l.as_slice().is_empty() => a[0].clone(),
        x => {
            let v = seq_vec(x)?;
            if v.is_empty() {
                Value::Nil
            } else {
                Value::list(v)
            }
        }
    }));
    native_mut!("conj", |a| {
        if a.is_empty() {
            return Ok(Value::list(vec![]));
        }
        let mut c = std::mem::replace(&mut a[0], Value::Nil);
        if c.is_nil() && a.len() > 1 {
            c = Value::list(vec![]);
        }
        if let Value::List(l) = &c
            && a.len() > 2
        {
            let mut v = Vec::with_capacity(l.as_slice().len() + a.len() - 1);
            for x in a[1..].iter_mut().rev() {
                v.push(std::mem::replace(x, Value::Nil));
            }
            v.extend_from_slice(l.as_slice());
            return Ok(Value::list(v));
        }
        for x in &mut a[1..] {
            conj_mut(&mut c, std::mem::replace(x, Value::Nil))?;
        }
        Ok(c)
    });
    native!("cons", |a| {
        if let Value::Lazy(l) = &a[1] {
            return Ok(lazy(Lazy::Prefix(vec![a[0].clone()], l.clone())));
        }
        let mut v = vec![a[0].clone()];
        v.extend(seq_vec(&a[1])?);
        Ok(Value::list(v))
    });
    native!("concat", |a| {
        let mut v = Vec::new();
        for c in a {
            if let Value::Lazy(l) = c {
                // Nothing after an infinite seq is ever reached.
                return Ok(lazy(Lazy::Prefix(v, l.clone())));
            }
            v.extend(seq_vec(c)?);
        }
        Ok(seq_out(v))
    });
    native!("vec", |a| Ok(match &a[0] {
        Value::Vec(_) => a[0].clone(),
        x => {
            let mut v = Vector::new();
            for_each_finite(x, |item| {
                v.push_back(item);
                Ok(true)
            })?;
            Value::Vec(v)
        }
    }));
    native!("vector", |a| Ok(Value::vec(a.to_vec())));
    native!("list", |a| Ok(Value::list(a.to_vec())));
    native!("list*", |a| {
        let mut v = a[..a.len() - 1].to_vec();
        v.extend(seq_vec(&a[a.len() - 1])?);
        Ok(Value::list(v))
    });
    native!("hash-map", |a| {
        let mut m = Map::default();
        for kv in a.chunks(2) {
            m.insert(kv[0].clone(), arg(kv, 1));
        }
        Ok(Value::map(m))
    });
    native!("%", |a| {
        let mut m = Map::default();
        for kv in a.chunks(2) {
            m.insert(kv[0].clone(), arg(kv, 1));
        }
        Ok(Value::map(m))
    });
    native!("omap", |a| {
        let mut m = Map::default();
        for kv in a.chunks(2) {
            m.insert(kv[0].clone(), arg(kv, 1));
        }
        Ok(Value::map(m))
    });
    native!("array-map", |a| {
        let mut m = Map::default();
        for kv in a.chunks(2) {
            m.insert(kv[0].clone(), arg(kv, 1));
        }
        Ok(Value::map(m))
    });
    native!("set", |a| {
        let mut s = Set::default();
        for_each_finite(&a[0], |x| {
            s.insert(x);
            Ok(true)
        })?;
        Ok(Value::Set(Rc::new(s)))
    });
    native!("hash-set", |a| Ok(Value::Set(Rc::new(
        a.iter().cloned().collect()
    ))));
    native!("sorted-set", |a| {
        let mut s = Set::new_sorted();
        for x in a {
            set_insert(&mut s, x.clone())?;
        }
        Ok(Value::Set(Rc::new(s)))
    });
    native_mut!("disj", |a| {
        let (head, rest) = a.split_first_mut().unwrap();
        let mut out = std::mem::replace(head, Value::Nil);
        let Value::Set(s) = &mut out else {
            return err("disj takes a set");
        };
        if rest.iter().any(|x| set_find(s, x).is_some()) {
            let ss = Rc::make_mut(s);
            for x in rest {
                if let Some(i) = set_find(ss, x) {
                    ss.shift_remove_index(i);
                }
            }
        }
        Ok(out)
    });
    native_mut!("into", |a| if a.len() < 2 {
        // (into) is [], (into to) is to.
        Ok(a.first().cloned().unwrap_or_else(|| Value::vec(vec![])))
    } else if a.len() == 2 {
        let to = std::mem::replace(&mut a[0], Value::Nil);
        into_mut(to, &a[1])
    } else {
        let mapped = call(&a[1], &[])?; // (into to xform from) is not supported
        let _ = mapped;
        err("into with a transducer is not supported")
    });
    native!("empty", |a| Ok(match &a[0] {
        Value::Vec(_) => Value::vec(vec![]),
        Value::Map(_) => Value::map(Map::default()),
        Value::Set(s) if s.sorted => Value::Set(Rc::new(Set::new_sorted())),
        Value::Set(_) => Value::Set(Rc::new(Set::default())),
        Value::List(_) => Value::list(vec![]),
        _ => Value::Nil,
    }));
    native!("subvec", |a| {
        let Value::Vec(v) = &a[0] else {
            return err("subvec takes a vector");
        };
        let s = int(&a[1])? as usize;
        let e = if a.len() > 2 {
            int(&a[2])? as usize
        } else {
            v.len()
        };
        if s > e || e > v.len() {
            return err("subvec index out of bounds");
        }
        Ok(Value::Vec(v.clone().slice(s..e)))
    });
    native!("map", |a| map_fn(a));
    native!("mapv", |a| mapv_fn(a));
    native!("map-indexed", |a| {
        if let Value::Lazy(l) = &a[1] {
            return Ok(lazy(Lazy::MapIndexed(a[0].clone(), l.clone())));
        }
        let mut out = Vec::new();
        for (i, x) in seq_vec(&a[1])?.into_iter().enumerate() {
            out.push(call(&a[0], &[Value::Int(i as i64), x])?);
        }
        Ok(seq_out(out))
    });
    native!("mapcat", |a| {
        let mut out = Vec::new();
        for x in seq_vec(&map_fn(a)?)? {
            out.extend(seq_vec(&x)?);
        }
        Ok(seq_out(out))
    });
    native!("filter", |a| {
        if let Value::Lazy(l) = &a[1] {
            return Ok(lazy(Lazy::Filter(a[0].clone(), l.clone(), true)));
        }
        let mut out = Vec::new();
        for_each_finite(&a[1], |x| {
            if call(&a[0], std::slice::from_ref(&x))?.truthy() {
                out.push(x);
            }
            Ok(true)
        })?;
        Ok(seq_out(out))
    });
    native!("filterv", |a| {
        let mut out = Vector::new();
        for_each_finite(&a[1], |x| {
            if call(&a[0], std::slice::from_ref(&x))?.truthy() {
                out.push_back(x);
            }
            Ok(true)
        })?;
        Ok(Value::Vec(out))
    });
    native!("remove", |a| {
        if let Value::Lazy(l) = &a[1] {
            return Ok(lazy(Lazy::Filter(a[0].clone(), l.clone(), false)));
        }
        let mut out = Vec::new();
        for_each_finite(&a[1], |x| {
            if !call(&a[0], std::slice::from_ref(&x))?.truthy() {
                out.push(x);
            }
            Ok(true)
        })?;
        Ok(seq_out(out))
    });
    native!("keep", |a| {
        if let Value::Lazy(l) = &a[1] {
            return Ok(lazy(Lazy::Keep(a[0].clone(), l.clone())));
        }
        let mut out = Vec::new();
        for_each_finite(&a[1], |x| {
            let r = call(&a[0], &[x])?;
            if !r.is_nil() {
                out.push(r);
            }
            Ok(true)
        })?;
        Ok(seq_out(out))
    });
    native!("keep-indexed", |a| {
        let mut out = Vec::new();
        for (i, x) in seq_vec(&a[1])?.into_iter().enumerate() {
            let r = call(&a[0], &[Value::Int(i as i64), x])?;
            if !r.is_nil() {
                out.push(r);
            }
        }
        Ok(seq_out(out))
    });
    native_mut!("reduce", |a| {
        if a.len() == 2 {
            let items = seq_vec(&a[1])?;
            if items.is_empty() {
                return call(&a[0], &[]);
            }
            let f = &a[0];
            let mut it = items.into_iter();
            let mut acc = it.next().unwrap();
            for x in it {
                let prev = std::mem::replace(&mut acc, Value::Nil);
                let mut call_args = [prev, x];
                acc = call_mut(f, &mut call_args)?;
                if let Value::Map(m) = &acc
                    && let Some(v) = m.get(&Value::kw("__reduced"))
                {
                    acc = v.clone();
                    break;
                }
            }
            return Ok(acc);
        }
        let mut acc = std::mem::replace(&mut a[1], Value::Nil);
        let f = &a[0];
        for_each_finite(&a[2], |x| {
            let prev = std::mem::replace(&mut acc, Value::Nil);
            let mut call_args = [prev, x];
            acc = call_mut(f, &mut call_args)?;
            if let Value::Map(m) = &acc
                && let Some(v) = m.get(&Value::kw("__reduced"))
            {
                acc = v.clone();
                return Ok(false);
            }
            Ok(true)
        })?;
        Ok(acc)
    });
    native!("reduced", |a| {
        let mut m = Map::default();
        m.insert(Value::kw("__reduced"), a[0].clone());
        Ok(Value::map(m))
    });
    native_mut!("reduce-kv", |a| {
        let mut acc = std::mem::replace(&mut a[1], Value::Nil);
        match &a[2] {
            Value::Map(m) => {
                for (k, v) in m.iter() {
                    let prev = std::mem::replace(&mut acc, Value::Nil);
                    let mut call_args = [prev, k.clone(), v.clone()];
                    acc = call_mut(&a[0], &mut call_args)?;
                }
            }
            Value::Vec(v) => {
                for (i, x) in v.iter().enumerate() {
                    let prev = std::mem::replace(&mut acc, Value::Nil);
                    let mut call_args = [prev, Value::Int(i as i64), x.clone()];
                    acc = call_mut(&a[0], &mut call_args)?;
                }
            }
            Value::Nil => {}
            _ => return err("reduce-kv takes a map or vector"),
        }
        Ok(acc)
    });
    native!("reductions", |a| {
        let (mut acc, items) = if a.len() == 2 {
            let v = seq_vec(&a[1])?;
            if v.is_empty() {
                return Ok(Value::list(vec![call(&a[0], &[])?]));
            }
            (v[0].clone(), v[1..].to_vec())
        } else {
            (a[1].clone(), seq_vec(&a[2])?)
        };
        let mut out = vec![acc.clone()];
        for x in items {
            acc = call(&a[0], &[acc, x])?;
            out.push(acc.clone());
        }
        Ok(Value::list(out))
    });
    native!("some", |a| {
        let mut found = Value::Nil;
        for_each(&a[1], |x| {
            let r = call(&a[0], &[x])?;
            if r.truthy() {
                found = r;
                return Ok(false);
            }
            Ok(true)
        })?;
        Ok(found)
    });
    native!("every?", |a| {
        let mut all = true;
        for_each(&a[1], |x| {
            if !call(&a[0], &[x])?.truthy() {
                all = false;
                return Ok(false);
            }
            Ok(true)
        })?;
        Ok(Value::Bool(all))
    });
    native!("not-any?", |a| {
        let mut any = false;
        for_each(&a[1], |x| {
            if call(&a[0], &[x])?.truthy() {
                any = true;
                return Ok(false);
            }
            Ok(true)
        })?;
        Ok(Value::Bool(!any))
    });
    native!("range", |a| {
        let (s, e, st) = match a.len() {
            0 => return Ok(lazy(Lazy::Range(0, 1))),
            1 => (Value::Int(0), a[0].clone(), Value::Int(1)),
            2 => (a[0].clone(), a[1].clone(), Value::Int(1)),
            _ => (a[0].clone(), a[1].clone(), a[2].clone()),
        };
        let mut out = Vec::new();
        if let (Value::Int(s), Value::Int(e), Value::Int(st)) = (&s, &e, &st) {
            let (s128, e128, st128) = (*s as i128, *e as i128, *st as i128);
            // As many as the loop below makes (a step of 0 makes none).
            let n = match st128 {
                0 => 0,
                _ => ((e128 - s128 + st128 - st128.signum()) / st128).max(0),
            };
            crate::eval::reserve(n.min(usize::MAX as i128) as usize, std::mem::size_of::<Value>())?;
            let mut i = *s;
            while (*st > 0 && i < *e) || (*st < 0 && i > *e) {
                out.push(Value::Int(i));
                i += st;
            }
        } else {
            let (s, e, st) = (flt(&s)?, flt(&e)?, flt(&st)?);
            // As many as the loop below makes: none for a step of 0 or a NaN.
            let n = ((e - s) / st).ceil();
            let n = if n.is_nan() || st == 0.0 { 0.0 } else { n.max(0.0) };
            crate::eval::reserve(n.min(usize::MAX as f64) as usize, std::mem::size_of::<Value>())?;
            let mut i = 0.0;
            loop {
                let x = s + i * st;
                if !((st > 0.0 && x < e) || (st < 0.0 && x > e)) {
                    break;
                }
                out.push(Value::Float(x));
                i += 1.0;
            }
        }
        Ok(seq_out(out))
    });
    native!("repeat", |a| Ok(if a.len() == 1 {
        lazy(Lazy::Repeat(a[0].clone()))
    } else {
        let n = int(&a[0])?.max(0) as usize;
        crate::eval::reserve(n, std::mem::size_of::<Value>())?;
        seq_out(vec![a[1].clone(); n])
    }));
    native!("iterate", |a| Ok(lazy(Lazy::Iterate(
        a[0].clone(),
        a[1].clone()
    ))));
    native!("cycle", |a| {
        let v = seq_vec(&a[0])?;
        Ok(if v.is_empty() {
            Value::list(vec![])
        } else {
            lazy(Lazy::Cycle(v))
        })
    });
    native!("take", |a| Ok(seq_out(take_finite(
        &a[1],
        Some(int(&a[0])?.max(0) as usize)
    )?)));
    native!("drop", |a| {
        let n = int(&a[0])?.max(0) as usize;
        if let Value::Lazy(l) = &a[1] {
            return Ok(lazy(Lazy::Drop(n, l.clone())));
        }
        let v = seq_vec(&a[1])?;
        Ok(seq_out(v.into_iter().skip(n).collect()))
    });
    native!("take-while", |a| {
        let mut out = Vec::new();
        for_each(&a[1], |x| {
            if call(&a[0], std::slice::from_ref(&x))?.truthy() {
                out.push(x);
                Ok(true)
            } else {
                Ok(false)
            }
        })?;
        Ok(seq_out(out))
    });
    native!("drop-while", |a| {
        let v = seq_vec(&a[1])?;
        let mut i = 0;
        while i < v.len() && call(&a[0], &[v[i].clone()])?.truthy() {
            i += 1;
        }
        Ok(seq_out(v[i..].to_vec()))
    });
    native!("take-last", |a| {
        let v = seq_vec(&a[1])?;
        let n = (int(&a[0])?.max(0) as usize).min(v.len());
        Ok(if n == 0 {
            Value::Nil
        } else {
            Value::list(v[v.len() - n..].to_vec())
        })
    });
    native!("drop-last", |a| {
        let (n, c) = if a.len() == 1 {
            (1, &a[0])
        } else {
            (int(&a[0])? as usize, &a[1])
        };
        let v = seq_vec(c)?;
        Ok(seq_out(v[..v.len().saturating_sub(n)].to_vec()))
    });
    native!("reverse", |a| {
        let mut v = seq_vec(&a[0])?;
        v.reverse();
        Ok(seq_out(v))
    });
    native!("sort", |a| {
        let (cmp, c) = if a.len() == 2 {
            (Some(&a[0]), &a[1])
        } else {
            (None, &a[0])
        };
        let mut v = seq_vec(c)?;
        sort_values(&mut v, cmp)?;
        Ok(seq_out(v))
    });
    native!("sort-by", |a| {
        let (kf, cmp, c) = if a.len() == 3 {
            (&a[0], Some(&a[1]), &a[2])
        } else {
            (&a[0], None, &a[1])
        };
        let v = seq_vec(c)?;
        let mut keyed: Vec<Value> = Vec::with_capacity(v.len());
        for x in &v {
            keyed.push(Value::vec(vec![
                call(kf, std::slice::from_ref(x))?,
                x.clone(),
            ]));
        }
        let mut idx: Vec<usize> = (0..v.len()).collect();
        let keys: Vec<Value> = keyed
            .iter()
            .map(|k| get3(k, &Value::Int(0), Value::Nil))
            .collect();
        let mut e = None;
        idx.sort_by(|i, j| {
            let r = match cmp {
                None => compare(&keys[*i], &keys[*j]),
                Some(f) => call(f, &[keys[*i].clone(), keys[*j].clone()]).map(|r| match r {
                    Value::Int(n) => n.cmp(&0),
                    Value::Bool(true) => std::cmp::Ordering::Less,
                    _ => std::cmp::Ordering::Greater,
                }),
            };
            r.unwrap_or_else(|x| {
                e = Some(x);
                std::cmp::Ordering::Equal
            })
        });
        if let Some(x) = e {
            return Err(x);
        }
        Ok(seq_out(idx.into_iter().map(|i| v[i].clone()).collect()))
    });
    native!("distinct", |a| {
        let mut seen = Set::default();
        let mut out = Vec::new();
        for x in seq_vec(&a[0])? {
            if seen.insert(x.clone()) {
                out.push(x);
            }
        }
        Ok(seq_out(out))
    });
    native!("partition", |a| {
        let (n, step, c) = match a.len() {
            2 => (int(&a[0])?, int(&a[0])?, &a[1]),
            _ => (int(&a[0])?, int(&a[1])?, &a[2]),
        };
        if n < 0 {
            // As Clojure's: no partition has a negative count of items.
            return Ok(seq_out(Vec::new()));
        }
        let (n, step) = (n as usize, step.max(1) as usize);
        let v = seq_vec(c)?;
        let mut out = Vec::new();
        let mut i = 0;
        while i + n <= v.len() {
            out.push(Value::list(v[i..i + n].to_vec()));
            i += step;
        }
        Ok(seq_out(out))
    });
    native!("partition-all", |a| {
        let (n, c) = (int(&a[0])? as usize, &a[1]);
        let v = seq_vec(c)?;
        Ok(seq_out(
            v.chunks(n.max(1))
                .map(|ch| Value::list(ch.to_vec()))
                .collect(),
        ))
    });
    native!("interpose", |a| {
        let v = seq_vec(&a[1])?;
        let mut out = Vec::new();
        for (i, x) in v.into_iter().enumerate() {
            if i > 0 {
                out.push(a[0].clone());
            }
            out.push(x);
        }
        Ok(seq_out(out))
    });
    native!("group-by", |a| {
        let mut m = Map::default();
        for x in seq_vec(&a[1])? {
            let k = call(&a[0], std::slice::from_ref(&x))?;
            if !m.contains_key(&k) {
                m.insert(k.clone(), Value::vec(vec![]));
            }
            if let Some(Value::Vec(v)) = m.get_mut(&k) {
                v.push_back(x);
            }
        }
        Ok(Value::map(m))
    });
    native!("partition-by", |a| {
        let mut out = Vec::new();
        let mut run: Vec<Value> = Vec::new();
        let mut key = Value::Nil;
        for x in seq_vec(&a[1])? {
            let k = call(&a[0], std::slice::from_ref(&x))?;
            if !run.is_empty() && k != key {
                out.push(Value::list(std::mem::take(&mut run)));
            }
            key = k;
            run.push(x);
        }
        if !run.is_empty() {
            out.push(Value::list(run));
        }
        Ok(seq_out(out))
    });
    native!("update-vals", |a| match &a[0] {
        Value::Map(m) => {
            let mut out = Map::default();
            for (k, v) in m.iter() {
                out.insert(k.clone(), call(&a[1], std::slice::from_ref(v))?);
            }
            Ok(Value::map(out))
        }
        Value::Nil => Ok(Value::map(Map::default())),
        _ => err("update-vals takes a map"),
    });
    native!("update-keys", |a| match &a[0] {
        Value::Map(m) => {
            let mut out = Map::default();
            for (k, v) in m.iter() {
                out.insert(call(&a[1], std::slice::from_ref(k))?, v.clone());
            }
            Ok(Value::map(out))
        }
        Value::Nil => Ok(Value::map(Map::default())),
        _ => err("update-keys takes a map"),
    });
    native!("memoize", |a| Ok(bound(
        a[0].clone(),
        vec![Value::Atom(Rc::new(RefCell::new(Value::map(Map::default()))))],
        BoundKind::Memo
    )));
    native!("frequencies", |a| {
        let mut m = Map::default();
        for x in seq_vec(&a[0])? {
            let n = match m.get(&x) {
                Some(Value::Int(n)) => *n,
                _ => 0,
            };
            m.insert(x, Value::Int(n + 1));
        }
        Ok(Value::map(m))
    });
    native!("doall", |a| Ok(a[0].clone()));
    native!("dorun", |_a| Ok(Value::Nil));
    native!("run!", |a| {
        for_each_finite(&a[1], |x| {
            call(&a[0], &[x])?;
            Ok(true)
        })?;
        Ok(Value::Nil)
    });
    native!("apply", |a| {
        let mut args = a[1..a.len() - 1].to_vec();
        args.extend(seq_vec(&a[a.len() - 1])?);
        call(&a[0], &args)
    });
    native!("identity", |a| Ok(a[0].clone()));
    native!("constantly", |a| Ok(bound(
        a[0].clone(),
        vec![],
        BoundKind::Constantly
    )));
    native!("partial", |a| Ok(bound(
        a[0].clone(),
        a[1..].to_vec(),
        BoundKind::Partial
    )));
    native!("complement", |a| Ok(bound(
        a[0].clone(),
        vec![],
        BoundKind::Complement
    )));
    native!("fnil", |a| Ok(bound(
        a[0].clone(),
        a[1..].to_vec(),
        BoundKind::Fnil
    )));
    native!("comp", |a| Ok(match a.len() {
        0 => crate::eval::find_var("identity")
            .map(|v| v.value.borrow().clone())
            .unwrap_or(Value::Nil),
        1 => a[0].clone(),
        _ => bound(a[0].clone(), a[1..].to_vec(), BoundKind::Comp),
    }));
    native!("max-key", |a| {
        let mut best = a[1].clone();
        let mut bk = call(&a[0], &[best.clone()])?;
        for x in &a[2..] {
            let k = call(&a[0], std::slice::from_ref(x))?;
            if cmp_num(&k, &bk)?.is_ge() {
                best = x.clone();
                bk = k;
            }
        }
        Ok(best)
    });
    native!("min-key", |a| {
        let mut best = a[1].clone();
        let mut bk = call(&a[0], &[best.clone()])?;
        for x in &a[2..] {
            let k = call(&a[0], std::slice::from_ref(x))?;
            if cmp_num(&k, &bk)?.is_le() {
                best = x.clone();
                bk = k;
            }
        }
        Ok(best)
    });
    native!("destructure-map", |a| Ok(match &a[0] {
        Value::List(l) if !l.as_slice().is_empty() => {
            let mut m = Map::default();
            for kv in l.as_slice().chunks(2) {
                m.insert(kv[0].clone(), arg(kv, 1));
            }
            Value::map(m)
        }
        x => x.clone(),
    }));

    // ----- strings
    native!("str", |a| {
        let mut s = String::new();
        for x in a {
            print(x, false, &mut s);
        }
        Ok(Value::str(&s))
    });
    native!("pr-str", |a| {
        let parts: Vec<String> = a.iter().map(pr_str).collect();
        Ok(Value::str(&parts.join(" ")))
    });
    native!("format", |a| match &a[0] {
        Value::Str(f) => format_str(f, &a[1..]),
        _ => err("format takes a string"),
    });
    native!("subs", |a| {
        let Value::Str(s) = &a[0] else {
            return err("subs takes a string");
        };
        // Byte offsets of the two characters: no copy of the whole string,
        // which made a text area's per-row subs cost the size of the text.
        let (st, e) = (int(&a[1])?, if a.len() > 2 { Some(int(&a[2])?) } else { None });
        let range = || -> Option<(usize, usize)> {
            let bs = char_byte(s, usize::try_from(st).ok()?)?;
            let be = match e {
                Some(e) => bs + char_byte(&s[bs..], usize::try_from(e).ok()?.checked_sub(st as usize)?)?,
                None => s.len(),
            };
            Some((bs, be))
        };
        match range() {
            Some((bs, be)) => Ok(Value::str(&s[bs..be])),
            None => err("subs index out of range"),
        }
    });
    native!("name", |a| Ok(match &a[0] {
        Value::Str(s) | Value::Kw(s) | Value::Sym(s) =>
            Value::Str(Rc::from(s.rsplit('/').next().unwrap_or(s))),
        x => Value::str(&to_str(x)),
    }));
    native!("keyword", |a| Ok(match &a[0] {
        Value::Str(s) | Value::Sym(s) => Value::Kw(s.clone()),
        Value::Kw(_) => a[0].clone(),
        _ => Value::Nil,
    }));
    native!("symbol", |a| Ok(match &a[0] {
        Value::Str(s) | Value::Kw(s) => Value::Sym(s.clone()),
        Value::Sym(_) => a[0].clone(),
        x => Value::sym(&to_str(x)),
    }));
    native!("clojure.string/join", |a| {
        let (sep, c) = if a.len() == 2 {
            (to_str(&a[0]), &a[1])
        } else {
            (String::new(), &a[0])
        };
        let parts: Vec<String> = seq_vec(c)?.iter().map(to_str).collect();
        Ok(Value::str(&parts.join(&sep)))
    });
    native!("join", |a| {
        let (sep, c) = if a.len() == 2 {
            (to_str(&a[0]), &a[1])
        } else {
            (String::new(), &a[0])
        };
        let parts: Vec<String> = seq_vec(c)?.iter().map(to_str).collect();
        Ok(Value::str(&parts.join(&sep)))
    });
    native!("clojure.string/split", |a| {
        let Value::Str(s) = &a[0] else {
            return err("split takes a string");
        };
        let re = regex_of(&a[1])?;
        let n = if a.len() > 2 { int(&a[2])? } else { -1 };
        Ok(Value::vec(go_split(&re, s, n)))
    });
    // ys.std/split: (split s) is the characters; the pattern may be a string
    // (read as a regex, as upstream does) and may come first.
    native!("split", |a| {
        let (sv, rv) = if matches!(a.first(), Some(Value::Regex(_))) {
            (arg(a, 1), arg(a, 0))
        } else {
            (arg(a, 0), arg(a, 1))
        };
        let st = to_str(&sv);
        if a.len() == 1 {
            return Ok(Value::vec(
                st.chars().map(|c| Value::str(&c.to_string())).collect(),
            ));
        }
        let re = regex_of(&rv)?;
        Ok(Value::vec(go_split(&re, &st, -1)))
    });
    native!("clojure.string/split-lines", |a| {
        let Value::Str(s) = &a[0] else {
            return err("split-lines takes a string");
        };
        Ok(Value::vec(split_lines(s)))
    });
    // ys.std/lines: split-lines without a trailing empty line.
    native!("lines", |a| {
        let Value::Str(s) = &a[0] else {
            return err("lines takes a string");
        };
        let mut v = split_lines(s);
        if matches!(v.last(), Some(Value::Str(x)) if x.is_empty()) {
            v.pop();
        }
        Ok(Value::vec(v))
    });
    native!("words", |a| {
        // Go's \s+: ASCII white space only.
        thread_local! {
            static WS: Rc<regex::Regex> = Rc::new(regex::Regex::new("[\\t\\n\\f\\r ]+").unwrap());
        }
        let Value::Str(s) = &a[0] else {
            return err("words takes a string");
        };
        Ok(Value::vec(WS.with(|re| go_split(re, s, -1))))
    });
    native!("clojure.string/trim", |a| Ok(Value::str(
        to_str(&a[0]).trim()
    )));
    native!("trim", |a| Ok(Value::str(to_str(&a[0]).trim())));
    native!("clojure.string/triml", |a| Ok(Value::str(
        to_str(&a[0]).trim_start()
    )));
    native!("clojure.string/trimr", |a| Ok(Value::str(
        to_str(&a[0]).trim_end()
    )));
    native!("clojure.string/lower-case", |a| Ok(Value::str(
        &to_str(&a[0]).to_lowercase()
    )));
    native!("clojure.string/upper-case", |a| Ok(Value::str(
        &to_str(&a[0]).to_uppercase()
    )));
    native!("clojure.string/capitalize", |a| {
        let s = to_str(&a[0]);
        let mut c = s.chars();
        Ok(Value::str(&match c.next() {
            Some(f) => f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase(),
            None => String::new(),
        }))
    });
    native!("clojure.string/starts-with?", |a| Ok(Value::Bool(
        to_str(&a[0]).starts_with(&to_str(&a[1]))
    )));
    native!("clojure.string/ends-with?", |a| Ok(Value::Bool(
        to_str(&a[0]).ends_with(&to_str(&a[1]))
    )));
    native!("clojure.string/includes?", |a| Ok(Value::Bool(
        to_str(&a[0]).contains(&to_str(&a[1]))
    )));
    native!("clojure.string/blank?", |a| Ok(Value::Bool(
        to_str(&a[0]).trim().is_empty()
    )));
    // Indexes count characters (Glojure counts bytes here but characters
    // in count and nth; the two agree on ASCII).
    native!("clojure.string/index-of", |a| {
        let (s, x) = (to_str(&a[0]), to_str(&a[1]));
        let from = if a.len() > 2 {
            int(&a[2])?.max(0) as usize
        } else {
            0
        };
        let Some(start) = char_byte(&s, from) else {
            return Ok(Value::Nil);
        };
        Ok(s[start..]
            .find(&x)
            .map(|i| Value::Int((from + s[start..start + i].chars().count()) as i64))
            .unwrap_or(Value::Nil))
    });
    // With `from`, the last match that starts at or before character `from`.
    native!("clojure.string/last-index-of", |a| {
        let (s, x) = (to_str(&a[0]), to_str(&a[1]));
        let from = if a.len() > 2 { Some(int(&a[2])?) } else { None };
        let end = match from {
            Some(f) if f < 0 => return Ok(Value::Nil),
            Some(f) => s.char_indices().nth(f as usize + x.chars().count()).map_or(s.len(), |(b, _)| b),
            None => s.len(),
        };
        Ok(s[..end].rfind(&*x).map(|i| Value::Int(s[..i].chars().count() as i64)).unwrap_or(Value::Nil))
    });
    native!("char", |a| match &a[0] {
        Value::Str(c) if c.chars().count() == 1 => Ok(a[0].clone()),
        x => {
            let n = int(x)?;
            match u32::try_from(n).ok().and_then(char::from_u32) {
                Some(c) => Ok(Value::str(&c.to_string())),
                None => err(format!("not a character code: {n}")),
            }
        }
    });
    native!("clojure.string/replace", |a| string_replace(a, usize::MAX));
    native!("clojure.string/replace-first", |a| string_replace(a, 1));
    native!("re-pattern", |a| Ok(Value::Regex(regex_of(&a[0])?)));
    native!("re-find", |a| {
        let re = regex_of(&a[0])?;
        let s = to_str(&a[1]);
        Ok(re.captures(&s).map(|c| re_groups(&c)).unwrap_or(Value::Nil))
    });
    native!("re-matches", |a| {
        let re = regex_of(&a[0])?;
        let s = to_str(&a[1]);
        let full = regex_of(&Value::str(&format!("^(?:{})$", re.as_str())))?;
        Ok(full
            .captures(&s)
            .map(|c| re_groups(&c))
            .unwrap_or(Value::Nil))
    });
    native!("re-seq", |a| {
        let re = regex_of(&a[0])?;
        let s = to_str(&a[1]);
        let v: Vec<Value> = re.captures_iter(&s).map(|c| re_groups(&c)).collect();
        Ok(if v.is_empty() {
            Value::Nil
        } else {
            Value::list(v)
        })
    });

    // ----- state, errors, vars
    native!("atom", |a| Ok(Value::Atom(Rc::new(RefCell::new(
        a[0].clone()
    )))));
    native!("deref", |a| Ok(match &a[0] {
        Value::Atom(x) => x.borrow().clone(),
        Value::Var(v) => v.value.borrow().clone(),
        _ => return err("deref takes an atom"),
    }));
    native!("reset!", |a| {
        let Value::Atom(x) = &a[0] else {
            return err("reset! takes an atom");
        };
        *x.borrow_mut() = a[1].clone();
        Ok(a[1].clone())
    });
    native!("swap!", |a| {
        let Value::Atom(x) = &a[0] else {
            return err("swap! takes an atom");
        };
        let cur = x.borrow().clone();
        let mut args = vec![cur];
        args.extend_from_slice(&a[2..]);
        let nv = call(&a[1], &args)?;
        *x.borrow_mut() = nv.clone();
        Ok(nv)
    });
    native!("alter-var-root", |a| {
        let Value::Var(v) = &a[0] else {
            return err("alter-var-root takes a var");
        };
        let cur = v.value.borrow().clone();
        let nv = call(&a[1], &[cur])?;
        *v.value.borrow_mut() = nv.clone();
        Ok(nv)
    });
    native!("ex-info", |a| Ok(ex_info(&to_str(&a[0]), arg(a, 1))));
    native!("ex-message", |a| Ok(Value::str(&ex_message(&a[0]))));
    native!("ex-data", |a| Ok(match &a[0] {
        Value::Map(m) => m
            .get(&Value::kw("__ex-data"))
            .cloned()
            .unwrap_or(Value::Nil),
        _ => Value::Nil,
    }));
    native!("die", |a| {
        let mut s = String::new();
        for x in a {
            print(x, false, &mut s);
        }
        err(s)
    });
    native!("hash", |a| {
        use std::hash::{Hash, Hasher};
        let mut h = crate::value::FxHasher::default();
        a[0].hash(&mut h);
        Ok(Value::Int((h.finish() & 0xffff_ffff) as i64))
    });
    native!("type", |a| Ok(Value::str(a[0].type_name())));
    native!("resolve", |a| Ok(match &a[0] {
        Value::Sym(s) => find_var(s).map(Value::Var).unwrap_or(Value::Nil),
        _ => Value::Nil,
    }));
    native!("ns-resolve", |a| Ok(match &a[1] {
        Value::Sym(s) => find_var(s).map(Value::Var).unwrap_or(Value::Nil),
        _ => Value::Nil,
    }));
    native!("intern", |a| {
        let ns = to_str(&a[0]);
        let name = to_str(&a[1]);
        let full = if ns == "main" || ns == "user" {
            name
        } else {
            format!("{ns}/{name}")
        };
        let v = crate::eval::var(&full);
        if a.len() > 2 {
            *v.value.borrow_mut() = a[2].clone();
            v.bound.set(true);
        }
        Ok(Value::Var(v))
    });
    native!("find-ns", |a| Ok(
        if crate::eval::env()
            .namespaces
            .borrow()
            .contains(&to_str(&a[0]))
        {
            a[0].clone()
        } else {
            Value::Nil
        }
    ));
    native!("create-ns", |a| {
        crate::eval::env()
            .namespaces
            .borrow_mut()
            .push(to_str(&a[0]));
        Ok(a[0].clone())
    });
    native!("alias", |a| {
        crate::eval::env()
            .aliases
            .borrow_mut()
            .insert(to_str(&a[0]), to_str(&a[1]));
        Ok(Value::Nil)
    });
    native!("call", |a| {
        let f = match &a[0] {
            Value::Str(s) | Value::Sym(s) => match find_var(s) {
                Some(v) => Value::Var(v),
                None => return err(format!("Can't call({s})")),
            },
            x => x.clone(),
        };
        call(&f, &a[1..])
    });
    native!("out", |a| {
        let mut s = String::new();
        for x in a {
            print(x, false, &mut s);
        }
        crate::log(&s);
        Ok(Value::Nil)
    });
    native!("say", |a| {
        let mut s = String::new();
        for x in a {
            print(x, false, &mut s);
        }
        crate::log(&s);
        Ok(Value::Nil)
    });
    native!("println", |a| {
        let parts: Vec<String> = a.iter().map(to_str).collect();
        crate::log(&parts.join(" "));
        Ok(Value::Nil)
    });
    native!("to-num", |a| to_num(&a[0]));
    native!("to-str", |a| Ok(Value::str(&to_str(&a[0]))));
    native!("to-vec", |a| Ok(Value::vec(seq_vec(&a[0])?)));
    native!("sum", |a| {
        let mut acc = Value::Int(0);
        for x in seq_vec(&a[0])? {
            if !x.is_nil() {
                acc = arith(Op::Add, &acc, &x)?;
            }
        }
        Ok(acc)
    });
    // Eager: every node, depth first, parents before children.
    native!("tree-seq", |a| {
        fn walk(branch: &Value, children: &Value, node: Value, out: &mut Vec<Value>) -> R<()> {
            out.push(node.clone());
            if call(branch, std::slice::from_ref(&node))?.truthy() {
                let kids = call(children, &[node])?;
                for k in seq_vec(&kids)? {
                    walk(branch, children, k, out)?;
                }
            }
            Ok(())
        }
        let mut out = Vec::new();
        walk(&a[0], &a[1], a[2].clone(), &mut out)?;
        Ok(Value::list(out))
    });
    native!("find", |a| Ok(match &a[0] {
        Value::Map(m) => m
            .get(&a[1])
            .map(|v| Value::vec(vec![a[1].clone(), v.clone()]))
            .unwrap_or(Value::Nil),
        _ => Value::Nil,
    }));
    // Code as data, and data as code (design decision D3: the compiler ships
    // in the runtime, so eval works everywhere).
    native!("read-string", |a| {
        let s = to_str(&a[0]);
        match crate::reader::read_all(&s) {
            Ok(forms) => Ok(forms.into_iter().next().unwrap_or(Value::Nil)),
            Err(e) => err(format!("read-string: {e}")),
        }
    });
    native!("eval", |a| eval_forms(std::slice::from_ref(&a[0])));
    // ys::json: the engine hands inputs and states over as JSON text.
    native!("ys.v0.json/load", |a| {
        // Games load any text with it (an http answer's text, a file). The
        // http fuzz case in crates/fuzz-cases runs every answer through it.
        #[allow(clippy::disallowed_methods)]
        match serde_json::from_str::<serde_json::Value>(&to_str(&a[0])) {
            Ok(j) => Ok(crate::value::from_json(&j)),
            Err(e) => err(format!("json/load: {e}")),
        }
    });
    native!("ys.v0.json/dump", |a| Ok(Value::str(
        &crate::value::to_json(&a[0]).to_string()
    )));
    native!("load-string", |a| {
        let s = to_str(&a[0]);
        match crate::reader::read_all(&s) {
            Ok(forms) => eval_forms(&forms),
            Err(e) => err(format!("load-string: {e}")),
        }
    });
    native!("flatten", |a| {
        fn walk(v: &Value, out: &mut Vec<Value>) -> R<()> {
            for x in seq_vec(v)? {
                if sequential(&x) {
                    walk(&x, out)?;
                } else {
                    out.push(x);
                }
            }
            Ok(())
        }
        let mut out = Vec::new();
        if sequential(&a[0]) {
            walk(&a[0], &mut out)?;
        }
        Ok(Value::list(out))
    });
    native!("blank?", |a| Ok(Value::Bool(match &a[0] {
        Value::Nil => true,
        x => to_str(x).trim().is_empty(),
    })));
    // ys.std/replace: on a string, replace every match (of a string or a
    // regex) with the replacement or with ""; otherwise clojure.core's
    // (replace smap coll).
    native!("replace", |a| match &a[0] {
        Value::Str(s) if a.len() >= 2 => {
            let rep = if a.len() > 2 {
                to_str(&a[2])
            } else {
                String::new()
            };
            Ok(Value::str(&match &a[1] {
                Value::Regex(re) => re.replace_all(s, rep.as_str()).into_owned(),
                x => s.replace(&to_str(x), &rep),
            }))
        }
        smap if a.len() == 2 => {
            let sub = |x: Value| get3(smap, &x, x.clone());
            Ok(match &a[1] {
                Value::Vec(v) => Value::Vec(v.iter().cloned().map(sub).collect()),
                other => Value::list(seq_vec(other)?.into_iter().map(sub).collect()),
            })
        }
        _ => err("replace: wrong arguments"),
    });
    // ys.dwim/+map: map with the function and the collection either way round.
    native!("+map", |a| {
        let (f, c) = if matches!(a[0], Value::Fn(_)) {
            (&a[0], &a[1])
        } else {
            (&a[1], &a[0])
        };
        let mut out = Vec::new();
        for x in seq_vec(c)? {
            out.push(call(f, &[x])?);
        }
        Ok(Value::list(out))
    });
    // System/... interop is not part of the subset: the prelude's
    // engine-no-exit table points at these names and they stay unbound.
    def("*ns*", Value::sym("main"));
    def("clojure.math/PI", Value::Float(std::f64::consts::PI));
    def("clojure.math/E", Value::Float(std::f64::consts::E));
    let _ = fmt_float;
    let _ = List::new;
    crate::eval::env().installing.set(false);
}

/// Compile and run forms in the current runtime; the last one's value.
fn eval_forms(forms: &[Value]) -> R<Value> {
    let mut c = crate::eval::Compiler::new();
    let mut last = Value::Nil;
    for f in forms {
        last = match c.eval_top(f) {
            Ok(r) => r?,
            Err(e) => return err(format!("eval: {e}")),
        };
    }
    Ok(last)
}

fn to_num(v: &Value) -> R<Value> {
    Ok(match v {
        Value::Int(_) | Value::Float(_) => v.clone(),
        Value::Str(s) => {
            if let Ok(i) = s.parse::<i64>() {
                Value::Int(i)
            } else if let Ok(f) = s.parse::<f64>() {
                Value::Float(f)
            } else {
                Value::Nil
            }
        }
        Value::Nil => return err("Can't convert a nil value to a number"),
        Value::Bool(b) => Value::Int(*b as i64),
        Value::Vec(_) | Value::List(_) | Value::Map(_) | Value::Set(_) => Value::Int(count(v)?),
        other => {
            return err(format!(
                "Can't convert a value of type '{}' to a number",
                other.type_name()
            ));
        }
    })
}

pub fn nth(c: &Value, i: &Value, d: Option<Value>) -> R<Value> {
    let i = int(i)?;
    let oob = |d: Option<Value>| match d {
        Some(x) => Ok(x),
        None => err(format!("index {i} out of bounds")),
    };
    if i < 0 {
        return oob(d);
    }
    let i = i as usize;
    match c {
        Value::Vec(v) => v.get(i).cloned().map_or_else(|| oob(d), Ok),
        Value::List(l) => l.as_slice().get(i).cloned().map_or_else(|| oob(d), Ok),
        Value::Nil => Ok(d.unwrap_or(Value::Nil)),
        Value::Lazy(lz) => {
            let mut it = LazyIter::new(lz);
            for _ in 0..i {
                it.next_item()?;
            }
            it.next_item()
        }
        Value::Str(s) => s
            .chars()
            .nth(i)
            .map(|c| Value::str(&c.to_string()))
            .map_or_else(|| oob(d), Ok),
        other => {
            let v = seq_vec(other)?;
            v.get(i).cloned().map_or_else(|| oob(d), Ok)
        }
    }
}

fn first(c: &Value) -> R<Value> {
    match c {
        Value::Vec(v) => Ok(v.front().cloned().unwrap_or(Value::Nil)),
        Value::List(l) => Ok(l.as_slice().first().cloned().unwrap_or(Value::Nil)),
        Value::Nil => Ok(Value::Nil),
        Value::Lazy(_) => nth(c, &Value::Int(0), None),
        Value::Map(m) => Ok(m
            .iter()
            .next()
            .map(|(k, v)| Value::vec(vec![k.clone(), v.clone()]))
            .unwrap_or(Value::Nil)),
        other => Ok(seq_vec(other)?.into_iter().next().unwrap_or(Value::Nil)),
    }
}

fn last(c: &Value) -> R<Value> {
    match c {
        Value::Vec(v) => Ok(v.last().cloned().unwrap_or(Value::Nil)),
        other => Ok(seq_vec(other)?.pop().unwrap_or(Value::Nil)),
    }
}

fn rest(c: &Value) -> R<Value> {
    Ok(match c {
        Value::List(l) => {
            if l.as_slice().is_empty() {
                Value::list(vec![])
            } else {
                Value::List(List {
                    items: l.items.clone(),
                    start: l.start + 1,
                })
            }
        }
        Value::Lazy(lz) => match &**lz {
            Lazy::Range(s, st) => lazy(Lazy::Range(s + st, *st)),
            Lazy::Repeat(_) => c.clone(),
            Lazy::Drop(n, l) => lazy(Lazy::Drop(n + 1, l.clone())),
            _ => lazy(Lazy::Drop(1, lz.clone())),
        },
        other => {
            let v = seq_vec(other)?;
            if v.is_empty() {
                Value::list(vec![])
            } else {
                Value::List(List {
                    items: Rc::new(v),
                    start: 1,
                })
            }
        }
    })
}

#[allow(dead_code)]
fn unused(_: Flow) {}
