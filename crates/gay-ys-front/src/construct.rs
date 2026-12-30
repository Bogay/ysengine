// Ported from YAMLScript 0.3.7 (`yamlscript.constructor`),
// Copyright (c) 2022-2026 Ingy döt Net and contributors, MIT License.
// See NOTICE in this crate.

//! The constructor: pairs to calls, `name =:` pairs in bodies to `let`,
//! data maps with code to `merge-omap` forms, splats to `apply`, tags to
//! calls, and the top-level fix-ups (`declare`, calling `main`, `+++`).

use crate::compose::Cond;
use crate::form::{self, K, Target, V, lst, sym, vect};
use crate::reader::{self, walk};
use crate::transform::gensym;
use std::rc::Rc;

type R<T> = Result<T, String>;

fn flatten(v: V) -> Vec<V> {
    match v {
        V::L(items) => items.into_iter().flat_map(flatten).collect(),
        v => vec![v],
    }
}

fn is_splat_sym(s: &str) -> bool {
    reader::SPLT.is_match(s)
}

fn splat_node(v: &V) -> bool {
    matches!(v.kind(), Some(K::Splat(_))) || v.sym_plain().is_some_and(is_splat_sym)
}

fn unsplat(v: &V) -> V {
    match v.kind() {
        Some(K::Splat(x)) => x.clone(),
        Some(K::Sym(s)) if is_splat_sym(s) => sym(&s[..s.len() - 1]),
        _ => V::Nil,
    }
}

fn expand_splats(nodes: Vec<V>) -> Vec<V> {
    if !nodes.iter().skip(1).any(splat_node) {
        return nodes;
    }
    let mut it = nodes.into_iter();
    let fun = it.next().unwrap_or_default();
    let mut new = Vec::new();
    let mut splats = Vec::new();
    for node in it {
        if !splats.is_empty() || splat_node(&node) {
            splats.push(if splat_node(&node) { unsplat(&node) } else { vect(vec![node]) });
        } else {
            new.push(node);
        }
    }
    let splats = if splats.len() > 1 {
        let mut c = vec![sym("concat")];
        c.extend(splats);
        vec![lst(c)]
    } else {
        splats
    };
    let mut out = vec![sym("apply"), fun];
    out.extend(new);
    out.extend(splats);
    out
}

fn operator_node(v: &V) -> bool {
    let op = v.sym_str();
    op == "<=" || op == ">=" || reader::OSYM.is_match(&op)
}

fn yes_pair(key: &V) -> Option<(V, V)> {
    let items = key.items()?;
    match items.len() {
        2 if operator_node(&items[1]) => Some((items[0].clone(), items[1].clone())),
        4 if operator_node(&items[1]) && operator_node(&items[3]) => {
            let op = form::operator(&items[1]).unwrap_or_else(|| items[1].clone());
            Some((lst(vec![op, items[0].clone(), items[2].clone()]), items[3].clone()))
        }
        _ => None,
    }
}

fn validate_operator_pair(lhs: &V, rhs: &V) -> R<()> {
    if let Some((_, op)) = yes_pair(lhs) {
        let op = op.sym_str();
        if rhs.is_nil() || matches!(rhs, V::L(v) if v.is_empty()) {
            return Err(format!("Binary operator pair '{op}' requires a right-hand side"));
        }
        if matches!(rhs, V::L(v) if v.len() > 1) {
            return Err(format!(
                "Binary operator pair '{op}' cannot have multiple scalar forms on the right-hand side"
            ));
        }
    }
    Ok(())
}

fn construct_call(key: V, val: V) -> V {
    // A key built as a plain list (`if big(n)`, `defn f(x)`) has its span on
    // its first item.
    let first = || key.items().and_then(|l| l.first()).and_then(V::span);
    let span = key.span().or_else(first).or_else(|| val.span());
    let (key, val) = match yes_pair(&key) {
        Some((k, op)) => (V::L(vec![form::operator(&op).unwrap_or(op), k]), val),
        None => (key, val),
    };
    if key.sym_plain() == Some("=>") {
        return val;
    }
    if key.str_val().is_some() && val.is_nil() {
        return key;
    }
    let mut flat = flatten(key);
    flat.extend(flatten(val));
    mark_kernel(&mut flat);
    lst(expand_splats(flat)).with_span(span)
}

