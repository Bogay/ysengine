//! A .yarn file into nodes and statements. Yarn's syntax is line based:
//! headers, `---`, the body, `===`. Inside a body, indentation matters only
//! under options (`->`) and line group items (`=>`), whose bodies are the
//! lines indented more than them.

use crate::Error;
use crate::expr::{self, Expr, Tok};

#[derive(Debug, Clone)]
pub struct File {
    pub name: String,
    /// `#tags` before the first node.
    pub tags: Vec<String>,
    pub nodes: Vec<Node>,
}

#[derive(Debug, Clone)]
pub struct Node {
    pub title: String,
    pub subtitle: Option<String>,
    /// Every header but title, subtitle and when, as written.
    pub headers: Vec<(String, String)>,
    pub tags: Vec<String>,
    pub when: Vec<When>,
    /// `tracking: never` turns visit counting off.
    pub track: bool,
    pub line: usize,
    pub body: Vec<Stmt>,
}

#[derive(Debug, Clone)]
pub enum When {
    Always,
    Once,
    OnceIf(Expr),
    If(Expr),
}

/// `<<if e>>`, `<<once>>` or `<<once if e>>` after a line or an option.
#[derive(Debug, Clone, Default)]
pub struct Cond {
    pub once: bool,
    pub expr: Option<Expr>,
}

/// A line's text: the template with `{0}`-style placeholders, as string
/// tables keep it, and the expressions that fill them.
#[derive(Debug, Clone)]
pub struct Text {
    pub template: String,
    pub exprs: Vec<Expr>,
    pub tags: Vec<String>,
    pub cond: Option<Cond>,
    pub line: usize,
}

impl Text {
    pub fn tag(&self, prefix: &str) -> Option<&str> {
        self.tags.iter().find_map(|t| t.strip_prefix(prefix))
    }
}

#[derive(Debug, Clone)]
pub enum Target {
    Node(String),
    Expr(Expr),
}

#[derive(Debug, Clone)]
pub enum Stmt {
    Line(Text),
    /// `->` options, each with its body.
    Options(Vec<(Text, Vec<Stmt>)>),
    /// `=>` line group items, each with its body.
    Group(Vec<(Text, Vec<Stmt>)>),
    /// `<<if>>` / `<<elseif>>` branches, then `<<else>>`.
    If(Vec<(Expr, Vec<Stmt>)>, Option<Vec<Stmt>>, usize),
    /// `<<once>>` / `<<once if e>>`, its body, and `<<else>>`.
    Once(Option<Expr>, Vec<Stmt>, Option<Vec<Stmt>>, usize),
    /// `<<set $x = e>>` (compound forms are expanded).
    Set(String, Expr, usize),
    /// `<<declare $x = e as type>>`.
    Declare(String, Expr, Option<String>, usize),
    /// `<<enum Name>>` with its cases (and their raw values).
    Enum(String, Vec<(String, Option<Expr>, usize)>, usize),
    Call(Expr, usize),
    Command(String, Vec<Expr>, usize),
    Jump(Target, usize),
    Detour(Target, usize),
    Return(usize),
    Stop(usize),
}

/// One line of a body.
#[derive(Debug, Clone)]
struct Raw {
    indent: usize,
    text: String,
    line: usize,
    /// Empty (or only spaces).
    blank: bool,
}

/// A `<<...>>` that ends a block, and what follows its keyword.
struct Term {
    kw: String,
    rest: String,
    line: usize,
}

fn indent_of(s: &str) -> usize {
    let mut n = 0;
    for c in s.chars() {
        match c {
            ' ' => n += 1,
            '\t' => n = (n / 8 + 1) * 8,
            _ => break,
        }
    }
    n
}

/// Is this line only a `//` comment?
fn comment_only(s: &str) -> bool {
    s.trim_start().starts_with("//")
}

/// Parse a file. `name` is how errors name it (dialogue/intro.yarn).
pub fn file(name: &str, text: &str) -> Result<File, Error> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let lines: Vec<&str> = text.lines().collect();
    let mut f = File {
        name: name.to_string(),
        tags: vec![],
        nodes: vec![],
    };
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i].trim();
        if l.is_empty() || l.starts_with("//") {
            i += 1;
            continue;
        }
        if l.starts_with('#') && f.nodes.is_empty() {
            f.tags.extend(
                l.split_whitespace()
                    .take_while(|t| !t.starts_with("//"))
                    .map(|t| t.trim_start_matches('#').to_string()),
            );
            i += 1;
            continue;
        }
        let (node, next) = node(&lines, i)?;
        f.nodes.push(node);
        i = next;
    }
    Ok(f)
}

