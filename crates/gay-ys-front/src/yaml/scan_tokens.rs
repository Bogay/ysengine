// Ported from go-yaml (internal/goyamlparser in YAMLScript 0.3.7):
// Copyright 2006-2010 Kirill Simonov
// Copyright 2011-2019 Canonical Ltd
// Copyright 2025 The go-yaml Project Contributors
// SPDX-License-Identifier: Apache-2.0 AND MIT
// See NOTICE in this crate.

//! Scanning the text of one token: anchors, scalars, comments, directives and tags
//! (the rest of go-yaml's scannerc.go).

use super::chars::{as_hex, at, is_alpha, is_anchor_char, is_blank, is_blank_or_zero, is_bom, is_break_or_zero, is_digit, is_end_of_scalar_in_flow, is_flow_indicator, is_hex, is_line_break, is_space, is_tab, is_tag_uri_char, is_zero, width};
use super::{Comment, GMark, MAX_NUMBER_LENGTH, Parser, Result, ScalarStyle, T, Token, scanner_error_context};

impl Parser {
    pub(super) fn scan_anchor(&mut self, typ: T) -> Result<Token> {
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

    pub(super) fn scan_block_scalar(&mut self, literal: bool) -> Result<Token> {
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

    pub(super) fn scan_directive(&mut self) -> Result<Token> {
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

    pub(super) fn scan_flow_scalar(&mut self, single: bool) -> Result<Token> {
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

    pub(super) fn scan_line_comment(&mut self, token_mark: GMark) -> Result<()> {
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

    pub(super) fn scan_plain_scalar(&mut self) -> Result<Token> {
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

    pub(super) fn scan_tag(&mut self) -> Result<Token> {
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

    pub(super) fn scan_to_next_token(&mut self) -> Result<()> {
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
}
