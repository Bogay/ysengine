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

// Character classes, as in go-yaml. Reads past the end see NUL, as go-yaml's
// buffer does once the input is used up.

fn at(b: &[u8], i: usize) -> u8 {
    b.get(i).copied().unwrap_or(0)
}

fn is_alpha(b: &[u8], i: usize) -> bool {
    let c = at(b, i);
    c.is_ascii_alphanumeric() || c == b'_' || c == b'-'
}

fn is_flow_indicator(b: &[u8], i: usize) -> bool {
    matches!(at(b, i), b'[' | b']' | b'{' | b'}' | b',')
}

fn is_anchor_char(b: &[u8], i: usize) -> bool {
    is_printable(b, i)
        && !is_line_break(b, i)
        && !is_blank(b, i)
        && !is_bom(b, 0)
        && !is_flow_indicator(b, i)
        && at(b, i) <= 0x7F
}

fn is_tag_uri_char(b: &[u8], i: usize, verbatim: bool) -> bool {
    if is_alpha(b, i) {
        return true;
    }
    match at(b, i) {
        b';' | b'/' | b'?' | b':' | b'@' | b'&' | b'=' | b'+' | b'$' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'('
        | b')' | b'%' => true,
        b',' | b'[' | b']' | b'{' | b'}' => verbatim,
        _ => false,
    }
}

fn is_digit(b: &[u8], i: usize) -> bool {
    at(b, i).is_ascii_digit()
}

fn is_hex(b: &[u8], i: usize) -> bool {
    at(b, i).is_ascii_hexdigit()
}

fn as_hex(b: &[u8], i: usize) -> u32 {
    (at(b, i) as char).to_digit(16).unwrap_or(0)
}

fn is_printable(b: &[u8], i: usize) -> bool {
    let (c, c1, c2) = (at(b, i), at(b, i + 1), at(b, i + 2));
    c == 0x0A
        || (0x20..=0x7E).contains(&c)
        || (c == 0xC2 && c1 >= 0xA0)
        || (c > 0xC2 && c < 0xED)
        || (c == 0xED && c1 < 0xA0)
        || c == 0xEE
        || (c == 0xEF && !(c1 == 0xBB && c2 == 0xBF) && !(c1 == 0xBF && (c2 == 0xBE || c2 == 0xBF)))
}

fn is_zero(b: &[u8], i: usize) -> bool {
    at(b, i) == 0
}

/// go-yaml's `isBOM(b, i)` ignores `i` and checks the start of its decode
/// buffer, so callers pass 0. The reader has already dropped a leading BOM,
/// so this is true only when the input starts with two BOMs; a BOM later in
/// the input is never skipped (go-yaml then rejects it as a stray character).
/// Past go-yaml's first buffer refill (about 1.5 KB) its buffer start moves,
/// which this port does not model.
fn is_bom(b: &[u8], i: usize) -> bool {
    at(b, i) == 0xEF && at(b, i + 1) == 0xBB && at(b, i + 2) == 0xBF
}

fn is_space(b: &[u8], i: usize) -> bool {
    at(b, i) == b' '
}

fn is_tab(b: &[u8], i: usize) -> bool {
    at(b, i) == b'\t'
}

fn is_blank(b: &[u8], i: usize) -> bool {
    matches!(at(b, i), b' ' | b'\t')
}

fn is_line_break(b: &[u8], i: usize) -> bool {
    let (c, c1, c2) = (at(b, i), at(b, i + 1), at(b, i + 2));
    c == b'\r' || c == b'\n' || (c == 0xC2 && c1 == 0x85) || (c == 0xE2 && c1 == 0x80 && (c2 == 0xA8 || c2 == 0xA9))
}

fn is_crlf(b: &[u8], i: usize) -> bool {
    at(b, i) == b'\r' && at(b, i + 1) == b'\n'
}

fn is_break_or_zero(b: &[u8], i: usize) -> bool {
    is_line_break(b, i) || is_zero(b, i)
}

fn is_blank_or_zero(b: &[u8], i: usize) -> bool {
    is_blank(b, i) || is_break_or_zero(b, i)
}

fn is_end_of_scalar_in_flow(b: &[u8], i: usize) -> bool {
    match at(b, i) {
        b',' | b'[' | b']' | b'{' | b'}' => true,
        b':' => matches!(at(b, i + 1), b' ' | b',' | b']' | b'}'),
        _ => false,
    }
}

