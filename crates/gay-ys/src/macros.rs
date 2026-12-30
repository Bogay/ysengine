//! Built-in macros, written in Rust: the Clojure core macros YS output uses,
//! expanded down to the special forms the compiler knows.

use crate::eval::{CR, gensym_pub as gensym, items, var};
use crate::value::Value;

fn l(v: Vec<Value>) -> Value {
    Value::list(v)
}
fn s(name: &str) -> Value {
    Value::sym(name)
}
fn kw_is(v: &Value, k: &str) -> bool {
    matches!(v, Value::Kw(x) if &**x == k)
}
fn is_sym(v: &Value, k: &str) -> bool {
    matches!(v, Value::Sym(x) if &**x == k)
}
fn do_body(body: &[Value]) -> Value {
    let mut v = vec![s("do")];
    v.extend_from_slice(body);
    l(v)
}

/// The fewest arguments each macro takes: fewer is an error, never an
/// index panic (the editor and REPL expand half-typed code).
fn min_args(h: &str) -> usize {
    match h {
        "defn" | "defn-" | "let" | "loop" | "when" | "when-not" | "condf" | "case" | "when-let"
        | "when-some" | "->" | "->>" | "doseq" | "dotimes" | "letfn" => 1,
        "if-not" | "condp" | "if-let" | "if-some" | "for" => 2,
        _ => 0,
    }
}

/// A binding vector's items, checked to come in pairs (`exactly`: that many).
fn bindings(v: &Value, h: &str, exactly: Option<usize>) -> CR<Vec<Value>> {
    let bs = items(v).ok_or_else(|| format!("{h} needs a vector of bindings"))?;
    match exactly {
        Some(n) if bs.len() != n => Err(format!("{h} needs exactly {} binding forms", n / 2)),
        _ if bs.len() % 2 == 1 => Err(format!("{h} needs an even number of forms in its bindings")),
        _ => Ok(bs),
    }
}

