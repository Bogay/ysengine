// Ported from YAMLScript 0.3.7 (`yamlscript.transformer` and `yamlscript.transformers`),
// Copyright (c) 2022-2026 Ingy döt Net and contributors, MIT License.
// See NOTICE in this crate.

//! The transformer: dot chains to calls, `name =:` forms, special forms
//! (`if`, `let`, `cond`, `defn` arities...) to their Clojure shapes, and
//! then references (`refs::transform`).

use std::rc::Rc;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use regex::Regex;

use crate::form::{self, Assign, K, Node, Target, V, lst, sym, vect};
use crate::re::find;
use crate::reader::{self, yes_expr};
use crate::refs;

type R<T> = Result<T, String>;

static IF_MARK: LazyLock<Regex> = LazyLock::new(|| find(r" +:if +"));
static GENSYM: AtomicU64 = AtomicU64::new(1000);

/// `gensym`: a fresh symbol name.
pub fn gensym(prefix: &str) -> String {
    format!("{prefix}{}", GENSYM.fetch_add(1, Ordering::Relaxed))
}

const PLUS_FNS: &[&str] = &[
    "+filter",
    "+filterv",
    "+keep",
    "+map",
    "+mapv",
    "+remove",
    "+replace",
    "+take-while",
    "apply",
    "chop",
    "cons",
    "contains?",
    "drop",
    "drop-last",
    "drop-while",
    "escape",
    "every?",
    "filter",
    "filterv",
    "format",
    "interpose",
    "keep",
    "map",
    "mapcat",
    "mapv",
    "not-any?",
    "nth",
    "partition",
    "random-sample",
    "re-find",
    "re-matches",
    "re-seq",
    "reduce",
    "remove",
    "repeat",
    "replace",
    "some",
    "sort",
    "sort-by",
    "split-at",
    "split-with",
    "take",
    "take-last",
    "take-while",
];

/// Glojure's error for map operations on a vector.
pub const VECTOR_NOT_MAP: &str =
    "interface conversion: *lang.Vector is not lang.IPersistentMap: missing method AssocEx";

/// `transform`: the transformer stage, references included.
pub fn transform(node: V, st: &mut refs::State) -> R<V> {
    if node.is_list() {
        // A document that is one multi-form expression: upstream's Glojure
        // build fails on the vector here.
        return Err(VECTOR_NOT_MAP.into());
    }
    let node = transform_node(top(node))?;
    refs::transform(node, true, st)
}

fn top(node: V) -> V {
    let data = node.data();
    match node.kind() {
        Some(K::Map(items) | K::DMap(items)) if items.first().is_some_and(|k| k.is_sym_named("=>")) => {
            let is_map = matches!(node.kind(), Some(K::Map(_)));
            let val = items.get(1).cloned().unwrap_or_default();
            let mut xmap = match val.xmap() {
                Some(x) => x.clone(),
                None => vec![sym("=>"), val],
            };
            let rest = items.get(2..).map(|r| r.to_vec()).unwrap_or_default();
            xmap.push(sym("=>"));
            xmap.push((if is_map { K::Map(rest) } else { K::DMap(rest) }).v().with_data(data));
            K::XMap(xmap).v()
        }
        Some(K::Vec(items)) => {
            let inner = items.first().and_then(|f| f.xmap()).and_then(|x| x.get(1)).and_then(|v| v.xmap());
            match inner {
                Some(val) => {
                    let mut xmap = val.clone();
                    xmap.push(sym("=>"));
                    xmap.push(vect(items[1..].to_vec()));
                    K::XMap(xmap).v()
                }
                None => node,
            }
        }
        _ => node,
    }
}

fn topic() -> V {
    sym("_")
}