/// `(defkernel f [x] ...)` is `(defn f {:kernel true} [x] ...)`, so that everything that reads
/// a program's functions reads it as one.
fn mark_kernel(form: &mut Vec<V>) {
    let to = match form.first().and_then(V::sym_plain) {
        Some("defkernel") => "defn",
        Some("defkernel-") => "defn-",
        _ => return,
    };
    if form.len() < 3 {
        return;
    }
    let span = form[0].span();
    form[0] = sym(to).with_span(span);
    let at = if form[2].str_val().is_some() { 3 } else { 2 };
    form.insert(at, K::Clj("{:kernel true}".into()).v());
}

fn construct_tag_call(node: V, tag: &str) -> V {
    let span = node.span();
    let tag = tag.strip_prefix(':').unwrap_or(tag);
    let mut tags: Vec<&str> = tag.split(':').collect();
    while tags.len() > 1 && tags.last() == Some(&"") {
        tags.pop();
    }
    let mut node = node;
    for t in tags {
        node = if let Some(t) = t.strip_suffix('*') {
            lst(vec![sym("apply"), sym(t), node]).with_span(span)
        } else if let V::L(items) = &node {
            lst(vec![sym(t), items.first().cloned().unwrap_or_default()]).with_span(span)
        } else {
            lst(vec![sym(t), node]).with_span(span)
        };
    }
    node
}

fn binding_rhs(rhs: &V, ctx: &Ctx) -> R<V> {
    if rhs.xmap().is_none() {
        return Ok(rhs.clone());
    }
    let span = rhs.span();
    let tag = rhs.tag().map(String::from);
    let mut forms = construct_xmap(rhs, ctx)?;
    if let Some(t) = tag {
        forms = vec![construct_tag_call(V::L(forms), &t)];
    }
    Ok(lst(forms.first().and_then(|f| f.lst()).cloned().unwrap_or_default()).with_span(span))
}

fn assignment_result(target: &Target, value: V, operator: Option<&V>, condition: Option<&V>) -> (V, V) {
    let (root, steps) = match target {
        Target::Root { root, steps } => (root.clone(), steps.clone()),
        Target::Raw(v) => (v.clone(), None),
    };
    let dot_op = operator.is_some_and(|o| o.sym_str() == ".");
    let result = match (&steps, dot_op, operator) {
        (Some(s), true, _) => lst(vec![sym("ys.v0.util/update-assignment-path"), root.clone(), s.clone(), value]),
        (Some(s), false, Some(op)) => {
            lst(vec![sym("ys.v0.util/update-assignment-path"), root.clone(), s.clone(), op.clone(), value])
        }
        (Some(s), false, None) => lst(vec![sym("ys.v0.util/assoc-assignment-path"), root.clone(), s.clone(), value]),
        (None, true, _) => lst(vec![value, root.clone()]),
        (None, false, Some(op)) => lst(vec![op.clone(), root.clone(), value]),
        (None, false, None) => value,
    };
    let result = match condition {
        Some(c) => lst(vec![sym("if"), c.clone(), result, root.clone()]),
        None => result,
    };
    (root, result)
}

fn assignment_bindings(a: &form::Assign, rhs: &V, ctx: &Ctx) -> R<Vec<V>> {
    let condition = a.condition.clone().filter(|c| !c.is_nil());
    let multi = a.targets.len() > 1;
    let dot_op = a.operator.as_ref().is_some_and(|o| o.sym_str() == ".");
    let condition_sym = condition.as_ref().map(|_| sym(gensym("condition__")));
    let values_sym = multi.then(|| sym(gensym("values__")));
    let rhs = binding_rhs(rhs, ctx)?;
    let updaters = a.updaters.clone().unwrap_or_default();
    let mut values_node = if dot_op { updaters.clone() } else { rhs.clone() };
    if let (Some(cs), false) = (&condition_sym, dot_op) {
        values_node = lst(vec![sym("when"), cs.clone(), values_node]);
    }
    let mut out = Vec::new();
    if let (Some(cs), Some(c)) = (&condition_sym, &condition) {
        out.push(cs.clone());
        out.push(c.clone());
    }
    if let Some(vs) = &values_sym {
        out.push(vs.clone());
        out.push(values_node);
    }
    for (i, t) in a.targets.iter().enumerate() {
        let value = match &values_sym {
            Some(vs) => lst(vec![sym("nth"), vs.clone(), form::int(i as i64), form::nil()]),
            None if dot_op => updaters.vec_items().and_then(|v| v.first()).cloned().unwrap_or_default(),
            None => rhs.clone(),
        };
        let (r, v) = assignment_result(t, value, a.operator.as_ref(), condition_sym.as_ref());
        out.push(r);
        out.push(v);
    }
    Ok(out)
}

