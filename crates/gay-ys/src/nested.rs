//! `get-in`, `assoc-in`, `update-in` and `update`: values inside values.

use crate::core::{assoc_mut, contains, get3, seq_vec};
use crate::eval::{R, call_mut};
use crate::value::Value;
use std::rc::Rc;

pub(crate) fn get_in(m: &Value, path: &Value, d: Value) -> R<Value> {
    let mut cur = m.clone();
    for k in seq_vec(path)? {
        if !contains(&cur, &k) {
            return Ok(d);
        }
        cur = get3(&cur, &k, Value::Nil);
    }
    Ok(cur)
}

/// The value under `k` in a map or vector that nothing else holds, to change
/// where it is. None when `m` is shared, is something else or lacks `k`.
fn own_slot<'a>(m: &'a mut Value, k: &Value) -> Option<&'a mut Value> {
    match (m, k) {
        (Value::Map(mm), k) => Rc::get_mut(mm)?.get_mut(k),
        (Value::Vec(v), Value::Int(i)) => v.own_slot(usize::try_from(*i).ok()?),
        _ => None,
    }
}

/// `assoc-in` on a value given away: what nothing else holds on the way down
/// changes in place, the rest is copied as by `assoc`.
pub(crate) fn assoc_in(m: &mut Value, path: &[Value], v: Value) -> R<()> {
    let (k, rest) = match path {
        // Clojure's (assoc-in m [] v) is (assoc m nil v).
        [] => return assoc_mut(m, Value::Nil, v),
        [k] => return assoc_mut(m, k.clone(), v),
        [k, rest @ ..] => (k, rest),
    };
    if let Some(slot) = own_slot(m, k) {
        return assoc_in(slot, rest, v);
    }
    let mut inner = get3(m, k, Value::Nil);
    assoc_in(&mut inner, rest, v)?;
    assoc_mut(m, k.clone(), inner)
}

/// `update-in` on a value given away, as `assoc_in`. The function gets a
/// value nothing else holds as its own, so `conj` and such add in place.
pub(crate) fn update_in(m: &mut Value, path: &[Value], f: &Value, extra: &[Value]) -> R<()> {
    let (k, rest) = match path {
        // As Clojure's: an empty path updates the nil key.
        [] => return update_in(m, &[Value::Nil], f, extra),
        [k, rest @ ..] => (k, rest),
    };
    let change = |old: Value| {
        let mut args: smallvec::SmallVec<[Value; 4]> = smallvec::SmallVec::new();
        args.push(old);
        args.extend(extra.iter().cloned());
        call_mut(f, &mut args)
    };
    if let Some(slot) = own_slot(m, k) {
        if !rest.is_empty() {
            return update_in(slot, rest, f, extra);
        }
        *slot = change(std::mem::replace(slot, Value::Nil))?;
        return Ok(());
    }
    let mut inner = get3(m, k, Value::Nil);
    if rest.is_empty() {
        inner = change(inner)?;
    } else {
        update_in(&mut inner, rest, f, extra)?;
    }
    assoc_mut(m, k.clone(), inner)
}
