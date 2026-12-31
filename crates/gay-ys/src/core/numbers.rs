//! Natives: arithmetic, bits and clojure.math.

use super::*;

/// A NaN among the numbers is the answer of `max` and `min`, as in Clojure.
fn nan(x: &Value) -> bool {
    matches!(x, Value::Float(f) if f.is_nan())
}

pub(super) fn install() {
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
                // As in Java, the smallest number divided by -1 is itself.
                Ok(Value::Int(x.wrapping_div(*y)))
            }
        }
        _ => Ok(Value::Float((flt(&a[0])? / divisor(&a[1])?).trunc())),
    });
    native!("rem", |a| match (&a[0], &a[1]) {
        (Value::Int(x), Value::Int(y)) => {
            if *y == 0 {
                err("divide by zero")
            } else {
                Ok(Value::Int(x.wrapping_rem(*y)))
            }
        }
        _ => Ok(Value::Float(flt(&a[0])? % divisor(&a[1])?)),
    });
    native!("mod", |a| modulo(&a[0], &a[1]));
    native!("abs", |a| match &a[0] {
        Value::Int(i) => Ok(Value::Int(i.wrapping_abs())),
        x => Ok(Value::Float(flt(x)?.abs())),
    });
    native!("max", |a| {
        let mut best = a[0].clone();
        for x in &a[1..] {
            if cmp_num(x, &best)?.map_or(!nan(&best), |o| o.is_ge()) {
                best = x.clone();
            }
        }
        Ok(best)
    });
    native!("min", |a| {
        let mut best = a[0].clone();
        for x in &a[1..] {
            if cmp_num(x, &best)?.map_or(!nan(&best), |o| o.is_le()) {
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

    // The prelude's m4-mul and m4-compose are these (crates/gay-core/prelude/68-3d.ys).
    def_native("gay.m4/mul", m4_mul_native);
    def_native("gay.m4/compose", m4_compose_native);
    // So are its v3-*, m4-apply and m4-apply-dir.
    def_native("gay.m4/apply", v3::apply_native);
    def_native("gay.m4/apply-dir", v3::apply_dir_native);
    def_native("gay.v3/add", v3::add_native);
    def_native("gay.v3/sub", v3::sub_native);
    def_native("gay.v3/scale", v3::scale_native);
    def_native("gay.v3/mul", v3::mul_native);
    def_native("gay.v3/neg", v3::neg_native);
    def_native("gay.v3/dot", v3::dot_native);
    def_native("gay.v3/len", v3::len_native);
    def_native("gay.v3/dist", v3::dist_native);
    def_native("gay.v3/lerp", v3::lerp_native);
    def_native("gay.v3/cross", v3::cross_native);
    def_native("gay.v3/norm", v3::norm_native);
}