fn assign_of(lhs: &V) -> Option<&form::Assign> {
    match lhs.nth(1)?.kind() {
        Some(K::Assign(a)) => Some(a),
        _ => None,
    }
}

#[derive(Clone, Copy)]
struct Ctx {
    lvl: usize,
}

fn apply_let_bindings(lets: &[(V, V)], rest: &[(V, V)], ctx: &Ctx) -> R<Vec<(V, V)>> {
    let span = lets.first().and_then(|(l, r)| l.span().or_else(|| r.span()));
    let mut bindings = Vec::new();
    for (lhs, rhs) in lets {
        match assign_of(lhs) {
            Some(a) => bindings.extend(assignment_bindings(a, rhs, ctx)?),
            None => {
                bindings.push(lhs.nth(1).cloned().unwrap_or_default());
                bindings.push(binding_rhs(rhs, ctx)?);
            }
        }
    }
    let flat: Vec<V> = rest.iter().flat_map(|(k, v)| [k.clone(), v.clone()]).collect();
    let mut body = vec![vect(bindings)];
    body.extend(construct_xmap(&K::XMap(flat).v(), ctx)?);
    Ok(vec![(sym("let").with_span(span), V::L(body))])
}

fn construct_side(side: &V, ctx: &Ctx) -> R<V> {
    match side {
        // A nested list is a body `let` already built from a block (`p =: 1`
        // then `=>:` and a mapping): keep its forms, do not build them again.
        V::L(items) => {
            let mut out = Vec::new();
            for x in items {
                match x {
                    V::L(_) => out.extend(flatten(x.clone())),
                    x => out.push(construct_node(x, ctx)?),
                }
            }
            Ok(V::L(out))
        }
        v => construct_node(v, ctx),
    }
}

fn construct_top_assignment(a: &form::Assign, rhs: &V, span: Option<crate::Span>, ctx: &Ctx) -> R<V> {
    let bindings = assignment_bindings(a, rhs, ctx)?;
    let mut roots: Vec<V> = Vec::new();
    for t in &a.targets {
        let r = match t {
            Target::Root { root, .. } => root.clone(),
            Target::Raw(v) => v.clone(),
        };
        if !roots.contains(&r) {
            roots.push(r);
        }
    }
    let mut f = vec![sym("let"), vect(bindings)];
    f.extend(roots.into_iter().map(|r| lst(vec![sym("def"), r.clone(), r])));
    construct_node(&lst(f).with_span(span), ctx)
}

fn construct_xmap(node: &V, ctx: &Ctx) -> R<Vec<V>> {
    let items = node.xmap().cloned().unwrap_or_default();
    let mut xmap: Vec<(V, V)> =
        items.chunks(2).map(|p| (p[0].clone(), p.get(1).cloned().unwrap_or_default())).collect();
    let mut new = Vec::new();
    while !xmap.is_empty() {
        if ctx.lvl > 1 {
            let n = xmap.iter().take_while(|(l, _)| l.nth(0).and_then(|x| x.sym_plain()) == Some("def")).count();
            if n > 0 {
                xmap = apply_let_bindings(&xmap[..n], &xmap[n..], ctx)?;
            }
        }
        let (lhs, rhs) = xmap.remove(0);
        validate_operator_pair(&lhs, &rhs)?;
        if let Some(a) = assign_of(&lhs) {
            let a = a.clone();
            let span = lhs.span().or_else(|| rhs.span());
            new.push(construct_top_assignment(&a, &rhs, span, ctx)?);
            continue;
        }
        let mut lhs = lhs;
        if let V::L(items) = &lhs {
            if items.len() == 2
                && items[0] == sym("def")
                && (items[1].sym_str().starts_with('[') || items[1].sym_str().starts_with('{'))
            {
                lhs = V::L(vec![sym("+def"), items[1].clone()]);
            }
        }
        if lhs == sym("do") && rhs.node().is_some() && !matches!(rhs.kind(), Some(K::XMap(_) | K::FMap(_))) {
            lhs = sym("=>");
        }
        let (is_form, lhs) = match lhs.kind() {
            Some(K::Form(f)) => (true, f.clone()),
            _ => (false, lhs),
        };
        let l = construct_side(&lhs, ctx)?;
        let r = construct_side(&rhs, ctx)?;
        let r = match r.fmap() {
            Some(f) => V::L(f.clone()),
            None => r,
        };
        if is_form {
            new.push(l);
            new.push(r);
        } else {
            new.push(construct_call(l, r));
        }
    }
    Ok(new)
}