pub fn expand(h: &str, f: &[Value]) -> CR<Option<Value>> {
    let a = &f[1..];
    let need = min_args(h);
    if a.len() < need {
        return Err(format!("wrong number of args ({}) passed to {h}", a.len()));
    }
    Ok(Some(match h {
        "defn" | "defn-" => {
            let name = a[0].clone();
            let mut rest = &a[1..];
            // `defkernel` is a defn with `{:kernel true}` after its name.
            let mut kernel = false;
            while let Some(x @ (Value::Str(_) | Value::Map(_))) = rest.first() {
                kernel |= matches!(x, Value::Map(m) if m.get(&Value::kw("kernel")).is_some_and(Value::truthy));
                rest = &rest[1..];
            }
            let mut fnf = vec![s("fn"), name.clone()];
            fnf.extend_from_slice(rest);
            let mut f = l(fnf);
            if kernel {
                f = l(vec![s("gay.kernel/of"), f]);
            }
            l(vec![s("def"), name, f])
        }
        "fn" => expand_fn(a)?,
        "let" => {
            let bs = bindings(&a[0], "let", None)?;
            let mut flat = Vec::new();
            for p in bs.chunks(2) {
                destructure(&p[0], &p[1], &mut flat)?;
            }
            let mut v = vec![s("let*"), Value::vec(flat)];
            v.extend_from_slice(&a[1..]);
            l(v)
        }
        "loop" => {
            let bs = bindings(&a[0], "loop", None)?;
            if bs.chunks(2).all(|p| matches!(p[0], Value::Sym(_))) {
                let mut v = vec![s("loop*"), Value::vec(bs)];
                v.extend_from_slice(&a[1..]);
                l(v)
            } else {
                let mut simple = Vec::new();
                let mut inner = Vec::new();
                for p in bs.chunks(2) {
                    let g = gensym("loop");
                    simple.push(g.clone());
                    simple.push(p[1].clone());
                    inner.push(p[0].clone());
                    inner.push(g);
                }
                let mut letf = vec![s("let"), Value::vec(inner)];
                letf.extend_from_slice(&a[1..]);
                l(vec![s("loop*"), Value::vec(simple), l(letf)])
            }
        }
        "when" => l(vec![s("if"), a[0].clone(), do_body(&a[1..]), Value::Nil]),
        "when-not" => l(vec![s("if"), a[0].clone(), Value::Nil, do_body(&a[1..])]),
        "if-not" => l(vec![
            s("if"),
            a[0].clone(),
            a.get(2).cloned().unwrap_or(Value::Nil),
            a[1].clone(),
        ]),
        "cond" => {
            let mut out = Value::Nil;
            for p in a.chunks(2).rev() {
                out = l(vec![
                    s("if"),
                    p[0].clone(),
                    p.get(1).cloned().unwrap_or(Value::Nil),
                    out,
                ]);
            }
            out
        }
        "condf" => {
            let g = gensym("condf");
            let mut out = Value::Nil;
            let pairs = &a[1..];
            let (pairs, default) = if pairs.len() % 2 == 1 {
                (&pairs[..pairs.len() - 1], pairs.last().cloned().unwrap())
            } else {
                (pairs, Value::Nil)
            };
            out = if default.is_nil() { out } else { default };
            for p in pairs.chunks(2).rev() {
                out = l(vec![
                    s("if"),
                    l(vec![p[0].clone(), g.clone()]),
                    p[1].clone(),
                    out,
                ]);
            }
            l(vec![s("let*"), Value::vec(vec![g, a[0].clone()]), out])
        }
        "condp" => {
            let (p, e) = (gensym("p"), gensym("e"));
            let rest = &a[2..];
            let (pairs, default) = if rest.len() % 2 == 1 {
                (
                    &rest[..rest.len() - 1],
                    l(vec![
                        s("throw"),
                        l(vec![
                            s("ex-info"),
                            Value::str("no condp clause"),
                            Value::Nil,
                        ]),
                    ]),
                )
            } else {
                (
                    rest,
                    l(vec![
                        s("throw"),
                        l(vec![
                            s("ex-info"),
                            Value::str("no condp clause"),
                            Value::Nil,
                        ]),
                    ]),
                )
            };
            let default = if rest.len() % 2 == 1 {
                rest.last().cloned().unwrap()
            } else {
                default
            };
            let mut out = default;
            for c in pairs.chunks(2).rev() {
                out = l(vec![
                    s("if"),
                    l(vec![p.clone(), c[0].clone(), e.clone()]),
                    c[1].clone(),
                    out,
                ]);
            }
            l(vec![
                s("let*"),
                Value::vec(vec![p, a[0].clone(), e, a[1].clone()]),
                out,
            ])
        }
        "case" => {
            let g = gensym("case");
            let rest = &a[1..];
            let (pairs, default) = if rest.len() % 2 == 1 {
                (&rest[..rest.len() - 1], rest.last().cloned().unwrap())
            } else {
                (
                    rest,
                    l(vec![
                        s("throw"),
                        l(vec![s("ex-info"), Value::str("no case clause"), Value::Nil]),
                    ]),
                )
            };
            let mut out = default;
            for c in pairs.chunks(2).rev() {
                let test = match &c[0] {
                    Value::List(lst) => {
                        let mut o = vec![s("or")];
                        for k in lst.as_slice() {
                            o.push(l(vec![s("="), g.clone(), l(vec![s("quote"), k.clone()])]));
                        }
                        l(o)
                    }
                    k => l(vec![s("="), g.clone(), l(vec![s("quote"), k.clone()])]),
                };
                out = l(vec![s("if"), test, c[1].clone(), out]);
            }
            l(vec![s("let*"), Value::vec(vec![g, a[0].clone()]), out])
        }
        "and" => match a.len() {
            0 => Value::Bool(true),
            1 => a[0].clone(),
            _ => {
                let g = gensym("and");
                let mut rest = vec![s("and")];
                rest.extend_from_slice(&a[1..]);
                l(vec![
                    s("let*"),
                    Value::vec(vec![g.clone(), a[0].clone()]),
                    l(vec![s("if"), g.clone(), l(rest), g]),
                ])
            }
        },
        "or" => match a.len() {
            0 => Value::Nil,
            1 => a[0].clone(),
            _ => {
                let g = gensym("or");
                let mut rest = vec![s("or")];
                rest.extend_from_slice(&a[1..]);
                l(vec![
                    s("let*"),
                    Value::vec(vec![g.clone(), a[0].clone()]),
                    l(vec![s("if"), g.clone(), g, l(rest)]),
                ])
            }
        },
        "if-let" | "when-let" | "if-some" | "when-some" => {
            let bs = bindings(&a[0], h, Some(2))?;
            let g = gensym("iflet");
            let then = if h.starts_with("when") {
                do_body(&a[1..])
            } else {
                a[1].clone()
            };
            let els = if h.starts_with("when") {
                Value::Nil
            } else {
                a.get(2).cloned().unwrap_or(Value::Nil)
            };
            let test = if h.ends_with("some") {
                l(vec![s("some?"), g.clone()])
            } else {
                g.clone()
            };
            l(vec![
                s("let*"),
                Value::vec(vec![g.clone(), bs[1].clone()]),
                l(vec![
                    s("if"),
                    test,
                    l(vec![s("let"), Value::vec(vec![bs[0].clone(), g]), then]),
                    els,
                ]),
            ])
        }
        "->" | "->>" => {
            let mut x = a[0].clone();
            for step in &a[1..] {
                x = match step {
                    Value::List(lst) => {
                        let mut v = lst.as_slice().to_vec();
                        if h == "->" {
                            v.insert(1, x);
                        } else {
                            v.push(x);
                        }
                        l(v)
                    }
                    other => l(vec![other.clone(), x]),
                };
            }
            x
        }
        "for" => {
            let bs = bindings(&a[0], "for", None)?;
            expand_for(&bs, &a[1])?
        }
        "doseq" => {
            let bs = bindings(&a[0], "doseq", None)?;
            let body = l(vec![s("do"), do_body(&a[1..]), Value::Nil]);
            l(vec![
                s("do"),
                l(vec![s("dorun"), expand_for(&bs, &body)?]),
                Value::Nil,
            ])
        }
        "dotimes" => {
            let bs = bindings(&a[0], "dotimes", Some(2))?;
            let n = gensym("n");
            let mut body = vec![s("do")];
            body.extend_from_slice(&a[1..]);
            body.push(l(vec![s("recur"), l(vec![s("inc"), bs[0].clone()])]));
            l(vec![
                s("let*"),
                Value::vec(vec![n.clone(), bs[1].clone()]),
                l(vec![
                    s("loop*"),
                    Value::vec(vec![bs[0].clone(), Value::Int(0)]),
                    l(vec![
                        s("if"),
                        l(vec![s("<"), bs[0].clone(), n]),
                        l(body),
                        Value::Nil,
                    ]),
                ]),
            ])
        }
        "declare" => {
            for x in a {
                if let Value::Sym(n) = x {
                    var(n);
                }
            }
            Value::Nil
        }
        "comment" => Value::Nil,
        "+++" => do_body(a),
        "ns" | "require" | "in-ns" | "refer-clojure" => Value::Nil,
        "letfn" => {
            // (letfn [(f [x] ...) ...] body): good enough when fns don't
            // call each other before being defined.
            let fs = items(&a[0]).ok_or("letfn needs a vector")?;
            let mut bs = Vec::new();
            for f in fs {
                let parts = items(&f)
                    .filter(|p| !p.is_empty())
                    .ok_or("letfn binds (name [params] body)")?;
                let mut fnf = vec![s("fn"), parts[0].clone()];
                fnf.extend_from_slice(&parts[1..]);
                bs.push(parts[0].clone());
                bs.push(l(fnf));
            }
            let mut v = vec![s("let"), Value::vec(bs)];
            v.extend_from_slice(&a[1..]);
            l(v)
        }
        _ => return Ok(None),
    }))
}

