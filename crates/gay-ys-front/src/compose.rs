// Ported from YAMLScript 0.3.7, Copyright (c) 2022-2026 Ingy döt Net and
// contributors, MIT License. See NOTICE in this crate.

//! Events to a node tree, and the document's mode from its YS tag
//! (a port of `yamlscript.composer`).

use crate::events::{Event, EventKind, Style};
use crate::{Error, Span};

/// A composed YAML node (`{:% [...]}`, `{:= "..."}` and so on upstream).
#[derive(Clone, Debug, PartialEq)]
pub struct CNode {
    pub kind: CKind,
    pub anchor: Option<String>,
    pub tag: Option<String>,
    /// Where the node is in the source. `None` only for the empty document
    /// the composer makes up.
    pub span: Option<Span>,
    /// Set by the resolver on `key:?` / `key:??` pair keys (`:|?`).
    pub cond: Option<Cond>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CKind {
    /// Block (`:%`) or flow (`:%%`) mapping: keys and values alternate.
    Map {
        flow: bool,
        items: Vec<CNode>,
    },
    /// Block (`:-`) or flow (`:--`) sequence.
    Seq {
        flow: bool,
        items: Vec<CNode>,
    },
    Scalar {
        style: Style,
        value: String,
    },
    /// `:*`
    Alias(String),
}

/// `key:?` (truthy) or `key:??` (not nil) conditional pairs in data mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cond {
    Truey,
    Some,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Code,
    Data,
    Bare,
}

impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Mode::Code => "code",
            Mode::Data => "data",
            Mode::Bare => "bare",
        }
    }
}

/// A composed document: its root node and mode (`:+` upstream).
#[derive(Clone, Debug, PartialEq)]
pub struct Composed {
    pub mode: Mode,
    pub node: CNode,
}

/// The stream state the composer threads from one document to the next.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ctx {
    /// A YS tag has been seen: later documents use `!ys` / `!ys:` / `!yaml`.
    pub init: bool,
    pub first: bool,
    pub last: bool,
}

impl CNode {
    pub fn scalar(style: Style, value: impl Into<String>, span: Option<Span>) -> CNode {
        CNode { kind: CKind::Scalar { style, value: value.into() }, anchor: None, tag: None, span, cond: None }
    }

    /// The text of a plain scalar (`(:= node)` upstream).
    pub fn plain(&self) -> Option<&str> {
        match &self.kind {
            CKind::Scalar { style: Style::Plain, value } => Some(value),
            _ => None,
        }
    }

    pub fn set_plain(&mut self, text: String) {
        if let CKind::Scalar { style: Style::Plain, value } = &mut self.kind {
            *value = text;
        }
    }

    pub fn is_map(&self) -> bool {
        matches!(self.kind, CKind::Map { .. })
    }

    pub fn is_seq(&self) -> bool {
        matches!(self.kind, CKind::Seq { .. })
    }

    /// The node as upstream would compare it to `{:= text}`: a plain scalar
    /// without anchor or tag.
    pub fn is_bare_plain(&self, text: &str) -> bool {
        self.anchor.is_none() && self.tag.is_none() && self.cond.is_none() && self.plain() == Some(text)
    }
}

/// Compose one document's events (`yamlscript.composer/compose`).
pub fn compose(events: &[Event], ctx: Ctx) -> Result<(Composed, Ctx), Error> {
    let node = match compose_events(events)? {
        Some((node, _)) => node,
        // An empty stream or document is empty code (and counts as the YS
        // tag having been seen, as upstream's `{:+ "code"}` does).
        None => {
            let ctx = Ctx { init: true, ..ctx };
            return Ok((Composed { mode: Mode::Code, node: CNode::scalar(Style::Plain, "", None) }, ctx));
        }
    };
    let (ys_tag, mut node) = get_ys_tag(node)?;
    let mut ctx = ctx;
    let mut mode = None;
    if let Some(ys_tag) = ys_tag {
        mode = Some(if !ctx.init {
            match ys_tag.as_str() {
                "ys-0" | "YS-v0" | "yamlscript/v0" | "yamlscript/v0/code" => Mode::Code,
                "ys-0:" | "YS-v0:" | "yamlscript/v0:" | "yamlscript/v0/data" => Mode::Data,
                "yamlscript/v0/bare" => Mode::Bare,
                _ => {
                    return Err(Error::compose(
                        format!(
                            "Invalid tag: '!{ys_tag}'\nFirst ys tag must be one of these: \
                             'ys-0', 'ys-0:', 'YS-v0', 'YS-v0:'"
                        ),
                        node.span,
                    ));
                }
            }
        } else {
            match ys_tag.as_str() {
                "ys" | "code" => Mode::Code,
                "ys:" | "data" => Mode::Data,
                "yaml" | "bare" => Mode::Bare,
                _ => return Err(Error::compose(format!("Invalid tag: !{ys_tag}"), node.span)),
            }
        });
    } else if ys_pair(&node)? {
        // `!YS v0:` as the first key of the top mapping: bare mode.
        if let CKind::Map { items, .. } = &mut node.kind {
            items.drain(..2);
        }
        mode = Some(Mode::Bare);
    }
    if mode.is_some() {
        ctx.init = true;
    }
    let mode = mode.unwrap_or(Mode::Bare);
    // An empty bare mapping or an empty data scalar is empty code.
    let empty_bare = mode == Mode::Bare
        && node.anchor.is_none()
        && node.tag.is_none()
        && matches!(&node.kind, CKind::Map { flow: false, items } if items.is_empty());
    let empty_data = mode == Mode::Data && node.is_bare_plain("");
    if empty_bare || empty_data {
        return Ok((Composed { mode: Mode::Code, node: CNode::scalar(Style::Plain, "", None) }, ctx));
    }
    Ok((Composed { mode, node }, ctx))
}