fn merge_maps(base: Option<V>, new: V) -> V {
    match base {
        Some(b) => lst(vec![sym("merge-omap"), b, new]),
        None => new,
    }
}

fn construct_conditional_pair(k: &V, v: &V, ctx: &Ctx) -> R<V> {
    let key_str = match k.str_val() {
        Some(s) => s.to_string(),
        None => k.pr(),
    };
    let val = construct_node(v, ctx)?;
    let some = k.cond() == Some(Cond::Some);
    let val = if some { val } else { lst(vec![sym("truey?"), val]) };
    Ok(lst(vec![
        sym(if some { "if-some" } else { "if-let" }),
        vect(vec![sym("_"), val]),
        form::map_node(vec![form::string(key_str), sym("_")])?,
        form::map_node(vec![])?,
    ]))
}

fn pairs_to_map(pairs: &[V], ctx: &Ctx) -> R<V> {
    let mut out = Vec::new();
    for p in pairs.chunks(2) {
        out.push(construct_node(&p[0], ctx)?);
        out.push(construct_node(&p.get(1).cloned().unwrap_or_default(), ctx)?);
    }
    form::map_node(out)
}

fn dmap_code(code: &[V], dmap: V, ctx: &Ctx) -> R<V> {
    let is_def = |x: &V| x.nth(0).is_some_and(|f| *f == sym("def"));
    let mut parts: Vec<Vec<V>> = Vec::new();
    for item in code {
        match parts.last_mut() {
            Some(p) if is_def(&p[0]) == is_def(item) => p.push(item.clone()),
            _ => parts.push(vec![item.clone()]),
        }
    }
    let mut dmap = dmap;
    for part in parts.iter().rev() {
        if is_def(&part[0]) {
            let mut bind = Vec::new();
            for item in part {
                for node in item.items().map(|v| &v[1..]).unwrap_or(&[]) {
                    let n = construct_node(node, ctx)?;
                    bind.push(match n {
                        V::L(v) => v.into_iter().next().unwrap_or_default(),
                        n => n,
                    });
                }
            }
            dmap = lst(vec![sym("let"), vect(bind), dmap]);
        } else {
            for item in part.iter().rev() {
                let f = item.nth(0).cloned().unwrap_or_default();
                let f = construct_node(&f, ctx)?;
                let f = match f {
                    V::L(mut v) => {
                        if v.len() == 1 {
                            v.remove(0)
                        } else {
                            let mut d = vec![sym("do")];
                            d.extend(v);
                            lst(d)
                        }
                    }
                    f => f,
                };
                dmap = if dmap == K::Map(vec![]).v() { f } else { merge_maps(Some(f), dmap) };
            }
        }
    }
    Ok(dmap)
}

