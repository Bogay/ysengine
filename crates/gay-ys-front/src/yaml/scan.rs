// Ported from go-yaml (internal/goyamlparser in YAMLScript 0.3.7):
// Copyright 2006-2010 Kirill Simonov
// Copyright 2011-2019 Canonical Ltd
// Copyright 2025 The go-yaml Project Contributors
// SPDX-License-Identifier: Apache-2.0 AND MIT
// See NOTICE in this crate.

//! The scanner's reading, its token queue, and its simple keys, flow levels and
//! indentation: which token comes next (go-yaml's scannerc.go).

use super::chars::{at, is_blank, is_blank_or_zero, is_break_or_zero, is_crlf, is_flow_indicator, is_line_break, is_zero, width};
use super::{GMark, MAX_DEPTH, Parser, Result, SimpleKey, T, Token, scanner_error, scanner_error_context};

impl Parser {
    // -----------------------------------------------------------------------
    // Reading.
    // -----------------------------------------------------------------------

    pub(super) fn c(&self) -> u8 {
        at(&self.buf, self.pos)
    }

    pub(super) fn c_at(&self, k: usize) -> u8 {
        at(&self.buf, self.pos + k)
    }

    pub(super) fn skip(&mut self) {
        if !is_blank(&self.buf, self.pos) {
            self.newlines = 0;
        }
        let w = width(self.c()).max(1);
        self.mark.index += w;
        self.mark.column += 1;
        self.pos += w;
    }

    pub(super) fn skip_line(&mut self) {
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

    pub(super) fn read(&mut self, s: &mut Vec<u8>) {
        if !is_blank(&self.buf, self.pos) {
            self.newlines = 0;
        }
        let w = width(self.c()).max(1);
        s.extend_from_slice(&self.buf[self.pos..(self.pos + w).min(self.buf.len())]);
        self.pos += w;
        self.mark.index += w;
        self.mark.column += 1;
    }

    pub(super) fn read_line(&mut self, s: &mut Vec<u8>) {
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

    pub(super) fn fetch_more_tokens(&mut self) -> Result<()> {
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
            if self.tokens.len() - self.tokens_head > self.ahead_max {
                return scanner_error_context("while reading ahead", self.mark, "too many values in one collection", self.mark);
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
}