/// A node starting at line `i`: its headers, `---`, body and `===`.
fn node(lines: &[&str], start: usize) -> Result<(Node, usize), Error> {
    let mut n = Node {
        title: String::new(),
        subtitle: None,
        headers: vec![],
        tags: vec![],
        when: vec![],
        track: true,
        line: start + 1,
        body: vec![],
    };
    let mut i = start;
    let mut title_seen = false;
    loop {
        let Some(raw) = lines.get(i) else {
            return Err(Error::at(
                start + 1,
                "a node's headers with no --- after them",
            ));
        };
        let l = raw.trim();
        i += 1;
        if l == "---" {
            break;
        }
        if l.is_empty() || l.starts_with("//") {
            continue;
        }
        if l.starts_with("===") {
            return Err(Error::at(
                i,
                "a node with no body: put --- after its headers",
            ));
        }
        let Some((k, v)) = l.split_once(':') else {
            return Err(Error::at(
                i,
                format!("{l:?} is not a header (key: value) and there is no --- before it"),
            ));
        };
        let (k, v) = (k.trim(), v.trim());
        match k {
            "title" => {
                if title_seen {
                    return Err(Error::at(i, "a node with two titles"));
                }
                if v.is_empty()
                    || !v
                        .chars()
                        .all(|c| c.is_alphanumeric() || c == '_' || c == '.')
                    || v.starts_with(|c: char| c.is_ascii_digit())
                {
                    return Err(Error::at(
                        i,
                        format!("{v:?} is not a node title: use letters, digits and _"),
                    ));
                }
                title_seen = true;
                n.title = v.to_string();
                n.line = i;
            }
            "subtitle" => {
                if v.is_empty() || !v.chars().all(|c| c.is_alphanumeric() || c == '_') {
                    return Err(Error::at(
                        i,
                        format!("{v:?} is not a subtitle: use letters, digits and _"),
                    ));
                }
                n.subtitle = Some(v.to_string());
            }
            "when" => n.when.push(when(v, i)?),
            "tags" => {
                n.tags.extend(
                    v.split_whitespace()
                        .map(|t| t.trim_start_matches('#').to_string()),
                );
                n.headers.push((k.to_string(), v.to_string()));
            }
            "tracking" => {
                n.track = match v {
                    "never" => false,
                    "always" => true,
                    _ => {
                        return Err(Error::at(
                            i,
                            format!("tracking: want always or never, got {v:?}"),
                        ));
                    }
                };
                n.headers.push((k.to_string(), v.to_string()));
            }
            _ => n.headers.push((k.to_string(), v.to_string())),
        }
    }
    if !title_seen {
        return Err(Error::at(start + 1, "a node with no title: header"));
    }
    let body_start = i;
    let mut raws = Vec::new();
    loop {
        let Some(raw) = lines.get(i) else {
            return Err(Error::at(
                n.line,
                format!("node {} has no === at its end", n.title),
            ));
        };
        i += 1;
        if raw.trim_end() == "===" || (raw.trim_start().starts_with("===") && raw.trim() == "===") {
            break;
        }
        raws.push(Raw {
            indent: indent_of(raw),
            text: raw.trim().to_string(),
            line: i,
            blank: raw.trim().is_empty(),
        });
    }
    let _ = body_start;
    let mut p = Body { raws, i: 0 };
    let (body, term) = p.block(None)?;
    if let Some(t) = term {
        return Err(Error::at(
            t.line,
            format!("<<{}>> with nothing it closes", t.kw),
        ));
    }
    n.body = body;
    Ok((n, i))
}

fn when(v: &str, line: usize) -> Result<When, Error> {
    let v = v.trim();
    if v.is_empty() {
        return Err(Error::at(
            line,
            "when: needs a condition, always, once or once if a condition",
        ));
    }
    if v == "always" {
        return Ok(When::Always);
    }
    if v == "once" {
        return Ok(When::Once);
    }
    if let Some(rest) = v.strip_prefix("once if ") {
        return Ok(When::OnceIf(expr::parse(rest, line)?));
    }
    Ok(When::If(expr::parse(v, line)?))
}