/// `(fn name? [params] body...)` or `(fn name? ([params] body...)+)` into fn*
/// with plain symbol params.
fn expand_fn(a: &[Value]) -> CR<Value> {
    let (name, rest) = match a.first() {
        Some(Value::Sym(_)) => (Some(a[0].clone()), &a[1..]),
        _ => (None, a),
    };
    let arities: Vec<Vec<Value>> = if matches!(rest.first(), Some(Value::Vec(_))) {
        vec![rest.to_vec()]
    } else {
        rest.iter()
            .map(|x| items(x).ok_or("fn arity must be a list"))
            .collect::<Result<_, _>>()?
    };
    let mut out = vec![s("fn*")];
    if let Some(n) = name {
        out.push(n);
    }
    for ar in arities {
        let params = ar.first().and_then(items).ok_or("fn params must be a vector")?;
        let mut plain = Vec::new();
        let mut binds = Vec::new();
        for p in params {
            match &p {
                Value::Sym(_) => plain.push(p),
                _ => {
                    let g = gensym("p");
                    plain.push(g.clone());
                    binds.push(p);
                    binds.push(g);
                }
            }
        }
        let mut body: Vec<Value> = ar[1..].to_vec();
        // A leading condition map ({:pre ...}) is dropped.
        if body.len() > 1 && matches!(body[0], Value::Map(_)) {
            body.remove(0);
        }
        let body = if binds.is_empty() {
            body
        } else {
            let mut v = vec![s("let"), Value::vec(binds)];
            v.extend(body);
            vec![l(v)]
        };
        let mut arity = vec![Value::vec(plain)];
        arity.extend(body);
        out.push(l(arity));
    }
    Ok(l(out))
}