fn dot_list(ctx: V, node: &V) -> R<V> {
    let items = node.lst().cloned().unwrap_or_default();
    let mut it = items.into_iter();
    let func = it.next().unwrap_or_default();
    let args: Vec<V> = it.collect();
    let topics = args.iter().filter(|a| **a == topic()).count();
    let (func, ctx, args) = match topics {
        0 => {
            let func = match func.sym_plain() {
                Some(s) if !args.is_empty() && PLUS_FNS.contains(&s) => {
                    let mut f = func.clone();
                    f.node_mut().unwrap().k = K::Sym(format!("+{s}"));
                    f
                }
                _ => func,
            };
            (func, ctx, args)
        }
        1 => {
            let args = args.into_iter().map(|a| if a == topic() { ctx.clone() } else { a }).collect();
            (func, V::Nil, args)
        }
        _ => return Err("XXX support for multiple topics not yet implemented".into()),
    };
    let (func, ctx, args) =
        if args.len() == 1 && args[0] == sym("*") { (sym("apply"), func, vec![ctx]) } else { (func, ctx, args) };
    let mut out = vec![func, ctx];
    out.extend(args);
    Ok(lst(out))
}

fn transform_dot(items: &[V]) -> R<V> {
    let mut ctx: Option<V> = None;
    for node in items {
        let node = transform_node(node.clone())?;
        ctx = Some(match ctx {
            None => node,
            Some(c) => match node.kind() {
                Some(K::Int(_)) => lst(vec![sym("get+"), c, node]),
                Some(K::Str(_)) => lst(vec![sym("get"), c, node]),
                Some(K::QSym(_)) => lst(vec![sym("get+"), c, node]),
                Some(K::Sym(_) | K::SymD(..)) => lst(vec![sym("get+"), c, node]),
                Some(K::Key(_)) => lst(vec![node, c]),
                Some(K::Lst(_)) => dot_list(c, &node)?,
                _ => c,
            },
        });
    }
    Ok(ctx.unwrap_or_default())
}

fn dot_rhs(rhs: &V, form: V) -> R<V> {
    let items = match rhs.kind() {
        Some(K::Dot(dots)) if !dots.is_empty() => {
            let first = match dots[0].kind() {
                Some(K::Sym(s)) => form::qsym(s.clone()),
                Some(K::SymD(..)) => form::qsym(dots[0].sym_str()),
                _ => dots[0].clone(),
            };
            let mut v = vec![form, first];
            v.extend(dots[1..].iter().cloned());
            v
        }
        Some(K::Sym(s)) => vec![form, form::qsym(s.clone())],
        Some(K::SymD(..)) => vec![form, form::qsym(rhs.sym_str())],
        _ => vec![form, rhs.clone()],
    };
    transform_dot(&items)
}

fn assignment_path_step(node: &V) -> R<V> {
    Ok(match node.kind() {
        Some(K::QSym(_)) => vect(vec![form::key("bare"), node.clone()]),
        Some(K::Lst(_)) => {
            let ctx = sym(gensym("container__"));
            let call = dot_list(ctx.clone(), &transform_node(node.clone())?)?;
            vect(vec![form::key("call"), lst(vec![sym("fn"), vect(vec![ctx]), call])])
        }
        _ => vect(vec![form::key("value"), transform_node(node.clone())?]),
    })
}

fn transform_assignment_target(t: &Target) -> R<Target> {
    let Target::Raw(target) = t else { return Ok(t.clone()) };
    if let Some(K::Dot(dots)) = target.kind() {
        let root = dots.first().cloned().unwrap_or_default();
        if !root.is_sym() {
            return Err("Dotted assignment root must be a symbol".into());
        }
        if dots.len() < 2 {
            return Err("Dotted assignment requires a path".into());
        }
        let steps = dots[1..].iter().map(assignment_path_step).collect::<R<Vec<V>>>()?;
        return Ok(Target::Root { root, steps: Some(vect(steps)) });
    }
    if target.is_sym() {
        return Ok(Target::Root { root: target.clone(), steps: None });
    }
    Err("Mixed assignment targets must be symbols or dotted paths".into())
}

fn transform_assign(a: &Assign) -> R<V> {
    if a.targets.iter().all(|t| matches!(t, Target::Root { .. })) {
        return Ok(K::Assign(Box::new(a.clone())).v());
    }
    let mut a = a.clone();
    a.targets = a.targets.iter().map(transform_assignment_target).collect::<R<_>>()?;
    a.condition = match a.condition {
        Some(c) if !c.is_nil() => Some(transform_node(c)?),
        c => c,
    };
    Ok(K::Assign(Box::new(a)).v())
}

