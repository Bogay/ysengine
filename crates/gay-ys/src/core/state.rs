//! Natives: atoms, errors, vars and namespaces, eval, JSON and the rest of ys.std.

use super::*;

pub(super) fn install() {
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
        #[allow(clippy::disallowed_methods, reason = "a native for games; the http fuzz case covers it")]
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
}
