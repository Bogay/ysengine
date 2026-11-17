// Ported from YAMLScript 0.3.7 (`yamlscript.ysreader` and the token regexes of `yamlscript.re`),
// Copyright (c) 2022-2026 Ingy döt Net and contributors, MIT License.
// See NOTICE in this crate.

//! The YS expression reader: an `:expr` scalar such as `foo(x + 1).bar` to
//! AST forms.

use std::rc::Rc;
use std::sync::LazyLock;

use regex::Regex;

use crate::form::{self, K, V, form, lst, sym, vect};
use crate::re::{SYMW, blank, find, whole};
use crate::refs;

type R<T> = Result<T, String>;

// Token patterns. Go's `\w`, `\s` and `\d` are ASCII, so they are spelled
// out; `(?-u:\B)` is an ASCII word boundary.
const S: &str = r"\t\n\f\r ";
const W: &str = r"0-9A-Za-z_";

fn p_inum() -> String {
    r"(?:[-+]?(?:0|[1-9][0-9]*))".into()
}
fn p_fnum() -> String {
    let i = p_inum();
    format!(r"(?:{i}\.[0-9]+(?:[eE]{i})?)")
}
fn p_xnum() -> String {
    let i = p_inum();
    let f = p_fnum();
    let fbig = format!(r"(?:(?:{f}|{i}\.?)M)");
    let hnum = r"(?:[-+]?0x[0-9a-fA-F]+)";
    let onum = r"(?:[-+]?0o[0-7]+)";
    let rnum = r"(?:[-+]?[0-9]+/[0-9]+)";
    let bnum = r"(?:[-+]?(?:[2-9]|[12][0-9]|3[0-6])r[0-9a-zA-Z]+)";
    let ibig = format!(r"(?:(?:{i})N)");
    let snum = r"(?:\\\\(?:Inf|-Inf|NaN))";
    format!(r"(?:{fbig}|{f}|{hnum}|{onum}|{rnum}|{bnum}|{ibig}|{i}|{snum})")
}
fn p_symw() -> String {
    format!("(?:{SYMW})")
}
fn p_ysym() -> String {
    format!(r"(?:{}[+?!]?|_)", p_symw())
}
fn p_nspc() -> String {
    let w = p_symw();
    format!(r"(?:{w}(?:::{w})+)")
}
fn p_fsym() -> String {
    format!(r"(?:(?:{}|{})/{})", p_nspc(), p_symw(), p_ysym())
}
fn p_dstr() -> String {
    r#"(?:"(?:\\.|[^\\"])*")"#.into()
}
fn p_char() -> String {
    r"(?:\\\\(?:newline|space|tab|formfeed|backspace|return|.))".into()
}
fn p_ccom() -> String {
    r"(?:;.*(?:\n|\z))".into()
}
fn p_icom() -> String {
    format!(r"(?:\\{})", p_dstr())
}
fn p_mnum() -> String {
    format!(r"(?:{}(?:\.[0-9])?[^:.,{S}\]\}})]*)", p_xnum())
}
fn p_ksym() -> String {
    let head = r"(?:(?:\$)?[a-zA-Z_][-a-zA-Z0-9_]*|[-+]?[0-9]+(?:\.[0-9]+)?|[)\]}]|\.(?:[a-zA-Z0-9]+(?:_[a-zA-Z0-9]+)+|[0-9]+|\#|--|\+\+|\?\??|!!?))";
    let call =
        r"(?:\.?:(?:(?:[a-zA-Z][-a-zA-Z0-9]*(?:::[a-zA-Z][-a-zA-Z0-9]*)*)/)?(?:~?[a-zA-Z_][-a-zA-Z0-9_]*[+?!]?))";
    format!(r"(?:{head}{call}+\*?)")
}
fn p_psym() -> String {
    format!(r"(?:(?:{}|{}|(?:~[{W}]+))\()", p_fsym(), p_ysym())
}
fn p_osym() -> String {
    r"(?:=>|//|\*\*|[=<>!]=|%{1,2}|[&|]{2,3}|[=!]~~?|\.{1,3}|[-+*/<>])".into()
}
fn p_dotx() -> String {
    r"(?:\.(?:\(|\?{1,2}|!{1,2}|\+\+|--|[\#@]|\$(?:(?-u:\B)|\z)|>>>|>))".into()
}
fn p_regx() -> String {
    format!(r"(?:/(?:\\.|[^\\/\n{S}])(?:\\.|[^\\/\n])*/)")
}
fn p_sstr() -> String {
    r"(?:'(?:''|[^'])*')".into()
}
fn p_dsym() -> String {
    format!(r"(?:{}=)", p_symw())
}
fn p_vsym() -> String {
    format!(r"(?:\${}|\$(?-u:\B))", p_symw())
}
fn p_ssym() -> String {
    r"(?:\$\$|\$\#|\$)".into()
}
fn p_asym() -> String {
    format!(r"(?:\*{})", p_symw())
}
fn p_splt() -> String {
    format!(r"(?:{}\*)", p_ysym())
}
fn p_csym() -> String {
    r"(?:[-a-zA-Z0-9_*+?!<=>$]+)".into()
}
fn p_narg() -> String {
    r"(?:[_%][0-9]+)".into()
}
fn p_dotn() -> String {
    r"(?:\.-?[0-9]+)".into()
}
fn p_dots() -> String {
    format!(r"(?:\.(?:[{W}]+(?:_[{W}]+)+))")
}