fn dot_assignment_updater(rhs: Option<&V>) -> R<V> {
    let old = sym(gensym("value__"));
    let body = match rhs {
        Some(r) if !r.is_nil() => dot_rhs(r, old.clone())?,
        _ => form::nil(),
    };
    Ok(lst(vec![sym("fn"), vect(vec![old]), body]))
}

fn finalize_assignment(lhs: V, rhs: V) -> R<(V, V)> {
    let assign = match lhs.nth(1).and_then(|x| x.kind()) {
        Some(K::Assign(a)) => a.clone(),
        _ => return Ok((lhs, rhs)),
    };
    if assign.operator.as_ref().map(|o| o.sym_str()).as_deref() != Some(".") {
        return Ok((lhs, rhs));
    }
    let n = assign.targets.len();
    let forms: Vec<V> = if n == 1 {
        vec![rhs.clone()]
    } else {
        match rhs.vec_items() {
            Some(v) => v.clone(),
            None => return Err("Multi-target '.=' requires positional RHS forms".into()),
        }
    };
    let updaters = (0..n).map(|i| dot_assignment_updater(forms.get(i))).collect::<R<Vec<V>>>()?;
    let mut lhs = lhs;
    if let V::L(items) = &mut lhs {
        let mut a = *assign;
        a.updaters = Some(vect(updaters));
        items[1] = K::Assign(Box::new(a)).v();
    }
    Ok((lhs, rhs))
}

/// `split-if-target`: `[x :if cond] =: value`.
pub fn split_if_target(target: Option<&V>) -> R<Option<(V, V, V)>> {
    let Some(s) = target.and_then(|t| t.sym_plain()) else { return Ok(None) };
    if !(s.chars().count() > 2 && s.starts_with('[') && s.ends_with(']') && IF_MARK.is_match(s)) {
        return Ok(None);
    }
    let inner = &s[1..s.len() - 1];
    let forms = match reader::read_string(inner)? {
        V::L(v) => v,
        f => vec![f],
    };
    let is_if = |f: &V| f.key_val() == Some("if");
    let lhs: Vec<V> = forms.iter().take_while(|f| !is_if(f)).cloned().collect();
    let rhs: Vec<V> = forms.iter().skip_while(|f| !is_if(f)).skip(1).cloned().collect();
    if lhs.is_empty() || rhs.len() != 1 {
        return Err(format!("Invalid conditional assignment: {inner}"));
    }
    let target = if lhs.len() == 1 { lhs[0].clone() } else { vect(lhs) };
    Ok(Some((target.clone(), rhs[0].clone(), target)))
}

/// `(second lhs)`: the second item of a vector; nothing for a node.
fn second(v: &V) -> Option<&V> {
    v.nth(1)
}

fn adjust_dot_def(lhs: V, rhs: V) -> R<(V, V)> {
    let split = split_if_target(second(&lhs))?;
    let orig = lhs.clone();
    let mut lhs = lhs;
    if let (Some((target, _, _)), V::L(items)) = (&split, &mut lhs) {
        items[1] = target.clone();
    }
    if let V::L(items) = &lhs {
        if items.len() == 3
            && items[0].sym_plain() == Some("def")
            && items[2].sym_str() == "."
            && !items[1].sym_str().contains('.')
        {
            if !(rhs.node().is_some() || rhs.count() > 1) {
                return Err("Invalid dot assignment".into());
            }
            let new_lhs = V::L(vec![items[0].clone(), items[1].clone()]);
            let r = dot_rhs(&rhs, items[1].clone())?;
            let r = match split {
                Some((_, cond, fallback)) => lst(vec![sym("if"), cond, r, fallback]),
                None => r,
            };
            return Ok((new_lhs, r));
        }
    }
    Ok((orig, rhs))
}

