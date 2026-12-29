// Ported from YAMLScript 0.3.7 (`yamlscript.builder`),
// Copyright (c) 2022-2026 Ingy döt Net and contributors, MIT License.
// See NOTICE in this crate.

//! The builder: the resolved YS AST to forms. Expression scalars go through
//! the reader; `defn` keys, `name =` keys and data maps get their shapes.

use std::rc::Rc;
use std::sync::LazyLock;

use regex::Regex;

use crate::ast::{Kind, Node};
use crate::form::{self, K, V, lst, string, sym, vect};
use crate::re::{self, SYMW, find, whole};
use crate::reader::{self, p_bpar};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildError {
    pub message: String,
    pub mark: Option<crate::Mark>,
}

impl From<String> for BuildError {
    fn from(message: String) -> Self {
        Self { message, mark: None }
    }
}

impl From<&str> for BuildError {
    fn from(message: &str) -> Self {
        Self { message: message.to_string(), mark: None }
    }
}

type R<T> = Result<T, BuildError>;

static COLON_NONWORD: LazyLock<Regex> = LazyLock::new(|| whole(r":.*[^-0-9A-Za-z_].*"));
static STAR_END: LazyLock<Regex> = LazyLock::new(|| find(r"(?:^| )\*$"));
static STAR_SYM: LazyLock<Regex> = LazyLock::new(|| find(&format!(r"\*({SYMW})")));
static DESTRUCT_WRAP: LazyLock<Regex> = LazyLock::new(|| find(&format!(r"(?:^{} |\] )", re::ysym())));
static DESTRUCT_REST: LazyLock<Regex> = LazyLock::new(|| find(&format!(r"\[(.*)\*({})[\t\n\f\r ]*\]", re::ysym())));
static INTERP_FIND: LazyLock<Regex> = LazyLock::new(|| find(r"\$[{(a-zA-Z]"));
static INTERP_TOKENS: LazyLock<Regex> = LazyLock::new(|| {
    let (w, b) = (format!("(?:{SYMW})"), p_bpar());
    find(&format!(r"(?s)(?:\$\{{{w}\}}|\${w}{b}|\${w}|\${b}|\\\$|.)"))
});
static BRACED: LazyLock<Regex> = LazyLock::new(|| whole(&format!(r"\$\{{(?:{SYMW})\}}")));
static CALLED: LazyLock<Regex> = LazyLock::new(|| whole(&format!(r"\$(?:{SYMW}){}", p_bpar())));
static SYMBOL: LazyLock<Regex> = LazyLock::new(|| whole(&format!(r"\$(?:{SYMW})")));
static FORMED: LazyLock<Regex> = LazyLock::new(|| whole(&format!(r"\${}", p_bpar())));
static ESCAPED_DOLLAR: LazyLock<Regex> = LazyLock::new(|| find(r"\\(\$)"));

/// `build`: the top node of a document.
pub fn build(node: &Node) -> R<V> {
    if let Kind::Map(items) = &node.kind {
        if let (Some(k), Some(v)) = (items.first(), items.get(1)) {
            if let Some(key) = k.expr() {
                if COLON_NONWORD.is_match(key) {
                    let val = if matches!(&v.kind, Kind::Nil(s) if s.is_empty())
                        && v.anchor.is_none()
                        && v.tag.is_none()
                        && v.cond.is_none()
                    {
                        Node::new(Kind::Expr(String::new()), v.span)
                    } else {
                        v.clone()
                    };
                    let xmap =
                        Node::new(Kind::XMap(vec![Node::new(Kind::Expr(key[1..].into()), k.span), val]), node.span);
                    let mut map = vec![Node::new(Kind::Expr("=>".into()), k.span), xmap];
                    map.extend(items[2..].iter().cloned());
                    let mut top = Node::new(Kind::Map(map), node.span);
                    top.anchor = node.anchor.clone();
                    top.tag = node.tag.clone();
                    top.cond = node.cond;
                    top.data = node.data;
                    return build_node(&top);
                }
            }
        }
    }
    build_node(node)
}

fn fix_args(args: &str) -> String {
    let args = if args == "*" { "& _".to_string() } else { args.to_string() };
    let args = STAR_END.replace_all(&args, "& _").into_owned();
    STAR_SYM.replace_all(&args, "& $1").into_owned()
}

fn as_items(v: V) -> Vec<V> {
    match v {
        V::L(items) => items,
        V::Nil => Vec::new(),
        v => vec![v],
    }
}