pub static TOKENIZE: LazyLock<Regex> = LazyLock::new(|| {
    let alts = [
        p_ccom(),
        p_icom(),
        format!(r"\*(?:\([^)]*\)|[^{S},\]}})(])+"),
        p_ksym(),
        r"(?:\\')".into(),
        format!(r"(?::{})", p_symw()),
        p_psym(),
        p_fsym(),
        p_nspc(),
        p_mnum(),
        p_char(),
        p_regx(),
        r"(?:[=!]~~?)".into(),
        p_dsym(),
        p_vsym(),
        p_ssym(),
        p_asym(),
        p_splt(),
        p_csym(),
        p_narg(),
        p_dotn(),
        p_dots(),
        r"(?:@)".into(),
        p_dotx(),
        p_osym(),
        r"(?:\\\()".into(),
        r"(?:\\\{)".into(),
        p_dstr(),
        p_sstr(),
        r"[)\]}]\*".into(),
        ".".into(),
    ];
    // Upstream builds this with `yamlscript.re/re`, whose Glojure
    // `str/replace` with a function doubles every `$` of an inserted part:
    // `\$` becomes `\$$` (a `$` at the very end) and `$` in a class stays a
    // `$`. So `$name` is never one token here; `csym` takes it.
    let alts: Vec<String> = alts
        .into_iter()
        .enumerate()
        .map(|(i, a)| if i == 2 || i >= LITERAL_TAIL { a } else { a.replace('$', "$$") })
        .collect();
    Regex::new(&format!("(?:{})", alts.join("|"))).unwrap()
});

/// The last alternatives of `TOKENIZE` that are written out in upstream's
/// template rather than inserted.
const LITERAL_TAIL: usize = 29;

macro_rules! whole_re {
    ($($name:ident = $e:expr;)*) => {
        $(pub static $name: LazyLock<Regex> = LazyLock::new(|| whole(AsRef::<str>::as_ref(&$e)));)*
    };
}

whole_re! {
    CCOM = p_ccom();
    ICOM = p_icom();
    CHAR = p_char();
    KEYW = format!(r":{}", p_symw());
    NSPC = p_nspc();
    NARG = p_narg();
    MNUM = p_mnum();
    XNUM = p_xnum();
    DOTN = p_dotn();
    DOTS = p_dots();
    DOTX = p_dotx();
    OSYM = p_osym();
    KSYM = p_ksym();
    QUOT = r"(?:\\')";
    SPEC = r"(?:@)";
    CSYM = p_csym();
    REGX = p_regx();
    DSTR = p_dstr();
    SSTR = p_sstr();
    FSYM = p_fsym();
    ASYM = p_asym();
    YSYM = p_ysym();
    VSYM = p_vsym();
    SSYM = p_ssym();
    SPLT = p_splt();
    DSYM = p_dsym();
    PSYM = p_psym();
    IGNR = format!(r"(?:|\#!.*\n?|[{S},]+|)");
    DIGITS_OP = r"[0-9]+[/*]".to_string();
    STAR_DIGITS = r"\*[0-9]+".to_string();
    DIGITS = r"[0-9]+".to_string();
    UNDERSCORE_N = r"_[0-9]+".to_string();
}