fn adjust_dot_pair(lhs: V, rhs: V) -> R<(V, V)> {
    let (l, r) = match (&lhs, &rhs) {
        (V::N(_), V::L(items)) if items.first().is_some_and(|d| d.sym_str() == ".") => {
            let rest = items[1..].to_vec();
            let r = if rest.len() == 1 { rest[0].clone() } else { V::L(rest) };
            (V::L(vec![lhs.clone(), items[0].clone()]), r)
        }
        _ => (lhs.clone(), rhs.clone()),
    };
    if let V::L(items) = &l {
        if items.len() == 2 && items[1].sym_str() == "." {
            if !(r.node().is_some() || r.count() > 1) {
                return Err("Invalid dot pair".into());
            }
            return Ok((sym("=>"), dot_rhs(&r, items[0].clone())?));
        }
    }
    Ok((lhs, rhs))
}

fn swap_underscores(lhs: V, rhs: V) -> (V, V) {
    let forms: Option<Vec<V>> = match (&lhs, lhs.lst()) {
        (_, Some(l)) => (l.len() >= 3).then(|| l.clone()),
        (V::L(v), None) => Some(v.clone()),
        _ => None,
    };
    if let Some(forms) = forms {
        // `_ =: expr` (a `def` key) binds `_`; it is not a `foo(_ 1): value` call key.
        let is_def = forms.first().is_some_and(|f| f.is_sym_named("def"));
        if !is_def
            && forms.first().is_some_and(|f| f.is_sym())
            && forms.iter().any(|f| *f == topic())
            && rhs.node().is_some()
        {
            let forms = forms.into_iter().map(|f| if f == topic() { rhs.clone() } else { f }).collect();
            return (V::L(forms), V::L(vec![]));
        }
    }
    (lhs, rhs)
}

fn with_else(lhs: &V, rhs: &V, subst: V) -> Option<(V, V)> {
    let mut fmap = rhs.fmap()?.clone();
    if fmap.len() >= 2 {
        let pos = fmap.len() - 2;
        if matches!(fmap[pos].sym_plain(), Some("=>" | "else")) {
            fmap[pos] = subst;
        }
    }
    let mut rhs = rhs.clone();
    rhs.node_mut().unwrap().k = K::FMap(fmap);
    Some((lhs.clone(), rhs))
}

fn assignment_operator(op: &str) -> V {
    sym(match op {
        "||" => "or",
        "|||" => "or?",
        "+" => "add+",
        "*" => "mul+",
        "/" => "div+",
        "**" => "pow",
        o => o,
    })
}

fn transform_def(lhs: V, rhs: V) -> R<(V, V)> {
    let split = split_if_target(second(&lhs))?;
    let target = match &split {
        Some((t, _, _)) => t.clone(),
        None => second(&lhs).cloned().unwrap_or_default(),
    };
    let mut lhs = lhs;
    if let (Some((t, _, _)), V::L(items)) = (&split, &mut lhs) {
        items[1] = t.clone();
    }
    // assignment-target-forms / dotted-assignment-targets
    let parsed = match target.sym_plain() {
        Some(s) if s.contains('.') => reader::read_string(s)?,
        _ => target.clone(),
    };
    let forms: Vec<V> = match (&parsed, parsed.vec_items()) {
        (_, Some(v)) => v.clone(),
        (V::L(v), None) => v.clone(),
        _ => vec![parsed.clone()],
    };
    let targets = forms.iter().any(|f| matches!(f.kind(), Some(K::Dot(_)))).then_some(forms);
    let rhs = match &rhs {
        V::L(v) if v.len() > 1 => vect(v.clone()),
        _ => rhs,
    };
    let condition = split.as_ref().map(|(_, c, _)| c.clone());
    let count = lhs.count();
    let (lhs, rhs) = if let Some(targets) = &targets {
        let op = if count == 3 { lhs.nth(2).and_then(|o| o.sym_plain()).map(String::from) } else { None };
        let assign = Assign {
            targets: targets.iter().cloned().map(Target::Raw).collect(),
            operator: op.map(|o| assignment_operator(&o)),
            condition: condition.clone(),
            updaters: None,
        };
        (V::L(vec![lhs.nth(0).cloned().unwrap_or_default(), K::Assign(Box::new(assign)).v()]), rhs)
    } else if count == 3 {
        let V::L(items) = &lhs else { unreachable!() };
        let op = assignment_operator(items[2].sym_plain().unwrap_or(""));
        let b = items[1].clone();
        (V::L(vec![items[0].clone(), b.clone()]), lst(vec![op, b, rhs]))
    } else {
        (lhs, rhs)
    };
    let rhs = match (&split, &targets) {
        (Some((_, cond, fallback)), None) => lst(vec![sym("if"), cond.clone(), rhs, fallback.clone()]),
        _ => rhs,
    };
    Ok((lhs, rhs))
}

