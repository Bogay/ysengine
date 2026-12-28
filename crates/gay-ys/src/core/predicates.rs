//! Natives: what kind of value something is, and conversions between kinds.

use super::*;

pub(super) fn install() {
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
}
