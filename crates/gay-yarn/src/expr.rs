//! Yarn expressions: `$gold >= 10 and visited("Shop")`, parsed into a tree.

use crate::Error;

/// An expression and the line it is on.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Num(f64),
    Str(String),
    Bool(bool),
    /// `$name`, with the `$`.
    Var(String),
    /// `name(args)`.
    Call(String, Vec<Expr>),
    /// `-x` (`"neg"`) and `!x` / `not x` (`"!"`).
    Unary(&'static str, Box<Expr>),
    /// `a op b`, the op in its symbol form (`"&&"`, `"=="`, `"+"`...).
    Binary(&'static str, Box<Expr>, Box<Expr>),
    /// `Food.Apple`, or `.Apple` when the enum is left to the checker.
    Case(Option<String>, String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    Num(f64),
    Str(String),
    Var(String),
    Ident(String),
    /// `.Case`
    Dot(String),
    Op(&'static str),
}

const OPS: &[&str] = &[
    "||", "&&", "==", "!=", "<=", ">=", "+=", "-=", "*=", "/=", "%=", "^", "!", "<", ">", "+", "-",
    "*", "/", "%", "(", ")", ",", "=",
];

/// Word forms of operators.
fn word_op(w: &str) -> Option<&'static str> {
    Some(match w {
        "and" => "&&",
        "or" => "||",
        "xor" => "^",
        "not" => "!",
        "is" | "eq" => "==",
        "neq" => "!=",
        "lt" => "<",
        "lte" => "<=",
        "gt" => ">",
        "gte" => ">=",
        _ => return None,
    })
}

fn ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

fn ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Split expression text into tokens.
pub fn lex(text: &str, line: usize) -> Result<Vec<Tok>, Error> {
    let cs: Vec<char> = text.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    while i < cs.len() {
        let c = cs[i];
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit()
            || (c == '.' && cs.get(i + 1).is_some_and(|d| d.is_ascii_digit()))
        {
            let start = i;
            while i < cs.len() && cs[i].is_ascii_digit() {
                i += 1;
            }
            if i < cs.len() && cs[i] == '.' && cs.get(i + 1).is_some_and(|d| d.is_ascii_digit()) {
                i += 1;
                while i < cs.len() && cs[i].is_ascii_digit() {
                    i += 1;
                }
            }
            let s: String = cs[start..i].iter().collect();
            out.push(Tok::Num(
                s.parse()
                    .map_err(|_| Error::at(line, format!("{s} is not a number")))?,
            ));
        } else if c == '"' {
            i += 1;
            let mut s = String::new();
            loop {
                match cs.get(i) {
                    None => return Err(Error::at(line, "a string with no closing \"")),
                    Some('"') => {
                        i += 1;
                        break;
                    }
                    Some('\\') => {
                        match cs.get(i + 1) {
                            Some('n') => s.push('\n'),
                            Some(&e) => s.push(e),
                            None => return Err(Error::at(line, "a string with no closing \"")),
                        }
                        i += 2;
                    }
                    Some(&ch) => {
                        s.push(ch);
                        i += 1;
                    }
                }
            }
            out.push(Tok::Str(s));
        } else if c == '$' {
            let start = i;
            i += 1;
            while i < cs.len() && (ident_char(cs[i]) || cs[i] == '.') {
                i += 1;
            }
            if i == start + 1 {
                return Err(Error::at(line, "a $ with no variable name after it"));
            }
            out.push(Tok::Var(cs[start..i].iter().collect()));
        } else if ident_start(c) {
            let start = i;
            while i < cs.len() && (ident_char(cs[i]) || cs[i] == '.') {
                i += 1;
            }
            let w: String = cs[start..i].iter().collect();
            match word_op(&w) {
                Some(op) => out.push(Tok::Op(op)),
                None => out.push(Tok::Ident(w)),
            }
        } else if c == '.' && cs.get(i + 1).is_some_and(|&d| ident_start(d)) {
            i += 1;
            let start = i;
            while i < cs.len() && ident_char(cs[i]) {
                i += 1;
            }
            out.push(Tok::Dot(cs[start..i].iter().collect()));
        } else {
            let rest: String = cs[i..cs.len().min(i + 2)].iter().collect();
            match OPS.iter().find(|op| rest.starts_with(**op)) {
                Some(op) => {
                    out.push(Tok::Op(op));
                    i += op.chars().count();
                }
                None => {
                    return Err(Error::at(
                        line,
                        format!("unexpected {c:?} in an expression"),
                    ));
                }
            }
        }
    }
    Ok(out)
}

/// A parser over tokens.
pub struct Parser<'a> {
    pub toks: &'a [Tok],
    pub pos: usize,
    pub line: usize,
    depth: usize,
}

impl<'a> Parser<'a> {
    pub fn new(toks: &'a [Tok], line: usize) -> Parser<'a> {
        Parser {
            toks,
            pos: 0,
            line,
            depth: 0,
        }
    }

    pub fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    pub fn done(&self) -> bool {
        self.pos >= self.toks.len()
    }

    fn eat(&mut self, op: &str) -> bool {
        if matches!(self.peek(), Some(Tok::Op(o)) if *o == op) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn err<T>(&self, msg: impl Into<String>) -> Result<T, Error> {
        Err(Error::at(self.line, msg))
    }

    /// One whole expression.
    pub fn expr(&mut self) -> Result<Expr, Error> {
        self.depth += 1;
        if self.depth > 200 {
            return self.err("an expression nested too deep");
        }
        let e = self.or();
        self.depth -= 1;
        e
    }

    fn binary(
        &mut self,
        ops: &[&'static str],
        next: fn(&mut Self) -> Result<Expr, Error>,
    ) -> Result<Expr, Error> {
        let mut a = next(self)?;
        'outer: loop {
            for op in ops {
                if self.eat(op) {
                    let b = next(self)?;
                    a = Expr::Binary(op, Box::new(a), Box::new(b));
                    continue 'outer;
                }
            }
            return Ok(a);
        }
    }

    fn or(&mut self) -> Result<Expr, Error> {
        self.binary(&["||", "^"], Self::and)
    }

    fn and(&mut self) -> Result<Expr, Error> {
        self.binary(&["&&"], Self::equality)
    }

    fn equality(&mut self) -> Result<Expr, Error> {
        self.binary(&["==", "!="], Self::compare)
    }

    fn compare(&mut self) -> Result<Expr, Error> {
        self.binary(&["<=", ">=", "<", ">"], Self::add)
    }

    fn add(&mut self) -> Result<Expr, Error> {
        self.binary(&["+", "-"], Self::mul)
    }

    fn mul(&mut self) -> Result<Expr, Error> {
        self.binary(&["*", "/", "%"], Self::unary)
    }

    fn unary(&mut self) -> Result<Expr, Error> {
        self.depth += 1;
        if self.depth > 200 {
            return self.err("an expression nested too deep");
        }
        let e = if self.eat("-") {
            let a = self.unary()?;
            // A minus sign on a number is part of the number (`-1` is a
            // constant, as declare needs).
            match a {
                Expr::Num(n) => Ok(Expr::Num(-n)),
                a => Ok(Expr::Unary("neg", Box::new(a))),
            }
        } else if self.eat("!") {
            Ok(Expr::Unary("!", Box::new(self.unary()?)))
        } else {
            self.primary()
        };
        self.depth -= 1;
        e
    }

    fn primary(&mut self) -> Result<Expr, Error> {
        let Some(t) = self.peek().cloned() else {
            return self.err("an expression ends too soon");
        };
        self.pos += 1;
        match t {
            Tok::Num(n) => Ok(Expr::Num(n)),
            Tok::Str(s) => Ok(Expr::Str(s)),
            Tok::Var(v) => Ok(Expr::Var(v)),
            Tok::Dot(c) => Ok(Expr::Case(None, c)),
            Tok::Op("(") => {
                let e = self.expr()?;
                if !self.eat(")") {
                    return self.err("a ( with no )");
                }
                Ok(e)
            }
            Tok::Ident(w) => {
                if w == "true" {
                    return Ok(Expr::Bool(true));
                }
                if w == "false" {
                    return Ok(Expr::Bool(false));
                }
                if self.eat("(") {
                    let mut args = Vec::new();
                    if !self.eat(")") {
                        loop {
                            args.push(self.expr()?);
                            if self.eat(")") {
                                break;
                            }
                            if !self.eat(",") {
                                return self.err(format!("want , or ) in the call to {w}"));
                            }
                        }
                    }
                    return Ok(Expr::Call(w, args));
                }
                match w.split_once('.') {
                    Some((e, c)) if !e.is_empty() && !c.is_empty() && !c.contains('.') => {
                        Ok(Expr::Case(Some(e.to_string()), c.to_string()))
                    }
                    _ => self.err(format!(
                        "{w} is not a value: variables start with $, strings go in \"quotes\""
                    )),
                }
            }
            Tok::Op(o) => self.err(format!("unexpected {o} in an expression")),
        }
    }
}

/// Parse a whole expression from text.
pub fn parse(text: &str, line: usize) -> Result<Expr, Error> {
    let toks = lex(text, line)?;
    if toks.is_empty() {
        return Err(Error::at(line, "an empty expression"));
    }
    let mut p = Parser::new(&toks, line);
    let e = p.expr()?;
    if !p.done() {
        return Err(Error::at(
            line,
            format!("unexpected {:?} after an expression", p.toks[p.pos]),
        ));
    }
    Ok(e)
}

/// Is the expression made only of constants (so declare gives a stored
/// variable, not a smart one)?
pub fn constant(e: &Expr) -> bool {
    match e {
        Expr::Num(_) | Expr::Str(_) | Expr::Bool(_) | Expr::Case(..) => true,
        Expr::Unary(_, a) => constant(a),
        Expr::Binary(_, a, b) => constant(a) && constant(b),
        Expr::Var(_) | Expr::Call(..) => false,
    }
}

/// How specific a condition is, for saliency: each test joined by and, or
/// or xor counts one.
pub fn complexity(e: &Expr) -> usize {
    match e {
        Expr::Binary("&&" | "||" | "^", a, b) => complexity(a) + complexity(b),
        Expr::Unary("!", a) => complexity(a),
        _ => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn precedence() {
        let e = parse("5 * 2 - 2 * -1", 1).unwrap();
        assert_eq!(
            e,
            Expr::Binary(
                "-",
                Box::new(Expr::Binary(
                    "*",
                    Box::new(Expr::Num(5.0)),
                    Box::new(Expr::Num(2.0))
                )),
                Box::new(Expr::Binary(
                    "*",
                    Box::new(Expr::Num(2.0)),
                    Box::new(Expr::Num(-1.0))
                ))
            )
        );
        assert!(matches!(
            parse("$a and not $b or $c", 1).unwrap(),
            Expr::Binary("||", ..)
        ));
        assert!(matches!(
            parse("max(1,2)-1", 1).unwrap(),
            Expr::Binary("-", ..)
        ));
        assert_eq!(
            parse("Food.Apple", 1).unwrap(),
            Expr::Case(Some("Food".into()), "Apple".into())
        );
        assert_eq!(parse(".Pear", 1).unwrap(), Expr::Case(None, "Pear".into()));
        assert!(parse("1 +", 1).is_err());
        assert!(parse("foo", 1).is_err());
        assert!(parse(&"(".repeat(1000), 1).is_err());
    }
}