fn transform_defn(lhs: &V, rhs: &V) -> Option<(V, V)> {
    let items: Vec<V> = lhs.items()?.iter().filter(|x| !x.is_nil()).cloned().collect();
    if items.len() != 2 || !matches!(items[0].sym_plain(), Some("defn" | "defkernel" | "defkernel-" | "fn")) {
        return None;
    }
    let xmap = rhs.xmap()?;
    if !xmap.chunks(2).all(|p| p[0].lst().is_some()) {
        return None;
    }
    let mut out = Vec::new();
    for p in xmap.chunks(2) {
        out.push(vect(p[0].lst().unwrap().clone()));
        out.push(p.get(1).cloned().unwrap_or_default());
    }
    Some((V::L(items), K::XMap(out).v()))
}

fn lhs_tests(lhs: V, rhs: V) -> (V, V) {
    if lhs.count() > 3 {
        let items = lhs.items().unwrap();
        return (V::L(vec![items[0].clone(), lst(yes_expr(items[1..].to_vec()))]), rhs);
    }
    (lhs, rhs)
}

fn set_xmap_key(rhs: &mut V, i: usize, v: V) {
    if let Some(K::XMap(x)) = rhs.node_mut().map(|n| &mut n.k) {
        x[i] = v;
    }
}

fn transform_if(lhs: V, rhs: V) -> R<(V, V)> {
    let (lhs, mut rhs) = lhs_tests(lhs, rhs);
    let Some(xmap) = rhs.xmap().cloned() else { return Ok((lhs, rhs)) };
    if xmap.len() != 4 {
        return Err("Invalid 'if' form".into());
    }
    let big = |v: &V| v.xmap().is_some_and(|x| x.len() > 2);
    if xmap[0] == sym("then") {
        if xmap[2] != sym("else") {
            return Err("Form after 'then' must be 'else'".into());
        }
        set_xmap_key(&mut rhs, 0, sym(if big(&xmap[1]) { "do" } else { "=>" }));
        set_xmap_key(&mut rhs, 2, sym(if big(&xmap[3]) { "do" } else { "=>" }));
    } else if xmap[2] == sym("else") {
        set_xmap_key(&mut rhs, 2, sym(if big(&xmap[3]) { "do" } else { "=>" }));
    }
    Ok((lhs, rhs))
}

fn vec_destructure(v: V) -> V {
    let Some(items) = v.vec_items() else { return v };
    if let Some(K::Ref(r)) = items.last().and_then(|l| l.kind()) {
        if let Some(name) = &r.name {
            let mut out = items[..items.len() - 1].to_vec();
            out.push(sym("&"));
            out.push(sym(name.clone()));
            return vect(out);
        }
    }
    if let Some(l) = items.last().and_then(|l| l.lst()) {
        if l.len() == 2 && l[0] == sym("_**") {
            if let Some(K::Qts(s)) = l[1].kind() {
                let mut out = items[..items.len() - 1].to_vec();
                out.push(sym("&"));
                out.push(sym(s.clone()));
                return vect(out);
            }
        }
    }
    v
}