/// KIND is `defn` or `fn` as a symbol, with the place it is written.
fn build_defn_defaults(name: &V, doc: &V, args: &V, body: &V, kind: V) -> R<Option<V>> {
    let Some(args) = args.vec_items() else { return Ok(None) };
    let dargs: Vec<&V> = args.iter().filter(|a| matches!(a.kind(), Some(K::SymD(..)))).collect();
    if dargs.is_empty() {
        return Ok(None);
    }
    let dmap: Vec<(V, V)> = dargs
        .iter()
        .map(|a| match a.kind() {
            Some(K::SymD(s, d)) => (sym(s.clone()), d.clone()),
            _ => unreachable!(),
        })
        .collect();
    // Upstream calls `(Sym nil)` for an argument that is not a symbol.
    let args: Vec<V> = args
        .iter()
        .map(|a| match a.kind() {
            Some(K::SymD(s, _)) | Some(K::Sym(s)) => Ok(sym(s.clone())),
            _ => Err("no conversion to symbol".into()),
        })
        .collect::<R<_>>()?;
    let orig_args = args.clone();
    let args: Vec<V> =
        if args.len() >= 2 && args[args.len() - 2].is_sym_named("&") { args[..args.len() - 2].to_vec() } else { args };
    let n_args = args.len() as isize;
    let mut bodies = vec![lst(vec![vect(orig_args), body.clone()])];
    for k in 0..dargs.len() as isize {
        let i = (n_args - 1 - k).max(0) as usize;
        let nargs: Vec<V> = args.iter().take(i).cloned().collect();
        let dvals: Vec<V> = args
            .iter()
            .skip(i)
            .map(|a| dmap.iter().find(|(k, _)| k == a).map(|(_, v)| v.clone()).unwrap_or_default())
            .collect();
        let mut call: Vec<V> = Vec::new();
        if !name.is_nil() {
            call.push(name.clone());
        }
        call.extend(nargs.iter().cloned());
        call.extend(dvals);
        bodies.push(lst(vec![vect(nargs), lst(call)]));
    }
    Ok(Some(V::L(vec![V::L(vec![kind, name.clone(), doc.clone()]), V::L(bodies)])))
}

/// `defasks f(x): BODY` is `defn f(x):` with BODY in an `asks:` block (each body of a function
/// with several arities), so what reads the compiled code meets only `defn` and `asks`.
fn in_asks(body: V, arities: bool, key: &Node) -> V {
    let asks = |b: V| {
        let at = b.span();
        K::XMap(vec![sym("asks").with_span(key.span), b]).v().with_span(at)
    };
    match body.xmap() {
        Some(items) if arities => {
            let items = items.iter().enumerate().map(|(i, v)| if i % 2 == 1 { asks(v.clone()) } else { v.clone() });
            K::XMap(items.collect()).v().with_span(body.span())
        }
        _ => asks(body),
    }
}

fn build_defn(key: &Node, val: &Node) -> R<(V, V)> {
    let (text, kind_re) = match &key.kind {
        Kind::Defn(s) => (s.as_str(), &*re::DFNK),
        Kind::Fn(s) => (s.as_str(), &*re::AFNK),
        _ => unreachable!(),
    };
    let caps = kind_re
        .captures(text)
        .ok_or_else(|| BuildError { message: format!("Invalid defn key: {text}"), mark: key.span.map(|s| s.start) })?;
    let (kind, waits) = match &caps[1] {
        "defasks" => ("defn", true),
        "defasks-" => ("defn-", true),
        k => (k, false),
    };
    let name = caps.get(2).map(|m| sym(m.as_str())).unwrap_or_default();
    let args = match caps.get(3) {
        None => V::Nil,
        Some(a) => {
            let built = build_node(&Node::new(Kind::Expr(fix_args(a.as_str())), key.span))?;
            vect(as_items(built))
        }
    };
    let body_src = match (&args, &val.kind) {
        (V::Nil, Kind::XMap(items)) => {
            let mut xmap = Vec::new();
            for pair in items.chunks(2) {
                let [k, v] = pair else { break };
                if matches!(v.kind, Kind::Nothing) {
                    break;
                }
                // Upstream runs `fix-args` (str/replace) on `(:expr k)`, nil for a non-expression key.
                let a = k.expr().map(fix_args).ok_or_else(|| BuildError {
                    message: "cannot call clojure.string function on nil".to_string(),
                    mark: k.span.map(|s| s.start),
                })?;
                xmap.push(Node::new(Kind::Expr(a), k.span));
                xmap.push(v.clone());
            }
            Node::new(Kind::XMap(xmap), val.span)
        }
        _ => val.clone(),
    };
    let body = build_node(&body_src)?;
    let (doc, body) = match body.xmap() {
        Some(items) if items.len() >= 2 && items[0].is_nil() && items[1].str_val().is_some() => {
            (items[1].clone(), K::XMap(items[2..].to_vec()).v().with_span(body.span()))
        }
        _ => (V::Nil, body),
    };
    let body = if waits { in_asks(body, args.is_nil(), key) } else { body };
    // The header line is where the function is written.
    let kind = sym(kind).with_span(key.span);
    if let Some(r) = build_defn_defaults(&name, &doc, &args, &body, kind.clone())? {
        let V::L(mut kv) = r else { unreachable!() };
        let v = kv.pop().unwrap();
        return Ok((kv.pop().unwrap(), v));
    }
    Ok((V::L(vec![kind, name, doc, args]), body))
}