fn construct_dmap(items: &[V], ctx: &Ctx) -> R<V> {
    let mut parts: Vec<Vec<V>> = Vec::new();
    for item in items {
        match parts.last_mut() {
            Some(p) if p[0].is_list() == item.is_list() => p.push(item.clone()),
            _ => parts.push(vec![item.clone()]),
        }
    }
    parts.reverse();
    if parts.first().and_then(|p| p.first()).and_then(|x| x.nth(0)).is_some_and(|x| !x.is_nil()) {
        parts.insert(0, vec![]);
    }
    let mut it = parts.into_iter();
    let amap = it.next().unwrap_or_default();
    let has_cond = amap.iter().step_by(2).any(|k| k.cond().is_some());
    let mut dmap = if has_cond {
        let mut regular: Vec<V> = Vec::new();
        let mut result: Option<V> = None;
        let mut i = 0;
        while i < amap.len() && !amap[i].is_nil() {
            let (k, v) = (&amap[i], amap.get(i + 1).cloned().unwrap_or_default());
            if k.cond().is_some() {
                let base = if regular.is_empty() {
                    result.take()
                } else {
                    Some(merge_maps(result.take(), pairs_to_map(&std::mem::take(&mut regular), ctx)?))
                };
                let c = construct_conditional_pair(k, &v, ctx)?;
                result = Some(merge_maps(base, c));
            } else {
                regular.push(k.clone());
                regular.push(v);
            }
            i += 2;
        }
        if regular.is_empty() { result.unwrap_or_default() } else { merge_maps(result, pairs_to_map(&regular, ctx)?) }
    } else {
        construct_node(&form::map_node(amap)?, ctx)?
    };
    for part in it {
        if part.first().and_then(|x| x.nth(0)).is_some_and(|x| !x.is_nil()) {
            dmap = dmap_code(&part, dmap, ctx)?;
        } else if part.len() == 2 && part[0].cond().is_some() {
            let c = construct_conditional_pair(&part[0], &part[1], ctx)?;
            dmap = merge_maps(Some(c), dmap);
        } else {
            let built = part.iter().map(|x| construct_node(x, ctx)).collect::<R<Vec<V>>>()?;
            dmap = merge_maps(Some(form::map_node(built)?), dmap);
        }
    }
    Ok(dmap)
}

fn construct_vec(items: &[V], ctx: &Ctx) -> R<V> {
    let single_code = |n: &V| n.dmap().is_some_and(|d| d.len() == 1 && d[0].items().is_some_and(|i| i.len() == 1));
    if items.iter().any(single_code) {
        let mut groups: Vec<Vec<V>> = Vec::new();
        for n in items {
            match groups.last_mut() {
                Some(g) if g[0].dmap().is_some() == n.dmap().is_some() => g.push(n.clone()),
                _ => groups.push(vec![n.clone()]),
            }
        }
        let mut vectv = vec![sym("+concat")];
        for g in groups {
            let nodes = g.iter().map(|x| construct_node(x, ctx)).collect::<R<Vec<V>>>()?;
            vectv.push(if g[0].dmap().is_some() {
                if g.len() > 1 {
                    let mut c = vec![sym("+concat")];
                    c.extend(nodes);
                    lst(c)
                } else {
                    nodes.into_iter().next().unwrap()
                }
            } else {
                vect(nodes)
            });
        }
        return Ok(lst(vectv));
    }
    if items.iter().any(splat_node) {
        return Err("Splat expression must be used in a call".into());
    }
    let nodes = items.iter().map(|x| construct_node(x, ctx)).collect::<R<Vec<V>>>()?;
    Ok(vect(nodes.into_iter().flat_map(flatten).collect()))
}

fn qts_or_str(name: &str) -> V {
    let ok = !name.is_empty()
        && name.chars().next().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if ok { form::qts(name) } else { form::string(name) }
}

fn construct_node(node: &V, ctx: &Ctx) -> R<V> {
    let ctx = Ctx { lvl: ctx.lvl + 1 };
    let n = match node {
        V::Nil => return Ok(V::Nil),
        // `(dissoc vector :& :! :|?)` fails in Glojure.
        V::L(_) => return Err(crate::transform::VECTOR_NOT_MAP.into()),
        V::N(n) => n,
    };
    let span = n.span;
    let mut plain = (**n).clone();
    let anchor = plain.anchor.take();
    let tag = plain.tag.take();
    plain.cond = None;
    let raw = plain.anchor_first && anchor.is_some();
    let built = match &plain.k {
        _ if raw => V::N(Rc::new(plain.clone())),
        K::XMap(_) => V::L(construct_xmap(&V::N(Rc::new(plain.clone())), &ctx)?),
        K::FMap(items) => {
            let mut out = Vec::new();
            for x in items {
                let c = construct_node(x, &ctx)?;
                if c.sym_plain() != Some("=>") {
                    out.push(c);
                }
            }
            K::FMap(out).v()
        }
        K::DMap(items) => construct_dmap(items, &ctx)?,
        K::Map(items) => {
            let nodes = items.iter().map(|x| construct_node(x, &ctx)).collect::<R<Vec<V>>>()?;
            K::Map(nodes.into_iter().flat_map(flatten).collect()).v()
        }
        K::Vec(items) => construct_vec(items, &ctx)?,
        K::Lst(items) => {
            let nodes = expand_splats(items.clone());
            let nodes = nodes.iter().map(|x| construct_node(x, &ctx)).collect::<R<Vec<V>>>()?;
            lst(nodes.into_iter().flat_map(flatten).collect())
        }
        K::BareAli(a) => lst(vec![sym("_*"), qts_or_str(a)]),
        K::Ali(a) => lst(vec![sym("_**"), form::qts(a.clone())]),
        K::Splat(x) => K::Splat(construct_node(x, &ctx)?).v(),
        _ => V::N(Rc::new(plain)),
    }
    .with_span(span);
    let built = match anchor {
        Some(a) => {
            let inner = match built {
                V::L(v) => v.into_iter().next().unwrap_or_default(),
                b => b,
            };
            lst(vec![sym("_&"), qts_or_str(&a), inner]).with_span(span)
        }
        None => built,
    };
    let built = match tag {
        Some(t) => construct_tag_call(built.with_span(span), &t),
        None => built,
    };
    Ok(interop_call(built).with_span(span))
}

