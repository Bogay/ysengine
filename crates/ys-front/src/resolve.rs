// Ported from YAMLScript 0.3.7, Copyright (c) 2022-2026 Ingy döt Net and
// contributors, MIT License. See NOTICE in this crate.

//! Tag every composed node with how YS reads it (a port of
//! `yamlscript.resolver`). Code mode, data mode and bare YAML mode each have
//! their own rules; `!`, `::` keys and the `!ys` tags switch between them.

use crate::ast::{Kind, Node};
use crate::compose::{CKind, CNode, Composed, Cond, Mode};
use crate::events::Style;
use crate::re::{self, blank};
use crate::{Error, Span};

type Result<T> = std::result::Result<T, Error>;

/// Resolve a composed document into the YS AST.
pub fn resolve(doc: Composed) -> Result<Node> {
    match doc.mode {
        Mode::Code => {
            check_code_top_preamble_forms(&doc.node)?;
            resolve_code_node(doc.node)
        }
        Mode::Data => resolve_data_node_top(doc.node),
        Mode::Bare => resolve_bare_node(doc.node),
    }
}

fn die<T>(msg: impl Into<String>, span: Option<Span>) -> Result<T> {
    Err(Error::resolve(msg.into(), span))
}

/// How diagnostics spell a tag: `!foo`, `!!str`.
fn tagp(tag: &str) -> String {
    format!("!{}", re::YAML_TAG.replace(tag, "!"))
}

/// A leaf node with the composed node's anchor, conditional flag and place.
fn leaf(node: &CNode, kind: Kind) -> Node {
    Node { kind, anchor: node.anchor.clone(), tag: None, cond: node.cond, data: false, span: node.span }
}

fn scalar_value(node: &CNode) -> (Style, &str) {
    match &node.kind {
        CKind::Scalar { style, value } => (*style, value),
        _ => unreachable!("not a scalar"),
    }
}

fn pairs(items: Vec<CNode>) -> Vec<(CNode, CNode)> {
    let mut out = Vec::with_capacity(items.len() / 2);
    let mut it = items.into_iter();
    while let (Some(k), Some(v)) = (it.next(), it.next()) {
        out.push((k, v));
    }
    out
}

