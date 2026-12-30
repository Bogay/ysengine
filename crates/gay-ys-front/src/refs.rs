// Ported from YAMLScript 0.3.7 (`yamlscript.references`),
// Copyright (c) 2022-2026 Ingy döt Net and contributors, MIT License.
// See NOTICE in this crate.

//! Expression references (`*name.key`, `*^.x`, `*-1`, `**0`) and YAML
//! aliases, lowered to reads of the document being built (`__`), of the
//! stream, or of named anchors.

use std::rc::Rc;
use std::sync::LazyLock;

use regex::Regex;

use crate::form::{self, K, Ref, Step, V, lst, sym, vect};
use crate::re::whole;
use crate::reader::{map_children, walk};

type R<T> = Result<T, String>;

static STEP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\.(?:[A-Za-z0-9_][A-Za-z0-9_-]*|[+-][0-9]+|\$|#|\?\??|!{1,2}|--|\+\+|@|>>>|>)|:[A-Za-z_][A-Za-z0-9_-]*\??",
    )
    .unwrap()
});
static CARETS: LazyLock<Regex> = LazyLock::new(|| whole(r"\*(\^+)([0-9]+)?([+-][0-9]*)?(.*)"));
static SIBLING: LazyLock<Regex> = LazyLock::new(|| whole(r"\*([+-][0-9]*)(.*)"));
static ALIAS: LazyLock<Regex> = LazyLock::new(|| whole(r"\*([A-Za-z0-9_][A-Za-z0-9_-]*)(.*)"));
static NAME: LazyLock<Regex> = LazyLock::new(|| whole(r"[A-Za-z0-9_][A-Za-z0-9_-]*"));
static NUMBER: LazyLock<Regex> = LazyLock::new(|| whole(r"[+-]?[0-9]+"));
/// `re-anchor`.
pub static ANCHOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\*~?([A-Za-z0-9_][A-Za-z0-9_-]*)").unwrap());
static PLAIN_BOOL: LazyLock<Regex> = LazyLock::new(|| whole(r"\(\+\+\+ (?:true|false)\)"));
static KNOWN_VALUE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^\(\+\+\+ (?:\(%|\{|\[|"|nil\)|[-+]?[0-9])"#).unwrap());
static KNOWN_LET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\(\+\+\+ \(let .*\] __\)\)$").unwrap());

fn special_call(part: &str) -> Option<&'static str> {
    Some(match part {
        "#" => "count",
        "?" => "truey?",
        "!" => "falsey?",
        "??" => "boolean",
        "!!" => "not",
        "--" => "dec+",
        "++" => "inc+",
        "@" => "deref",
        ">" | ">>>" => "DBG",
        _ => return None,
    })
}

/// `parse-reference`.
pub fn parse_reference(original: &str) -> R<V> {
    let invalid = || format!("Invalid reference syntax: {original}");
    let snapshot = original.starts_with("*~");
    let source = if snapshot {
        if original == "*~" { "*.".to_string() } else { format!("*{}", &original[2..]) }
    } else {
        original.to_string()
    };
    if snapshot && source.starts_with("**") {
        return Err(invalid());
    }
    let (kind, name, level, offset, body): (&'static str, Option<String>, usize, Option<String>, String) =
        if let Some(b) = source.strip_prefix("**") {
            ("stream", None, 0, None, b.to_string())
        } else if let Some(b) = source.strip_prefix("*/") {
            ("root", None, 0, None, format!(".{b}"))
        } else if source.starts_with("*^") {
            let c = CARETS.captures(&source).ok_or_else(invalid)?;
            let level = match c.get(2) {
                Some(d) => d.as_str().parse().map_err(|_| invalid())?,
                None => c[1].len(),
            };
            ("container", None, level, c.get(3).map(|m| m.as_str().to_string()), c[4].to_string())
        } else if source.starts_with("*+") || source.starts_with("*-") {
            let c = SIBLING.captures(&source).ok_or_else(invalid)?;
            ("container", None, 0, Some(c[1].to_string()), c[2].to_string())
        } else if source.starts_with("*.") || source.starts_with("*:") {
            ("container", None, 0, None, source[1..].to_string())
        } else {
            let c = ALIAS.captures(&source).ok_or_else(invalid)?;
            ("alias", Some(c[1].to_string()), 0, None, c[2].to_string())
        };
    let body = if body == "." || body.starts_with(".:") { body[1..].to_string() } else { body };
    let tokens: Vec<&str> = STEP.find_iter(&body).map(|m| m.as_str()).collect();
    if tokens.concat() != body {
        return Err(invalid());
    }
    let steps = tokens
        .into_iter()
        .map(|t| {
            let part = &t[1..];
            if t.starts_with(':') {
                Step::Call(part.to_string())
            } else if let Some(c) = special_call(part) {
                Step::Call(c.to_string())
            } else if part == "$" {
                Step::Last
            } else {
                Step::Lookup(part.to_string())
            }
        })
        .collect();
    let offset = match offset.as_deref() {
        None => None,
        Some("+") => Some(1),
        Some("-") => Some(-1),
        Some(o) => Some(o.parse::<i64>().map_err(|_| invalid())?),
    };
    Ok(K::Ref(Ref { source: original.to_string(), kind, name, level, offset, steps, snapshot }).v())
}

// ---------------------------------------------------------------------------
// Paths and the per-compile state.
// ---------------------------------------------------------------------------

/// A path step: a map key or a sequence index.
#[derive(Clone, Debug, PartialEq)]
pub enum P {
    Int(i64),
    Str(String),
    Key(String),
    Sym(String),
    Node(V),
    Nil,
}

impl P {
    fn is_int(&self) -> bool {
        matches!(self, P::Int(_))
    }
}

fn literal(p: &P) -> V {
    match p {
        P::Node(v) => v.clone(),
        P::Int(n) => form::int(*n),
        P::Str(s) | P::Sym(s) => form::string(s.clone()),
        P::Key(k) => form::string(format!(":{k}")),
        P::Nil => form::string(""),
    }
}

fn path_node(path: &[P]) -> V {
    vect(path.iter().map(literal).collect())
}

fn node_key(v: &V) -> P {
    match v.kind() {
        Some(K::Str(s)) => P::Str(s.clone()),
        Some(K::Int(n)) => P::Int(*n),
        Some(K::Key(k)) => P::Key(k.clone()),
        Some(K::Sym(s)) => P::Sym(s.clone()),
        _ => P::Nil,
    }
}

fn doc_symbol() -> V {
    sym("__")
}

fn stream_node() -> V {
    lst(vec![sym("stream")])
}

#[derive(Clone, Debug)]
pub struct Anchor {
    pub document: i64,
    pub path: Vec<P>,
    pub position_known: bool,
}

/// The state upstream keeps in dynamic vars while compiling a stream.
#[derive(Default)]
pub struct State {
    /// `*anchors*`: anchors of earlier documents, by name.
    pub anchors: Vec<(String, Anchor)>,
    /// `*used-anchors*`
    pub used: Vec<String>,
    /// `*document*`
    pub document: i64,
    /// `*document-result?*`
    pub result: bool,
    /// `*stream-size-known?*`
    pub size_known: bool,
}

/// `known-stream-size`.
pub fn known_stream_size(blocks: &[String]) -> Option<i64> {
    let mut size = 0;
    for b in blocks {
        if crate::re::blank(b) || PLAIN_BOOL.is_match(b) {
            continue;
        }
        if KNOWN_VALUE.is_match(b) || KNOWN_LET.is_match(b) {
            size += 1;
        } else {
            return None;
        }
    }
    Some(size)
}

/// `document-position`.
pub fn document_position(blocks: &[String]) -> i64 {
    known_stream_size(blocks).unwrap_or_else(|| blocks.iter().filter(|b| !crate::re::blank(b)).count() as i64)
}

#[derive(Clone, Debug, Default)]
struct Schema {
    seq: bool,
    size: usize,
    keys: Vec<P>,
    dynamic: bool,
}

#[derive(Clone, Default)]
struct Ctx {
    schema: Vec<(Vec<P>, Schema)>,
    anchors: Vec<(String, Anchor)>,
    path: Vec<P>,
    /// `nil` outside data documents.
    containers: Option<Vec<Vec<P>>>,
    marks: Vec<Vec<P>>,
    reads: Option<Vec<Vec<P>>>,
}

impl Ctx {
    fn schema(&self, path: &[P]) -> Option<&Schema> {
        self.schema.iter().find(|(p, _)| p == path).map(|(_, s)| s)
    }
}

#[derive(Clone, Debug, Default)]
struct Target {
    stream: bool,
    path: Option<Vec<P>>,
    alias: Option<String>,
    document: Option<i64>,
    dynamic: Option<(Vec<P>, P, Vec<P>, i64)>,
    missing: bool,
}

fn sibling_path(path: &[P], offset: i64, ctx: &Ctx) -> R<Target> {
    let parent: Vec<P> = path[..path.len().saturating_sub(1)].to_vec();
    let s = ctx.schema(&parent).cloned().unwrap_or_default();
    let key = path.last().cloned().unwrap_or(P::Nil);
    if s.dynamic {
        return Ok(Target { dynamic: Some((parent, key, path.to_vec(), offset)), ..Default::default() });
    }
    let index = if s.seq {
        match key {
            P::Int(i) => Some(i),
            _ => None,
        }
    } else {
        s.keys.iter().position(|k| *k == key).map(|i| i as i64)
    };
    let Some(index) = index else { return Err("Cannot resolve a sibling reference here".into()) };
    let target = index + offset;
    let size = if s.seq { s.size } else { s.keys.len() } as i64;
    if target >= 0 && target < size {
        let mut p = parent;
        p.push(if s.seq { P::Int(target) } else { s.keys[target as usize].clone() });
        Ok(Target { path: Some(p), ..Default::default() })
    } else {
        Ok(Target { missing: true, ..Default::default() })
    }
}

fn resolve_reference(r: &Ref, ctx: &Ctx, st: &State) -> R<Target> {
    let target = match r.kind {
        "stream" => Target { stream: true, path: Some(vec![]), ..Default::default() },
        "alias" => {
            let name = r.name.clone().unwrap_or_default();
            let local = ctx.anchors.iter().find(|(n, _)| *n == name).map(|(_, a)| a.clone());
            let global = st.anchors.iter().find(|(n, _)| *n == name).map(|(_, a)| a.clone());
            match (local, global) {
                (Some(a), _) => Target { path: Some(a.path), document: Some(a.document), ..Default::default() },
                (None, Some(a)) if a.document != st.document && a.position_known => {
                    Target { path: Some(a.path), document: Some(a.document), ..Default::default() }
                }
                _ => Target { alias: Some(name), ..Default::default() },
            }
        }
        "root" => match &ctx.containers {
            Some(_) => Target { path: Some(vec![]), ..Default::default() },
            None => return Err(format!("Reference requires a containing data collection: {}", r.source)),
        },
        _ => {
            let containers = ctx.containers.as_deref().unwrap_or(&[]);
            let index = containers.len() as i64 - r.level as i64 - 1;
            if index < 0 {
                return Err(format!(
                    "{}{}",
                    if containers.is_empty() {
                        "Reference requires a containing data collection: "
                    } else {
                        "Reference exceeds available ancestor depth: "
                    },
                    r.source
                ));
            }
            Target { path: Some(containers[index as usize].clone()), ..Default::default() }
        }
    };
    match (r.offset, &target.path) {
        (Some(offset), Some(_)) => {
            let n = ctx.path.len().saturating_sub(r.level);
            sibling_path(&ctx.path[..n], offset, ctx)
        }
        _ => Ok(target),
    }
}

fn actual_path(path: &[P], marks: &[Vec<P>]) -> V {
    let prefix = marks.iter().filter(|m| m.len() <= path.len() && path[..m.len()] == m[..]).max_by_key(|m| m.len());
    match prefix {
        Some(prefix) => {
            let base = lst(vec![sym("get"), sym("__positions"), path_node(prefix)]);
            let tail = &path[prefix.len()..];
            if tail.is_empty() { base } else { lst(vec![sym("into"), base, path_node(tail)]) }
        }
        None => path_node(path),
    }
}

fn read_path(base: V, path: &[P]) -> V {
    match path.len() {
        0 => base,
        1 => {
            let f = if matches!(path[0], P::Int(_) | P::Node(_)) { "nth" } else { "get" };
            lst(vec![sym(f), base, literal(&path[0])])
        }
        _ => lst(vec![sym("get-in"), base, path_node(path)]),
    }
}

fn local_read(path: &[P], marks: &[Vec<P>]) -> V {
    let actual = actual_path(path, marks);
    if actual == path_node(path) {
        return read_path(doc_symbol(), path);
    }
    if path.len() == 1 {
        let f = if path[0].is_int() { "nth" } else { "get" };
        return lst(vec![sym(f), doc_symbol(), lst(vec![sym("last"), actual])]);
    }
    lst(vec![sym("get-in"), doc_symbol(), actual])
}

fn lower_reference(r: &Ref, ctx: &mut Ctx, st: &State) -> R<V> {
    let target = resolve_reference(r, ctx, st)?;
    let foreign = target.document.is_some_and(|d| d != st.document);
    let base = if let Some(a) = &target.alias {
        lst(vec![sym("_**"), form::qts(a.clone())])
    } else if target.stream || foreign {
        stream_node()
    } else {
        doc_symbol()
    };
    let start: Option<Vec<P>> = if foreign {
        let mut p = vec![P::Int(target.document.unwrap())];
        p.extend(target.path.clone().unwrap_or_default());
        Some(p)
    } else {
        target.path.clone()
    };
    let mut path = start;
    let mut target = target;
    let mut first = true;
    let mut steps: &[Step] = &r.steps;
    loop {
        match steps.first() {
            Some(Step::Last)
                if r.kind == "container" && path.as_deref().and_then(|p| ctx.schema(p)).is_some_and(|s| s.seq) =>
            {
                let size = ctx.schema(path.as_deref().unwrap()).unwrap().size as i64;
                path.as_mut().unwrap().push(P::Int(size - 1));
            }
            Some(Step::Lookup(part)) => {
                let number = if NUMBER.is_match(part) { part.parse::<i64>().ok() } else { None };
                let relative = first && r.kind == "container" && number.is_some() && part.starts_with(['+', '-']);
                if relative {
                    target = sibling_path(&ctx.path.clone(), number.unwrap(), ctx)?;
                    path = target.path.clone();
                } else {
                    let index = match number {
                        Some(n) if r.kind == "stream" && n < 0 => {
                            if st.size_known {
                                P::Int(st.document + n)
                            } else {
                                P::Node(lst(vec![sym("add+"), lst(vec![sym("count"), stream_node()]), form::int(n)]))
                            }
                        }
                        Some(n) => P::Int(n),
                        None => P::Str(part.clone()),
                    };
                    path.get_or_insert_with(Vec::new).push(index);
                }
            }
            _ => break,
        }
        steps = &steps[1..];
        first = false;
    }
    let value = if target.missing {
        form::nil()
    } else if let Some((parent, key, node_path, offset)) = &target.dynamic {
        let k = if key.is_int() && !ctx.marks.is_empty() {
            lst(vec![sym("last"), actual_path(node_path, &ctx.marks)])
        } else {
            literal(key)
        };
        let base =
            lst(vec![sym("ys.v0.util/reference-sibling"), local_read(parent, &ctx.marks), k, form::int(*offset)]);
        read_path(base, path.as_deref().unwrap_or(&[]))
    } else if target.stream || foreign {
        read_path(base, path.as_deref().unwrap_or(&[]))
    } else if target.alias.is_some() {
        path.as_deref().unwrap_or(&[]).iter().fold(base, |acc, p| {
            let k = match p {
                P::Int(_) => literal(p),
                P::Str(s) | P::Sym(s) => form::qsym(s.clone()),
                other => literal(other),
            };
            lst(vec![sym("get+"), acc, k])
        })
    } else {
        local_read(path.as_deref().unwrap_or(&[]), &ctx.marks)
    };
    if let (Some(reads), false, Some(p)) = (ctx.reads.as_mut(), r.snapshot, &path) {
        if !foreign && !target.stream && !target.missing {
            reads.push(p.clone());
        }
    }
    let mut value = value;
    for step in steps {
        value = match step {
            Step::Call(name) => lst(vec![sym(name.clone()), value]),
            Step::Last => lst(vec![sym("last"), value]),
            Step::Lookup(part) => {
                let k =
                    if NUMBER.is_match(part) { form::int(part.parse().unwrap_or(0)) } else { form::qsym(part.clone()) };
                lst(vec![sym("get+"), value, k])
            }
        };
    }
    Ok(value)
}

fn lower_node(v: V, ctx: &mut Ctx, st: &State) -> R<V> {
    match v.kind() {
        Some(K::Ref(r)) => return lower_reference(&r.clone(), ctx, st),
        Some(K::Ali(name)) => {
            let r = parse_reference(&format!("*{name}"))?;
            return lower_node(r, ctx, st);
        }
        _ => {}
    }
    let mut err = None;
    let out = map_children(v, &mut |child| match lower_node(child, ctx, st) {
        Ok(c) => c,
        Err(e) => {
            err.get_or_insert(e);
            V::Nil
        }
    });
    match err {
        Some(e) => Err(e),
        None => Ok(out),
    }
}

fn is_reference(v: &V) -> bool {
    let mut found = false;
    walk(v, &mut |x| {
        if matches!(x.kind(), Some(K::Ref(_) | K::Ali(_))) {
            found = true;
        }
    });
    found
}

fn map_body(v: &V) -> Option<&Vec<V>> {
    match v.kind() {
        Some(K::Map(b) | K::DMap(b)) => Some(b),
        _ => None,
    }
}

fn map_pairs(v: &V) -> Vec<(V, V)> {
    let mut pairs = Vec::new();
    let body = map_body(v).cloned().unwrap_or_default();
    let mut i = 0;
    while i < body.len() {
        if body[i].is_list() {
            i += 1;
        } else {
            pairs.push((body[i].clone(), body.get(i + 1).cloned().unwrap_or_default()));
            i += 2;
        }
    }
    pairs
}

type Schemas = Vec<(Vec<P>, Schema)>;

fn index_document(node: &V, st: &mut State) -> (Schemas, Vec<(String, Anchor)>) {
    let mut schema = Vec::new();
    let mut anchors: Vec<(String, Anchor)> = Vec::new();
    fn visit(
        node: &V,
        path: Vec<P>,
        st: &State,
        schema: &mut Vec<(Vec<P>, Schema)>,
        anchors: &mut Vec<(String, Anchor)>,
    ) {
        if let Some(name) = node.node().and_then(|n| n.anchor.clone()) {
            let a = Anchor { document: st.document, path: path.clone(), position_known: st.size_known };
            match anchors.iter_mut().find(|(n, _)| *n == name) {
                Some(e) => e.1 = a,
                None => anchors.push((name, a)),
            }
        }
        if !node.data() {
            return;
        }
        if let Some(items) = node.vec_items() {
            schema.push((
                path.clone(),
                Schema {
                    seq: true,
                    size: items.len(),
                    keys: vec![],
                    dynamic: items.iter().any(|c| c.dmap().is_some()),
                },
            ));
            for (i, child) in items.iter().enumerate() {
                let mut p = path.clone();
                p.push(P::Int(i as i64));
                visit(child, p, st, schema, anchors);
            }
        } else {
            let pairs = map_pairs(node);
            schema.push((
                path.clone(),
                Schema {
                    seq: false,
                    size: 0,
                    keys: pairs.iter().map(|(k, _)| node_key(k)).collect(),
                    dynamic: node.dmap().is_some(),
                },
            ));
            for (k, v) in &pairs {
                let mut p = path.clone();
                p.push(node_key(k));
                visit(v, p, st, schema, anchors);
            }
        }
    }
    visit(node, vec![], st, &mut schema, &mut anchors);
    if st.result {
        for (name, a) in &anchors {
            match st.anchors.iter_mut().find(|(n, _)| n == name) {
                Some(e) => e.1 = a.clone(),
                None => st.anchors.push((name.clone(), a.clone())),
            }
        }
    }
    (schema, anchors)
}

struct Task {
    path: Vec<P>,
    containers: Vec<Vec<P>>,
    merge: bool,
    value: V,
    reads: Vec<Vec<P>>,
    deps: Vec<usize>,
}

fn strip_anchors(v: V) -> V {
    let v = match v {
        V::N(mut n_rc) => {
            let n = Rc::make_mut(&mut n_rc);
            n.anchor = None;
            V::N(n_rc)
        }
        v => v,
    };
    // Upstream's `strip` walks maps and vectors only; a `dmap` body is a
    // seq after the transformer, so anchors inside it stay.
    if v.dmap().is_some() {
        return v;
    }
    map_children(v, &mut strip_anchors)
}

fn path_str(p: &[P]) -> String {
    let parts: Vec<String> = p
        .iter()
        .map(|x| match x {
            P::Int(i) => i.to_string(),
            P::Str(s) | P::Sym(s) => s.clone(),
            P::Key(k) => format!(":{k}"),
            P::Node(v) => v.pr(),
            P::Nil => String::new(),
        })
        .collect();
    format!("/{}", parts.join("/"))
}

fn dependency_order(tasks: &[Task]) -> R<Vec<usize>> {
    let mut remaining: Vec<usize> = (0..tasks.len()).collect();
    let mut done: Vec<usize> = Vec::new();
    let mut order = Vec::new();
    while !remaining.is_empty() {
        match remaining.iter().position(|&id| tasks[id].deps.iter().all(|d| done.contains(d))) {
            Some(i) => {
                let id = remaining.remove(i);
                done.push(id);
                order.push(id);
            }
            None => {
                let cycle = cycle_path(tasks, &remaining);
                let names: Vec<String> = cycle.iter().map(|&id| path_str(&tasks[id].path)).collect();
                return Err(format!("Circular deferred dependency: {}", names.join(" -> ")));
            }
        }
    }
    Ok(order)
}

fn cycle_path(tasks: &[Task], remaining: &[usize]) -> Vec<usize> {
    let mut sorted = remaining.to_vec();
    sorted.sort();
    let mut todo: Vec<(usize, Vec<usize>, Vec<usize>)> = sorted.iter().rev().map(|&id| (id, vec![], vec![])).collect();
    while let Some((id, path, active)) = todo.pop() {
        if active.contains(&id) {
            let start = path.iter().position(|&x| x == id).unwrap_or(0);
            let mut cycle = path[start..].to_vec();
            cycle.push(id);
            return cycle;
        }
        let mut next: Vec<usize> = tasks[id].deps.iter().copied().filter(|d| remaining.contains(d)).collect();
        next.sort();
        next.dedup();
        for d in next.into_iter().rev() {
            let mut p = path.clone();
            p.push(id);
            let mut a = active.clone();
            a.push(id);
            todo.push((d, p, a));
        }
    }
    vec![]
}

fn qts_or_str(name: &str) -> V {
    if NAME.is_match(name) { form::qts(name) } else { form::string(name) }
}

#[allow(clippy::too_many_arguments, reason = "a recursive walk: half is where it is, half what it gathers")]
fn collect(
    node: V,
    path: Vec<P>,
    containers: Vec<Vec<P>>,
    base_ctx: &Ctx,
    strip: bool,
    active: bool,
    tasks: &mut Vec<Task>,
    marks: &mut Vec<Vec<P>>,
    st: &State,
) -> R<V> {
    let mut ctx = base_ctx.clone();
    ctx.path = path.clone();
    ctx.containers = Some(containers.clone());
    let mut node = node;
    if strip {
        if let Some(n) = node.node_mut() {
            n.anchor = None;
        }
    }
    if node.data() && node.vec_items().is_some() {
        let dynamic = base_ctx.schema(&path).is_some_and(|s| s.dynamic);
        let mut inner = containers.clone();
        inner.push(path.clone());
        let items = node.vec_items().unwrap().clone();
        let mut out = Vec::with_capacity(items.len());
        for (i, child) in items.into_iter().enumerate() {
            let mut child_path = path.clone();
            child_path.push(P::Int(i as i64));
            let child = collect(child, child_path.clone(), inner.clone(), base_ctx, strip, active, tasks, marks, st)?;
            if active && dynamic && child.dmap().is_none() {
                marks.push(child_path.clone());
                out.push(lst(vec![sym("ys.v0.util/reference-mark"), path_node(&child_path), child]));
            } else {
                out.push(child);
            }
        }
        if let Some(n) = node.node_mut() {
            n.k = K::Vec(out);
        }
        return Ok(node);
    }
    if node.data() && map_body(&node).is_some() {
        let mut inner = containers.clone();
        inner.push(path.clone());
        let is_map = matches!(node.kind(), Some(K::Map(_)));
        let body = map_body(&node).unwrap().clone();
        let mut new = Vec::with_capacity(body.len());
        let mut i = 0;
        while i < body.len() {
            if body[i].is_list() {
                new.push(lower_node(body[i].clone(), &mut ctx, st)?);
                i += 1;
            } else if node_key(&body[i]) == P::Key("-<<".into()) {
                tasks.push(Task {
                    path: path.clone(),
                    containers: inner.clone(),
                    merge: true,
                    value: body.get(i + 1).cloned().unwrap_or_default(),
                    reads: vec![],
                    deps: vec![],
                });
                i += 2;
            } else {
                let key = body[i].clone();
                let value = body.get(i + 1).cloned().unwrap_or_default();
                let mut p = path.clone();
                p.push(node_key(&key));
                let value = collect(value, p, inner.clone(), base_ctx, strip, active, tasks, marks, st)?;
                new.push(key);
                new.push(value);
                i += 2;
            }
        }
        if let Some(n) = node.node_mut() {
            n.k = if is_map { K::Map(new) } else { K::DMap(new) };
            if n.tag.as_deref() == Some("+merge") {
                n.tag = None;
            }
        }
        return Ok(node);
    }
    if is_reference(&node) {
        tasks.push(Task { path, containers, merge: false, value: node, reads: vec![], deps: vec![] });
        return Ok(form::nil());
    }
    Ok(node)
}

fn lower_document(node: V, st: &mut State) -> R<V> {
    let (schema, anchors) = index_document(&node, st);
    let active = is_reference(&node);
    let ctx =
        Ctx { schema, anchors: anchors.clone(), path: vec![], containers: Some(vec![]), marks: vec![], reads: None };
    let strip = active || (st.result && st.size_known && anchors.iter().any(|(n, _)| st.used.contains(n)));
    let mut tasks = Vec::new();
    let mut marks = Vec::new();
    let base = if active {
        collect(node, vec![], vec![], &ctx, strip, active, &mut tasks, &mut marks, st)?
    } else if strip {
        strip_anchors(node)
    } else {
        node
    };
    for t in tasks.iter_mut() {
        let mut c = ctx.clone();
        c.path = t.path.clone();
        c.containers = Some(t.containers.clone());
        c.marks = marks.clone();
        c.reads = Some(vec![]);
        t.value = lower_node(std::mem::take(&mut t.value), &mut c, st)?;
        t.reads = c.reads.unwrap_or_default();
    }
    let paths: Vec<Vec<P>> = tasks.iter().map(|t| t.path.clone()).collect();
    for t in tasks.iter_mut() {
        t.deps = paths
            .iter()
            .enumerate()
            .filter(|(_, other)| {
                t.reads.iter().any(|r| {
                    (r.len() <= other.len() && other[..r.len()] == r[..])
                        || (other.len() <= r.len() && r[..other.len()] == other[..])
                })
            })
            .map(|(i, _)| i)
            .collect();
    }
    let mut bindings = Vec::new();
    for index in dependency_order(&tasks)? {
        let t = &tasks[index];
        let actual = actual_path(&t.path, &marks);
        let dynamic = actual != path_node(&t.path);
        let single = t.path.len() == 1;
        let key = if single {
            if dynamic { lst(vec![sym("last"), actual.clone()]) } else { literal(&t.path[0]) }
        } else {
            actual.clone()
        };
        let value = if t.merge {
            lst(vec![
                sym("fn"),
                vect(vec![sym("value")]),
                lst(vec![sym("merge-omap"), sym("value"), t.value.clone(), sym("value")]),
            ])
        } else {
            t.value.clone()
        };
        let f = if t.path.is_empty() {
            if t.merge { lst(vec![value, doc_symbol()]) } else { value }
        } else {
            let op = match (t.merge, single) {
                (true, true) => "update",
                (true, false) => "update-in",
                (false, true) => "assoc",
                (false, false) => "assoc-in",
            };
            lst(vec![sym(op), doc_symbol(), key, value])
        };
        bindings.push(doc_symbol());
        bindings.push(f);
    }
    let mut anchor_binds = Vec::new();
    if active && (!st.result || !st.size_known) {
        for (name, a) in &anchors {
            anchor_binds.push(sym("_"));
            anchor_binds.push(lst(vec![sym("_&"), qts_or_str(name), local_read(&a.path, &marks)]));
        }
    }
    let mut initial = if marks.is_empty() {
        vec![doc_symbol(), base.clone()]
    } else {
        vec![
            vect(vec![doc_symbol(), sym("__positions")]),
            lst(vec![sym("ys.v0.util/reference-positions"), base.clone()]),
        ]
    };
    if tasks.is_empty() {
        return Ok(base);
    }
    initial.extend(bindings);
    initial.extend(anchor_binds);
    Ok(lst(vec![sym("let"), vect(initial), doc_symbol()]))
}

/// `references/transform`.
pub fn transform(node: V, result: bool, st: &mut State) -> R<V> {
    if node.data() {
        let saved = st.result;
        st.result = result;
        let out = lower_document(node, st);
        st.result = saved;
        return out;
    }
    if let Some(items) = node.xmap() {
        let mut out = Vec::with_capacity(items.len());
        for pair in items.chunks_exact(2) {
            let k_result = result && pair[0].sym_plain() == Some("=>");
            out.push(transform(pair[0].clone(), false, st)?);
            out.push(transform(pair[1].clone(), k_result, st)?);
        }
        let mut node = node;
        if let Some(n) = node.node_mut() {
            n.k = K::XMap(out);
        }
        return Ok(node);
    }
    if matches!(node.kind(), Some(K::Ref(_) | K::Ali(_))) {
        return lower_node(node, &mut Ctx::default(), st);
    }
    let mut err = None;
    let out = map_children(node, &mut |c| match transform(c, false, st) {
        Ok(c) => c,
        Err(e) => {
            err.get_or_insert(e);
            V::Nil
        }
    });
    match err {
        Some(e) => Err(e),
        None => Ok(out),
    }
}
