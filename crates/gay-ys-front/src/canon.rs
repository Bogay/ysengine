//! One text form for composed trees and ASTs, the same one
//! `crates/gay-ys-front/parity/oracle.clj` printed for upstream's nodes through libys
//! (removed after 0.3.0; commit d8922b0 has it):
//! maps with their keys sorted, `D` before data-mode collections and
//! `@line.column ` before nodes that carry a source position upstream.

use crate::ast::{Kind, Node};
use crate::compose::{CKind, CNode, Composed, Cond};
use crate::events::Style;

/// Clojure's `pr-str` of a string.
pub fn pr_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\u{c}' => out.push_str("\\f"),
            '\u{8}' => out.push_str("\\b"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn map(prefix: String, mut entries: Vec<(&str, String)>) -> String {
    entries.sort_by(|a, b| a.0.cmp(b.0));
    let body: Vec<String> = entries.into_iter().map(|(k, v)| format!("{k} {v}")).collect();
    format!("{prefix}{{{}}}", body.join(", "))
}

fn vector<T>(items: &[T], f: impl Fn(&T) -> String) -> String {
    let items: Vec<String> = items.iter().map(f).collect();
    format!("[{}]", items.join(" "))
}

fn pos(span: Option<crate::Span>) -> String {
    span.map(|s| format!("@{}.{} ", s.start.line, s.start.column)).unwrap_or_default()
}

/// A composed document, with its mode as `:+`.
pub fn composed(doc: &Composed) -> String {
    cnode(&doc.node, Some(doc.mode.name()))
}

pub fn cnode(node: &CNode, mode: Option<&str>) -> String {
    let mut e: Vec<(&str, String)> = Vec::new();
    match &node.kind {
        CKind::Map { flow, items } => e.push((if *flow { ":%%" } else { ":%" }, vector(items, |n| cnode(n, None)))),
        CKind::Seq { flow, items } => e.push((if *flow { ":--" } else { ":-" }, vector(items, |n| cnode(n, None)))),
        CKind::Scalar { style, value } => {
            let key = match style {
                Style::Plain => ":=",
                Style::Single => ":'",
                Style::Double => ":$",
                Style::Literal => ":|",
                Style::Folded => ":>",
            };
            e.push((key, pr_str(value)));
        }
        CKind::Alias(name) => e.push((":*", pr_str(name))),
    }
    if let Some(a) = &node.anchor {
        e.push((":&", pr_str(a)));
    }
    if let Some(t) = &node.tag {
        e.push((":!", pr_str(t)));
    }
    if let Some(m) = mode {
        e.push((":+", pr_str(m)));
    }
    map(pos(node.span), e)
}

/// A resolved AST node.
pub fn node(node: &Node) -> String {
    let leaf = |s: &str| pr_str(s);
    let value = match &node.kind {
        Kind::Nothing => return "nil".into(),
        Kind::Map(items) | Kind::Seq(items) | Kind::XMap(items) | Kind::FMap(items) => vector(items, self::node),
        Kind::Str(s)
        | Kind::Int(s)
        | Kind::Flt(s)
        | Kind::Bln(s)
        | Kind::Nil(s)
        | Kind::Key(s)
        | Kind::Alias(s)
        | Kind::BareAlias(s)
        | Kind::Expr(s)
        | Kind::XStr(s)
        | Kind::Clj(s)
        | Kind::Def(s)
        | Kind::Defn(s)
        | Kind::Fn(s) => leaf(s),
        Kind::DefnPair(k, v) => format!("[{} {}]", self::node(k), self::node(v)),
        Kind::Form(k) => self::node(k),
    };
    let key = format!(":{}", node.key_name());
    let mut e: Vec<(&str, String)> = vec![(key.as_str(), value)];
    if let Some(a) = &node.anchor {
        e.push((":&", pr_str(a)));
    }
    if let Some(t) = &node.tag {
        e.push((":!", pr_str(t)));
    }
    if let Some(c) = node.cond {
        e.push((":|?", if c == Cond::Some { ":some".into() } else { ":truey".into() }));
    }
    // Upstream keeps positions on scalars and aliases only.
    let positioned = matches!(
        node.kind,
        Kind::Str(_)
            | Kind::Int(_)
            | Kind::Flt(_)
            | Kind::Bln(_)
            | Kind::Nil(_)
            | Kind::Key(_)
            | Kind::Alias(_)
            | Kind::BareAlias(_)
            | Kind::Expr(_)
            | Kind::XStr(_)
            | Kind::Clj(_)
    );
    let mut prefix = String::new();
    if node.data && matches!(node.kind, Kind::Map(_) | Kind::Seq(_)) {
        prefix.push('D');
    }
    if positioned {
        prefix.push_str(&pos(node.span));
    }
    map(prefix, e)
}

/// Every stage for one YS source, as upstream's nodes print in the same form:
/// `C` (composed) and `R` (resolved) lines per document, or the error.
pub fn source(src: &str) -> String {
    let groups = match crate::parse(src) {
        Ok(events) => crate::documents(events),
        Err(e) => return format!("PARSE ERROR {}", e.message),
    };
    let n = groups.len();
    let mut ctx = crate::Ctx::default();
    let mut out = Vec::new();
    for (i, events) in groups.into_iter().enumerate() {
        ctx.first = i == 0;
        ctx.last = i + 1 >= n;
        match crate::compose(&events, ctx) {
            Ok((doc, next)) => {
                ctx = next;
                let c = composed(&doc);
                let r = match crate::resolve(doc) {
                    Ok(ast) => node(&ast),
                    Err(e) => format!("ERROR {}", e.message),
                };
                out.push(format!("C {c}\nR {r}"));
            }
            Err(e) => out.push(format!("C ERROR {}", e.message)),
        }
    }
    out.join("\n")
}