fn lhs_bindings(lhs: V, rhs: V) -> (V, V) {
    if lhs.count() > 2 {
        let items = lhs.items().cloned().unwrap_or_default();
        let mut out = Vec::new();
        let mut rest = items[1..].iter();
        while let Some(l) = rest.next() {
            let l = if l.vec_items().is_some() { vec_destructure(l.clone()) } else { l.clone() };
            out.push(l);
            out.push(rest.next().cloned().unwrap_or_default());
        }
        return (V::L(vec![items[0].clone(), vect(out)]), rhs);
    }
    if lhs.is_sym() {
        return (V::L(vec![lhs, vect(vec![])]), rhs);
    }
    (lhs, rhs)
}

fn apply_transformer(key: V, val: V) -> R<(V, V)> {
    let (key, val) = swap_underscores(key, val);
    let name = key.sym_plain().or_else(|| key.nth(0).and_then(|k| k.sym_plain())).map(String::from);
    let Some(name) = name else { return Ok((key, val)) };
    let r = match name.as_str() {
        "cond" => with_else(&key, &val, form::key("else")),
        "condf" | "condp" | "case" => with_else(&key, &val, sym("=>")),
        "def" => Some(transform_def(key.clone(), val.clone())?),
        "defn" | "defkernel" | "defkernel-" => transform_defn(&key, &val),
        "catch" => {
            let lhs = if key == sym("catch") {
                V::L(vec![key.clone(), sym("Exception"), sym("_e")])
            } else if key.count() == 2 {
                V::L(vec![key.nth(0).cloned().unwrap_or_default(), sym("Exception"), key.nth(1).cloned().unwrap()])
            } else {
                key.clone()
            };
            Some((lhs, val.clone()))
        }
        "if" | "if-not" => Some(transform_if(key.clone(), val.clone())?),
        "when" | "when-not" | "while" => Some(lhs_tests(key.clone(), val.clone())),
        "binding" | "doseq" | "dotimes" | "each" | "for" | "if-let" | "if-lets" | "if-some" | "let" | "loop"
        | "when-first" | "when-let" | "when-lets" | "when-some" | "with-open" => {
            Some(lhs_bindings(key.clone(), val.clone()))
        }
        "require" => return Err(retired_require()),
        _ => None,
    };
    Ok(r.unwrap_or((key, val)))
}

fn retired_require() -> String {
    "The 'require' function is retired. Use 'use' instead.".into()
}

fn transform_child(v: V) -> R<V> {
    match v {
        V::L(items) => Ok(V::L(items.into_iter().map(transform_node).collect::<R<_>>()?)),
        v => transform_node(v),
    }
}

fn normalize_fmap_form(f: V) -> V {
    let big = matches!(&f, V::L(v) if v.len() > 1) || f.xmap().is_some_and(|x| x.len() > 2);
    if big { K::XMap(vec![sym("do"), f]).v() } else { f }
}

fn transform_xmap(items: &[V], fmap: bool) -> R<V> {
    let mut pairs = Vec::new();
    for p in items.chunks_exact(2) {
        let (k, v) = adjust_dot_def(p[0].clone(), p[1].clone())?;
        let (k, v) = adjust_dot_pair(k, v)?;
        pairs.push((transform_child(k)?, transform_child(v)?));
    }
    let mut acc = Vec::with_capacity(items.len());
    for (k, v) in pairs {
        let (k, v) = if fmap {
            (normalize_fmap_form(k), normalize_fmap_form(v))
        } else {
            let (k, v) = apply_transformer(k, v)?;
            let (k, v) = (transform_child(k)?, transform_child(v)?);
            finalize_assignment(k, v)?
        };
        acc.push(k);
        acc.push(v);
    }
    Ok(if fmap { K::FMap(acc) } else { K::XMap(acc) }.v())
}

fn transform_dmap(items: &[V]) -> R<V> {
    let mut flat = Vec::new();
    for x in items {
        flat.push(x.clone());
        if x.is_list() {
            flat.push(V::Nil);
        }
    }
    let mut acc = Vec::new();
    for p in flat.chunks(2) {
        let (k, v) = adjust_dot_def(p[0].clone(), p.get(1).cloned().unwrap_or_default())?;
        let (k, v) = adjust_dot_pair(k, v)?;
        acc.push(transform_child(k)?);
        acc.push(transform_child(v)?);
    }
    acc.retain(|x| !x.is_nil());
    Ok(K::DMap(acc).v())
}