fn build_xmap(items: &[Node]) -> R<V> {
    let mut nodes = Vec::with_capacity(items.len());
    for pair in items.chunks_exact(2) {
        let (k, v) = (&pair[0], &pair[1]);
        let (k, v) = match &k.kind {
            Kind::Defn(_) | Kind::Fn(_) => build_defn(k, v)?,
            Kind::Form(inner) => (K::Form(build_node(inner)?).v().with_span(k.span), build_node(v)?),
            _ => (build_node(k)?, build_node(v)?),
        };
        nodes.push(k);
        nodes.push(v);
    }
    Ok(K::XMap(nodes).v())
}

fn optimize(expr: V) -> V {
    if let Some(l) = expr.lst() {
        if l.first().and_then(|f| f.sym_plain()) == Some("=>") {
            return l.get(1).cloned().unwrap_or_default();
        }
    }
    expr
}

fn build_expr(s: &str) -> R<V> {
    if s.is_empty() {
        return Ok(V::Nil);
    }
    Ok(optimize(reader::read_string(s)?))
}

fn destruct_vec(s: &str) -> String {
    let s = if s.contains(" :if ") || DESTRUCT_WRAP.is_match(s) { format!("[{s}]") } else { s.to_string() };
    DESTRUCT_REST.replace_all(&s, "[$1 & $2]").into_owned()
}

fn build_def(s: &str) -> R<V> {
    let Some(m) = re::DEFK.captures(s) else { return Ok(V::Nil) };
    let mut v = vec![sym("def"), sym(destruct_vec(&m[1]))];
    if !m[2].is_empty() {
        v.push(sym(&m[2]));
    }
    Ok(V::L(v))
}

fn build_dmap(body: Vec<V>) -> V {
    let mut new = Vec::new();
    let mut it = body.into_iter();
    while let Some(k) = it.next() {
        if k.is_nil() {
            break;
        }
        let v = it.next().unwrap_or_default();
        let (k, v) = if k == form::nil() { (V::L(vec![v]), V::Nil) } else { (k, v) };
        match k {
            V::L(mut items) => {
                if !v.is_nil() {
                    items.push(v);
                }
                new.push(V::L(items));
            }
            k => {
                new.push(k);
                new.push(v);
            }
        }
    }
    K::DMap(new).v()
}

fn build_map(node: &Node, items: &[Node]) -> R<V> {
    let mut adjusted = Vec::with_capacity(items.len());
    for pair in items.chunks(2) {
        let (k, v) = (&pair[0], pair.get(1));
        match k.expr() {
            Some(e) if e.starts_with(':') => {
                adjusted.push(Node::new(Kind::Nil(String::new()), k.span));
                let mut xmap = vec![Node::new(Kind::Expr(e[1..].to_string()), k.span)];
                xmap.extend(v.cloned());
                adjusted.push(Node::new(Kind::XMap(xmap), k.span));
            }
            _ => {
                adjusted.push(k.clone());
                adjusted.extend(v.cloned());
            }
        }
    }
    let body: Vec<V> = adjusted.iter().map(build_node).collect::<R<_>>()?;
    let code = body.iter().any(V::is_list)
        || body.first().is_some_and(|b| b.is_sym_named("=>"))
        || body.chunks(2).any(|p| p[0] == form::nil())
        || body.iter().step_by(2).any(|k| k.cond().is_some());
    let _ = node;
    if code {
        return Ok(build_dmap(body));
    }
    let built: Vec<V> = items.iter().map(build_node).collect::<R<_>>()?;
    Ok(form::map_node(built)?)
}

/// `build-xstr`: a string with `$name`, `${name}`, `$(expr)` or
/// `$name(args)` interpolation.
pub fn build_xstr(s: &str) -> Result<V, String> {
    build_xstr_inner(s).map_err(|e| e.message)
}