fn map_items(node: &CNode) -> Option<&Vec<CNode>> {
    match &node.kind {
        CKind::Map { items, .. } => Some(items),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Ty {
    Str,
    Int,
    Flt,
    Bln,
    Nil,
    Key,
}

fn typed(ty: Ty, value: &str) -> Kind {
    let v = value.to_string();
    match ty {
        Ty::Str => Kind::Str(v),
        Ty::Int => Kind::Int(v),
        Ty::Flt => Kind::Flt(v),
        Ty::Bln => Kind::Bln(v),
        Ty::Nil => Kind::Nil(v),
        Ty::Key => Kind::Key(v),
    }
}

/// The core-schema type of an untagged plain scalar.
fn resolve_plain_scalar(value: &str) -> Ty {
    if re::INT.is_match(value) {
        Ty::Int
    } else if re::FLOAT.is_match(value) || re::INF_NAN.is_match(value) {
        Ty::Flt
    } else if re::BOOL.is_match(value) {
        Ty::Bln
    } else if re::NULL.is_match(value) {
        Ty::Nil
    } else if re::KEYWORD.is_match(value) {
        Ty::Key
    } else {
        Ty::Str
    }
}

// ---------------------------------------------------------------------------
// Compact code keys and the data-mode preamble.
// ---------------------------------------------------------------------------

fn compact_code_key(text: Option<&str>) -> bool {
    text.is_some_and(|t| t.chars().count() > 2 && t.starts_with("::"))
}

fn compact_assignment_key(text: Option<&str>) -> bool {
    compact_code_key(text) && re::DEFK.is_match(&text.unwrap()[2..])
}

fn die_compact_assignment<T>(text: &str, span: Option<Span>) -> Result<T> {
    die(format!("Compact assignment '{text}:' is not allowed; use '{}:' instead", &text[2..]), span)
}

fn die_compact_code_pair<T>(text: &str, span: Option<Span>) -> Result<T> {
    die(format!("Compact code pair '{text}:' is only allowed in a data-mode preamble"), span)
}

fn check_code_top_preamble_forms(node: &CNode) -> Result<()> {
    if let Some(items) = map_items(node) {
        for key in items.iter().step_by(2) {
            let text = key.plain();
            if text == Some(":") {
                return die("Standalone '::' is only allowed in data mode", key.span);
            }
            if compact_assignment_key(text) {
                return die_compact_assignment(text.unwrap(), key.span);
            }
            if compact_code_key(text) {
                return die_compact_code_pair(text.unwrap(), key.span);
            }
        }
    }
    Ok(())
}

fn check_data_compact_key(key: &CNode) -> Result<()> {
    let text = key.plain();
    if compact_code_key(text) {
        if compact_assignment_key(text) {
            return die_compact_assignment(text.unwrap(), key.span);
        }
        return die_compact_code_pair(text.unwrap(), key.span);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Mode switches written into pair keys.
// ---------------------------------------------------------------------------

/// `key: !tag` after a `key::` swap moves the swap onto the tag.
fn check_double_colon_with_tag(key: &mut CNode, val: &mut CNode) -> Result<()> {
    let (Some(text), Some(tag)) = (key.plain(), val.tag.as_deref()) else { return Ok(()) };
    if re::ENDS_COLON.is_match(text) && re::STARTS_WORD.is_match(tag) {
        if tag.ends_with(':') {
            return die(format!("Tag '!{tag}' can't end with ':' after '::' key"), val.span);
        }
        let text = re::COLON_SPACE.replace_all(text, "").into_owned();
        let tag = format!("{tag}:");
        key.set_plain(text);
        val.tag = Some(tag);
    }
    Ok(())
}

/// `key:?` and `key:??` pairs (data mode only).
fn check_conditional_pair(key: &mut CNode, val: &mut CNode) -> Result<()> {
    let Some(text) = key.plain() else { return Ok(()) };
    if let Some(suffix) = re::COND_SUFFIX.find(text) {
        let suffix = suffix.as_str().to_string();
        if val.tag.is_some() {
            return die(format!("Can't specify tag on value of '{suffix}' pair"), val.span);
        }
        let text = re::COND_SUFFIX_SPACE.replace_all(text, "").into_owned();
        key.set_plain(text);
        key.cond = Some(if suffix == ":??" { Cond::Some } else { Cond::Truey });
        val.tag = Some(String::new());
    } else if re::BAD_KEY_SUFFIX.is_match(text) {
        return die(
            format!("Invalid key suffix in '{text}'.\nQuote the key if you meant it as a string literal."),
            key.span,
        );
    }
    Ok(())
}

/// `key::` switches the value between code and data mode.
fn check_mode_swap(key: &mut CNode, val: &mut CNode) -> Result<()> {
    check_double_colon_with_tag(key, val)?;
    let Some(text) = key.plain() else { return Ok(()) };
    if re::ENDS_COLON.is_match(text) {
        if re::ENDS_COLON_COLON.is_match(text) {
            let text = re::COLON_COLON_SPACE.replace_all(text, "").into_owned();
            key.set_plain(text);
        } else if val.tag.is_some() {
            return die("Can't specify tag on value of '::' pair", val.span);
        } else {
            let text = re::COLON_SPACE.replace_all(text, "").into_owned();
            key.set_plain(text);
            val.tag = Some(String::new());
        }
    }
    Ok(())
}

/// `key:::` gives a value whose collections are data and whose scalars are
/// code. Returns whether the pair is one.
fn check_code_value_mode(key: &mut CNode, val: &CNode) -> Result<bool> {
    let Some(text) = key.plain() else { return Ok(false) };
    let base = re::COLON_COLON_SPACE.replace_all(text, "").into_owned();
    let swap = re::ENDS_COLON_COLON.is_match(text) && !blank(&base);
    if swap && !(val.is_map() || val.is_seq()) {
        return die("Code-value mode requires a mapping or sequence", val.span);
    }
    if swap {
        key.set_plain(base);
    }
    Ok(swap)
}

// ---------------------------------------------------------------------------
// Explicit YAML core tags (`!!str`, `!!int`, `!!map`, ...).
// ---------------------------------------------------------------------------

fn check_core(tag: &str, ty: Ty, value: &str, mode: &str, span: Option<Span>) -> Result<Ty> {
    let ok = match ty {
        Ty::Int => re::INT.is_match(value),
        Ty::Flt => re::FLOAT.is_match(value),
        Ty::Bln => re::BOOL.is_match(value),
        Ty::Nil => re::NULL.is_match(value),
        _ => true,
    };
    if ok {
        Ok(ty)
    } else {
        die(format!("Invalid value for {mode} mode scalar with tag {}: '{value}'", tagp(tag)), span)
    }
}

fn resolve_yaml_tagged(node: CNode, tag: &str, mode: &str) -> Result<Node> {
    match &node.kind {
        CKind::Map { .. } => {
            if tag == "tag:yaml.org,2002:map" {
                resolve_bare_mapping(node)
            } else {
                die(format!("Invalid tag for {mode} mode mapping: {}", tagp(tag)), node.span)
            }
        }
        CKind::Seq { .. } => {
            if tag == "tag:yaml.org,2002:seq" {
                resolve_bare_sequence(node)
            } else {
                die(format!("Invalid tag for {mode} mode sequence: {}", tagp(tag)), node.span)
            }
        }
        CKind::Scalar { value, .. } => {
            let ty = match tag.strip_prefix("tag:yaml.org,2002:").unwrap_or("") {
                "str" => Ty::Str,
                "int" => check_core(tag, Ty::Int, value, mode, node.span)?,
                "float" => check_core(tag, Ty::Flt, value, mode, node.span)?,
                "bool" => check_core(tag, Ty::Bln, value, mode, node.span)?,
                "null" => check_core(tag, Ty::Nil, value, mode, node.span)?,
                "map" | "seq" => {
                    return die(format!("Invalid tag for {mode} mode scalar: {}", tagp(tag)), node.span);
                }
                // Code mode has no default case upstream.
                _ if mode == "code" => return die(format!("No matching clause: {tag}"), node.span),
                _ => {
                    return die(format!("Invalid tag for {mode} mode scalar: {}", tagp(tag)), node.span);
                }
            };
            let kind = typed(ty, value);
            Ok(leaf(&node, kind))
        }
        CKind::Alias(_) => die("No matching clause: :ali", node.span),
    }
}

// ---------------------------------------------------------------------------
// Code mode.
// ---------------------------------------------------------------------------

fn alias(node: &CNode) -> Node {
    let CKind::Alias(name) = &node.kind else { unreachable!() };
    leaf(node, Kind::Alias(name.clone()))
}

fn resolve_code_scalar(node: CNode) -> Result<Node> {
    let (style, value) = scalar_value(&node);
    let kind = match style {
        Style::Plain => {
            // A leading `+` or `:` that escapes a YAML indicator goes.
            if re::PLUS_ESC.is_match(value) || re::COLON_ESC.is_match(value) {
                let mut chars = value.chars();
                chars.next();
                Kind::Expr(chars.as_str().to_string())
            } else {
                Kind::Expr(value.to_string())
            }
        }
        Style::Double | Style::Literal => Kind::XStr(value.to_string()),
        Style::Single => Kind::Str(value.to_string()),
        Style::Folded => return die("Folded scalars not allowed in code mode", node.span),
    };
    Ok(leaf(&node, kind))
}

fn resolve_code_node(mut node: CNode) -> Result<Node> {
    let tag = node.tag.take();
    let Some(tag) = tag else {
        return match &node.kind {
            CKind::Scalar { .. } => resolve_code_scalar(node),
            CKind::Map { .. } => resolve_code_mapping(node),
            CKind::Seq { .. } => resolve_code_sequence(&node),
            CKind::Alias(_) => Ok(alias(&node)),
        };
    };
    if tag == "clj" {
        if let CKind::Scalar { value, .. } = &node.kind {
            let kind = Kind::Clj(value.clone());
            return Ok(leaf(&node, kind));
        }
    }
    if tag.is_empty() || tag == "data" {
        return match &node.kind {
            CKind::Map { .. } => resolve_data_mapping(node, ValueMode::Data),
            CKind::Seq { .. } => resolve_data_sequence(node),
            CKind::Scalar { .. } => resolve_data_node(node),
            CKind::Alias(_) => Ok(alias(&node)),
        };
    }
    if tag == "bare" {
        return match &node.kind {
            CKind::Map { .. } => resolve_bare_mapping(node),
            CKind::Seq { .. } => resolve_bare_sequence(node),
            CKind::Scalar { .. } => resolve_bare_node(node),
            CKind::Alias(_) => die("No matching clause: :ali", node.span),
        };
    }
    if re::CALL_TAG.is_match(&tag) {
        return Ok(if let Some(t) = tag.strip_suffix(':') {
            with_tag(resolve_data_node(node)?, t)
        } else {
            with_tag(resolve_code_node(node)?, &tag)
        });
    }
    if re::YAML_TAG.is_match(&tag) {
        return resolve_yaml_tagged(node, &tag, "code");
    }
    die(format!("Invalid tag for code mode node: {}", tagp(&tag)), node.span)
}

fn with_tag(mut node: Node, tag: &str) -> Node {
    node.tag = Some(tag.to_string());
    node
}

fn resolve_code_sequence(node: &CNode) -> Result<Node> {
    die("Sequences (block and flow) not allowed in code mode", node.span)
}

fn resolve_code_mapping(node: CNode) -> Result<Node> {
    let CKind::Map { flow, items } = node.kind else { unreachable!() };
    if flow {
        return die("Flow mappings not allowed in code mode", node.span);
    }
    let mut xmap = Vec::with_capacity(items.len());
    for (key, val) in pairs(items) {
        let [k, v] = resolve_code_pair(key, val)?;
        xmap.push(k);
        xmap.push(v);
    }
    // A mapping whose first key is `defn ...` (upstream keeps this case).
    if xmap.len() >= 2 && xmap[0].expr().is_some_and(|k| re::DFNK.is_match(k)) {
        let mut it = xmap.into_iter();
        let (k, v) = (it.next().unwrap(), it.next().unwrap());
        return Ok(Node::new(Kind::DefnPair(Box::new(k), Box::new(v)), node.span));
    }
    let mut out = Node::new(Kind::XMap(xmap), node.span);
    out.anchor = node.anchor;
    Ok(out)
}

fn resolve_code_pair(mut key: CNode, mut val: CNode) -> Result<[Node; 2]> {
    if compact_assignment_key(key.plain()) {
        return die_compact_assignment(key.plain().unwrap(), key.span);
    }
    let code_value = check_code_value_mode(&mut key, &val)?;
    if !code_value {
        check_mode_swap(&mut key, &mut val)?;
    }
    let k = resolve_code_node(key)?;
    let v = if code_value { resolve_code_value_node(val)? } else { resolve_code_node(val)? };
    Ok(tag_pair(k, v))
}

/// The code-mode pair taggers, first match wins (`tag-str`, `tag-fn`,
/// `tag-def`, `tag-defn`, `tag-fmap`, `tag-form`).
fn tag_pair(mut key: Node, mut val: Node) -> [Node; 2] {
    // "string": as a pair is just the string.
    if let Kind::XStr(s) | Kind::Str(s) = &key.kind {
        if val.expr() == Some("") {
            return [Node::new(Kind::Str(s.clone()), None), Node::new(Kind::Nothing, None)];
        }
    }
    if let Some(k) = key.expr() {
        let k = k.to_string();
        if re::AFNK.is_match(&k) {
            return [Node::new(Kind::Fn(k), key.span), val];
        }
        if re::DEFK.is_match(&k) {
            return [Node::new(Kind::Def(k), key.span), val];
        }
        if re::DFNK.is_match(&k) {
            return [Node::new(Kind::Defn(k), key.span), val];
        }
        let fmap_key =
            re::ENDS_SPACE_PERCENT.is_match(&k) || k == "cond" || re::COND_FP.is_match(&k) || re::CASE.is_match(&k);
        if fmap_key && matches!(val.kind, Kind::XMap(_)) {
            key.kind = Kind::Expr(re::ENDS_SPACE_PERCENT.replace_all(&k, "").into_owned());
            let Kind::XMap(items) = std::mem::replace(&mut val.kind, Kind::Nothing) else { unreachable!() };
            val.kind = Kind::FMap(items);
            return [key, val];
        }
        let form_val = matches!(val.kind, Kind::Expr(_) | Kind::Str(_) | Kind::XStr(_) | Kind::XMap(_));
        if form_val && re::ENDS_SPACE_BAR.is_match(&k) {
            key.kind = Kind::Expr(re::ENDS_SPACE_BAR.replace_all(&k, "").into_owned());
            return [Node::new(Kind::Form(Box::new(key)), None), val];
        }
    }
    [key, val]
}

// ---------------------------------------------------------------------------
// Code-value mode: data collections whose scalars are code.
// ---------------------------------------------------------------------------

fn resolve_code_value_node(mut node: CNode) -> Result<Node> {
    let Some(tag) = node.tag.take() else {
        return match &node.kind {
            CKind::Scalar { .. } => resolve_code_node(node),
            CKind::Map { .. } => resolve_data_mapping(node, ValueMode::CodeValue),
            CKind::Seq { .. } => {
                let CKind::Seq { items, .. } = node.kind else { unreachable!() };
                let items = items.into_iter().map(resolve_code_value_node).collect::<Result<Vec<_>>>()?;
                let mut out = Node::new(Kind::Seq(items), node.span);
                out.anchor = node.anchor;
                Ok(out)
            }
            CKind::Alias(_) => Ok(alias(&node)),
        };
    };
    if tag.is_empty() || tag == "data" {
        resolve_data_node(node)
    } else if tag == "code" {
        resolve_code_node(node)
    } else if re::CALL_TAG.is_match(&tag) {
        Ok(if let Some(t) = tag.strip_suffix(':') {
            with_tag(resolve_data_node(node)?, t)
        } else {
            with_tag(resolve_code_value_node(node)?, &tag)
        })
    } else {
        node.tag = Some(tag);
        resolve_code_node(node)
    }
}

// ---------------------------------------------------------------------------
// Data mode.
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum ValueMode {
    Data,
    CodeValue,
}

fn resolve_data_mapping(node: CNode, value_mode: ValueMode) -> Result<Node> {
    let CKind::Map { items, .. } = node.kind else { unreachable!() };
    let merge = items.iter().step_by(2).any(|k| k.plain().is_some_and(|t| re::MERGE_KEY.is_match(t)));
    let mut map = Vec::with_capacity(items.len());
    for (mut key, mut val) in pairs(items) {
        check_data_compact_key(&key)?;
        let code_value = check_code_value_mode(&mut key, &val)?;
        let okey = key.plain().map(str::to_string);
        let conditional = !code_value && okey.as_deref().is_some_and(|t| re::COND_SUFFIX.is_match(t));
        if !code_value {
            check_conditional_pair(&mut key, &mut val)?;
            check_mode_swap(&mut key, &mut val)?;
        }
        let key_str = key.plain().map(str::to_string);
        let (mut k, v) = match key_str.as_deref() {
            Some(ks) if re::DEFK.is_match(ks) => {
                let k = Node::new(Kind::Def(ks.to_string()), key.span);
                let v = if code_value { resolve_code_value_node(val)? } else { resolve_code_node(val)? };
                (k, v)
            }
            Some(ks) if re::COLON_CODE_KEY.is_match(ks) => {
                let k = resolve_code_node(key)?;
                let v = if code_value {
                    resolve_code_value_node(val)?
                } else if okey.as_deref().is_some_and(|t| t.ends_with(':')) {
                    val.tag = None;
                    resolve_data_node(val)?
                } else {
                    resolve_code_node(val)?
                };
                (k, v)
            }
            _ => {
                let k = resolve_data_node(key)?;
                let v = if conditional || (!code_value && value_mode == ValueMode::Data) {
                    resolve_data_node(val)?
                } else {
                    resolve_code_value_node(val)?
                };
                (k, v)
            }
        };
        if key_str.as_deref() == Some("<<") {
            k = Node::new(Kind::Key(":-<<".into()), None);
        }
        map.push(k);
        map.push(v);
    }
    let mut out = Node::new(Kind::Map(map), node.span);
    out.anchor = node.anchor;
    out.data = true;
    if merge {
        out.tag = Some("+merge".into());
    }
    Ok(out)
}

fn resolve_data_sequence(node: CNode) -> Result<Node> {
    let CKind::Seq { items, .. } = node.kind else { unreachable!() };
    let items = items.into_iter().map(resolve_data_node).collect::<Result<Vec<_>>>()?;
    let mut out = Node::new(Kind::Seq(items), node.span);
    out.anchor = node.anchor;
    out.data = true;
    Ok(out)
}

fn resolve_data_node(mut node: CNode) -> Result<Node> {
    let Some(tag) = node.tag.take() else {
        return match &node.kind {
            CKind::Scalar { style, value } => {
                let ty = if *style == Style::Plain { resolve_plain_scalar(value) } else { Ty::Str };
                let kind = typed(ty, value);
                Ok(leaf(&node, kind))
            }
            CKind::Map { .. } => resolve_data_mapping(node, ValueMode::Data),
            CKind::Seq { .. } => resolve_data_sequence(node),
            CKind::Alias(_) => Ok(alias(&node)),
        };
    };
    if tag.is_empty() || tag == "code" {
        return match &node.kind {
            CKind::Map { .. } => resolve_code_mapping(node),
            CKind::Seq { .. } => resolve_code_sequence(&node),
            CKind::Scalar { .. } => resolve_code_node(node),
            CKind::Alias(_) => Ok(alias(&node)),
        };
    }
    // Upstream tests call tags before `bare`, so `!bare` is a call here.
    if re::CALL_TAG.is_match(&tag) {
        return Ok(if let Some(t) = tag.strip_suffix(':') {
            with_tag(resolve_code_node(node)?, t)
        } else {
            with_tag(resolve_data_node(node)?, &tag)
        });
    }
    if re::YAML_TAG.is_match(&tag) {
        return resolve_yaml_tagged(node, &tag, "data");
    }
    die(format!("Invalid tag for data mode node: {}", tagp(&tag)), node.span)
}

fn data_preamble_pair(key: &CNode) -> bool {
    let text = key.plain();
    matches!(text, Some(":" | "=>")) || text.is_some_and(|t| re::DEFK.is_match(t)) || compact_code_key(text)
}

fn resolve_data_preamble_pair(mut key: CNode, val: CNode) -> Result<Vec<Node>> {
    let text = key.plain().map(str::to_string);
    match text.as_deref() {
        Some(":" | "=>") => {
            let v = resolve_code_node(val)?;
            Ok(match v.kind {
                Kind::XMap(items) => items,
                _ => vec![Node::new(Kind::Expr("=>".into()), None), v],
            })
        }
        Some(t) if compact_code_key(Some(t)) => {
            key.set_plain(t[2..].to_string());
            Ok(resolve_code_pair(key, val)?.into())
        }
        _ => Ok(resolve_code_pair(key, val)?.into()),
    }
}

/// The top node of a data-mode document: a leading run of code pairs
/// (`=>:`, `x =:`, `::key:`) is its preamble.
fn resolve_data_node_top(node: CNode) -> Result<Node> {
    match &node.kind {
        CKind::Map { .. } => {
            let CKind::Map { flow, items } = node.kind else { unreachable!() };
            for key in items.iter().step_by(2) {
                if compact_assignment_key(key.plain()) {
                    return die_compact_assignment(key.plain().unwrap(), key.span);
                }
            }
            let all = pairs(items);
            let n = all.iter().take_while(|(k, _)| data_preamble_pair(k)).count();
            if n == 0 {
                let items = all.into_iter().flat_map(|(k, v)| [k, v]).collect();
                return resolve_data_node(CNode { kind: CKind::Map { flow, items }, ..node });
            }
            let mut it = all.into_iter();
            let mut code = Vec::new();
            for (k, v) in it.by_ref().take(n) {
                code.extend(resolve_data_preamble_pair(k, v)?);
            }
            let rest = it.flat_map(|(k, v)| [k, v]).collect();
            let data = resolve_data_node(CNode { kind: CKind::Map { flow, items: rest }, ..node })?;
            let mut map = vec![
                Node::new(Kind::Expr("=>".into()), None),
                Node::new(Kind::XMap(code), None),
            ];
            if let Kind::Map(items) = data.kind {
                map.extend(items);
            }
            let mut out = Node::new(Kind::Map(map), node.span);
            out.data = true;
            Ok(out)
        }
        CKind::Seq { items, .. }
            if items.first().is_some_and(|first| {
                matches!(&first.kind, CKind::Map { flow: false, items } if items.first().and_then(CNode::plain) == Some("=>"))
            }) =>
        {
            let CKind::Seq { items, .. } = node.kind else { unreachable!() };
            let mut it = items.into_iter();
            let mut out = vec![resolve_code_mapping(it.next().unwrap())?];
            for item in it {
                out.push(resolve_data_node(item)?);
            }
            Ok(Node::new(Kind::Seq(out), node.span))
        }
        _ => resolve_data_node(node),
    }
}

// ---------------------------------------------------------------------------
// Bare mode: plain YAML.
// ---------------------------------------------------------------------------

fn resolve_bare_mapping(node: CNode) -> Result<Node> {
    let CKind::Map { items, .. } = node.kind else { unreachable!() };
    let mut merge = false;
    let mut map = Vec::with_capacity(items.len());
    for (i, item) in items.into_iter().enumerate() {
        if i % 2 == 0 && item.is_bare_plain("<<") {
            merge = true;
            map.push(Node::new(Kind::Key(":-<<".into()), None));
        } else {
            map.push(resolve_bare_node(item)?);
        }
    }
    let mut out = Node::new(Kind::Map(map), node.span);
    out.anchor = node.anchor;
    if merge {
        out.tag = Some("+merge".into());
    }
    Ok(out)
}

fn resolve_bare_sequence(node: CNode) -> Result<Node> {
    let CKind::Seq { items, .. } = node.kind else { unreachable!() };
    let items = items.into_iter().map(resolve_bare_node).collect::<Result<Vec<_>>>()?;
    let mut out = Node::new(Kind::Seq(items), node.span);
    out.anchor = node.anchor;
    Ok(out)
}

fn resolve_bare_node(mut node: CNode) -> Result<Node> {
    let Some(tag) = node.tag.take() else {
        return match &node.kind {
            CKind::Scalar { style, value } => {
                let ty = if *style == Style::Plain { resolve_plain_scalar(value) } else { Ty::Str };
                let kind = typed(ty, value);
                Ok(leaf(&node, kind))
            }
            CKind::Map { .. } => resolve_bare_mapping(node),
            CKind::Seq { .. } => resolve_bare_sequence(node),
            CKind::Alias(name) => {
                let kind = Kind::BareAlias(name.clone());
                Ok(leaf(&node, kind))
            }
        };
    };
    if re::YAML_TAG.is_match(&tag) {
        return resolve_yaml_tagged(node, &tag, "bare");
    }
    die(format!("Invalid tag for bare mode node: {}", tagp(&tag)), node.span)
}
