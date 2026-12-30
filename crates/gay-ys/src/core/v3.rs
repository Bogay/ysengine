//! 3D vectors: the natives behind the prelude's `v3-*`, `m4-apply` and
//! `m4-apply-dir` (crates/gay-core/prelude/68-3d.ys).
//!
//! As with `m4-mul` (m4.rs), they do the same arithmetic in the same order as
//! the YS definitions the prelude's tests keep, so the results are the same to
//! the bit: whole numbers stay integers, and a nil or missing number is an error.

use super::m4::M4n;
use super::{collections::get_plus, divide, get3};
use crate::eval::R;
use crate::value::Value;

type V3 = [M4n; 3];

/// `v.i` as a number.
#[inline]
fn item(v: &Value, i: usize) -> R<M4n> {
    match v {
        Value::Vec(xs) => M4n::of(xs.get(i)),
        other => M4n::of(Some(&get_plus(other, &Value::Int(i as i64))?)),
    }
}

/// `get(m i)` as a number.
#[inline]
fn cell(m: &Value, i: usize) -> R<M4n> {
    match m {
        Value::Vec(xs) => M4n::of(xs.get(i)),
        other => M4n::of(Some(&get3(other, &Value::Int(i as i64), Value::Nil))),
    }
}

#[inline]
fn v3(v: &Value) -> R<V3> {
    Ok([item(v, 0)?, item(v, 1)?, item(v, 2)?])
}

fn value(v: V3) -> Value {
    Value::vec(v.iter().map(|x| x.value()).collect())
}

/// Two vectors axis by axis.
#[inline]
fn zip(a: V3, b: V3, f: impl Fn(M4n, M4n) -> R<M4n>) -> R<V3> {
    Ok([f(a[0], b[0])?, f(a[1], b[1])?, f(a[2], b[2])?])
}

#[inline]
fn sub(a: V3, b: V3) -> R<V3> {
    zip(a, b, M4n::sub)
}

#[inline]
fn scale(a: V3, k: M4n) -> R<V3> {
    zip(a, [k; 3], M4n::mul)
}

/// `a + b + ...` as YS adds a chain up: from its first item, not from 0, so that a sum of
/// -0.0 alone stays one.
#[inline]
fn sum<const N: usize>(first: M4n, rest: [M4n; N]) -> R<M4n> {
    rest.into_iter().try_fold(first, M4n::add)
}

#[inline]
fn dot(a: V3, b: V3) -> R<M4n> {
    let [x, y, z] = zip(a, b, M4n::mul)?;
    sum(x, [y, z])
}

#[inline]
fn len(a: V3) -> R<f64> {
    Ok(dot(a, a)?.f().sqrt())
}

pub(super) fn add_native(a: &[Value]) -> R<Value> {
    Ok(value(zip(v3(&a[0])?, v3(&a[1])?, M4n::add)?))
}

pub(super) fn sub_native(a: &[Value]) -> R<Value> {
    Ok(value(sub(v3(&a[0])?, v3(&a[1])?)?))
}

pub(super) fn scale_native(a: &[Value]) -> R<Value> {
    Ok(value(scale(v3(&a[0])?, M4n::of(Some(&a[1]))?)?))
}

pub(super) fn mul_native(a: &[Value]) -> R<Value> {
    Ok(value(zip(v3(&a[0])?, v3(&a[1])?, M4n::mul)?))
}

pub(super) fn neg_native(a: &[Value]) -> R<Value> {
    Ok(value(sub([M4n::I(0); 3], v3(&a[0])?)?))
}

pub(super) fn dot_native(a: &[Value]) -> R<Value> {
    Ok(dot(v3(&a[0])?, v3(&a[1])?)?.value())
}

pub(super) fn len_native(a: &[Value]) -> R<Value> {
    Ok(Value::Float(len(v3(&a[0])?)?))
}

pub(super) fn dist_native(a: &[Value]) -> R<Value> {
    Ok(Value::Float(len(sub(v3(&a[1])?, v3(&a[0])?)?)?))
}

pub(super) fn lerp_native(a: &[Value]) -> R<Value> {
    let (from, to) = (v3(&a[0])?, v3(&a[1])?);
    let way = scale(sub(to, from)?, M4n::of(Some(&a[2]))?)?;
    Ok(value(zip(from, way, M4n::add)?))
}

pub(super) fn cross_native(a: &[Value]) -> R<Value> {
    let ([a0, a1, a2], [b0, b1, b2]) = (v3(&a[0])?, v3(&a[1])?);
    Ok(value([
        a1.mul(b2)?.sub(a2.mul(b1)?)?,
        a2.mul(b0)?.sub(a0.mul(b2)?)?,
        a0.mul(b1)?.sub(a1.mul(b0)?)?,
    ]))
}

pub(super) fn norm_native(a: &[Value]) -> R<Value> {
    let v = v3(&a[0])?;
    let l = len(v)?;
    Ok(value(if l == 0.0 {
        [M4n::I(0); 3]
    } else {
        scale(v, M4n::F(1.0 / l))?
    }))
}

/// m times (p, last), as m4-apply4.
fn apply4(m: &Value, p: V3, last: i64) -> R<[M4n; 4]> {
    let mut out = [M4n::I(0); 4];
    for (r, x) in out.iter_mut().enumerate() {
        let first = cell(m, r)?.mul(p[0])?;
        let rest = [
            cell(m, 4 + r)?.mul(p[1])?,
            cell(m, 8 + r)?.mul(p[2])?,
            cell(m, 12 + r)?.mul(M4n::I(last))?,
        ];
        *x = sum(first, rest)?;
    }
    Ok(out)
}

pub(super) fn apply_native(a: &[Value]) -> R<Value> {
    let [x, y, z, w] = apply4(&a[0], v3(&a[1])?, 1)?;
    let w = if w.f() == 0.0 { Value::Int(1) } else { w.value() };
    let over = |v: M4n| divide(&v.value(), &w);
    Ok(Value::vec(vec![over(x)?, over(y)?, over(z)?]))
}

pub(super) fn apply_dir_native(a: &[Value]) -> R<Value> {
    let [x, y, z, _] = apply4(&a[0], v3(&a[1])?, 0)?;
    Ok(value([x, y, z]))
}