static UNDERSCORE_ANY: LazyLock<Regex> = LazyLock::new(|| find(r"_."));
static DOLLAR_WORD: LazyLock<Regex> = LazyLock::new(|| find(&format!(r"^\$[{W}]")));
static STRING_ESCAPE: LazyLock<Regex> = LazyLock::new(|| find(r#"\\[\\bfnrt"]|:\\ | \\#"#));

/// The `bpar` pattern: balanced parentheses, up to six levels deep.
pub fn p_bpar() -> String {
    let mut inner = r"[^)(]*".to_string();
    for _ in 0..5 {
        inner = format!(r"[^)(]*(?:\({inner}\)[^)(]*)*");
    }
    format!(r"(?:\({inner}\))")
}

pub fn is_operator(t: &str) -> bool {
    (t == "<=" || t == ">=" || OSYM.is_match(t)) && t != "&"
}

fn is_symbol(t: &str) -> bool {
    FSYM.is_match(t) || YSYM.is_match(t) || VSYM.is_match(t) || SSYM.is_match(t) || ASYM.is_match(t) || SPLT.is_match(t)
}

/// A lexer token: text, or an expression reference already parsed.
#[derive(Clone, Debug)]
enum Tok {
    S(String),
    F(V),
}

impl Tok {
    #[allow(dead_code)]
    fn text(&self) -> &str {
        match self {
            Tok::S(s) => s,
            Tok::F(_) => "",
        }
    }
}

fn split_colon_calls(token: &str) -> Vec<String> {
    let splat = token.ends_with('*');
    let token = if splat { &token[..token.len() - 1] } else { token };
    // `str/split` drops trailing empty strings.
    let mut tokens: Vec<&str> = token.split(':').collect();
    while tokens.len() > 1 && tokens.last() == Some(&"") {
        tokens.pop();
    }
    let token1 = tokens[0];
    let (start, rest): (Vec<String>, Vec<&str>) = if token1.ends_with('.') {
        let t2 = tokens.get(1).copied().unwrap_or("");
        let mut cut = token1.to_string();
        cut.pop();
        (vec![cut, ".".into(), format!(":{t2}")], tokens.iter().skip(2).copied().collect())
    } else if token1.starts_with('.') && token1.contains('_') {
        (vec![".".into(), token1[1..].to_string()], tokens[1..].to_vec())
    } else {
        (vec![token1.to_string()], tokens[1..].to_vec())
    };
    let mut result: Vec<String> =
        start.into_iter().map(|t| if UNDERSCORE_ANY.is_match(&t) { format!("\"{t}\"") } else { t }).collect();
    for t in rest {
        result.push(".".into());
        result.push(format!("{t}("));
        result.push(")".into());
    }
    if splat {
        result.last_mut().unwrap().push('*');
    }
    result
}

fn special_expansion(token: &str) -> R<Vec<String>> {
    let e = match token {
        ".(" => ". call(",
        ".@" => ". deref( )",
        ".$" => ". last( )",
        ".#" => ". count( )",
        ".?" => ". truey?( )",
        ".!" => ". falsey?( )",
        ".??" => ". boolean( )",
        ".!!" => ". not( )",
        ".--" => ". dec+( )",
        ".++" => ". inc+( )",
        ".>" => ". DBG( )",
        ".>>>" => ". DBG( )",
        _ => return Err(format!("Unsupported dot special operation: {token}")),
    };
    Ok(e.split(' ').map(String::from).collect())
}

fn re_lex(tokens: Vec<Tok>) -> R<Vec<Tok>> {
    let mut acc = Vec::with_capacity(tokens.len());
    for t in tokens {
        match &t {
            Tok::S(s) if s == "+++" => return Err("Invalid symbol: '+++'".into()),
            Tok::S(s) if KSYM.is_match(s) => {
                acc.extend(re_lex(split_colon_calls(s).into_iter().map(Tok::S).collect())?)
            }
            Tok::S(s) if DOTX.is_match(s) => {
                acc.extend(re_lex(special_expansion(s)?.into_iter().map(Tok::S).collect())?)
            }
            _ => acc.push(t),
        }
    }
    Ok(acc)
}

fn lex(expr: &str) -> R<Vec<Tok>> {
    let raw: Vec<&str> = TOKENIZE.find_iter(expr).map(|m| m.as_str()).collect();
    for (index, token) in raw.iter().copied().enumerate() {
        let previous = raw[..index].iter().rev().find(|t| !blank(t)).copied();
        let following = raw.get(index + 1).copied().unwrap_or("");
        let before = if index == 0 { "" } else { raw[index - 1] };
        let trailing = DIGITS_OP.is_match(token).then(|| &token[token.len() - 1..]);
        let operator = trailing
            .or_else(|| {
                (["/", "*", "+", "-", "**"].contains(&token)
                    && previous.is_some_and(|p| !["(", "[", "{"].contains(&p) && !p.ends_with('(')))
                .then_some(token)
            })
            .or_else(|| (STAR_DIGITS.is_match(token) && previous.is_some_and(|p| DIGITS.is_match(p))).then_some("*"));
        if let Some(op) = operator {
            if trailing.is_some() || STAR_DIGITS.is_match(token) || !blank(following) || !blank(before) {
                return Err(format!("Binary operator '{op}' must be surrounded by whitespace"));
            }
        }
    }
    let mut toks = Vec::with_capacity(raw.len());
    for (index, token) in raw.iter().copied().enumerate() {
        let spaced_pow =
            token == "**" && index > 0 && index + 1 < raw.len() && blank(raw[index - 1]) && blank(raw[index + 1]);
        if token.starts_with('*') && token.chars().count() > 1 && !spaced_pow {
            toks.push(Tok::F(refs::parse_reference(token)?));
        } else if !(blank(token) || token == "," || IGNR.is_match(token)) {
            toks.push(Tok::S(token.to_string()));
        }
    }
    re_lex(toks)
}

/// Reading state: the tokens left.
struct Reader {
    toks: Vec<Tok>,
    pos: usize,
}

impl Reader {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn peek_text(&self) -> Option<&str> {
        match self.peek() {
            Some(Tok::S(s)) => Some(s),
            _ => None,
        }
    }

    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        self.pos += 1;
        t
    }

    fn push_front(&mut self, t: Tok) {
        if self.pos > 0 {
            self.pos -= 1;
            self.toks[self.pos] = t;
        } else {
            self.toks.insert(0, t);
        }
    }

    fn read_form(&mut self) -> R<Option<V>> {
        let token = self.peek_text().map(String::from);
        if let Some(t) = &token {
            if PSYM.is_match(t) {
                let name = t[..t.len() - 1].replace("::", ".");
                self.toks[self.pos] = Tok::S("(".into());
                return self.read_list(Coll::Lst, ")", Some(sym(name))).map(Some);
            }
        }
        match token.as_deref() {
            Some("\\(") => self.read_anon_fn().map(Some),
            Some("(") => self.read_list(Coll::Lst, ")", None).map(Some),
            Some("[") => self.read_list(Coll::Vec, "]", None).map(Some),
            Some("{") => self.read_list(Coll::Map, "}", None).map(Some),
            Some("\\{") => self.read_list(Coll::Set, "}", None).map(Some),
            _ => self.read_scalar(),
        }
    }

    fn read_anon_fn(&mut self) -> R<V> {
        self.next();
        let mut list = Vec::new();
        loop {
            match self.peek() {
                None => return Err("Unexpected end of input".into()),
                Some(Tok::S(s)) if s == ")" => break,
                _ => {
                    if let Some(f) = self.read_form()? {
                        list.push(f);
                    }
                }
            }
        }
        self.next();
        let mut f = yes_expr(group_dots(list)?);
        if f.len() == 1 && matches!(f[0].kind(), Some(K::Rgx(_))) {
            f = vec![sym("re-find"), f.remove(0), sym("_1")];
        }
        let f: Vec<V> = f.into_iter().map(replace_underscore).collect();
        let args = anon_fn_args(&V::L(f.clone()));
        Ok(lst(vec![sym("fn"), vect(vec![sym("&"), vect(args)]), form(f)]))
    }

    fn read_list(&mut self, coll: Coll, end: &str, head: Option<V>) -> R<V> {
        self.next();
        let mut list = Vec::new();
        let splat_end = format!("{end}*");
        let splat = loop {
            match self.peek() {
                None => return Err("Unexpected end of input".into()),
                Some(Tok::S(s)) if s == end => break false,
                Some(Tok::S(s)) if *s == splat_end => break true,
                _ => {
                    if let Some(f) = self.read_form()? {
                        list.push(f);
                    }
                }
            }
        };
        self.next();
        let node = match coll {
            Coll::Lst => {
                let list = group_dots(list)?;
                let forms = yes_expr(list.clone());
                let items = match head {
                    Some(h) if list != forms => vec![h, form(forms)],
                    Some(h) => std::iter::once(h).chain(forms).collect(),
                    None => forms,
                };
                lst(items)
            }
            Coll::Vec => vect(group_dots(list)?),
            Coll::Map => form::map_node(group_dots(list)?)?,
            Coll::Set => K::Set(group_dots(list)?).v(),
        };
        Ok(if splat { K::Splat(node).v() } else { node })
    }

    fn read_scalar(&mut self) -> R<Option<V>> {
        let tok = self.next();
        let token = match tok {
            Some(Tok::F(f)) => return Ok(Some(f)),
            Some(Tok::S(s)) => s,
            None => String::new(),
        };
        let t = token.as_str();
        if CCOM.is_match(t) {
            return Err(format!("Clojure style comments are not allowed: '{t}'."));
        }
        if ICOM.is_match(t) {
            return Ok(None);
        }
        match t {
            "nil" => return Ok(Some(form::nil())),
            "true" => return Ok(Some(K::Bln(true).v())),
            "false" => return Ok(Some(K::Bln(false).v())),
            _ => {}
        }
        if NARG.is_match(t) {
            if let Some(n) = t.strip_prefix('%') {
                return Err(format!("Invalid anonymous function argument '{t}'. Use '_{n}' instead."));
            }
            let n: i64 = t[1..].parse().unwrap_or(i64::MAX);
            if n <= 0 || n > 20 {
                return Err(format!("Invalid numbered argument: {t}"));
            }
            return Ok(Some(sym(t)));
        }
        if MNUM.is_match(t) && !XNUM.is_match(t) {
            return Err(format!("Invalid number: {t}"));
        }
        if XNUM.is_match(t) {
            // Upstream replaces with "$10", which Go reads as group 10: the
            // sign and `0o` both go.
            let t = OCTAL_PREFIX.replace(t, "");
            let t = t.replace("\\\\", "##");
            return form::num(&t).map(Some);
        }
        if DOTN.is_match(t) {
            self.push_front(Tok::S(t[1..].to_string()));
            return Ok(Some(sym(".")));
        }
        if DOTS.is_match(t) {
            self.push_front(Tok::F(sym(&t[1..])));
            return Ok(Some(sym(".")));
        }
        if QUOT.is_match(t) || SPEC.is_match(t) {
            let value = self.read_form()?.unwrap_or_default();
            let tok = if QUOT.is_match(t) { "'" } else { t };
            return Ok(Some(K::Tup(vec![K::Tok(tok.into()).v(), value]).v()));
        }
        if ASYM.is_match(t) {
            return Ok(Some(lst(vec![sym("_**"), form::qts(&t[1..])])));
        }
        if is_operator(t) || t == "&" {
            return Ok(Some(sym(t)));
        }
        if DSTR.is_match(t) {
            return read_dq_string(t).map(Some);
        }
        if SSTR.is_match(t) {
            let s = &t[1..t.len() - 1];
            let s = s.replace(":\\ ", ": ").replace(" \\#", " #").replace("''", "'");
            return Ok(Some(form::string(s)));
        }
        if KEYW.is_match(t) {
            return Ok(Some(form::key(&t[1..])));
        }
        if CHAR.is_match(t) || (t.chars().count() == 3 && t.starts_with("\\\\")) {
            return Ok(Some(K::Chr(t[2..].to_string()).v()));
        }
        if REGX.is_match(t) {
            return Ok(Some(K::Rgx(t[1..t.len() - 1].to_string()).v()));
        }
        if FSYM.is_match(t) {
            return Ok(Some(sym(t.replace("::", "."))));
        }
        if is_symbol(t) {
            return Ok(Some(sym(t)));
        }
        if DSYM.is_match(t) {
            let value = self.read_form()?.unwrap_or_default();
            return Ok(Some(K::SymD(t[..t.len() - 1].to_string(), value).v()));
        }
        if CSYM.is_match(t) {
            return Err(format!("Invalid symbol: '{t}'"));
        }
        if NSPC.is_match(t) {
            return Ok(Some(K::Spc(t.to_string()).v()));
        }
        Err(format!("Unexpected token: '{t}'"))
    }
}

static OCTAL_PREFIX: LazyLock<Regex> = LazyLock::new(|| find(r"^[-+]?0o"));

#[derive(Clone, Copy)]
enum Coll {
    Lst,
    Vec,
    Map,
    Set,
}

/// `(prewalk-replace {{:Sym '_} {:Sym '_1}} form)`.
fn replace_underscore(v: V) -> V {
    if v.is_sym_named("_") {
        return sym("_1");
    }
    map_children(v, &mut replace_underscore)
}

/// Apply `f` to every child value of a node or list (one level).
pub fn map_children(v: V, f: &mut dyn FnMut(V) -> V) -> V {
    match v {
        V::Nil => V::Nil,
        V::L(items) => V::L(items.into_iter().map(&mut *f).collect()),
        V::N(mut n_rc) => {
            let n = Rc::make_mut(&mut n_rc);
            let k = std::mem::replace(&mut n.k, K::Nil);
            let mv = |items: Vec<V>, f: &mut dyn FnMut(V) -> V| items.into_iter().map(f).collect::<Vec<V>>();
            n.k = match k {
                K::Lst(x) => K::Lst(mv(x, f)),
                K::Vec(x) => K::Vec(mv(x, f)),
                K::Set(x) => K::Set(mv(x, f)),
                K::Map(x) => K::Map(mv(x, f)),
                K::Tup(x) => K::Tup(mv(x, f)),
                K::XMap(x) => K::XMap(mv(x, f)),
                K::FMap(x) => K::FMap(mv(x, f)),
                K::DMap(x) => K::DMap(mv(x, f)),
                K::Dot(x) => K::Dot(mv(x, f)),
                K::Splat(x) => K::Splat(f(x)),
                K::Form(x) => K::Form(f(x)),
                K::SymD(s, d) => K::SymD(s, f(d)),
                k => k,
            };
            V::N(n_rc)
        }
    }
}

/// Visit every value under `v` (prewalk order).
pub fn walk(v: &V, f: &mut dyn FnMut(&V)) {
    f(v);
    match v {
        V::Nil => {}
        V::L(items) => items.iter().for_each(|x| walk(x, f)),
        V::N(n) => match &n.k {
            K::Lst(x)
            | K::Vec(x)
            | K::Set(x)
            | K::Map(x)
            | K::Tup(x)
            | K::XMap(x)
            | K::FMap(x)
            | K::DMap(x)
            | K::Dot(x) => x.iter().for_each(|x| walk(x, f)),
            K::Splat(x) | K::Form(x) | K::SymD(_, x) => walk(x, f),
            K::Assign(a) => {
                for t in &a.targets {
                    match t {
                        form::Target::Raw(x) => walk(x, f),
                        form::Target::Root { root, steps } => {
                            walk(root, f);
                            if let Some(s) = steps {
                                walk(s, f);
                            }
                        }
                    }
                }
                for x in [&a.operator, &a.condition, &a.updaters].into_iter().flatten() {
                    walk(x, f);
                }
            }
            _ => {}
        },
    }
}

fn anon_fn_args(node: &V) -> Vec<V> {
    let mut seen = std::collections::BTreeSet::new();
    walk(node, &mut |v| {
        if let Some(K::Sym(s)) = v.kind() {
            if UNDERSCORE_N.is_match(s) {
                if let Ok(n) = s[1..].parse::<usize>() {
                    seen.insert(n);
                }
            }
        }
    });
    let max = seen.iter().next_back().copied().unwrap_or(0);
    (1..=max).map(|i| if seen.contains(&i) { sym(format!("_{i}")) } else { sym("_") }).collect()
}

fn read_dq_string(t: &str) -> R<V> {
    let s = &t[1..t.len() - 1];
    let s = STRING_ESCAPE.replace_all(s, |c: &regex::Captures| {
        match &c[0] {
            "\\\\" => "\\",
            ":\\ " => ": ",
            " \\#" => " #",
            "\\b" => "\u{8}",
            "\\f" => "\u{c}",
            "\\n" => "\n",
            "\\r" => "\r",
            "\\t" => "\t",
            "\\\"" => "\"",
            _ => "",
        }
        .to_string()
    });
    crate::build::build_xstr(&s)
}

// ---------------------------------------------------------------------------
// Grouping (shared with the transformers).
// ---------------------------------------------------------------------------

fn conj_seq(acc: &mut Vec<V>, part: Vec<V>) {
    if !part.is_empty() {
        acc.push(form(yes_expr(part)));
    }
}

/// `qf`: quote a symbol after a dot.
fn qf(v: V) -> V {
    if let Some(K::Sym(s)) = v.kind() {
        if DOLLAR_WORD.is_match(s) {
            return sym(&s[1..]);
        }
        return form::qsym(s.clone());
    }
    if let Some(K::SymD(..)) = v.kind() {
        return form::qsym(v.sym_str());
    }
    v
}

pub fn fix_dot_chain(expr: Vec<V>) -> Vec<V> {
    let list: &Vec<V> = match expr.first().and_then(|f| f.lst()) {
        Some(l) => l,
        None => &expr,
    };
    if list.first().is_some_and(|f| f.is_sym_named("_dot_")) {
        let mut dots: Vec<V> = list[1..].to_vec();
        let splat = match dots.last().and_then(|d| d.kind()) {
            Some(K::Splat(s)) => Some(s.clone()),
            _ => None,
        };
        if let Some(s) = &splat {
            dots.pop();
            dots.push(s.clone());
        }
        let node = K::Dot(dots).v();
        return vec![if splat.is_some() { K::Splat(node).v() } else { node }];
    }
    expr
}

pub fn group_dots(forms: Vec<V>) -> R<Vec<V>> {
    if forms.len() < 3 {
        return Ok(fix_dot_chain(forms));
    }
    let sep = sym(".");
    let mut acc: Vec<V> = Vec::new();
    let mut grp: Vec<V> = Vec::new();
    let mut i = 0;
    while i < forms.len() {
        let a = &forms[i];
        let b = forms.get(i + 1);
        let c = forms.get(i + 2);
        if let (Some(b), Some(c)) = (b, c) {
            if *b == sep && *a != sep && *c != sep {
                conj_seq(&mut acc, std::mem::take(&mut grp));
                grp = vec![a.clone(), b.clone(), qf(c.clone())];
                i += 3;
                continue;
            }
        }
        if let Some(b) = b {
            if *a == sep && !grp.is_empty() {
                grp.push(a.clone());
                grp.push(qf(b.clone()));
                i += 2;
                continue;
            }
        }
        conj_seq(&mut acc, std::mem::take(&mut grp));
        acc.push(a.clone());
        i += 1;
    }
    conj_seq(&mut acc, grp);
    Ok(fix_dot_chain(acc))
}

const CHAIN_OPS: [&str; 16] =
    ["+", "-", "*", "/", "||", "|||", "&&", "&&&", ".", "**", "=", "==", ">", ">=", "<", "<="];

/// `yes-expr`: infix `a op b (op c)...` to a prefix call.
pub fn yes_expr(expr: Vec<V>) -> Vec<V> {
    let out = if expr.len() == 3 {
        if is_operator(&expr[1].sym_str()) {
            let op = form::operator(&expr[1]).unwrap_or_else(|| expr[1].clone());
            vec![op, expr[0].clone(), expr[2].clone()]
        } else {
            expr
        }
    } else if expr.len() > 3
        && CHAIN_OPS.iter().any(|op| {
            let op = sym(*op);
            expr.chunks_exact(2).all(|p| p[1] == op)
        })
    {
        let op = form::operator(&expr[1]).unwrap_or_else(|| expr[1].clone());
        let mut out = vec![op];
        out.extend(expr.iter().step_by(2).take(expr.len().div_ceil(2)).cloned());
        // `(cons nil expr)` paired up drops a trailing operator.
        if expr.len() % 2 == 0 {
            out.truncate(1 + expr.len() / 2);
        }
        out
    } else {
        expr
    };
    fix_dot_chain(out)
}

/// `ysreader/read-string`.
pub fn read_string(s: &str) -> R<V> {
    let mut r = Reader { toks: lex(s)?, pos: 0 };
    let mut forms = Vec::new();
    while r.pos < r.toks.len() {
        if let Some(f) = r.read_form()? {
            forms.push(f);
        }
    }
    Ok(match forms.len() {
        0 => V::Nil,
        1 => forms.remove(0),
        2 => V::L(forms),
        _ => {
            let forms = group_dots(forms)?;
            let expr = yes_expr(forms.clone());
            if expr == forms {
                if expr.len() == 1 { expr.into_iter().next().unwrap() } else { V::L(expr) }
            } else {
                form(expr)
            }
        }
    })
}
