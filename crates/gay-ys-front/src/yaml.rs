// Ported from go-yaml (internal/goyamlparser in YAMLScript 0.3.7):
// Copyright 2006-2010 Kirill Simonov
// Copyright 2011-2019 Canonical Ltd
// Copyright 2025 The go-yaml Project Contributors
// SPDX-License-Identifier: Apache-2.0 AND MIT
// See NOTICE in this crate.

//! A YAML parser: a Rust port of the go-yaml scanner and parser that
//! YAMLScript 0.3.7 vendors as `internal/goyamlparser` (go-yaml v4's port of
//! libyaml), so the events, marks and error messages are the ones libys
//! gives.
//!
//! The port follows the Go code function by function. What it leaves out:
//! reading in chunks and UTF-16 input (the input is a whole `&str`),
//! the indentation-style options (upstream leaves them off) and the comment
//! text that go-yaml attaches to events (YS drops it). Comments are still
//! scanned the same way, since where they end moves block-end marks.
//!
//! Marks here are go-yaml's: 1-based lines and columns, with the index as a
//! byte offset.

mod chars;
mod scan;
mod scan_tokens;

use std::fmt;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GMark {
    pub index: usize,
    pub line: usize,
    pub column: usize,
}

impl GMark {
    fn short(self) -> String {
        if self.line == 0 {
            "<unknown position>".into()
        } else if self.column > 0 {
            format!("L{}.C{}", self.line, self.column)
        } else {
            format!("L{}", self.line)
        }
    }

    fn range(self, end: GMark) -> String {
        let start = self.short();
        if self.line == end.line {
            if self.column == 0 && end.column == 0 {
                return start;
            }
            if self.column > 0 && end.column > 0 {
                if self.column == end.column {
                    return start;
                }
                return format!("{start}-C{}", end.column);
            }
        }
        format!("{start}-{}", end.short())
    }
}

/// go-yaml's `LoadError`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadError {
    pub stage: &'static str,
    pub message: String,
    pub mark: GMark,
    pub context: Option<String>,
    pub context_mark: GMark,
}

impl std::error::Error for LoadError {}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.context {
            Some(c) => write!(
                f,
                "go-yaml load error in {} ({c}) at {}: {}",
                self.stage,
                self.context_mark.range(self.mark),
                self.message
            ),
            None => write!(f, "go-yaml load error in {} at {}: {}", self.stage, self.mark.short(), self.message),
        }
    }
}

type Result<T> = std::result::Result<T, LoadError>;

fn scanner_error<T>(problem: &str, mark: GMark) -> Result<T> {
    Err(LoadError { stage: "scanner", message: problem.into(), mark, context: None, context_mark: GMark::default() })
}

fn scanner_error_context<T>(context: &str, context_mark: GMark, problem: &str, mark: GMark) -> Result<T> {
    Err(LoadError { stage: "scanner", message: problem.into(), mark, context: Some(context.into()), context_mark })
}

fn parser_error<T>(problem: &str, mark: GMark) -> Result<T> {
    Err(LoadError { stage: "parser", message: problem.into(), mark, context: None, context_mark: GMark::default() })
}

