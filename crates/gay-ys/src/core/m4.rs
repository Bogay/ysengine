//! 4x4 matrices: the natives behind the prelude's `m4-mul` and `m4-compose`.

use super::{Op, divide, flt, seq_vec};
use crate::eval::{R, err};
use crate::value::Value;

// The prelude's m4-mul and m4-compose (crates/gay-core/prelude/68-3d.ys) call these
// (#550): posing a model part by part with them in YS
// cost about 100 µs a part. They do the same arithmetic in the same order
// as the YS definitions, so the results are the same to the bit: a cell of
// whole numbers stays an integer, and a nil or a missing element is an
// error, as it is in YS.

/// A matrix element: a whole number or a double, as `arith` keeps them.
#[derive(Clone, Copy)]
pub(super) enum M4n {
    I(i64),
    F(f64),
}

impl M4n {
    pub(super) fn of(v: Option<&Value>) -> R<M4n> {
        match v {
            Some(Value::Int(i)) => Ok(M4n::I(*i)),
            Some(Value::Float(f)) => Ok(M4n::F(*f)),
            Some(other) => flt(other).map(M4n::F),
            None => err("expected a number, got nil"),
        }
    }
    pub(super) fn f(self) -> f64 {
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
    pub(super) fn add(self, b: M4n) -> R<M4n> {
        self.op(Op::Add, b)
    }
    pub(super) fn sub(self, b: M4n) -> R<M4n> {
        self.op(Op::Sub, b)
    }
    pub(super) fn mul(self, b: M4n) -> R<M4n> {
        self.op(Op::Mul, b)
    }
    pub(super) fn value(self) -> Value {
        match self {
            M4n::I(i) => Value::Int(i),
            M4n::F(f) => Value::Float(f),
        }
    }
}

type M4 = [M4n; 16];

/// `(+ a b ...)`: summed from 0, as the `+` native does.
pub(super) fn m4_sum(xs: &[M4n]) -> R<M4n> {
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
pub(super) fn m4_mul_native(a: &[Value]) -> R<Value> {
    Ok(m4_value(&m4_mul(&m4_of(&a[0])?, &m4_of(&a[1])?)?))
}

/// `gay.m4/compose`: the prelude's m4-compose(pos rot scale), T * (R * S).
pub(super) fn m4_compose_native(a: &[Value]) -> R<Value> {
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