/// Destructure `pat` against `val` into flat let* pairs.
pub fn destructure(pat: &Value, val: &Value, out: &mut Vec<Value>) -> CR<()> {
    match pat {
        Value::Sym(_) => {
            out.push(pat.clone());
            out.push(val.clone());
        }
        Value::Vec(ps) => {
            let g = gensym("vec");
            out.push(g.clone());
            out.push(val.clone());
            let ps: Vec<Value> = ps.iter().cloned().collect();
            let mut i = 0;
            let mut n = 0i64;
            while i < ps.len() {
                if (is_sym(&ps[i], "&") || kw_is(&ps[i], "as")) && i + 1 >= ps.len() {
                    return Err(format!("{} needs a name after it", crate::value::pr_str(&ps[i])));
                } else if is_sym(&ps[i], "&") {
                    destructure(
                        &ps[i + 1],
                        &l(vec![s("nthnext"), g.clone(), Value::Int(n)]),
                        out,
                    )?;
                    i += 2;
                } else if kw_is(&ps[i], "as") {
                    destructure(&ps[i + 1], &g, out)?;
                    i += 2;
                } else {
                    destructure(
                        &ps[i],
                        &l(vec![s("nth"), g.clone(), Value::Int(n), Value::Nil]),
                        out,
                    )?;
                    n += 1;
                    i += 1;
                }
            }
        }
        Value::Map(m) => {
            let g = gensym("map");
            out.push(g.clone());
            out.push(l(vec![s("destructure-map"), val.clone()]));
            let defaults = m
                .iter()
                .find(|(k, _)| kw_is(k, "or"))
                .map(|(_, v)| v.clone());
            let default_of = |name: &str| -> Value {
                if let Some(Value::Map(d)) = &defaults
                    && let Some(v) = d.get(&Value::sym(name))
                {
                    return v.clone();
                }
                Value::Nil
            };
            for (k, v) in m.iter() {
                if kw_is(k, "keys") || kw_is(k, "strs") || kw_is(k, "syms") {
                    for name in items(v).unwrap_or_default() {
                        let n = match &name {
                            Value::Sym(x) | Value::Kw(x) => x.to_string(),
                            _ => return Err("bad :keys entry".into()),
                        };
                        let key = if kw_is(k, "keys") {
                            Value::kw(&n)
                        } else if kw_is(k, "strs") {
                            Value::str(&n)
                        } else {
                            l(vec![s("quote"), Value::sym(&n)])
                        };
                        out.push(Value::sym(&n));
                        out.push(l(vec![s("get"), g.clone(), key, default_of(&n)]));
                    }
                } else if kw_is(k, "as") {
                    out.push(v.clone());
                    out.push(g.clone());
                } else if kw_is(k, "or") {
                } else {
                    let d = match k {
                        Value::Sym(n) => default_of(n),
                        _ => Value::Nil,
                    };
                    destructure(k, &l(vec![s("get"), g.clone(), v.clone(), d]), out)?;
                }
            }
        }
        other => return Err(format!("can't destructure {}", crate::value::pr_str(other))),
    }
    Ok(())
}

/// One binding of a `for`: pattern, collection and its :let/:when/:while.
type ForGroup = (Value, Value, Vec<(Value, Value)>);

/// Eager `for`: nested mapcat over fns, with :let / :when / :while.
fn expand_for(bs: &[Value], body: &Value) -> CR<Value> {
    // Group into (pattern, coll, modifiers).
    let mut groups: Vec<ForGroup> = Vec::new();
    let mut i = 0;
    if bs.is_empty() {
        return Err("for needs at least one binding".into());
    }
    while i + 1 < bs.len() {
        if let Value::Kw(_) = &bs[i] {
            let g = groups.last_mut().ok_or("for starts with a modifier")?;
            g.2.push((bs[i].clone(), bs[i + 1].clone()));
        } else {
            groups.push((bs[i].clone(), bs[i + 1].clone(), vec![]));
        }
        i += 2;
    }
    fn build(groups: &[ForGroup], body: &Value) -> CR<Value> {
        let (pat, coll, mods) = &groups[0];
        let last = groups.len() == 1;
        let mut inner = if last {
            l(vec![s("list"), body.clone()])
        } else {
            build(&groups[1..], body)?
        };
        let mut has_while = None;
        for (k, v) in mods.iter().rev() {
            inner = match k {
                Value::Kw(x) if &**x == "let" => l(vec![s("let"), v.clone(), inner]),
                Value::Kw(x) if &**x == "when" => {
                    l(vec![s("if"), v.clone(), inner, l(vec![s("list")])])
                }
                Value::Kw(x) if &**x == "while" => {
                    has_while = Some(v.clone());
                    inner
                }
                _ => return Err("unknown for modifier".into()),
            };
        }
        if last && mods.is_empty() {
            return Ok(l(vec![
                s("map"),
                l(vec![s("fn"), Value::vec(vec![pat.clone()]), body.clone()]),
                coll.clone(),
            ]));
        }
        let coll = match has_while {
            Some(w) => l(vec![
                s("take-while"),
                l(vec![s("fn"), Value::vec(vec![pat.clone()]), w]),
                coll.clone(),
            ]),
            None => coll.clone(),
        };
        Ok(l(vec![
            s("mapcat"),
            l(vec![s("fn"), Value::vec(vec![pat.clone()]), inner]),
            coll,
        ]))
    }
    if groups.is_empty() {
        return Err("empty for".into());
    }
    build(&groups, body)
}