fn parser_error_context<T>(context: &str, context_mark: GMark, problem: &str, mark: GMark) -> Result<T> {
    Err(LoadError { stage: "parser", message: problem.into(), mark, context: Some(context.into()), context_mark })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScalarStyle {
    Plain,
    Single,
    Double,
    Literal,
    Folded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum T {
    StreamStart,
    StreamEnd,
    VersionDirective,
    TagDirective,
    DocumentStart,
    DocumentEnd,
    BlockSequenceStart,
    BlockMappingStart,
    BlockEnd,
    FlowSequenceStart,
    FlowSequenceEnd,
    FlowMappingStart,
    FlowMappingEnd,
    BlockEntry,
    FlowEntry,
    Key,
    Value,
    Alias,
    Anchor,
    Tag,
    Scalar,
}

#[derive(Clone, Debug)]
struct Token {
    typ: T,
    start: GMark,
    end: GMark,
    value: Vec<u8>,
    suffix: Vec<u8>,
    prefix: Vec<u8>,
    style: ScalarStyle,
    major: i8,
    minor: i8,
}

impl Token {
    fn new(typ: T, start: GMark, end: GMark) -> Token {
        Token {
            typ,
            start,
            end,
            value: Vec::new(),
            suffix: Vec::new(),
            prefix: Vec::new(),
            style: ScalarStyle::Plain,
            major: 0,
            minor: 0,
        }
    }
}

/// A parse event.
#[derive(Clone, Debug, PartialEq)]
pub enum EventType {
    StreamStart,
    StreamEnd,
    DocumentStart,
    DocumentEnd,
    Alias,
    Scalar,
    SequenceStart,
    SequenceEnd,
    MappingStart,
    MappingEnd,
}

#[derive(Clone, Debug, PartialEq)]
pub struct YEvent {
    pub typ: EventType,
    pub start: GMark,
    pub end: GMark,
    pub anchor: Vec<u8>,
    pub tag: Vec<u8>,
    pub value: Vec<u8>,
    pub style: ScalarStyle,
    pub flow: bool,
}

impl YEvent {
    fn new(typ: EventType, start: GMark, end: GMark) -> YEvent {
        YEvent {
            typ,
            start,
            end,
            anchor: Vec::new(),
            tag: Vec::new(),
            value: Vec::new(),
            style: ScalarStyle::Plain,
            flow: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct SimpleKey {
    flow_level: usize,
    required: bool,
    token_number: usize,
    mark: GMark,
}

#[derive(Clone, Copy, Debug)]
struct Comment {
    scan: GMark,
    start: GMark,
    end: GMark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    StreamStart,
    ImplicitDocumentStart,
    DocumentStart,
    DocumentContent,
    DocumentEnd,
    BlockNode,
    BlockSequenceFirstEntry,
    BlockSequenceEntry,
    IndentlessSequenceEntry,
    BlockMappingFirstKey,
    BlockMappingKey,
    BlockMappingValue,
    FlowSequenceFirstEntry,
    FlowSequenceEntry,
    FlowSequenceEntryMappingKey,
    FlowSequenceEntryMappingValue,
    FlowSequenceEntryMappingEnd,
    FlowMappingFirstKey,
    FlowMappingKey,
    FlowMappingValue,
    FlowMappingEmptyValue,
    End,
}

const MAX_NUMBER_LENGTH: i8 = 2;
const MAX_DEPTH: usize = 10000;

/// The YAML parser over one input string.
pub struct Parser {
    buf: Vec<u8>,
    pos: usize,
    newlines: usize,
    mark: GMark,

    comments: Vec<Comment>,
    stream_start_produced: bool,
    stream_end_produced: bool,
    flow_level: usize,
    tokens: Vec<Token>,
    tokens_head: usize,
    tokens_parsed: usize,
    /// The most tokens read ahead: a flow collection may turn out to be a key, so all of it is.
    ahead_max: usize,
    token_available: bool,
    indent: isize,
    indents: Vec<isize>,
    block_indent_tab: GMark,
    simple_key_allowed: bool,
    simple_key_possible: bool,
    simple_key: SimpleKey,
    simple_key_stack: Vec<SimpleKey>,

    state: State,
    states: Vec<State>,
    marks: Vec<GMark>,
    tag_directives: Vec<(Vec<u8>, Vec<u8>)>,
    last_error: Option<LoadError>,
}

impl Parser {
    pub fn new(input: &str) -> Parser {
        Parser {
            buf: input.as_bytes().to_vec(),
            pos: 0,
            newlines: 0,
            mark: GMark { index: 0, line: 1, column: 1 },
            comments: Vec::new(),
            stream_start_produced: false,
            stream_end_produced: false,
            flow_level: 0,
            tokens: Vec::new(),
            tokens_head: 0,
            tokens_parsed: 0,
            ahead_max: usize::MAX,
            token_available: false,
            indent: 0,
            indents: Vec::new(),
            block_indent_tab: GMark::default(),
            simple_key_allowed: false,
            simple_key_possible: false,
            simple_key: SimpleKey::default(),
            simple_key_stack: Vec::new(),
            state: State::StreamStart,
            states: Vec::new(),
            marks: Vec::new(),
            tag_directives: Vec::new(),
            last_error: None,
        }
    }

    /// Check the input as go-yaml's reader does, and skip a UTF-8 BOM.
    fn read_input(&mut self) -> Result<()> {
        if self.buf.starts_with(b"\xEF\xBB\xBF") {
            self.buf.drain(..3);
        }
        let text = std::str::from_utf8(&self.buf).expect("str input");
        let mut offset = 0;
        for c in text.chars() {
            let v = c as u32;
            let ok = matches!(v, 0x09 | 0x0A | 0x0D | 0x20..=0x7E | 0x7F..=0x9F | 0xA0..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10FFFF);
            if !ok {
                return Err(LoadError {
                    stage: "reader",
                    message: format!("control characters are not allowed (value: {v})"),
                    mark: GMark { index: offset, line: 0, column: 0 },
                    context: None,
                    context_mark: GMark::default(),
                });
            }
            offset += c.len_utf8();
        }
        Ok(())
    }

    /// All events up to the end of the stream.
    pub fn events(mut self) -> Result<Vec<YEvent>> {
        self.read_input()?;
        let mut out = Vec::new();
        loop {
            if self.stream_end_produced || self.state == State::End {
                return Ok(out);
            }
            let ev = self.parse()?;
            let end = ev.typ == EventType::StreamEnd;
            out.push(ev);
            if end {
                return Ok(out);
            }
        }
    }

    /// Whether the input is YAML of at most `values` values and aliases, nested at most `depth` deep.
    /// Keeps only the tokens it reads ahead, and stops at the first event past a limit.
    pub fn within(mut self, values: usize, depth: usize) -> Result<bool> {
        // `[],` has the most tokens for a value. The rest are the start and end of the text.
        self.ahead_max = values.saturating_mul(3).saturating_add(16);
        self.read_input()?;
        let (mut seen, mut deep) = (0, 0usize);
        while !self.stream_end_produced && self.state != State::End {
            match self.parse()?.typ {
                EventType::Scalar | EventType::Alias => seen += 1,
                EventType::SequenceStart | EventType::MappingStart => (seen, deep) = (seen + 1, deep + 1),
                EventType::SequenceEnd | EventType::MappingEnd => deep = deep.saturating_sub(1),
                EventType::StreamEnd => break,
                _ => {}
            }
            if seen > values || deep > depth {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn parse(&mut self) -> Result<YEvent> {
        if let Some(e) = &self.last_error {
            return Err(e.clone());
        }
        let r = self.state_machine();
        if let Err(e) = &r {
            self.last_error = Some(e.clone());
        }
        r
    }

    fn peek_token(&mut self) -> Result<Token> {
        if !self.token_available {
            self.fetch_more_tokens()?;
        }
        Ok(self.tokens[self.tokens_head].clone())
    }

    fn skip_token(&mut self) {
        self.token_available = false;
        self.tokens_parsed += 1;
        self.stream_end_produced = self.tokens[self.tokens_head].typ == T::StreamEnd;
        self.tokens_head += 1;
    }

    fn pop_state(&mut self) {
        self.state = self.states.pop().expect("parser state");
    }

    fn state_machine(&mut self) -> Result<YEvent> {
        match self.state {
            State::StreamStart => self.parse_stream_start(),
            State::ImplicitDocumentStart => self.parse_document_start(true),
            State::DocumentStart => self.parse_document_start(false),
            State::DocumentContent => self.parse_document_content(),
            State::DocumentEnd => self.parse_document_end(),
            State::BlockNode => self.parse_node(true, false),
            State::BlockSequenceFirstEntry => self.parse_block_sequence_entry(true),
            State::BlockSequenceEntry => self.parse_block_sequence_entry(false),
            State::IndentlessSequenceEntry => self.parse_indentless_sequence_entry(),
            State::BlockMappingFirstKey => self.parse_block_mapping_key(true),
            State::BlockMappingKey => self.parse_block_mapping_key(false),
            State::BlockMappingValue => self.parse_block_mapping_value(),
            State::FlowSequenceFirstEntry => self.parse_flow_sequence_entry(true),
            State::FlowSequenceEntry => self.parse_flow_sequence_entry(false),
            State::FlowSequenceEntryMappingKey => self.parse_flow_sequence_entry_mapping_key(),
            State::FlowSequenceEntryMappingValue => self.parse_flow_sequence_entry_mapping_value(),
            State::FlowSequenceEntryMappingEnd => self.parse_flow_sequence_entry_mapping_end(),
            State::FlowMappingFirstKey => self.parse_flow_mapping_key(true),
            State::FlowMappingKey => self.parse_flow_mapping_key(false),
            State::FlowMappingValue => self.parse_flow_mapping_value(false),
            State::FlowMappingEmptyValue => self.parse_flow_mapping_value(true),
            State::End => unreachable!("parse after the end"),
        }
    }

    fn parse_stream_start(&mut self) -> Result<YEvent> {
        let token = self.peek_token()?;
        if token.typ != T::StreamStart {
            return parser_error("did not find expected <stream-start>", token.start);
        }
        self.state = State::ImplicitDocumentStart;
        self.skip_token();
        Ok(YEvent::new(EventType::StreamStart, token.start, token.end))
    }

    fn parse_document_start(&mut self, implicit: bool) -> Result<YEvent> {
        let mut token = self.peek_token()?;
        while token.typ == T::DocumentEnd {
            self.skip_token();
            token = self.peek_token()?;
        }
        if implicit && !matches!(token.typ, T::VersionDirective | T::TagDirective | T::DocumentStart | T::StreamEnd) {
            self.process_directives()?;
            self.states.push(State::DocumentEnd);
            self.state = State::BlockNode;
            Ok(YEvent::new(EventType::DocumentStart, token.start, token.end))
        } else if token.typ != T::StreamEnd {
            let start = token.start;
            self.process_directives()?;
            let token = self.peek_token()?;
            if token.typ != T::DocumentStart {
                return parser_error("did not find expected <document start>", token.start);
            }
            self.states.push(State::DocumentEnd);
            self.state = State::DocumentContent;
            self.skip_token();
            Ok(YEvent::new(EventType::DocumentStart, start, token.end))
        } else {
            self.state = State::End;
            self.skip_token();
            Ok(YEvent::new(EventType::StreamEnd, token.start, token.end))
        }
    }

    fn parse_document_content(&mut self) -> Result<YEvent> {
        let token = self.peek_token()?;
        if matches!(token.typ, T::VersionDirective | T::TagDirective | T::DocumentStart | T::DocumentEnd | T::StreamEnd)
        {
            self.pop_state();
            return Ok(empty_scalar(token.start));
        }
        self.parse_node(true, false)
    }

    fn parse_document_end(&mut self) -> Result<YEvent> {
        let token = self.peek_token()?;
        let start = token.start;
        let mut end = token.start;
        let mut implicit = true;
        match token.typ {
            T::DocumentEnd => {
                end = token.end;
                self.skip_token();
                implicit = false;
            }
            T::VersionDirective | T::TagDirective => {
                return parser_error("did not find expected <document end> before directive", token.start);
            }
            T::DocumentStart | T::StreamEnd => {}
            _ => return parser_error("did not find expected <document start>", token.start),
        }
        self.tag_directives.clear();
        self.state = if implicit { State::DocumentStart } else { State::ImplicitDocumentStart };
        Ok(YEvent::new(EventType::DocumentEnd, start, end))
    }

    fn process_directives(&mut self) -> Result<()> {
        let mut version_seen = false;
        let mut token = self.peek_token()?;
        while matches!(token.typ, T::VersionDirective | T::TagDirective) {
            if token.typ == T::VersionDirective {
                if version_seen {
                    return parser_error("found duplicate %YAML directive", token.start);
                }
                if token.major != 1 || token.minor != 1 {
                    return parser_error("found incompatible YAML document", token.start);
                }
                version_seen = true;
            } else {
                self.append_tag_directive(token.value.clone(), token.prefix.clone(), false, token.start)?;
            }
            self.skip_token();
            token = self.peek_token()?;
        }
        self.append_tag_directive(b"!".to_vec(), b"!".to_vec(), true, token.start)?;
        self.append_tag_directive(b"!!".to_vec(), b"tag:yaml.org,2002:".to_vec(), true, token.start)?;
        Ok(())
    }

    fn append_tag_directive(
        &mut self,
        handle: Vec<u8>,
        prefix: Vec<u8>,
        allow_duplicates: bool,
        mark: GMark,
    ) -> Result<()> {
        if self.tag_directives.iter().any(|(h, _)| *h == handle) {
            if allow_duplicates {
                return Ok(());
            }
            return parser_error("found duplicate %TAG directive", mark);
        }
        self.tag_directives.push((handle, prefix));
        Ok(())
    }

    fn parse_node(&mut self, block: bool, indentless_sequence: bool) -> Result<YEvent> {
        let mut token = self.peek_token()?;
        if token.typ == T::Alias {
            self.pop_state();
            let mut ev = YEvent::new(EventType::Alias, token.start, token.end);
            ev.anchor = token.value;
            self.skip_token();
            return Ok(ev);
        }
        let mut start = token.start;
        let mut end = token.start;
        let mut tag_token = false;
        let mut tag_handle = Vec::new();
        let mut tag_suffix = Vec::new();
        let mut anchor = Vec::new();
        let mut tag_mark = GMark::default();
        match token.typ {
            T::Anchor => {
                anchor = token.value.clone();
                start = token.start;
                end = token.end;
                self.skip_token();
                token = self.peek_token()?;
                if token.typ == T::Tag {
                    tag_token = true;
                    tag_handle = token.value.clone();
                    tag_suffix = token.suffix.clone();
                    tag_mark = token.start;
                    end = token.end;
                    self.skip_token();
                    token = self.peek_token()?;
                }
            }
            T::Tag => {
                tag_token = true;
                tag_handle = token.value.clone();
                tag_suffix = token.suffix.clone();
                start = token.start;
                tag_mark = token.start;
                end = token.end;
                self.skip_token();
                token = self.peek_token()?;
                if token.typ == T::Anchor {
                    anchor = token.value.clone();
                    end = token.end;
                    self.skip_token();
                    token = self.peek_token()?;
                }
            }
            _ => {}
        }
        let mut tag = Vec::new();
        if tag_token {
            if tag_handle.is_empty() {
                tag = tag_suffix;
            } else {
                if let Some((_, prefix)) = self.tag_directives.iter().find(|(h, _)| *h == tag_handle) {
                    tag = prefix.clone();
                    tag.extend_from_slice(&tag_suffix);
                }
                if tag.is_empty() {
                    return parser_error_context("while parsing a node", start, "found undefined tag handle", tag_mark);
                }
            }
        }
        let node = |typ, end, style: ScalarStyle, flow: bool, anchor: &Vec<u8>, tag: &Vec<u8>| {
            let mut ev = YEvent::new(typ, start, end);
            ev.anchor = anchor.clone();
            ev.tag = tag.clone();
            ev.style = style;
            ev.flow = flow;
            ev
        };
        if indentless_sequence && token.typ == T::BlockEntry {
            self.state = State::IndentlessSequenceEntry;
            return Ok(node(EventType::SequenceStart, token.end, ScalarStyle::Plain, false, &anchor, &tag));
        }
        if token.typ == T::Scalar {
            self.pop_state();
            let mut ev = node(EventType::Scalar, token.end, token.style, false, &anchor, &tag);
            ev.value = token.value;
            self.skip_token();
            return Ok(ev);
        }
        if token.typ == T::FlowSequenceStart {
            self.state = State::FlowSequenceFirstEntry;
            return Ok(node(EventType::SequenceStart, token.end, ScalarStyle::Plain, true, &anchor, &tag));
        }
        if token.typ == T::FlowMappingStart {
            self.state = State::FlowMappingFirstKey;
            return Ok(node(EventType::MappingStart, token.end, ScalarStyle::Plain, true, &anchor, &tag));
        }
        if block && token.typ == T::BlockSequenceStart {
            self.state = State::BlockSequenceFirstEntry;
            return Ok(node(EventType::SequenceStart, token.end, ScalarStyle::Plain, false, &anchor, &tag));
        }
        if block && token.typ == T::BlockMappingStart {
            self.state = State::BlockMappingFirstKey;
            return Ok(node(EventType::MappingStart, token.end, ScalarStyle::Plain, false, &anchor, &tag));
        }
        if !anchor.is_empty() || !tag.is_empty() {
            self.pop_state();
            return Ok(node(EventType::Scalar, end, ScalarStyle::Plain, false, &anchor, &tag));
        }
        let context = if block { "while parsing a block node" } else { "while parsing a flow node" };
        parser_error_context(context, start, "did not find expected node content", token.start)
    }

    fn parse_block_sequence_entry(&mut self, first: bool) -> Result<YEvent> {
        if first {
            let token = self.peek_token()?;
            self.marks.push(token.start);
            self.skip_token();
        }
        let mut token = self.peek_token()?;
        if token.typ == T::BlockEntry {
            let mark = token.end;
            self.skip_token();
            token = self.peek_token()?;
            if token.typ != T::BlockEntry && token.typ != T::BlockEnd {
                self.states.push(State::BlockSequenceEntry);
                return self.parse_node(true, false);
            }
            self.state = State::BlockSequenceEntry;
            return Ok(empty_scalar(mark));
        }
        if token.typ == T::BlockEnd {
            self.pop_state();
            self.marks.pop();
            self.skip_token();
            return Ok(YEvent::new(EventType::SequenceEnd, token.start, token.end));
        }
        let context_mark = self.marks.pop().unwrap_or_default();
        parser_error_context(
            "while parsing a block collection",
            context_mark,
            "did not find expected '-' indicator",
            token.start,
        )
    }

    fn parse_indentless_sequence_entry(&mut self) -> Result<YEvent> {
        let mut token = self.peek_token()?;
        if token.typ == T::BlockEntry {
            let mark = token.end;
            self.skip_token();
            token = self.peek_token()?;
            if !matches!(token.typ, T::BlockEntry | T::Key | T::Value | T::BlockEnd) {
                self.states.push(State::IndentlessSequenceEntry);
                return self.parse_node(true, false);
            }
            self.state = State::IndentlessSequenceEntry;
            return Ok(empty_scalar(mark));
        }
        self.pop_state();
        Ok(YEvent::new(EventType::SequenceEnd, token.start, token.start))
    }

    fn parse_block_mapping_key(&mut self, first: bool) -> Result<YEvent> {
        if first {
            let token = self.peek_token()?;
            self.marks.push(token.start);
            self.skip_token();
        }
        let mut token = self.peek_token()?;
        match token.typ {
            T::Key => {
                let mark = token.end;
                self.skip_token();
                token = self.peek_token()?;
                if !matches!(token.typ, T::Key | T::Value | T::BlockEnd) {
                    self.states.push(State::BlockMappingValue);
                    return self.parse_node(true, true);
                }
                self.state = State::BlockMappingValue;
                Ok(empty_scalar(mark))
            }
            T::Value => {
                self.state = State::BlockMappingValue;
                Ok(empty_scalar(token.start))
            }
            T::BlockEnd => {
                self.pop_state();
                self.marks.pop();
                self.skip_token();
                Ok(YEvent::new(EventType::MappingEnd, token.start, token.end))
            }
            _ => {
                let context_mark = self.marks.pop().unwrap_or_default();
                parser_error_context(
                    "while parsing a block mapping",
                    context_mark,
                    "did not find expected key",
                    token.start,
                )
            }
        }
    }

    fn parse_block_mapping_value(&mut self) -> Result<YEvent> {
        let mut token = self.peek_token()?;
        if token.typ == T::Value {
            let mark = token.end;
            self.skip_token();
            token = self.peek_token()?;
            if !matches!(token.typ, T::Key | T::Value | T::BlockEnd) {
                self.states.push(State::BlockMappingKey);
                return self.parse_node(true, true);
            }
            self.state = State::BlockMappingKey;
            return Ok(empty_scalar(mark));
        }
        self.state = State::BlockMappingKey;
        Ok(empty_scalar(token.start))
    }

    fn parse_flow_sequence_entry(&mut self, first: bool) -> Result<YEvent> {
        if first {
            let token = self.peek_token()?;
            self.marks.push(token.start);
            self.skip_token();
        }
        let mut token = self.peek_token()?;
        if token.typ != T::FlowSequenceEnd {
            if !first {
                if token.typ == T::FlowEntry {
                    self.skip_token();
                    token = self.peek_token()?;
                } else {
                    let context_mark = self.marks.pop().unwrap_or_default();
                    return parser_error_context(
                        "while parsing a flow sequence",
                        context_mark,
                        "did not find expected ',' or ']'",
                        token.start,
                    );
                }
            }
            if token.typ == T::Key || token.typ == T::Value {
                self.state = State::FlowSequenceEntryMappingKey;
                let mut ev = YEvent::new(EventType::MappingStart, token.start, token.end);
                ev.flow = true;
                if token.typ == T::Key {
                    self.skip_token();
                }
                return Ok(ev);
            } else if token.typ != T::FlowSequenceEnd {
                self.states.push(State::FlowSequenceEntry);
                return self.parse_node(false, false);
            }
        }
        self.pop_state();
        self.marks.pop();
        self.skip_token();
        Ok(YEvent::new(EventType::SequenceEnd, token.start, token.end))
    }

    fn parse_flow_sequence_entry_mapping_key(&mut self) -> Result<YEvent> {
        let token = self.peek_token()?;
        if !matches!(token.typ, T::Value | T::FlowEntry | T::FlowSequenceEnd) {
            self.states.push(State::FlowSequenceEntryMappingValue);
            return self.parse_node(false, false);
        }
        self.state = State::FlowSequenceEntryMappingValue;
        Ok(empty_scalar(token.start))
    }

    fn parse_flow_sequence_entry_mapping_value(&mut self) -> Result<YEvent> {
        let token = self.peek_token()?;
        if token.typ == T::Value {
            self.skip_token();
            let next = self.peek_token()?;
            if next.typ != T::FlowEntry && next.typ != T::FlowSequenceEnd {
                self.states.push(State::FlowSequenceEntryMappingEnd);
                return self.parse_node(false, false);
            }
        }
        self.state = State::FlowSequenceEntryMappingEnd;
        // go-yaml uses the token peeked first (the value indicator), even after skipping it.
        Ok(empty_scalar(token.start))
    }

    fn parse_flow_sequence_entry_mapping_end(&mut self) -> Result<YEvent> {
        let token = self.peek_token()?;
        self.state = State::FlowSequenceEntry;
        Ok(YEvent::new(EventType::MappingEnd, token.start, token.start))
    }

    fn parse_flow_mapping_key(&mut self, first: bool) -> Result<YEvent> {
        if first {
            let token = self.peek_token()?;
            self.marks.push(token.start);
            self.skip_token();
        }
        let mut token = self.peek_token()?;
        if token.typ != T::FlowMappingEnd {
            if !first {
                if token.typ == T::FlowEntry {
                    self.skip_token();
                    token = self.peek_token()?;
                } else {
                    let context_mark = self.marks.pop().unwrap_or_default();
                    return parser_error_context(
                        "while parsing a flow mapping",
                        context_mark,
                        "did not find expected ',' or '}'",
                        token.start,
                    );
                }
            }
            if token.typ == T::Value {
                self.state = State::FlowMappingValue;
                return Ok(empty_scalar(token.start));
            }
            if token.typ == T::Key {
                self.skip_token();
                token = self.peek_token()?;
                if !matches!(token.typ, T::Value | T::FlowEntry | T::FlowMappingEnd) {
                    self.states.push(State::FlowMappingValue);
                    return self.parse_node(false, false);
                }
                self.state = State::FlowMappingValue;
                return Ok(empty_scalar(token.start));
            } else if token.typ != T::FlowMappingEnd {
                self.states.push(State::FlowMappingEmptyValue);
                return self.parse_node(false, false);
            }
        }
        self.pop_state();
        self.marks.pop();
        self.skip_token();
        Ok(YEvent::new(EventType::MappingEnd, token.start, token.end))
    }

    fn parse_flow_mapping_value(&mut self, empty: bool) -> Result<YEvent> {
        let mut token = self.peek_token()?;
        if empty && token.typ != T::Value {
            self.state = State::FlowMappingKey;
            return Ok(empty_scalar(token.start));
        }
        if token.typ == T::Value {
            self.skip_token();
            token = self.peek_token()?;
            if token.typ != T::FlowEntry && token.typ != T::FlowMappingEnd {
                self.states.push(State::FlowMappingKey);
                return self.parse_node(false, false);
            }
        }
        self.state = State::FlowMappingKey;
        Ok(empty_scalar(token.start))
    }
}

fn empty_scalar(mark: GMark) -> YEvent {
    YEvent::new(EventType::Scalar, mark, mark)
}