fn width(c: u8) -> usize {
    if c & 0x80 == 0 {
        1
    } else if c & 0xE0 == 0xC0 {
        2
    } else if c & 0xF0 == 0xE0 {
        3
    } else if c & 0xF8 == 0xF0 {
        4
    } else {
        0
    }
}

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

    // -----------------------------------------------------------------------
    // Reading.
    // -----------------------------------------------------------------------

    fn c(&self) -> u8 {
        at(&self.buf, self.pos)
    }

    fn c_at(&self, k: usize) -> u8 {
        at(&self.buf, self.pos + k)
    }

    fn skip(&mut self) {
        if !is_blank(&self.buf, self.pos) {
            self.newlines = 0;
        }
        let w = width(self.c()).max(1);
        self.mark.index += w;
        self.mark.column += 1;
        self.pos += w;
    }

    fn skip_line(&mut self) {
        if is_crlf(&self.buf, self.pos) {
            self.mark.index += 2;
            self.mark.column = 1;
            self.mark.line += 1;
            self.pos += 2;
            self.newlines += 1;
        } else if is_line_break(&self.buf, self.pos) {
            let w = width(self.c());
            self.mark.index += w;
            self.mark.column = 1;
            self.mark.line += 1;
            self.pos += w;
            self.newlines += 1;
        }
    }

    fn read(&mut self, s: &mut Vec<u8>) {
        if !is_blank(&self.buf, self.pos) {
            self.newlines = 0;
        }
        let w = width(self.c()).max(1);
        s.extend_from_slice(&self.buf[self.pos..(self.pos + w).min(self.buf.len())]);
        self.pos += w;
        self.mark.index += w;
        self.mark.column += 1;
    }

    fn read_line(&mut self, s: &mut Vec<u8>) {
        let (c, c1, c2) = (self.c(), self.c_at(1), self.c_at(2));
        let w = if c == b'\r' && c1 == b'\n' {
            s.push(b'\n');
            2
        } else if c == b'\r' || c == b'\n' {
            s.push(b'\n');
            1
        } else if c == 0xC2 && c1 == 0x85 {
            s.push(b'\n');
            2
        } else if c == 0xE2 && c1 == 0x80 && (c2 == 0xA8 || c2 == 0xA9) {
            s.extend_from_slice(&self.buf[self.pos..self.pos + 3]);
            3
        } else {
            return;
        };
        self.pos += w;
        self.mark.index += w;
        self.mark.column = 1;
        self.mark.line += 1;
        self.newlines += 1;
    }

    // -----------------------------------------------------------------------
    // The token queue.
    // -----------------------------------------------------------------------

    fn insert_token(&mut self, pos: isize, token: Token) {
        // Drop consumed tokens now and then, keeping the last two.
        if self.tokens_head > 1024 && self.tokens_head + 2 >= self.tokens.len() {
            let drop = self.tokens_head.min(self.tokens.len().saturating_sub(2));
            self.tokens.drain(..drop);
            self.tokens_head -= drop;
        }
        if pos < 0 {
            self.tokens.push(token);
        } else {
            self.tokens.insert(self.tokens_head + pos as usize, token);
        }
    }

    fn last_token(&self) -> Option<&Token> {
        self.tokens.last()
    }

    fn fetch_more_tokens(&mut self) -> Result<()> {
        loop {
            if self.tokens.len() >= 2 && self.tokens_head < self.tokens.len() - 2 {
                let first_key = if let Some(k) = self.simple_key_stack.first() {
                    Some(k.token_number)
                } else if self.simple_key_possible {
                    Some(self.simple_key.token_number)
                } else {
                    None
                };
                match first_key {
                    None => break,
                    Some(k) if self.tokens_parsed != k => break,
                    _ => {}
                }
            }
            self.fetch_next_token()?;
        }
        self.token_available = true;
        Ok(())
    }

    fn fetch_next_token(&mut self) -> Result<()> {
        if !self.stream_start_produced {
            return self.fetch_stream_start();
        }
        let scan_mark = self.mark;
        self.scan_to_next_token()?;
        self.unroll_indent(self.mark.column as isize, scan_mark)?;

        let b = &self.buf;
        let p = self.pos;
        if is_zero(b, p) {
            return self.fetch_stream_end();
        }
        if self.mark.column == 1 && at(b, p) == b'%' {
            return self.fetch_directive();
        }
        if self.mark.column == 1
            && at(b, p) == b'-'
            && at(b, p + 1) == b'-'
            && at(b, p + 2) == b'-'
            && is_blank_or_zero(b, p + 3)
        {
            return self.fetch_document_indicator(T::DocumentStart);
        }
        if self.mark.column == 1
            && at(b, p) == b'.'
            && at(b, p + 1) == b'.'
            && at(b, p + 2) == b'.'
            && is_blank_or_zero(b, p + 3)
        {
            return self.fetch_document_indicator(T::DocumentEnd);
        }
        let mut comment_mark = self.mark;
        if !self.tokens.is_empty()
            && ((self.flow_level == 0 && at(b, p) == b':') || (self.flow_level > 0 && at(b, p) == b','))
        {
            comment_mark = self.tokens.last().unwrap().start;
        }
        self.fetch_token_body()?;
        // The deferred part of go-yaml's fetchNextToken.
        if self.newlines == 0 && self.c() == b'#' && self.last_token().is_some_and(|t| t.end.index == self.mark.index) {
            return scanner_error("found a comment without preceding whitespace", self.mark);
        }
        if self.last_token().is_some_and(|t| t.typ == T::BlockEntry) {
            return Ok(());
        }
        self.scan_line_comment(comment_mark)
    }

    fn fetch_token_body(&mut self) -> Result<()> {
        let b = &self.buf;
        let p = self.pos;
        let c = at(b, p);
        match c {
            b'[' => return self.fetch_flow_collection_start(T::FlowSequenceStart),
            b'{' => return self.fetch_flow_collection_start(T::FlowMappingStart),
            b']' => return self.fetch_flow_collection_end(T::FlowSequenceEnd),
            b'}' => return self.fetch_flow_collection_end(T::FlowMappingEnd),
            b',' => return self.fetch_flow_entry(),
            _ => {}
        }
        if c == b'-' && is_blank_or_zero(b, p + 1) {
            return self.fetch_block_entry();
        }
        if c == b'?' && is_blank_or_zero(b, p + 1) {
            return self.fetch_key();
        }
        if c == b':' {
            let plain_scalar =
                self.last_token().is_some_and(|t| matches!(t.typ, T::Value | T::Key | T::FlowMappingStart))
                    && !is_flow_indicator(b, p + 1);
            if is_blank_or_zero(b, p + 1) || (self.flow_level > 0 && !self.is_flow_sequence() && !plain_scalar) {
                return self.fetch_value();
            }
        }
        match c {
            b'*' => return self.fetch_anchor(T::Alias),
            b'&' => return self.fetch_anchor(T::Anchor),
            b'!' => return self.fetch_tag(),
            b'|' if self.flow_level == 0 => return self.fetch_block_scalar(true),
            b'>' if self.flow_level == 0 => return self.fetch_block_scalar(false),
            b'\'' => return self.fetch_flow_scalar(true),
            b'"' => return self.fetch_flow_scalar(false),
            _ => {}
        }
        let indicator = is_blank_or_zero(b, p)
            || matches!(
                c,
                b'-' | b'?'
                    | b':'
                    | b','
                    | b'['
                    | b']'
                    | b'{'
                    | b'}'
                    | b'#'
                    | b'&'
                    | b'*'
                    | b'!'
                    | b'|'
                    | b'>'
                    | b'\''
                    | b'"'
                    | b'%'
                    | b'@'
                    | b'`'
            );
        if !indicator
            || (c == b'-' && !is_blank_or_zero(b, p + 1) && (self.flow_level == 0 || !is_flow_indicator(b, p + 1)))
            || ((c == b'?' || c == b':') && !is_blank_or_zero(b, p + 1))
        {
            return self.fetch_plain_scalar();
        }
        scanner_error_context(
            "while scanning for the next token",
            self.mark,
            "found character that cannot start any token",
            self.mark,
        )
    }

    fn fetch_anchor(&mut self, typ: T) -> Result<()> {
        self.save_simple_key()?;
        self.simple_key_allowed = false;
        let token = self.scan_anchor(typ)?;
        self.insert_token(-1, token);
        Ok(())
    }

    fn fetch_block_entry(&mut self) -> Result<()> {
        if self.flow_level == 0 {
            if !self.simple_key_allowed {
                return scanner_error("block sequence entries are not allowed in this context", self.mark);
            }
            self.roll_indent(self.mark.column as isize, -1, T::BlockSequenceStart, self.mark)?;
        }
        self.remove_simple_key()?;
        self.simple_key_allowed = true;
        let start = self.mark;
        self.skip();
        let token = Token::new(T::BlockEntry, start, self.mark);
        self.insert_token(-1, token);
        Ok(())
    }

    fn fetch_block_scalar(&mut self, literal: bool) -> Result<()> {
        self.remove_simple_key()?;
        self.simple_key_allowed = true;
        let token = self.scan_block_scalar(literal)?;
        self.insert_token(-1, token);
        Ok(())
    }

    fn fetch_directive(&mut self) -> Result<()> {
        self.unroll_indent(-1, self.mark)?;
        self.remove_simple_key()?;
        self.simple_key_allowed = false;
        let token = self.scan_directive()?;
        self.insert_token(-1, token);
        Ok(())
    }

    fn fetch_document_indicator(&mut self, typ: T) -> Result<()> {
        self.unroll_indent(-1, self.mark)?;
        self.remove_simple_key()?;
        self.simple_key_allowed = false;
        let start = self.mark;
        self.skip();
        self.skip();
        self.skip();
        let end = self.mark;
        if typ == T::DocumentEnd {
            while is_blank(&self.buf, self.pos) {
                self.skip();
            }
            if !is_break_or_zero(&self.buf, self.pos) && self.c() != b'#' {
                return scanner_error_context(
                    "while scanning a document-end marker",
                    start,
                    "found unexpected content after document-end marker",
                    self.mark,
                );
            }
        }
        self.insert_token(-1, Token::new(typ, start, end));
        Ok(())
    }

    fn fetch_flow_collection_end(&mut self, typ: T) -> Result<()> {
        self.remove_simple_key()?;
        self.decrease_flow_level();
        self.simple_key_allowed = false;
        let start = self.mark;
        self.skip();
        self.insert_token(-1, Token::new(typ, start, self.mark));
        Ok(())
    }

    fn fetch_flow_collection_start(&mut self, typ: T) -> Result<()> {
        self.save_simple_key()?;
        self.increase_flow_level()?;
        self.simple_key_allowed = true;
        let start = self.mark;
        self.skip();
        self.insert_token(-1, Token::new(typ, start, self.mark));
        Ok(())
    }

    fn fetch_flow_entry(&mut self) -> Result<()> {
        self.remove_simple_key()?;
        self.simple_key_allowed = true;
        let start = self.mark;
        self.skip();
        self.insert_token(-1, Token::new(T::FlowEntry, start, self.mark));
        Ok(())
    }

    fn fetch_flow_scalar(&mut self, single: bool) -> Result<()> {
        self.save_simple_key()?;
        self.simple_key_allowed = false;
        let token = self.scan_flow_scalar(single)?;
        self.insert_token(-1, token);
        Ok(())
    }

    fn fetch_key(&mut self) -> Result<()> {
        if self.flow_level == 0 {
            if !self.simple_key_allowed {
                return scanner_error("mapping keys are not allowed in this context", self.mark);
            }
            self.roll_indent(self.mark.column as isize, -1, T::BlockMappingStart, self.mark)?;
        }
        self.remove_simple_key()?;
        self.simple_key_allowed = self.flow_level == 0;
        let start = self.mark;
        self.skip();
        self.insert_token(-1, Token::new(T::Key, start, self.mark));
        Ok(())
    }

    fn fetch_plain_scalar(&mut self) -> Result<()> {
        self.save_simple_key()?;
        self.simple_key_allowed = false;
        let token = self.scan_plain_scalar()?;
        self.insert_token(-1, token);
        Ok(())
    }

    fn fetch_stream_end(&mut self) -> Result<()> {
        if self.mark.column != 1 {
            self.mark.column = 1;
            self.mark.line += 1;
        }
        self.unroll_indent(-1, self.mark)?;
        self.remove_simple_key()?;
        self.simple_key = SimpleKey::default();
        self.simple_key_stack.clear();
        self.simple_key_allowed = false;
        self.insert_token(-1, Token::new(T::StreamEnd, self.mark, self.mark));
        Ok(())
    }

    fn fetch_stream_start(&mut self) -> Result<()> {
        self.indent = -1;
        self.simple_key = SimpleKey::default();
        self.simple_key_stack.clear();
        self.simple_key_allowed = true;
        self.stream_start_produced = true;
        self.insert_token(-1, Token::new(T::StreamStart, self.mark, self.mark));
        Ok(())
    }

    fn fetch_tag(&mut self) -> Result<()> {
        self.save_simple_key()?;
        self.simple_key_allowed = false;
        let token = self.scan_tag()?;
        self.insert_token(-1, token);
        Ok(())
    }

    fn fetch_value(&mut self) -> Result<()> {
        if self.flow_level > 0 && (self.mark.column as isize) <= self.indent {
            return scanner_error("mapping values are not allowed in this context", self.mark);
        }
        if self.simple_key_possible && self.simple_key.mark.line == self.mark.line {
            let sk = self.simple_key;
            let token = Token::new(T::Key, sk.mark, sk.mark);
            self.insert_token(sk.token_number as isize - self.tokens_parsed as isize, token);
            self.roll_indent(sk.mark.column as isize, sk.token_number as isize, T::BlockMappingStart, sk.mark)?;
            self.simple_key_possible = false;
            self.simple_key.required = false;
            self.simple_key_allowed = false;
        } else {
            if self.flow_level == 0 {
                if !self.simple_key_allowed {
                    return scanner_error("mapping values are not allowed in this context", self.mark);
                }
                self.roll_indent(self.mark.column as isize, -1, T::BlockMappingStart, self.mark)?;
            }
            self.simple_key_allowed = self.flow_level == 0;
        }
        let start = self.mark;
        self.skip();
        self.insert_token(-1, Token::new(T::Value, start, self.mark));
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Scanning tokens.
    // -----------------------------------------------------------------------

    fn scan_anchor(&mut self, typ: T) -> Result<Token> {
        let mut s = Vec::new();
        let start = self.mark;
        self.skip();
        while is_anchor_char(&self.buf, self.pos) {
            if self.c() == b':' {
                // A colon run belongs to the name only if a name character follows it.
                let mut offset = 1;
                while self.c_at(offset) == b':' {
                    offset += 1;
                }
                if !is_anchor_char(&self.buf, self.pos + offset) {
                    break;
                }
                for _ in 0..offset {
                    self.read(&mut s);
                }
            }
            self.read(&mut s);
        }
        let end = self.mark;
        let c = self.c();
        if s.is_empty()
            || !(is_blank_or_zero(&self.buf, self.pos)
                || matches!(c, b'?' | b':' | b',' | b']' | b'}' | b'%' | b'@' | b'`'))
        {
            let context = if typ == T::Anchor { "while scanning an anchor" } else { "while scanning an alias" };
            return scanner_error_context(
                context,
                start,
                "did not find expected alphabetic or numeric character",
                self.mark,
            );
        }
        let mut token = Token::new(typ, start, end);
        token.value = s;
        Ok(token)
    }

    fn scan_block_scalar(&mut self, literal: bool) -> Result<Token> {
        let start = self.mark;
        self.skip();
        let mut chomping = 0i8;
        let mut increment = 0isize;
        if self.c() == b'+' || self.c() == b'-' {
            chomping = if self.c() == b'+' { 1 } else { -1 };
            self.skip();
            if is_digit(&self.buf, self.pos) {
                if self.c() == b'0' {
                    return scanner_error_context(
                        "while scanning a block scalar",
                        start,
                        "found an indentation indicator equal to 0",
                        self.mark,
                    );
                }
                increment = (self.c() - b'0') as isize;
                self.skip();
            }
        } else if is_digit(&self.buf, self.pos) {
            if self.c() == b'0' {
                return scanner_error_context(
                    "while scanning a block scalar",
                    start,
                    "found an indentation indicator equal to 0",
                    self.mark,
                );
            }
            increment = (self.c() - b'0') as isize;
            self.skip();
            if self.c() == b'+' || self.c() == b'-' {
                chomping = if self.c() == b'+' { 1 } else { -1 };
                self.skip();
            }
        }
        let header_end = self.mark.index;
        while is_blank(&self.buf, self.pos) {
            self.skip();
        }
        if self.c() == b'#' {
            if self.mark.index == header_end {
                return scanner_error_context(
                    "while scanning a block scalar",
                    start,
                    "found a comment without preceding whitespace",
                    self.mark,
                );
            }
            self.scan_line_comment(start)?;
            while !is_break_or_zero(&self.buf, self.pos) {
                self.skip();
            }
        }
        if !is_break_or_zero(&self.buf, self.pos) {
            return scanner_error_context(
                "while scanning a block scalar",
                start,
                "did not find expected comment or line break",
                self.mark,
            );
        }
        if is_line_break(&self.buf, self.pos) {
            self.skip_line();
        }
        let mut end = self.mark;
        let mut indent: isize = 0;
        if increment > 0 {
            indent = if self.indent >= 0 { self.indent + increment } else { increment + 1 };
        }
        let mut s = Vec::new();
        let mut leading_break = Vec::new();
        let mut trailing_breaks = Vec::new();
        self.scan_block_scalar_breaks(&mut indent, &mut trailing_breaks, start, &mut end)?;
        let mut leading_blank = false;
        while self.mark.column as isize == indent && !is_zero(&self.buf, self.pos) {
            let trailing_blank = is_blank(&self.buf, self.pos);
            if !literal && !leading_blank && !trailing_blank && leading_break.first() == Some(&b'\n') {
                if trailing_breaks.is_empty() {
                    s.push(b' ');
                }
            } else {
                s.extend_from_slice(&leading_break);
            }
            leading_break.clear();
            s.extend_from_slice(&trailing_breaks);
            trailing_breaks.clear();
            leading_blank = is_blank(&self.buf, self.pos);
            let line_start = s.len();
            while !is_break_or_zero(&self.buf, self.pos) {
                self.read(&mut s);
            }
            let blank_line = s[line_start..].iter().all(|&c| c == b' ' || c == b'\t');
            if is_zero(&self.buf, self.pos) && blank_line {
                leading_break.push(b'\n');
            } else {
                self.read_line(&mut leading_break);
            }
            self.scan_block_scalar_breaks(&mut indent, &mut trailing_breaks, start, &mut end)?;
        }
        if chomping != -1 {
            s.extend_from_slice(&leading_break);
        }
        if chomping == 1 {
            s.extend_from_slice(&trailing_breaks);
        }
        let mut token = Token::new(T::Scalar, start, end);
        token.value = s;
        token.style = if literal { ScalarStyle::Literal } else { ScalarStyle::Folded };
        Ok(token)
    }

    fn scan_block_scalar_breaks(
        &mut self,
        indent: &mut isize,
        breaks: &mut Vec<u8>,
        start: GMark,
        end: &mut GMark,
    ) -> Result<()> {
        *end = self.mark;
        let mut max_indent: isize = 0;
        loop {
            while (*indent == 0 || (self.mark.column as isize) < *indent) && is_space(&self.buf, self.pos) {
                self.skip();
            }
            if self.mark.column as isize > max_indent {
                max_indent = self.mark.column as isize;
            }
            let col = self.mark.column as isize;
            if is_tab(&self.buf, self.pos) && ((*indent == 0 && col <= self.indent) || (*indent > 0 && col < *indent)) {
                return scanner_error_context(
                    "while scanning a block scalar",
                    start,
                    "found a tab character where an indentation space is expected",
                    self.mark,
                );
            }
            if !is_line_break(&self.buf, self.pos) {
                break;
            }
            self.read_line(breaks);
            *end = self.mark;
        }
        let col = self.mark.column as isize;
        if is_zero(&self.buf, self.pos) && self.mark.line > start.line && col > 1 && (*indent == 0 || col <= *indent) {
            breaks.push(b'\n');
        }
        if *indent == 0 {
            *indent = max_indent;
            if *indent < self.indent + 1 {
                *indent = self.indent + 1;
            }
            if *indent < 1 {
                *indent = 1;
            }
        }
        Ok(())
    }

    /// Scan comment lines, as go-yaml does to collect head and foot comments.
    /// Only where they are matters here (for block-end marks).
    fn scan_comments(&mut self, scan_mark: GMark) -> Result<()> {
        let mut scan_mark = scan_mark;
        let mut token = self.tokens.last().cloned().expect("a token before comments");
        if token.typ == T::FlowEntry && self.tokens.len() > 1 {
            token = self.tokens[self.tokens.len() - 2].clone();
        }
        let mut start_mark = GMark::default();
        let mut next_indent = self.indent.max(0);
        let mut recent_empty = false;
        let mut first_empty = self.newlines <= 1;
        let mut line = self.mark.line;
        let mut column = self.mark.column;
        let mut text = false;
        let mut foot_line: isize = -1;
        if scan_mark.line > 0 {
            foot_line = self.mark.line as isize - self.newlines as isize + 1;
            if self.newlines == 0 && self.mark.column > 1 {
                foot_line += 1;
            }
        }
        let mut peek = 0usize;
        while peek < 512 {
            column += 1;
            let b = &self.buf;
            let i = self.pos + peek;
            if is_blank(b, i) {
                peek += 1;
                continue;
            }
            let c = at(b, i);
            let close_flow = self.flow_level > 0 && (c == b']' || c == b'}');
            if close_flow || is_break_or_zero(b, i) {
                if (close_flow || !recent_empty)
                    && (close_flow
                        || first_empty
                            && ((start_mark.line as isize == foot_line && token.typ != T::Value)
                                || (start_mark.column as isize - 1) < next_indent))
                    && text
                {
                    let here = GMark { index: self.mark.index + peek, line, column };
                    self.comments.push(Comment { scan: scan_mark, start: start_mark, end: here });
                    scan_mark = here;
                    text = false;
                }
                if !is_line_break(&self.buf, self.pos + peek) {
                    break;
                }
                first_empty = false;
                recent_empty = true;
                column = 1;
                line += 1;
                peek += 1;
                continue;
            }
            if text && (close_flow || ((column as isize - 1) < next_indent && column != start_mark.column)) {
                let here = GMark { index: self.mark.index + peek, line, column };
                self.comments.push(Comment { scan: scan_mark, start: start_mark, end: here });
                scan_mark = here;
                text = false;
            }
            if c != b'#' {
                break;
            }
            if !text {
                start_mark = GMark { index: self.mark.index + peek, line, column };
            }
            recent_empty = false;
            let seen = self.mark.index + peek;
            loop {
                if is_break_or_zero(&self.buf, self.pos) {
                    if self.mark.index >= seen {
                        break;
                    }
                    self.skip_line();
                } else if self.mark.index >= seen {
                    let mut sink = Vec::new();
                    self.read(&mut sink);
                    text = true;
                } else {
                    self.skip();
                }
            }
            peek = 0;
            column = 1;
            line = self.mark.line;
            next_indent = self.indent.max(0);
        }
        if text {
            let end = GMark { index: (self.mark.index + peek).saturating_sub(1), line, column };
            self.comments.push(Comment { scan: scan_mark, start: start_mark, end });
        }
        Ok(())
    }

    fn scan_directive(&mut self) -> Result<Token> {
        let start = self.mark;
        self.skip();
        let name = self.scan_directive_name(start)?;
        let token = if name == b"YAML" {
            let (major, minor) = self.scan_version_directive_value(start)?;
            let mut t = Token::new(T::VersionDirective, start, self.mark);
            t.major = major;
            t.minor = minor;
            t
        } else if name == b"TAG" {
            let (handle, prefix) = self.scan_tag_directive_value(start)?;
            let mut t = Token::new(T::TagDirective, start, self.mark);
            t.value = handle;
            t.prefix = prefix;
            t
        } else {
            return scanner_error_context(
                "while scanning a directive",
                start,
                "found unknown directive name",
                self.mark,
            );
        };
        while is_blank(&self.buf, self.pos) {
            self.skip();
        }
        if self.c() == b'#' {
            if self.mark.index == token.end.index {
                return scanner_error_context(
                    "while scanning a directive",
                    start,
                    "found a comment without preceding whitespace",
                    self.mark,
                );
            }
            while !is_break_or_zero(&self.buf, self.pos) {
                self.skip();
            }
        }
        if !is_break_or_zero(&self.buf, self.pos) {
            return scanner_error_context(
                "while scanning a directive",
                start,
                "did not find expected comment or line break",
                self.mark,
            );
        }
        if is_line_break(&self.buf, self.pos) {
            self.skip_line();
        }
        Ok(token)
    }

    fn scan_directive_name(&mut self, start: GMark) -> Result<Vec<u8>> {
        let mut s = Vec::new();
        while is_alpha(&self.buf, self.pos) {
            self.read(&mut s);
        }
        if s.is_empty() {
            return scanner_error_context(
                "while scanning a directive",
                start,
                "could not find expected directive name",
                self.mark,
            );
        }
        if !is_blank_or_zero(&self.buf, self.pos) {
            return scanner_error_context(
                "while scanning a directive",
                start,
                "found unexpected non-alphabetical character",
                self.mark,
            );
        }
        Ok(s)
    }

    fn scan_flow_scalar(&mut self, single: bool) -> Result<Token> {
        let start = self.mark;
        self.skip();
        let mut s = Vec::new();
        let mut leading_break = Vec::new();
        let mut trailing_breaks = Vec::new();
        let mut whitespaces = Vec::new();
        loop {
            let b = &self.buf;
            let p = self.pos;
            if self.mark.column == 1
                && ((at(b, p) == b'-' && at(b, p + 1) == b'-' && at(b, p + 2) == b'-')
                    || (at(b, p) == b'.' && at(b, p + 1) == b'.' && at(b, p + 2) == b'.'))
                && is_blank_or_zero(b, p + 3)
            {
                return scanner_error_context(
                    "while scanning a quoted scalar",
                    start,
                    "found unexpected document indicator",
                    self.mark,
                );
            }
            if is_zero(b, p) {
                return scanner_error_context(
                    "while scanning a quoted scalar",
                    start,
                    "found unexpected end of stream",
                    self.mark,
                );
            }
            let mut leading_blanks = false;
            while !is_blank_or_zero(&self.buf, self.pos) {
                let c = self.c();
                if single && c == b'\'' && self.c_at(1) == b'\'' {
                    s.push(b'\'');
                    self.skip();
                    self.skip();
                } else if (single && c == b'\'') || (!single && c == b'"') {
                    break;
                } else if !single && c == b'\\' && is_line_break(&self.buf, self.pos + 1) {
                    self.skip();
                    self.skip_line();
                    leading_blanks = true;
                    break;
                } else if !single && c == b'\\' {
                    let mut code_length = 0;
                    match self.c_at(1) {
                        b'0' => s.push(0),
                        b'a' => s.push(0x07),
                        b'b' => s.push(0x08),
                        b't' | b'\t' => s.push(0x09),
                        b'n' => s.push(0x0A),
                        b'v' => s.push(0x0B),
                        b'f' => s.push(0x0C),
                        b'r' => s.push(0x0D),
                        b'e' => s.push(0x1B),
                        b' ' => s.push(0x20),
                        b'"' => s.push(b'"'),
                        b'/' => s.push(b'/'),
                        b'\\' => s.push(b'\\'),
                        b'N' => s.extend_from_slice(b"\xC2\x85"),
                        b'_' => s.extend_from_slice(b"\xC2\xA0"),
                        b'L' => s.extend_from_slice(b"\xE2\x80\xA8"),
                        b'P' => s.extend_from_slice(b"\xE2\x80\xA9"),
                        b'x' => code_length = 2,
                        b'u' => code_length = 4,
                        b'U' => code_length = 8,
                        _ => {
                            return scanner_error_context(
                                "while scanning a quoted scalar",
                                start,
                                "found unknown escape character",
                                self.mark,
                            );
                        }
                    }
                    self.skip();
                    self.skip();
                    if code_length > 0 {
                        let mut value: u32 = 0;
                        for k in 0..code_length {
                            if !is_hex(&self.buf, self.pos + k) {
                                return scanner_error_context(
                                    "while scanning a quoted scalar",
                                    start,
                                    "did not find expected hexadecimal number",
                                    self.mark,
                                );
                            }
                            value = (value << 4) + as_hex(&self.buf, self.pos + k);
                        }
                        let Some(ch) = char::from_u32(value) else {
                            return scanner_error_context(
                                "while scanning a quoted scalar",
                                start,
                                "found invalid Unicode character escape code",
                                self.mark,
                            );
                        };
                        let mut tmp = [0u8; 4];
                        s.extend_from_slice(ch.encode_utf8(&mut tmp).as_bytes());
                        for _ in 0..code_length {
                            self.skip();
                        }
                    }
                } else {
                    self.read(&mut s);
                }
            }
            let c = self.c();
            if (single && c == b'\'') || (!single && c == b'"') {
                break;
            }
            while is_blank(&self.buf, self.pos) || is_line_break(&self.buf, self.pos) {
                if is_blank(&self.buf, self.pos) {
                    if !leading_blanks {
                        self.read(&mut whitespaces);
                    } else {
                        self.skip();
                    }
                } else if !leading_blanks {
                    whitespaces.clear();
                    self.read_line(&mut leading_break);
                    leading_blanks = true;
                } else {
                    self.read_line(&mut trailing_breaks);
                }
            }
            if leading_blanks {
                if leading_break.first() == Some(&b'\n') {
                    if trailing_breaks.is_empty() {
                        s.push(b' ');
                    } else {
                        s.extend_from_slice(&trailing_breaks);
                    }
                } else {
                    s.extend_from_slice(&leading_break);
                    s.extend_from_slice(&trailing_breaks);
                }
                trailing_breaks.clear();
                leading_break.clear();
            } else {
                s.extend_from_slice(&whitespaces);
                whitespaces.clear();
            }
        }
        self.skip();
        let mut token = Token::new(T::Scalar, start, self.mark);
        token.value = s;
        token.style = if single { ScalarStyle::Single } else { ScalarStyle::Double };
        Ok(token)
    }

    fn scan_line_comment(&mut self, token_mark: GMark) -> Result<()> {
        if self.newlines > 0 {
            return Ok(());
        }
        let mut start_mark = GMark::default();
        let mut text = false;
        let mut peek = 0;
        while peek < 512 {
            if is_blank(&self.buf, self.pos + peek) {
                peek += 1;
                continue;
            }
            if at(&self.buf, self.pos + peek) == b'#' {
                let seen = self.mark.index + peek;
                loop {
                    if is_break_or_zero(&self.buf, self.pos) {
                        if self.mark.index >= seen {
                            break;
                        }
                        self.skip_line();
                    } else if self.mark.index >= seen {
                        if !text {
                            start_mark = self.mark;
                        }
                        let mut sink = Vec::new();
                        self.read(&mut sink);
                        text = true;
                    } else {
                        self.skip();
                    }
                }
            }
            break;
        }
        if text {
            self.comments.push(Comment { scan: token_mark, start: start_mark, end: self.mark });
        }
        Ok(())
    }

    fn scan_plain_scalar(&mut self) -> Result<Token> {
        let mut s = Vec::new();
        let mut leading_break = Vec::new();
        let mut trailing_breaks = Vec::new();
        let mut whitespaces = Vec::new();
        let mut leading_blanks = false;
        let indent = self.indent + 1;
        let start = self.mark;
        let mut end = self.mark;
        loop {
            let b = &self.buf;
            let p = self.pos;
            if self.mark.column == 1
                && ((at(b, p) == b'-' && at(b, p + 1) == b'-' && at(b, p + 2) == b'-')
                    || (at(b, p) == b'.' && at(b, p + 1) == b'.' && at(b, p + 2) == b'.'))
                && is_blank_or_zero(b, p + 3)
            {
                break;
            }
            if at(b, p) == b'#' {
                break;
            }
            while !is_blank_or_zero(&self.buf, self.pos) {
                let b = &self.buf;
                let p = self.pos;
                if (at(b, p) == b':' && is_blank_or_zero(b, p + 1))
                    || (self.flow_level > 0 && is_end_of_scalar_in_flow(b, p))
                {
                    break;
                }
                if leading_blanks || !whitespaces.is_empty() {
                    if leading_blanks {
                        if leading_break.first() == Some(&b'\n') {
                            if trailing_breaks.is_empty() {
                                s.push(b' ');
                            } else {
                                s.extend_from_slice(&trailing_breaks);
                            }
                        } else {
                            s.extend_from_slice(&leading_break);
                            s.extend_from_slice(&trailing_breaks);
                        }
                        trailing_breaks.clear();
                        leading_break.clear();
                        leading_blanks = false;
                    } else {
                        s.extend_from_slice(&whitespaces);
                        whitespaces.clear();
                    }
                }
                self.read(&mut s);
                end = self.mark;
            }
            if !(is_blank(&self.buf, self.pos) || is_line_break(&self.buf, self.pos)) {
                break;
            }
            let mut bad_tab = GMark::default();
            while is_blank(&self.buf, self.pos) || is_line_break(&self.buf, self.pos) {
                if is_blank(&self.buf, self.pos) {
                    if leading_blanks
                        && (self.mark.column as isize) < indent
                        && is_tab(&self.buf, self.pos)
                        && bad_tab.line == 0
                    {
                        bad_tab = self.mark;
                    }
                    if !leading_blanks {
                        self.read(&mut whitespaces);
                    } else {
                        self.skip();
                    }
                } else {
                    if !leading_blanks {
                        whitespaces.clear();
                        self.read_line(&mut leading_break);
                        leading_blanks = true;
                    } else {
                        self.read_line(&mut trailing_breaks);
                    }
                    bad_tab = GMark::default();
                }
            }
            if bad_tab.line != 0 && !is_zero(&self.buf, self.pos) && self.c() != b'#' {
                return scanner_error_context(
                    "while scanning a plain scalar",
                    start,
                    "found a tab character that violates indentation",
                    bad_tab,
                );
            }
            if self.flow_level == 0 && (self.mark.column as isize) < indent {
                break;
            }
        }
        let mut token = Token::new(T::Scalar, start, end);
        token.value = s;
        token.style = ScalarStyle::Plain;
        if leading_blanks {
            self.simple_key_allowed = true;
        }
        Ok(token)
    }

    fn scan_tag(&mut self) -> Result<Token> {
        let start = self.mark;
        let mut handle;
        let mut suffix;
        if self.c_at(1) == b'<' {
            handle = Vec::new();
            self.skip();
            self.skip();
            suffix = self.scan_tag_uri(false, true, &[], start)?;
            if self.c() != b'>' {
                return scanner_error_context(
                    "while scanning a tag",
                    start,
                    "did not find the expected '>'",
                    self.mark,
                );
            }
            self.skip();
        } else {
            handle = self.scan_tag_handle(false, start)?;
            if handle[0] == b'!' && handle.len() > 1 && handle[handle.len() - 1] == b'!' {
                suffix = self.scan_tag_uri(false, false, &[], start)?;
            } else {
                suffix = self.scan_tag_uri(false, false, &handle, start)?;
                handle = vec![b'!'];
                if suffix.is_empty() {
                    std::mem::swap(&mut handle, &mut suffix);
                }
            }
        }
        let c = self.c();
        if !is_blank_or_zero(&self.buf, self.pos) && !(self.flow_level > 0 && matches!(c, b',' | b']' | b'}')) {
            return scanner_error_context(
                "while scanning a tag",
                start,
                "did not find expected whitespace or line break",
                self.mark,
            );
        }
        let mut token = Token::new(T::Tag, start, self.mark);
        token.value = handle;
        token.suffix = suffix;
        Ok(token)
    }

    fn scan_tag_directive_value(&mut self, start: GMark) -> Result<(Vec<u8>, Vec<u8>)> {
        while is_blank(&self.buf, self.pos) {
            self.skip();
        }
        let handle = self.scan_tag_handle(true, start)?;
        if !is_blank(&self.buf, self.pos) {
            return scanner_error_context(
                "while scanning a %TAG directive",
                start,
                "did not find expected whitespace",
                self.mark,
            );
        }
        while is_blank(&self.buf, self.pos) {
            self.skip();
        }
        let prefix = self.scan_tag_uri(true, true, &[], start)?;
        if !is_blank_or_zero(&self.buf, self.pos) {
            return scanner_error_context(
                "while scanning a %TAG directive",
                start,
                "did not find expected whitespace or line break",
                self.mark,
            );
        }
        Ok((handle, prefix))
    }

    fn tag_error<X>(&self, directive: bool, start: GMark, problem: &str) -> Result<X> {
        let context = if directive { "while parsing a %TAG directive" } else { "while parsing a tag" };
        scanner_error_context(context, start, problem, self.mark)
    }

    fn scan_tag_handle(&mut self, directive: bool, start: GMark) -> Result<Vec<u8>> {
        if self.c() != b'!' {
            return self.tag_error(directive, start, "did not find expected '!'");
        }
        let mut s = Vec::new();
        self.read(&mut s);
        while is_alpha(&self.buf, self.pos) {
            self.read(&mut s);
        }
        if self.c() == b'!' {
            self.read(&mut s);
        } else if directive && s != b"!" {
            return self.tag_error(directive, start, "did not find expected '!'");
        }
        Ok(s)
    }

    fn scan_tag_uri(&mut self, directive: bool, verbatim: bool, head: &[u8], start: GMark) -> Result<Vec<u8>> {
        let mut s = Vec::new();
        let mut has_tag = !head.is_empty();
        if head.len() > 1 {
            s.extend_from_slice(&head[1..]);
        }
        while is_tag_uri_char(&self.buf, self.pos, verbatim) {
            if self.c() == b'%' {
                self.scan_uri_escapes(directive, start, &mut s)?;
            } else {
                self.read(&mut s);
            }
            has_tag = true;
        }
        if !verbatim {
            let c = self.c();
            let flow_end = self.flow_level > 0 && is_flow_indicator(&self.buf, self.pos);
            if !is_blank_or_zero(&self.buf, self.pos) && !flow_end && (0x20..=0x7E).contains(&c) {
                let msg = format!("found character '{}' that is not allowed in a YAML tag", c as char);
                return self.tag_error(directive, start, &msg);
            }
        }
        if !has_tag {
            return self.tag_error(directive, start, "did not find expected tag URI");
        }
        Ok(s)
    }

    fn scan_to_next_token(&mut self) -> Result<()> {
        let scan_mark = self.mark;
        loop {
            if self.mark.column == 1 && is_bom(&self.buf, 0) {
                self.skip();
            }
            while self.c() == b' ' || ((self.flow_level > 0 || !self.simple_key_allowed) && self.c() == b'\t') {
                self.skip();
            }
            if self.flow_level == 0 && is_tab(&self.buf, self.pos) {
                if let Some(previous) = self.tokens.last() {
                    if (previous.typ == T::BlockEntry && previous.end.line == self.mark.line)
                        || (self.mark.line > previous.end.line && (self.mark.column as isize) > self.indent)
                    {
                        self.block_indent_tab = self.mark;
                        while is_blank(&self.buf, self.pos) {
                            self.skip();
                        }
                    }
                }
            }
            if self.flow_level == 0 && is_tab(&self.buf, self.pos) {
                let tab_mark = self.mark;
                while is_blank(&self.buf, self.pos) {
                    self.skip();
                }
                let root_flow = self.indent < 0 && (self.c() == b'[' || self.c() == b'{');
                if root_flow {
                    self.block_indent_tab = tab_mark;
                }
                if !root_flow && !is_break_or_zero(&self.buf, self.pos) && self.c() != b'#' {
                    return scanner_error_context(
                        "while scanning for the next token",
                        tab_mark,
                        "found character that cannot start any token",
                        tab_mark,
                    );
                }
            }
            if self.c() == b'#' {
                self.scan_comments(scan_mark)?;
            }
            if is_line_break(&self.buf, self.pos) {
                self.skip_line();
                if self.flow_level == 0 {
                    self.simple_key_allowed = true;
                }
            } else {
                break;
            }
        }
        Ok(())
    }

    fn scan_uri_escapes(&mut self, directive: bool, start: GMark, s: &mut Vec<u8>) -> Result<()> {
        let mut w = 1024usize;
        while w > 0 {
            if !(self.c() == b'%' && is_hex(&self.buf, self.pos + 1) && is_hex(&self.buf, self.pos + 2)) {
                return self.tag_error(directive, start, "did not find URI escaped octet");
            }
            let octet = ((as_hex(&self.buf, self.pos + 1) << 4) + as_hex(&self.buf, self.pos + 2)) as u8;
            if w == 1024 {
                w = width(octet);
                if w == 0 {
                    return self.tag_error(directive, start, "found an incorrect leading UTF-8 octet");
                }
            } else if octet & 0xC0 != 0x80 {
                return self.tag_error(directive, start, "found an incorrect trailing UTF-8 octet");
            }
            s.push(octet);
            self.skip();
            self.skip();
            self.skip();
            w -= 1;
        }
        Ok(())
    }

    fn scan_version_directive_number(&mut self, start: GMark) -> Result<i8> {
        let mut value: i8 = 0;
        let mut length: i8 = 0;
        while is_digit(&self.buf, self.pos) {
            length += 1;
            if length > MAX_NUMBER_LENGTH {
                return scanner_error_context(
                    "while scanning a %YAML directive",
                    start,
                    "found extremely long version number",
                    self.mark,
                );
            }
            value = value.wrapping_mul(10).wrapping_add((self.c() - b'0') as i8);
            self.skip();
        }
        if length == 0 {
            return scanner_error_context(
                "while scanning a %YAML directive",
                start,
                "did not find expected version number",
                self.mark,
            );
        }
        Ok(value)
    }

    fn scan_version_directive_value(&mut self, start: GMark) -> Result<(i8, i8)> {
        while is_blank(&self.buf, self.pos) {
            self.skip();
        }
        let major = self.scan_version_directive_number(start)?;
        if self.c() != b'.' {
            return scanner_error_context(
                "while scanning a %YAML directive",
                start,
                "did not find expected digit or '.' character",
                self.mark,
            );
        }
        self.skip();
        let minor = self.scan_version_directive_number(start)?;
        Ok((major, minor))
    }

    // -----------------------------------------------------------------------
    // Simple keys, flow levels and indentation.
    // -----------------------------------------------------------------------

    fn save_simple_key(&mut self) -> Result<()> {
        let required = self.flow_level == 0 && self.indent == self.mark.column as isize;
        if self.simple_key_allowed {
            self.remove_simple_key()?;
            self.simple_key_possible = true;
            self.simple_key = SimpleKey {
                required,
                flow_level: self.flow_level,
                token_number: self.tokens_parsed + (self.tokens.len() - self.tokens_head),
                mark: self.mark,
            };
        }
        Ok(())
    }

    fn remove_simple_key(&mut self) -> Result<()> {
        if self.simple_key.required {
            return scanner_error_context(
                "while scanning a simple key",
                self.simple_key.mark,
                "could not find expected ':'",
                self.mark,
            );
        }
        self.simple_key_possible = false;
        Ok(())
    }

    fn is_flow_sequence(&self) -> bool {
        self.tokens.last().is_some_and(|t| matches!(t.typ, T::FlowEntry | T::FlowSequenceStart))
    }

    fn increase_flow_level(&mut self) -> Result<()> {
        self.flow_level += 1;
        if self.flow_level > MAX_DEPTH {
            return scanner_error_context(
                "while increasing flow level",
                self.simple_key.mark,
                &format!("exceeded max depth of {MAX_DEPTH}"),
                self.mark,
            );
        }
        if self.simple_key_possible {
            self.simple_key_stack.push(self.simple_key);
        }
        self.simple_key = SimpleKey::default();
        Ok(())
    }

    fn decrease_flow_level(&mut self) {
        if self.flow_level > 0 {
            self.flow_level -= 1;
            if let Some(last) = self.simple_key_stack.last() {
                if last.flow_level == self.flow_level {
                    self.simple_key = self.simple_key_stack.pop().unwrap();
                    self.simple_key_possible = true;
                }
            }
        }
    }

    fn roll_indent(&mut self, column: isize, number: isize, typ: T, mark: GMark) -> Result<()> {
        if self.flow_level > 0 {
            return Ok(());
        }
        if self.indent < column {
            if self.block_indent_tab.line != 0 && self.block_indent_tab.line == mark.line {
                return scanner_error(
                    "found a tab character where an indentation space is expected",
                    self.block_indent_tab,
                );
            }
            self.indents.push(self.indent);
            self.indent = column;
            if self.indents.len() > MAX_DEPTH {
                return scanner_error_context(
                    "while increasing indent level",
                    self.simple_key.mark,
                    &format!("exceeded max depth of {MAX_DEPTH}"),
                    self.mark,
                );
            }
            let token = Token::new(typ, mark, mark);
            let number = if number > -1 { number - self.tokens_parsed as isize } else { number };
            self.insert_token(number, token);
        }
        Ok(())
    }

    fn unroll_indent(&mut self, column: isize, scan_mark: GMark) -> Result<()> {
        if self.flow_level > 0 {
            return Ok(());
        }
        let mut block_mark = scan_mark;
        block_mark.index = block_mark.index.wrapping_sub(1);
        while self.indent > column {
            let mut stop_index = block_mark.index;
            for comment in self.comments.iter().rev() {
                if comment.end.index < stop_index {
                    break;
                }
                if comment.start.column as isize == self.indent + 1 {
                    block_mark = comment.start;
                }
                stop_index = comment.scan.index;
            }
            self.insert_token(-1, Token::new(T::BlockEnd, block_mark, block_mark));
            self.indent = self.indents.pop().unwrap_or(-1);
        }
        Ok(())
    }

    // -----------------------------------------------------------------------
    // The parser: tokens to events.
    // -----------------------------------------------------------------------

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