fn build_xstr_inner(s: &str) -> R<V> {
    if !INTERP_FIND.is_match(s) {
        let s = s.replace("\\$", "$").replace("\\ ", " ");
        return Ok(string(s));
    }
    let is_interp = |t: &str| BRACED.is_match(t) || CALLED.is_match(t) || SYMBOL.is_match(t) || FORMED.is_match(t);
    let mut parts: Vec<String> = Vec::new();
    for m in INTERP_TOKENS.find_iter(s) {
        let t = m.as_str();
        if is_interp(t) {
            parts.push(t.to_string());
        } else if parts.last().is_some_and(|p| !is_interp(p)) {
            parts.last_mut().unwrap().push_str(t);
        } else {
            parts.push(t.to_string());
        }
    }
    let mut exprs = Vec::with_capacity(parts.len());
    for p in parts {
        exprs.push(if BRACED.is_match(&p) {
            sym(&p[2..p.len() - 1])
        } else if CALLED.is_match(&p) {
            build_expr(&p[1..])?
        } else if SYMBOL.is_match(&p) {
            sym(&p[1..])
        } else if FORMED.is_match(&p) {
            let expr = build_expr(&p[1..])?;
            let lst1 = expr.lst().cloned().unwrap_or_default();
            if lst1.len() == 1 && matches!(lst1[0].kind(), Some(K::Dot(_))) {
                lst1[0].clone()
            } else if lst1.len() == 1 && lst1[0].lst().is_some() {
                lst(lst1[0].lst().unwrap().clone())
            } else {
                expr
            }
        } else {
            string(ESCAPED_DOLLAR.replace_all(&p, "$1").into_owned())
        });
    }
    if exprs.len() == 1 {
        return Ok(exprs.remove(0));
    }
    let mut call = vec![sym("str")];
    call.extend(exprs);
    Ok(lst(call))
}

fn build_node_inner(node: &Node) -> R<V> {
    let built = match &node.kind {
        Kind::Nothing => V::Nil,
        Kind::XMap(items) => build_xmap(items)?,
        Kind::FMap(items) => K::FMap(items.iter().map(build_node).collect::<R<_>>()?).v(),
        Kind::Expr(s) => build_expr(s)?,
        Kind::XStr(s) => build_xstr_inner(s)?,
        Kind::Str(s) => string(s.clone()),
        Kind::Def(s) => build_def(s)?,
        Kind::BareAlias(s) => K::BareAli(s.clone()).v(),
        Kind::Alias(s) => K::Ali(s.clone()).v(),
        Kind::Map(items) => build_map(node, items)?,
        Kind::Seq(items) => vect(items.iter().map(build_node).collect::<R<_>>()?),
        Kind::Int(s) => {
            let s = s.strip_prefix("0o").map(|r| format!("0{r}")).unwrap_or_else(|| s.clone());
            form::num(&s)?
        }
        Kind::Flt(s) => form::flt(s),
        Kind::Bln(s) => K::Bln(matches!(s.as_str(), "true" | "True" | "TRUE")).v(),
        Kind::Key(s) => form::key(&s[1..]),
        Kind::Clj(s) => K::Clj(s.clone()).v(),
        Kind::Nil(_) => form::nil(),
        _ => return Err(format!("Don't know how to build node: {{:{} ...}}", node.key_name()).into()),
    };
    let extra = node.anchor.is_some() || node.cond.is_some() || node.tag.is_some();
    let built = match built {
        // `(assoc nil :& "a")` is a map with no type key.
        V::Nil if extra => K::Empty.v(),
        V::L(_) if extra => return Err("vector assoc expects an int as a key, got lang.Keyword".into()),
        b => b,
    };
    Ok(match built {
        V::N(mut n_rc) => {
            let n = Rc::make_mut(&mut n_rc);
            if node.anchor.is_some() {
                n.anchor = node.anchor.clone();
            }
            if node.cond.is_some() {
                n.cond = node.cond;
            }
            if node.tag.is_some() {
                n.tag = node.tag.clone();
            }
            if n.span.is_none() {
                n.span = node.span;
            }
            n.data = node.data;
            V::N(n_rc)
        }
        // A plain list (a key such as `if big(n)`, which the transformer
        // splits into `if` and its test) has no node for the span: its first
        // node carries it, so the call it becomes knows its line.
        V::L(mut items) => {
            if let Some(first) = items.first_mut().filter(|f| f.span().is_none()) {
                *first = std::mem::take(first).with_span(node.span);
            }
            V::L(items)
        }
        other => other,
    })
}

/// `build-node`.
pub fn build_node(node: &Node) -> R<V> {
    build_node_inner(node).map_err(|mut e| {
        if e.mark.is_none() {
            e.mark = node.span.map(|s| s.start);
        }
        e
    })
}