/// `!YS v0:` with an empty value as the first pair.
fn ys_pair(node: &CNode) -> Result<bool, Error> {
    let CKind::Map { flow: false, items } = &node.kind else { return Ok(false) };
    let Some(key) = items.first() else { return Ok(false) };
    if key.tag.as_deref() == Some("YS") && key.plain() == Some("v0") {
        if items.get(1).is_some_and(|v| v.is_bare_plain("")) {
            Ok(true)
        } else {
            Err(Error::compose("Values not yet supported for '!YS v0:' key".into(), key.span))
        }
    } else {
        Ok(false)
    }
}

/// Split the YS tag off the top node (`get-ys-tag`).
fn get_ys_tag(mut node: CNode) -> Result<(Option<String>, CNode), Error> {
    let Some(tag) = node.tag.clone() else { return Ok((None, node)) };
    const YS_TAGS: &[&str] = &[
        "ys",
        "ys:",
        "ys-0",
        "ys-0:",
        "YS-v0",
        "YS-v0:",
        "bare",
        "data",
        "code",
        "yamlscript/v0",
        "yamlscript/v0:",
        "yamlscript/v0/bare",
        "yamlscript/v0/data",
        "yamlscript/v0/code",
    ];
    if YS_TAGS.contains(&tag.as_str()) {
        node.tag = None;
        Ok((Some(tag), node))
    } else if tag.starts_with("ys:") || tag.starts_with("ys-0:") {
        let prefix = if tag.starts_with("ys-0:") { "ys-0" } else { "ys" };
        let data_mode = tag.ends_with(':');
        let end = if data_mode { tag.len() - 1 } else { tag.len() };
        let function_tag = tag[prefix.len()..end].to_string();
        let ys_tag = if data_mode { prefix.to_string() } else { format!("{prefix}:") };
        node.tag = Some(function_tag);
        Ok((Some(ys_tag), node))
    } else if tag.starts_with("tag:yaml.org,2002:") {
        Ok((None, node))
    } else {
        Err(Error::compose(format!("Invalid tag: !{tag}"), node.span))
    }
}

/// The next node in `events`, and how many events it used.
fn compose_events(events: &[Event]) -> Result<Option<(CNode, usize)>, Error> {
    let Some(first) = events.first() else { return Ok(None) };
    let node = |kind, anchor: &Option<String>, tag: &Option<String>, span| CNode {
        kind,
        anchor: anchor.clone(),
        tag: tag.clone(),
        span: Some(span),
        cond: None,
    };
    match &first.kind {
        EventKind::MapStart { anchor, tag, flow } | EventKind::SeqStart { anchor, tag, flow } => {
            let is_map = matches!(first.kind, EventKind::MapStart { .. });
            let mut items = Vec::new();
            let mut i = 1;
            loop {
                match events.get(i).map(|e| &e.kind) {
                    Some(EventKind::MapEnd) if is_map => break,
                    Some(EventKind::SeqEnd) if !is_map => break,
                    None => {
                        return Err(Error::compose("Unexpected end of events".into(), Some(first.span)));
                    }
                    _ => {}
                }
                let Some((item, used)) = compose_events(&events[i..])? else {
                    return Err(Error::compose("Unexpected end of events".into(), Some(first.span)));
                };
                items.push(item);
                i += used;
            }
            let span = crate::Span { start: first.span.start, end: events[i].span.end };
            let kind = if is_map { CKind::Map { flow: *flow, items } } else { CKind::Seq { flow: *flow, items } };
            Ok(Some((node(kind, anchor, tag, span), i + 1)))
        }
        EventKind::Scalar { anchor, tag, style, value } => {
            Ok(Some((node(CKind::Scalar { style: *style, value: value.clone() }, anchor, tag, first.span), 1)))
        }
        EventKind::Alias { name } => Ok(Some((node(CKind::Alias(name.clone()), &None, &None, first.span), 1))),
        // Upstream's message for the same input (a Go type assertion).
        EventKind::TagOnly { .. } => {
            Err(Error::compose("interface conversion: interface {} is nil, not string".into(), None))
        }
        _ => Ok(None),
    }
}
