// Ported from YAMLScript 0.3.7, Copyright (c) 2022-2026 Ingy döt Net and
// contributors, MIT License. See NOTICE in this crate.

//! YAML parse events, as upstream YS (`yamlscript.parser/parse` in the
//! Glojure build that libys ships) produces them.
//!
//! libys parses with go-yaml's port of libyaml; `crate::yaml` is a Rust port
//! of that parser. On top of the plain events, YS
//! adds three things, ported as they are:
//!
//! - `*` at the start of a token is masked with a private-use character
//!   before parsing, so `*name.field` and friends are plain scalars rather
//!   than YAML aliases. The mask is undone in every event string afterwards,
//!   and a scalar that then starts with `*` and a word character (or is a
//!   whole `*~snapshot` token) becomes an alias event.
//! - The first `+DOC` event is dropped (the composer starts without it).
//! - A `#!/usr/bin/env ys-0` (or bash `source <(`) shebang tags the first
//!   node `!ys-0` unless it already has a `!ys-0...` tag.

use std::sync::LazyLock;

use regex::Regex;

use crate::yaml::{self, EventType, ScalarStyle};
use crate::{Error, Mark, Span};

/// One parse event. Marks are 0-based lines and columns (in characters),
/// and the index is a byte offset into the source.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub kind: EventKind,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    /// `:=` upstream.
    Plain,
    /// `:'`
    Single,
    /// `:$`
    Double,
    /// `:|`
    Literal,
    /// `:>`
    Folded,
}

#[derive(Clone, Debug, PartialEq)]
pub enum EventKind {
    DocStart,
    DocEnd,
    MapStart {
        anchor: Option<String>,
        tag: Option<String>,
        flow: bool,
    },
    MapEnd,
    SeqStart {
        anchor: Option<String>,
        tag: Option<String>,
        flow: bool,
    },
    SeqEnd,
    Scalar {
        anchor: Option<String>,
        tag: Option<String>,
        style: Style,
        value: String,
    },
    Alias {
        name: String,
    },
    /// What upstream's parser makes when a shebang tags the first event of a
    /// stream that has none (only comments): a lone tag, which the composer
    /// then fails on.
    TagOnly {
        tag: String,
    },
}

impl EventKind {
    fn tag_mut(&mut self) -> Option<&mut Option<String>> {
        match self {
            EventKind::MapStart { tag, .. } | EventKind::SeqStart { tag, .. } | EventKind::Scalar { tag, .. } => {
                Some(tag)
            }
            _ => None,
        }
    }
}