struct Body {
    raws: Vec<Raw>,
    i: usize,
}

/// Find the `>>` that closes a `<<` whose inside starts at `from`, past
/// strings and `{...}`.
fn close_of_command(cs: &[char], from: usize) -> Option<usize> {
    let mut i = from;
    let mut in_str = false;
    let mut braces = 0usize;
    while i < cs.len() {
        let c = cs[i];
        if in_str {
            if c == '\\' {
                i += 1;
            } else if c == '"' {
                in_str = false;
            }
        } else if c == '"' {
            in_str = true;
        } else if c == '{' {
            braces += 1;
        } else if c == '}' {
            braces = braces.saturating_sub(1);
        } else if c == '>' && braces == 0 && cs.get(i + 1) == Some(&'>') {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// The `}` that closes a `{` whose inside starts at `from`, past strings.
fn close_of_brace(cs: &[char], from: usize) -> Option<usize> {
    let mut i = from;
    let mut in_str = false;
    while i < cs.len() {
        let c = cs[i];
        if in_str {
            if c == '\\' {
                i += 1;
            } else if c == '"' {
                in_str = false;
            }
        } else if c == '"' {
            in_str = true;
        } else if c == '}' {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Check what follows a command's `>>`: nothing, a comment or #tags.
fn check_tail(tail: &str, line: usize) -> Result<Vec<String>, Error> {
    let mut tags = Vec::new();
    for w in tail.split_whitespace() {
        if w.starts_with("//") {
            break;
        }
        match w.strip_prefix('#') {
            Some(t) => tags.push(t.to_string()),
            None => {
                return Err(Error::at(
                    line,
                    format!("unexpected {w:?} after a command's >>"),
                ));
            }
        }
    }
    Ok(tags)
}

/// Template text with `{expr}` placeholders: a command's text, or (with
/// `line_mode`) a line's, which also ends at `//`, `#` and `<<`.
struct Scan {
    template: String,
    exprs: Vec<Expr>,
    /// Where the scan stopped (`#`, `//` or `<<`), if before the end.
    stop: Option<usize>,
}

fn scan(cs: &[char], line: usize, line_mode: bool) -> Result<Scan, Error> {
    let mut t = String::new();
    let mut exprs = Vec::new();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        match c {
            '\\' => {
                match cs.get(i + 1) {
                    // Kept as escapes: markup and placeholders read them.
                    Some(&e @ ('[' | ']' | '\\' | ':' | '{' | '}')) => {
                        t.push('\\');
                        t.push(e);
                    }
                    Some(&e) => t.push(e),
                    None => t.push('\\'),
                }
                i += 2;
                continue;
            }
            '{' => {
                let Some(end) = close_of_brace(cs, i + 1) else {
                    return Err(Error::at(line, "a { with no } after it"));
                };
                let inner: String = cs[i + 1..end].iter().collect();
                exprs.push(expr::parse(&inner, line)?);
                t.push_str(&format!("{{{}}}", exprs.len() - 1));
                i = end + 1;
                continue;
            }
            '}' => {
                return Err(Error::at(
                    line,
                    "a } with no { before it (write \\} for the character)",
                ));
            }
            '/' if line_mode && cs.get(i + 1) == Some(&'/') => {
                return Ok(Scan {
                    template: t,
                    exprs,
                    stop: Some(i),
                });
            }
            '#' if line_mode => {
                return Ok(Scan {
                    template: t,
                    exprs,
                    stop: Some(i),
                });
            }
            '<' if line_mode && cs.get(i + 1) == Some(&'<') => {
                return Ok(Scan {
                    template: t,
                    exprs,
                    stop: Some(i),
                });
            }
            _ => t.push(c),
        }
        i += 1;
    }
    Ok(Scan {
        template: t,
        exprs,
        stop: None,
    })
}

/// A line's text after `->`, `=>` or none: text, then optionally a
/// condition, then #tags, then a comment.
fn text(s: &str, line: usize) -> Result<Text, Error> {
    let cs: Vec<char> = s.chars().collect();
    let sc = scan(&cs, line, true)?;
    let mut out = Text {
        template: sc.template.trim().to_string(),
        exprs: sc.exprs,
        tags: vec![],
        cond: None,
        line,
    };
    let mut i = match sc.stop {
        None => return Ok(out),
        Some(i) => i,
    };
    loop {
        while i < cs.len() && cs[i].is_whitespace() {
            i += 1;
        }
        if i >= cs.len() {
            break;
        }
        if cs[i] == '/' && cs.get(i + 1) == Some(&'/') {
            break;
        }
        if cs[i] == '<' && cs.get(i + 1) == Some(&'<') {
            if out.cond.is_some() || !out.tags.is_empty() {
                return Err(Error::at(
                    line,
                    "a line can have one <<if>> or <<once>>, before its #tags",
                ));
            }
            let Some(end) = close_of_command(&cs, i + 2) else {
                return Err(Error::at(line, "a << with no >> on the same line"));
            };
            let inner: String = cs[i + 2..end].iter().collect();
            out.cond = Some(cond(inner.trim(), line)?);
            i = end + 2;
            continue;
        }
        if cs[i] == '#' {
            let start = i + 1;
            while i < cs.len() && !cs[i].is_whitespace() {
                i += 1;
            }
            let tag: String = cs[start..i].iter().collect();
            if tag.is_empty() {
                return Err(Error::at(
                    line,
                    "a # with no tag after it (write \\# for the character)",
                ));
            }
            out.tags.push(tag);
            continue;
        }
        let rest: String = cs[i..].iter().collect();
        let hint = if out.tags.is_empty() {
            ""
        } else {
            " (# starts a line's #tags: write \\# for the character, as in [color=\\#fc0])"
        };
        return Err(Error::at(
            line,
            format!(
                "unexpected {:?} after a line's condition or tags{hint}",
                rest.trim()
            ),
        ));
    }
    Ok(out)
}

fn cond(inner: &str, line: usize) -> Result<Cond, Error> {
    let (kw, rest) = split_kw(inner);
    match kw {
        "if" => {
            if rest.is_empty() {
                return Err(Error::at(line, "<<if>> needs a condition"));
            }
            Ok(Cond {
                once: false,
                expr: Some(expr::parse(rest, line)?),
            })
        }
        "once" => {
            if rest.is_empty() {
                return Ok(Cond {
                    once: true,
                    expr: None,
                });
            }
            let (kw2, rest2) = split_kw(rest);
            if kw2 != "if" || rest2.is_empty() {
                return Err(Error::at(line, "want <<once>> or <<once if condition>>"));
            }
            Ok(Cond {
                once: true,
                expr: Some(expr::parse(rest2, line)?),
            })
        }
        _ => Err(Error::at(
            line,
            format!("<<{inner}>> after a line: only <<if ...>> or <<once>> can go there"),
        )),
    }
}

/// The first word and the rest, trimmed.
fn split_kw(s: &str) -> (&str, &str) {
    let s = s.trim();
    match s.find(|c: char| c.is_whitespace()) {
        Some(i) => (&s[..i], s[i..].trim()),
        None => (s, ""),
    }
}

/// A node name after jump or detour, or `{expr}`.
fn target(rest: &str, kw: &str, line: usize) -> Result<Target, Error> {
    let r = rest.trim();
    if r.starts_with('{') && r.ends_with('}') {
        return Ok(Target::Expr(expr::parse(&r[1..r.len() - 1], line)?));
    }
    if r.is_empty()
        || !r
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '.')
    {
        return Err(Error::at(
            line,
            format!("<<{kw}>> wants a node name or {{an expression}}, got {r:?}"),
        ));
    }
    Ok(Target::Node(r.to_string()))
}

impl Body {
    /// Statements until the end of the body, a line indented no more than
    /// `min` (the end of an option's body), or a closing command
    /// (`<<endif>>`, `<<else>>`...), which comes back as the Term.
    fn block(&mut self, min: Option<usize>) -> Result<(Vec<Stmt>, Option<Term>), Error> {
        let mut out = Vec::new();
        // Just past the last statement: an option's body gives back the
        // blank lines after it, which end its group of options.
        let mut resume = self.i;
        loop {
            let Some(r) = self.raws.get(self.i).cloned() else {
                if min.is_some() {
                    self.i = resume;
                }
                return Ok((out, None));
            };
            if r.blank || comment_only(&r.text) {
                self.i += 1;
                continue;
            }
            if let Some(m) = min
                && r.indent <= m
            {
                self.i = resume;
                return Ok((out, None));
            }
            if r.text.starts_with("->") || r.text.starts_with("=>") {
                let group = r.text.starts_with("=>");
                let items = self.items(group, r.indent)?;
                out.push(if group {
                    Stmt::Group(items)
                } else {
                    Stmt::Options(items)
                });
                resume = self.i;
                continue;
            }
            if r.text.starts_with("<<") {
                let cs: Vec<char> = r.text.chars().collect();
                let Some(end) = close_of_command(&cs, 2) else {
                    return Err(Error::at(
                        r.line,
                        "a << with no >> on the same line (commands can't span lines)",
                    ));
                };
                let inner: String = cs[2..end].iter().collect();
                let tail: String = cs[end + 2..].iter().collect();
                check_tail(&tail, r.line)?;
                let (kw, rest) = split_kw(&inner);
                match kw {
                    "elseif" | "else" | "endif" | "endonce" | "endenum" | "case" => {
                        self.i += 1;
                        return Ok((
                            out,
                            Some(Term {
                                kw: kw.to_string(),
                                rest: rest.to_string(),
                                line: r.line,
                            }),
                        ));
                    }
                    _ => {}
                }
                self.i += 1;
                out.push(self.command(kw, rest, &inner, r.line, min)?);
                resume = self.i;
                continue;
            }
            self.i += 1;
            out.push(Stmt::Line(text(&r.text, r.line)?));
            resume = self.i;
        }
    }

    /// A run of `->` (or `=>`) items at this indent, with their bodies.
    fn items(&mut self, group: bool, indent: usize) -> Result<Vec<(Text, Vec<Stmt>)>, Error> {
        let mark = if group { "=>" } else { "->" };
        let mut items = Vec::new();
        loop {
            let r = self.raws[self.i].clone();
            self.i += 1;
            let t = text(r.text[2..].trim(), r.line)?;
            if t.template.is_empty() && t.exprs.is_empty() {
                return Err(Error::at(r.line, format!("{mark} with no text")));
            }
            if let Some(c) = &t.cond
                && group
                && !c.once
                && c.expr.is_none()
            {
                return Err(Error::at(r.line, "<<if>> needs a condition"));
            }
            let (body, term) = self.block(Some(indent))?;
            if let Some(t) = term {
                // A closing command inside an item's body that belongs to
                // an outer block: give it back to that block.
                self.i -= 1;
                let _ = t;
            }
            items.push((t, body));
            // The next item: right after (comments between are fine), at
            // the same indent, with no blank line in between.
            let mut j = self.i;
            let mut blank = false;
            while let Some(n) = self.raws.get(j) {
                if n.blank {
                    blank = true;
                } else if !comment_only(&n.text) {
                    break;
                }
                j += 1;
            }
            match self.raws.get(j) {
                Some(n) if !blank && n.indent == indent && n.text.starts_with(mark) => self.i = j,
                _ => return Ok(items),
            }
        }
    }

    fn command(
        &mut self,
        kw: &str,
        rest: &str,
        inner: &str,
        line: usize,
        min: Option<usize>,
    ) -> Result<Stmt, Error> {
        Ok(match kw {
            "if" => {
                if rest.is_empty() {
                    return Err(Error::at(line, "<<if>> needs a condition"));
                }
                let mut branches = vec![];
                let mut cond = expr::parse(rest, line)?;
                let mut otherwise = None;
                loop {
                    let (body, term) = self.block(min)?;
                    let Some(t) = term else {
                        return Err(Error::at(line, "<<if>> with no <<endif>>"));
                    };
                    match t.kw.as_str() {
                        "elseif" => {
                            branches.push((cond, body));
                            if t.rest.is_empty() {
                                return Err(Error::at(t.line, "<<elseif>> needs a condition"));
                            }
                            cond = expr::parse(&t.rest, t.line)?;
                        }
                        "else" => {
                            branches.push((cond, body));
                            let (body, term) = self.block(min)?;
                            match term {
                                Some(t) if t.kw == "endif" => {}
                                _ => {
                                    return Err(Error::at(
                                        line,
                                        "<<if>> ... <<else>> with no <<endif>>",
                                    ));
                                }
                            }
                            otherwise = Some(body);
                            break;
                        }
                        "endif" => {
                            branches.push((cond, body));
                            break;
                        }
                        other => {
                            return Err(Error::at(
                                t.line,
                                format!(
                                    "<<{other}>> inside <<if>>: want <<elseif>>, <<else>> or <<endif>>"
                                ),
                            ));
                        }
                    }
                }
                Stmt::If(branches, otherwise, line)
            }
            "once" => {
                let c = if rest.is_empty() {
                    None
                } else {
                    let (k, r) = split_kw(rest);
                    if k != "if" || r.is_empty() {
                        return Err(Error::at(line, "want <<once>> or <<once if condition>>"));
                    }
                    Some(expr::parse(r, line)?)
                };
                let (body, term) = self.block(min)?;
                let Some(t) = term else {
                    return Err(Error::at(line, "<<once>> with no <<endonce>>"));
                };
                match t.kw.as_str() {
                    "endonce" => Stmt::Once(c, body, None, line),
                    "else" => {
                        let (other, term) = self.block(min)?;
                        match term {
                            Some(t) if t.kw == "endonce" => Stmt::Once(c, body, Some(other), line),
                            _ => {
                                return Err(Error::at(
                                    line,
                                    "<<once>> ... <<else>> with no <<endonce>>",
                                ));
                            }
                        }
                    }
                    other => {
                        return Err(Error::at(
                            t.line,
                            format!("<<{other}>> inside <<once>>: want <<else>> or <<endonce>>"),
                        ));
                    }
                }
            }
            "set" => {
                let toks = expr::lex(rest, line)?;
                let Some(Tok::Var(v)) = toks.first().cloned() else {
                    return Err(Error::at(line, "<<set>> wants a $variable"));
                };
                let op = match toks.get(1) {
                    Some(Tok::Op("=")) => None,
                    Some(Tok::Ident(w)) if w == "to" => None,
                    Some(Tok::Op(o @ ("+=" | "-=" | "*=" | "/=" | "%="))) => Some(&o[..1]),
                    _ => {
                        return Err(Error::at(
                            line,
                            format!("<<set {v}>> wants = or to and a value"),
                        ));
                    }
                };
                if toks.len() < 3 {
                    return Err(Error::at(line, format!("<<set {v}>> has no value")));
                }
                let mut p = expr::Parser::new(&toks[2..], line);
                let e = p.expr()?;
                if !p.done() {
                    return Err(Error::at(line, "unexpected text after <<set>>'s value"));
                }
                let e = match op {
                    None => e,
                    Some(o) => Expr::Binary(binop(o), Box::new(Expr::Var(v.clone())), Box::new(e)),
                };
                Stmt::Set(v, e, line)
            }
            "declare" => {
                let toks = expr::lex(rest, line)?;
                let Some(Tok::Var(v)) = toks.first().cloned() else {
                    return Err(Error::at(line, "<<declare>> wants a $variable"));
                };
                match toks.get(1) {
                    Some(Tok::Op("=")) => {}
                    Some(Tok::Ident(w)) if w == "to" => {}
                    _ => {
                        return Err(Error::at(
                            line,
                            format!("<<declare {v}>> needs a value: <<declare {v} = 0>>"),
                        ));
                    }
                }
                let mut end = toks.len();
                let mut ty = None;
                if end >= 2
                    && let (Tok::Ident(a), Tok::Ident(t)) = (&toks[end - 2], &toks[end - 1])
                    && a == "as"
                {
                    ty = Some(t.clone());
                    end -= 2;
                }
                if end < 3 {
                    return Err(Error::at(
                        line,
                        format!("<<declare {v}>> needs a value: <<declare {v} = 0>>"),
                    ));
                }
                let mut p = expr::Parser::new(&toks[2..end], line);
                let e = p.expr()?;
                if !p.done() {
                    return Err(Error::at(line, "unexpected text after <<declare>>'s value"));
                }
                Stmt::Declare(v, e, ty, line)
            }
            "enum" => {
                let name = rest.trim();
                if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
                    return Err(Error::at(line, "<<enum>> wants a name: <<enum Food>>"));
                }
                let mut cases = vec![];
                loop {
                    let (stmts, term) = self.block(min)?;
                    if let Some(s) = stmts.first() {
                        let _ = s;
                        return Err(Error::at(
                            line,
                            format!("enum {name} may hold only <<case>>s"),
                        ));
                    }
                    let Some(t) = term else {
                        return Err(Error::at(
                            line,
                            format!("<<enum {name}>> with no <<endenum>>"),
                        ));
                    };
                    match t.kw.as_str() {
                        "case" => {
                            let (c, raw) = match t.rest.split_once('=') {
                                Some((c, raw)) => {
                                    (c.trim().to_string(), Some(expr::parse(raw, t.line)?))
                                }
                                None => (t.rest.trim().to_string(), None),
                            };
                            if c.is_empty()
                                || !c.chars().all(|ch| ch.is_alphanumeric() || ch == '_')
                            {
                                return Err(Error::at(t.line, format!("{c:?} is not a case name")));
                            }
                            cases.push((c, raw, t.line));
                        }
                        "endenum" => break,
                        other => {
                            return Err(Error::at(t.line, format!("<<{other}>> inside <<enum>>")));
                        }
                    }
                }
                Stmt::Enum(name.to_string(), cases, line)
            }
            "jump" => Stmt::Jump(target(rest, kw, line)?, line),
            "detour" => Stmt::Detour(target(rest, kw, line)?, line),
            "return" | "stop" => {
                if !rest.is_empty() {
                    return Err(Error::at(line, format!("<<{kw}>> takes nothing after it")));
                }
                if kw == "return" {
                    Stmt::Return(line)
                } else {
                    Stmt::Stop(line)
                }
            }
            "call" => match expr::parse(rest, line)? {
                e @ Expr::Call(..) => Stmt::Call(e, line),
                _ => {
                    return Err(Error::at(
                        line,
                        "<<call>> wants a function call: <<call shake(2)>>",
                    ));
                }
            },
            "declare_function" | "local" => {
                return Err(Error::at(line, format!("<<{kw}>> isn't supported")));
            }
            _ => {
                let cs: Vec<char> = inner.trim().chars().collect();
                if cs.is_empty() {
                    return Err(Error::at(line, "an empty command <<>>"));
                }
                let sc = scan(&cs, line, false)?;
                Stmt::Command(sc.template, sc.exprs, line)
            }
        })
    }
}

fn binop(o: &str) -> &'static str {
    match o {
        "+" => "+",
        "-" => "-",
        "*" => "*",
        "/" => "/",
        _ => "%",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(src: &str) -> Vec<Stmt> {
        let f = file("t", &format!("title: Start\n---\n{src}\n===\n")).unwrap();
        f.nodes[0].body.clone()
    }

    #[test]
    fn lines_tags_and_conditions() {
        let b = body("Mae: Hi {$name}! #line:abc #happy // note\nA line <<if $x > 1>> #t");
        let Stmt::Line(t) = &b[0] else { panic!() };
        assert_eq!(t.template, "Mae: Hi {0}!");
        assert_eq!(t.tags, ["line:abc", "happy"]);
        let Stmt::Line(t) = &b[1] else { panic!() };
        assert_eq!(t.template, "A line");
        assert!(t.cond.as_ref().unwrap().expr.is_some());
        assert_eq!(t.tags, ["t"]);
    }

    #[test]
    fn escapes() {
        let b = body(r"a \#b \{0\} \<\<c\>\> \/\/d \[e\] f\: \\");
        let Stmt::Line(t) = &b[0] else { panic!() };
        assert_eq!(t.template, r"a #b \{0\} <<c>> //d \[e\] f\: \\");
    }

    #[test]
    fn options_and_bodies() {
        let b =
            body("-> A\n    in A\n    -> A1\n    -> A2\n    after\n-> B <<if false>>\n\n-> C\nend");
        assert_eq!(b.len(), 3, "{b:?}");
        let Stmt::Options(o) = &b[0] else { panic!() };
        assert_eq!(o.len(), 2);
        assert_eq!(o[0].1.len(), 3);
        assert!(matches!(&b[1], Stmt::Options(o) if o.len() == 1));
    }

    #[test]
    fn ifs_ignore_indentation() {
        let b = body("  <<if true>>\nx\n<<elseif false>>\n    y\n  <<else>>\nz\n<<endif>>");
        let Stmt::If(br, Some(e), _) = &b[0] else {
            panic!("{b:?}")
        };
        assert_eq!(br.len(), 2);
        assert_eq!(e.len(), 1);
    }

    #[test]
    fn errors_name_the_line() {
        let e = file("t", "title: Start\n---\nok\n<<if true>>\n===\n").unwrap_err();
        assert_eq!(e.line, 4);
        assert!(file("t", "title: Start\n===\n").is_err());
        assert!(file("t", "title: Start\n---\n<<flip\n===\n").is_err());
        assert!(file("t", "title: Start\n---\nno end").is_err());
    }
}