fn interop_call(node: V) -> V {
    if let Some(items) = node.lst() {
        if let Some(name) = items.first().and_then(|f| f.sym_plain()) {
            if let Some(m) = name.strip_prefix('~') {
                let mut out = vec![sym(format!(".{m}"))];
                out.extend(items[1..].iter().cloned());
                return lst(out);
            }
        }
    }
    node
}

fn defn_name(v: &V) -> Option<String> {
    let l = v.lst()?;
    if matches!(l.first()?.sym_plain(), Some("defn" | "defn-")) {
        return Some(l.get(1).map(|n| n.sym_str()).unwrap_or_default());
    }
    None
}

fn declare_undefined(top: &mut Vec<V>) {
    // Sets, not lists: the prelude has ~2,000 defns and ~10^5 symbols.
    let defns: std::collections::HashSet<String> = top.iter().skip(1).filter_map(defn_name).collect();
    let mut defined: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut declare: Vec<String> = Vec::new();
    let mut visit = |v: &V| {
        if let Some(name) = defn_name(v) {
            defined.insert(name);
        }
        if let Some(s) = v.sym_plain() {
            if defns.contains(s) && !defined.contains(s) && seen.insert(s.to_string()) {
                declare.push(s.to_string());
            }
        }
    };
    for v in top.iter() {
        walk(v, &mut visit);
    }
    if declare.is_empty() {
        return;
    }
    let declare = form::glojure_key_order(declare, form::symbol_hash);
    let mut f = vec![sym("declare")];
    f.extend(declare.into_iter().map(sym));
    let f = lst(f);
    let at = usize::from(
        top.first().and_then(|t| t.lst()).and_then(|l| l.first()).and_then(|s| s.sym_plain()) == Some("ns"),
    );
    top.insert(at, f);
}

fn calls_main(top: &[V]) -> bool {
    let mut found = false;
    let mut visit = |v: &V| {
        if let Some(l) = v.lst() {
            if l.first().and_then(|f| f.sym_plain()) == Some("defn")
                && l.get(1).and_then(|n| n.sym_plain()) == Some("main")
            {
                found = true;
            }
        }
    };
    for v in top {
        walk(v, &mut visit);
    }
    found
}

/// `construct`: one document's forms, the last wrapped in `(+++ ...)`.
pub fn construct(node: &V) -> R<Vec<V>> {
    let built = construct_node(node, &Ctx { lvl: 0 })?;
    let mut top = match built {
        V::L(v) => v,
        b => vec![b],
    };
    let mut splat = false;
    for v in &top {
        walk(v, &mut |v| splat |= matches!(v.kind(), Some(K::Splat(_))));
    }
    if splat {
        return Err("Splat expression must be used in a call".into());
    }
    declare_undefined(&mut top);
    if calls_main(&top) {
        top.push(lst(vec![sym("apply"), sym("main"), sym("ARGS")]));
    }
    if let Some(last) = top.last_mut() {
        if !last.is_nil() && *last != K::Bln(false).v() {
            *last = lst(vec![sym("+++"), std::mem::take(last)]);
        }
    }
    Ok(top)
}