static MASK_STAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(^|[ \t\n\[\{,:])\*([^\t\n\f\r ])").unwrap());
static ALIAS_START: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\*[A-Za-z0-9_]").unwrap());
static SNAPSHOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\*~[^\t\n\f\r ,\[\]{}]*$").unwrap());
static SHEBANG_YS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^#!.*/env ys-0(?:\.[0-9]+\.[0-9]+)?\r?\n").unwrap());
static SHEBANG_BASH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^#!.*[/ ]bash\r?\n+source +<\(").unwrap());

/// Parse YS source text into events (`yamlscript.parser/parse`).
pub fn parse(src: &str) -> Result<Vec<Event>, Error> {
    // A private-use character that the source does not contain.
    let marker =
        (0xE000u32..).filter_map(char::from_u32).find(|c| !src.contains(*c)).expect("a free private-use character");
    // Mask, remembering where each replacement is in the source and in the
    // masked text, to map mark indexes back. Glojure's `str/replace` with a
    // function mangles a `$` in the match: upstream masks `*$` as the marker
    // and `$$`, or `$$$` after a space, `[`, `{`, `,` or `:` (measured
    // through libys for every prefix the pattern allows). That is kept, since
    // the value changes and later columns move.
    let mut input = String::with_capacity(src.len() + 16);
    let mut spans: Vec<(usize, usize, usize, usize)> = Vec::new();
    let mut last = 0;
    for c in MASK_STAR.captures_iter(src) {
        let whole = c.get(0).unwrap();
        input.push_str(&src[last..whole.start()]);
        let at = input.len();
        input.push_str(&c[1]);
        input.push(marker);
        if &c[2] == "$" {
            input.push_str(if matches!(&c[1], " " | "[" | "{" | "," | ":") { "$$$" } else { "$$" });
        } else {
            input.push_str(&c[2]);
        }
        spans.push((whole.start(), whole.end(), at, input.len()));
        last = whole.end();
    }
    input.push_str(&src[last..]);
    if !input.ends_with('\n') {
        input.push('\n');
    }

    let raw = yaml_events(&input)?;
    let source_index = |i: u32| {
        let i = i as usize;
        let k = spans.partition_point(|&(_, _, m, _)| m <= i);
        if k == 0 {
            return i as u32;
        }
        let (s, e, m, me) = spans[k - 1];
        (if i >= me { e + (i - me) } else { (s + (i - m)).min(e) }) as u32
    };
    let star = marker.to_string();
    let unmask = |s: &mut String| {
        if s.contains(marker) {
            *s = s.replace(&star, "*");
        }
    };
    let mut events: Vec<Event> = raw
        .into_iter()
        .skip(1)
        .map(|mut ev| {
            ev.span.start.index = source_index(ev.span.start.index);
            ev.span.end.index = source_index(ev.span.end.index);
            match &mut ev.kind {
                EventKind::MapStart { anchor, tag, .. } | EventKind::SeqStart { anchor, tag, .. } => {
                    anchor.as_mut().map(unmask);
                    tag.as_mut().map(unmask);
                }
                EventKind::Scalar { anchor, tag, value, style } => {
                    anchor.as_mut().map(unmask);
                    tag.as_mut().map(unmask);
                    unmask(value);
                    // Upstream checks the plain-scalar value (`:=`) only.
                    if *style == Style::Plain && (ALIAS_START.is_match(value) || SNAPSHOT.is_match(value)) {
                        ev.kind = EventKind::Alias { name: value[1..].to_string() };
                    }
                }
                EventKind::Alias { name } => {
                    unmask(name);
                }
                _ => {}
            }
            ev
        })
        .collect();

    if SHEBANG_YS.is_match(src) || SHEBANG_BASH.is_match(src) {
        if events.is_empty() {
            events.push(Event { kind: EventKind::TagOnly { tag: "ys-0".into() }, span: Span::default() });
        } else if let Some(first) = events.first_mut() {
            if let Some(tag) = first.kind.tag_mut() {
                if !tag.as_deref().is_some_and(|t| t.starts_with("ys-0")) {
                    *tag = Some("ys-0".to_string());
                }
            }
        }
    }
    Ok(events)
}

/// Split events into one group per YAML document, without the document
/// events (`yamlscript.compiler/parse-events-to-groups`).
pub fn documents(events: Vec<Event>) -> Vec<Vec<Event>> {
    let mut groups = vec![Vec::new()];
    for ev in events {
        match ev.kind {
            EventKind::DocStart => groups.push(Vec::new()),
            EventKind::DocEnd => {}
            _ => groups.last_mut().unwrap().push(ev),
        }
    }
    groups
}

/// YS drops the `!` of local tags and keeps `tag:...` ones.
fn normalize_tag(tag: String) -> String {
    match tag.strip_prefix('!') {
        Some(rest) => rest.to_string(),
        None => tag,
    }
}

fn mark(m: yaml::GMark) -> Mark {
    // go-yaml counts lines and columns from 1; upstream YS from 0.
    Mark { line: m.line.saturating_sub(1) as u32, column: m.column.saturating_sub(1) as u32, index: m.index as u32 }
}

fn opt(bytes: Vec<u8>) -> Option<String> {
    if bytes.is_empty() { None } else { Some(String::from_utf8_lossy(&bytes).into_owned()) }
}

/// The node and document events go-yaml gives for `input`.
fn yaml_events(input: &str) -> Result<Vec<Event>, Error> {
    let raw = yaml::Parser::new(input).events().map_err(|e| {
        let at = (e.mark.line > 0).then(|| mark(e.mark));
        Error::yaml(e.to_string(), at)
    })?;
    let mut out = Vec::with_capacity(raw.len());
    for ev in raw {
        let span = Span { start: mark(ev.start), end: mark(ev.end) };
        let kind = match ev.typ {
            EventType::StreamStart => continue,
            EventType::StreamEnd => break,
            EventType::DocumentStart => EventKind::DocStart,
            EventType::DocumentEnd => EventKind::DocEnd,
            EventType::MappingStart => {
                EventKind::MapStart { anchor: opt(ev.anchor), tag: opt(ev.tag).map(normalize_tag), flow: ev.flow }
            }
            EventType::MappingEnd => EventKind::MapEnd,
            EventType::SequenceStart => {
                EventKind::SeqStart { anchor: opt(ev.anchor), tag: opt(ev.tag).map(normalize_tag), flow: ev.flow }
            }
            EventType::SequenceEnd => EventKind::SeqEnd,
            EventType::Scalar => EventKind::Scalar {
                anchor: opt(ev.anchor),
                tag: opt(ev.tag).map(normalize_tag),
                style: match ev.style {
                    ScalarStyle::Plain => Style::Plain,
                    ScalarStyle::Single => Style::Single,
                    ScalarStyle::Double => Style::Double,
                    ScalarStyle::Literal => Style::Literal,
                    ScalarStyle::Folded => Style::Folded,
                },
                value: String::from_utf8_lossy(&ev.value).into_owned(),
            },
            EventType::Alias => EventKind::Alias { name: opt(ev.anchor).unwrap_or_default() },
        };
        out.push(Event { kind, span });
    }
    Ok(out)
}