/// `transform-node`.
/// Whether a node's children are all marked done (so a second pass would
/// change nothing): not when an anchored `xmap` is in there.
fn settled(k: &K) -> bool {
    fn ok(v: &V) -> bool {
        match v {
            V::Nil => true,
            V::L(items) => items.iter().all(ok),
            V::N(n) => n.done && !(n.anchor_first && n.anchor.is_some() && matches!(n.k, K::XMap(_))),
        }
    }
    match k {
        K::Lst(v)
        | K::Vec(v)
        | K::Set(v)
        | K::Map(v)
        | K::Tup(v)
        | K::XMap(v)
        | K::FMap(v)
        | K::DMap(v)
        | K::Dot(v) => v.iter().all(ok),
        K::Splat(x) | K::Form(x) => ok(x),
        K::Assign(_) | K::SymD(..) => false,
        _ => true,
    }
}

pub fn transform_node(node: V) -> R<V> {
    let V::N(n) = node else { return Ok(node) };
    let n = Rc::unwrap_or_clone(n);
    // Upstream transforms the children of an `xmap` twice, so nesting costs
    // 2^depth there. Output of this function is not changed by a second
    // pass (checked against libys), except for the anchored `xmap` quirk
    // below, so it is marked and passed through.
    let quirk = n.anchor_first && n.anchor.is_some() && matches!(n.k, K::XMap(_));
    if n.done && !quirk {
        return Ok(V::N(Rc::new(n)));
    }
    let Node { k, anchor, tag, cond, data, span, .. } = n;
    let mut keep_cond = false;
    let out = match k {
        K::XMap(_) if quirk => {
            // `transform-xmap` takes the first entry, `[:& "name"]`, as
            // its pairs: the characters of the name.
            if anchor.as_ref().is_some_and(|a| a.chars().count() > 1) {
                return Err("can't convert lang.Char to ISeq".into());
            }
            let mut e = K::Empty.v();
            if let Some(o) = e.node_mut() {
                o.anchor = anchor;
                o.tag = tag;
                o.data = data;
                o.span = span;
            }
            return Ok(e);
        }
        K::XMap(items) => transform_xmap(&items, false)?,
        K::FMap(items) => transform_xmap(&items, true)?,
        K::DMap(items) => transform_dmap(&items)?,
        K::Assign(a) => transform_assign(&a)?,
        K::Dot(items) => transform_dot(&items)?,
        K::Lst(items) => {
            if items.first().and_then(|f| f.sym_plain()) == Some("require") {
                return Err(retired_require());
            }
            keep_cond = true;
            K::Lst(items.into_iter().map(transform_node).collect::<R<_>>()?).v()
        }
        K::Map(items) => {
            keep_cond = true;
            K::Map(items.into_iter().map(transform_node).collect::<R<_>>()?).v()
        }
        K::Vec(items) => {
            keep_cond = true;
            K::Vec(items.into_iter().map(transform_node).collect::<R<_>>()?).v()
        }
        K::Splat(x) => {
            keep_cond = true;
            K::Splat(transform_node(x)?).v()
        }
        k => {
            let n = Node { k, anchor, tag, cond, data, anchor_first: n.anchor_first, done: true, span };
            return Ok(V::N(Rc::new(n)));
        }
    };
    Ok(match out {
        V::N(mut o_rc) => {
            let o = Rc::make_mut(&mut o_rc);
            if anchor.is_some() {
                o.anchor_first |= matches!(o.k, K::XMap(_) | K::DMap(_));
                o.anchor = anchor;
            }
            if tag.is_some() {
                o.tag = tag;
            }
            if keep_cond {
                o.cond = cond;
            }
            if o.span.is_none() {
                o.span = span;
            }
            o.data = data;
            o.done = settled(&o.k);
            V::N(o_rc)
        }
        o => o,
    })
}
