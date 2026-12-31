//! Natives: maps, vectors, sets, lists and lazy sequences.

use super::*;

/// `c.k`: a map's value by symbol, string or keyword, or an item by its place; nil when it isn't there.
pub(crate) fn get_plus(c: &Value, k: &Value) -> R<Value> {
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
}

pub(super) fn install() {
    native!("get", |a| Ok(get3(&a[0], &a[1], arg(a, 2))));
    native!("get+", |a| get_plus(&a[0], &a[1]));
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
    native_mut!("assoc-in", |a| {
        let mut m = std::mem::replace(&mut a[0], Value::Nil);
        assoc_in(&mut m, &seq_vec(&a[1])?, std::mem::replace(&mut a[2], Value::Nil))?;
        Ok(m)
    });
    native_mut!("dissoc", |a| {
        let (head, rest) = a.split_first_mut().unwrap();
        let mut m = std::mem::replace(head, Value::Nil);
        dissoc_mut(&mut m, rest)?;
        Ok(m)
    });
    native_mut!("update", |a| {
        let mut m = std::mem::replace(&mut a[0], Value::Nil);
        update_in(&mut m, std::slice::from_ref(&a[1]), &a[2], &a[3..])?;
        Ok(m)
    });
    native_mut!("update-in", |a| {
        let mut m = std::mem::replace(&mut a[0], Value::Nil);
        update_in(&mut m, &seq_vec(&a[1])?, &a[2], &a[3..])?;
        Ok(m)
    });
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
    native_mut!("vector", |a| Ok(Value::vec(a.iter_mut().map(|v| std::mem::replace(v, Value::Nil)).collect())));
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
        if matches!(out, Value::Nil) {
            return Ok(out);
        }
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
                // Past the largest whole number there is no next one.
                let Some(next) = i.checked_add(*st) else { break };
                i = next;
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
    native!("gay.kernel/of", |a| crate::kernel::of(&a[0]));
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
    // With a NaN for a key Clojure takes the later of the first two, and then keeps what it has.
    native!("max-key", |a| {
        let mut best = a[1].clone();
        let mut bk = call(&a[0], &[best.clone()])?;
        for (i, x) in a[2..].iter().enumerate() {
            let k = call(&a[0], std::slice::from_ref(x))?;
            if cmp_num(&k, &bk)?.map_or(i == 0, |o| o.is_ge()) {
                best = x.clone();
                bk = k;
            }
        }
        Ok(best)
    });
    native!("min-key", |a| {
        let mut best = a[1].clone();
        let mut bk = call(&a[0], &[best.clone()])?;
        for (i, x) in a[2..].iter().enumerate() {
            let k = call(&a[0], std::slice::from_ref(x))?;
            if cmp_num(&k, &bk)?.map_or(i == 0, |o| o.is_le()) {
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
}
