//! Built-in functions: the parts of clojure.core, clojure.string,
//! clojure.math and ys.std that YS games and the prelude use.

use crate::eval::{
    BoundKind, Function, R, call, call_mut, def, def_native, def_native_mut, err, ex_info,
    find_var,
};
use crate::nested::{assoc_in, get_in, update_in};
use crate::value::{Lazy, List, Map, Set, Value, Vector, fmt_float, pr_str, print};
use std::cell::RefCell;
use std::rc::Rc;

pub(crate) mod collections;
mod m4;
mod numbers;
mod predicates;
mod re;
mod state;
mod strings;
mod v3;

use m4::{m4_compose_native, m4_mul_native};
pub use re::{Re, compile_regex};
use re::{drop_trailing_empty, go_split, re_groups, regex_of, split_lines, string_replace};

// ---------------------------------------------------------------- helpers

fn arg(a: &[Value], i: usize) -> Value {
    a.get(i).cloned().unwrap_or(Value::Nil)
}

pub(crate) fn int(v: &Value) -> R<i64> {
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

/// `c.k` (see `collections::get_plus`).
pub(crate) fn get_dot(c: &Value, k: &Value) -> R<Value> {
    collections::get_plus(c, k)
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
        Value::Str(s) => {
            // A value and a counted text for each character: 48 bytes and up.
            if s.len() > 1 << 20 {
                crate::eval::reserve(s.chars().count(), 2 * std::mem::size_of::<Value>())?;
            }
            s.chars().map(|c| Value::str(&c.to_string())).collect()
        }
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
            Value::Int(i) if *i >= 0 && s.is_ascii() => usize::try_from(*i).ok()
                .and_then(|i| s.get(i..i.checked_add(1)?))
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

pub(crate) fn contains(m: &Value, k: &Value) -> bool {
    match m {
        Value::Map(mm) => mm.contains_key(k),
        Value::Set(s) => set_find(s, k).is_some(),
        Value::Vec(v) => matches!(k, Value::Int(i) if *i >= 0 && (*i as usize) < v.len()),
        Value::Str(s) => matches!(k, Value::Int(i) if *i >= 0 && (*i as usize) < s.chars().count()),
        _ => false,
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
            // None for the smallest number by -1, whose answer only a double holds.
            if x.checked_rem(*y) == Some(0) {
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

/// None when one is a NaN: no comparison with it holds.
fn cmp_num(a: &Value, b: &Value) -> R<Option<std::cmp::Ordering>> {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => Ok(Some(x.cmp(y))),
        _ => Ok(flt(a)?.partial_cmp(&flt(b)?)),
    }
}

/// The divisor of `quot`, `rem` and `mod` when one of the two is a float: an error when it is 0.
fn divisor(b: &Value) -> R<f64> {
    let d = flt(b)?;
    if d == 0.0 { err("divide by zero") } else { Ok(d) }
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
        (Value::Int(_) | Value::Float(_), Value::Int(_) | Value::Float(_)) => {
            // As in Clojure, a NaN is neither before nor after a number.
            cmp_num(a, b)?.unwrap_or(Equal)
        }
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
        if !cmp_num(&w[0], &w[1])?.is_some_and(ok) {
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
            let m = x.wrapping_rem(*y);
            Ok(Value::Int(if m != 0 && ((m < 0) != (*y < 0)) {
                m + y
            } else {
                m
            }))
        }
        _ => {
            let (x, y) = (flt(a)?, divisor(b)?);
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

/// The places 0..n in sorted order, equal ones as they were. `cmp` gets the later place first, and only
/// its `Less` counts. A merge sort of our own: the standard library's may panic when the answers don't
/// make an order, as with a NaN among the items or a game's odd comparator.
fn sorted_places(n: usize, mut cmp: impl FnMut(usize, usize) -> R<std::cmp::Ordering>) -> R<Vec<usize>> {
    let mut from: Vec<usize> = (0..n).collect();
    let mut to = Vec::with_capacity(n);
    let mut width = 1;
    while width < n {
        for run in from.chunks(2 * width) {
            let (mut a, mut b) = run.split_at(width.min(run.len()));
            // Two runs in order already stay as they are.
            if let (Some(x), Some(y)) = (a.last(), b.first())
                && cmp(*y, *x)?.is_lt()
            {
                while let ([x, more_a @ ..], [y, more_b @ ..]) = (a, b) {
                    if cmp(*y, *x)?.is_lt() {
                        to.push(*y);
                        b = more_b;
                    } else {
                        to.push(*x);
                        a = more_a;
                    }
                }
            }
            to.extend_from_slice(a);
            to.extend_from_slice(b);
        }
        std::mem::swap(&mut from, &mut to);
        to.clear();
        width *= 2;
    }
    Ok(from)
}

fn sort_values(v: &[Value], cmp: Option<&Value>) -> R<Vec<Value>> {
    let places = sorted_places(v.len(), |i, j| {
        let (a, b) = (&v[i], &v[j]);
        let Some(f) = cmp else { return compare(a, b) };
        Ok(match call(f, &[a.clone(), b.clone()])? {
            Value::Int(i) => i.cmp(&0),
            Value::Bool(true) => std::cmp::Ordering::Less,
            Value::Bool(false) => std::cmp::Ordering::Equal,
            other => flt(&other)?.partial_cmp(&0.0).unwrap_or(std::cmp::Ordering::Equal),
        })
    })?;
    Ok(places.into_iter().map(|i| v[i].clone()).collect())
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
        "gay.kernel/of" | "gay.v3/len" | "gay.v3/neg" | "gay.v3/norm" | "val" | "vals" | "var?" | "vec" | "vector?" | "words" | "ys.v0.json/dump" |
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
        "zipmap" | "gay.m4/mul" | "gay.m4/apply" | "gay.m4/apply-dir" | "gay.v3/add" | "gay.v3/sub" |
        "gay.v3/scale" | "gay.v3/mul" | "gay.v3/dot" | "gay.v3/dist" | "gay.v3/cross" => 2,
        "assoc-in" | "gay.m4/compose" | "gay.v3/lerp" | "clojure.string/replace" | "clojure.string/replace-first" | "reduce-kv" | "tree-seq" | "update" | "update-in" => 3,
        _ => 0,
    }
}

macro_rules! native {
    ($name:expr, |$a:ident| $body:expr) => {{
        fn f($a: &[Value]) -> R<Value> {
            $body
        }
        def_native($name, f);
    }};
}

macro_rules! native_mut {
    ($name:expr, |$a:ident| $body:expr) => {{
        fn f($a: &mut [Value]) -> R<Value> {
            $body
        }
        def_native_mut($name, f);
    }};
}

use {native, native_mut};

pub fn install() {
    crate::eval::env().installing.set(true);
    crate::eval::env()
        .namespaces
        .borrow_mut()
        .extend(["main".to_string(), "clojure.core".to_string()]);
    numbers::install();
    predicates::install();
    collections::install();
    strings::install();
    state::install();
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
    if matches!(c, Value::Nil) {
        return Ok(d.unwrap_or(Value::Nil));
    }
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

