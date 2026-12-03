//! Type-check parsed files together and turn them into the program the YS
//! runner plays: plain data, with each node's statements flattened into a
//! list of steps that jump by index.

use crate::Error;
use crate::expr::{self, Expr};
use crate::parse::{Cond, File, Node, Stmt, Target, Text, When};
use serde_json::{Map, Value as J, json};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Debug, Clone, PartialEq)]
enum Ty {
    Num,
    Str,
    Bool,
    Enum(String),
    /// What a game's own function gives: anything.
    Any,
}

impl Ty {
    fn name(&self) -> String {
        match self {
            Ty::Num => "number".into(),
            Ty::Str => "string".into(),
            Ty::Bool => "bool".into(),
            Ty::Enum(e) => e.clone(),
            Ty::Any => "any".into(),
        }
    }

    fn fits(&self, want: &Ty) -> bool {
        self == want || *self == Ty::Any || *want == Ty::Any
    }
}

/// The built-in functions: arguments and result.
fn builtin(name: &str) -> Option<(&'static [Ty], Ty)> {
    use Ty::*;
    const S: &[Ty] = &[Str];
    const N: &[Ty] = &[Num];
    const NN: &[Ty] = &[Num, Num];
    const A: &[Ty] = &[Any];
    const NONE: &[Ty] = &[];
    Some(match name {
        "visited" => (S, Bool),
        "visited_count" => (S, Num),
        "has_any_content" => (S, Bool),
        "random" => (NONE, Num),
        "random_range" | "random_range_float" => (NN, Num),
        "dice" => (N, Num),
        "round" | "floor" | "ceil" | "inc" | "dec" | "decimal" | "int" => (N, Num),
        "round_places" => (NN, Num),
        "min" | "max" => (NN, Num),
        "string" => (A, Str),
        "number" => (A, Num),
        "bool" => (A, Bool),
        "format_invariant" => (N, Str),
        _ => return None,
    })
}

struct EnumDef {
    /// Cases in order, with their raw values.
    cases: Vec<(String, J)>,
    /// Do the cases have values of their own (`<<case A = "a">>`)? Without
    /// them a case's value is its name, but the enum counts as a number
    /// enum, as in Yarn Spinner.
    raw: bool,
}

/// A game function's signature, as its calls show it.
struct FnSig {
    params: Vec<Option<Ty>>,
    ret: Option<Ty>,
}

struct Checker<'a> {
    /// Sorted: the program's vars and types come out in this order, and a
    /// json-order build (gay-server) keeps it, so it must not be random.
    vars: BTreeMap<String, Ty>,
    /// Where each variable was declared (to report a second declaration).
    declared: HashMap<String, (String, usize)>,
    smart: BTreeMap<String, &'a Expr>,
    defaults: BTreeMap<String, J>,
    enums: BTreeMap<String, EnumDef>,
    /// `.Case` with no enum name, resolved: the expression's address.
    cases: HashMap<usize, String>,
    /// Every variable used, and where first.
    used: BTreeMap<String, (String, usize)>,
    funcs: HashMap<String, FnSig>,
    changed: bool,
    strict: bool,
    errors: Vec<Error>,
    file: String,
    line: usize,
}

impl<'a> Checker<'a> {
    fn err(&mut self, msg: impl Into<String>) {
        if self.strict {
            let e = Error::at(self.line, msg).in_file(&self.file);
            if !self.errors.contains(&e) {
                self.errors.push(e);
            }
        }
    }

    fn want(&mut self, got: Option<Ty>, want: &Ty, what: &str) {
        if let Some(g) = got
            && !g.fits(want)
        {
            self.err(format!(
                "{what} should be a {}, but it is a {}",
                want.name(),
                g.name()
            ));
        }
    }

    fn infer(&mut self, e: &'a Expr, want: Option<&Ty>) -> Option<Ty> {
        let want = want.filter(|w| **w != Ty::Any);
        match e {
            Expr::Num(_) => Some(Ty::Num),
            Expr::Str(_) => Some(Ty::Str),
            Expr::Bool(_) => Some(Ty::Bool),
            Expr::Var(v) => {
                self.used
                    .entry(v.clone())
                    .or_insert((self.file.clone(), self.line));
                if let Some(t) = self.vars.get(v) {
                    return Some(t.clone());
                }
                if let Some(w) = want {
                    self.vars.insert(v.clone(), w.clone());
                    self.changed = true;
                    return Some(w.clone());
                }
                None
            }
            Expr::Case(en, c) => {
                let key = e as *const Expr as usize;
                let found: Vec<String> = match en {
                    Some(en) => {
                        let Some(def) = self.enums.get(en) else {
                            self.err(format!("there is no enum called {en}"));
                            return None;
                        };
                        if !def.cases.iter().any(|(n, _)| n == c) {
                            self.err(format!("enum {en} has no case {c}"));
                            return None;
                        }
                        vec![en.clone()]
                    }
                    None => match want {
                        Some(Ty::Enum(w))
                            if self
                                .enums
                                .get(w)
                                .is_some_and(|d| d.cases.iter().any(|(n, _)| n == c)) =>
                        {
                            vec![w.clone()]
                        }
                        _ => self
                            .enums
                            .iter()
                            .filter(|(_, d)| d.cases.iter().any(|(n, _)| n == c))
                            .map(|(n, _)| n.clone())
                            .collect(),
                    },
                };
                match found.len() {
                    1 => {
                        self.cases.insert(key, found[0].clone());
                        Some(Ty::Enum(found[0].clone()))
                    }
                    0 => {
                        self.err(format!("no enum has a case called {c}"));
                        None
                    }
                    _ => {
                        self.err(format!(
                            ".{c} could be {}: write which, like {}.{c}",
                            found.join(" or "),
                            found[0]
                        ));
                        None
                    }
                }
            }
            Expr::Unary(op, a) => {
                let t = if *op == "neg" { Ty::Num } else { Ty::Bool };
                let got = self.infer(a, Some(&t));
                self.want(
                    got,
                    &t,
                    if *op == "neg" {
                        "what - negates"
                    } else {
                        "what not applies to"
                    },
                );
                Some(t)
            }
            Expr::Binary(op, a, b) => match *op {
                "+" => {
                    let w = want.filter(|w| matches!(w, Ty::Num | Ty::Str));
                    let mut ta = self.infer(a, w);
                    let tb = self.infer(b, ta.as_ref().or(w));
                    if ta.is_none() && tb.is_some() {
                        ta = self.infer(a, tb.as_ref());
                    }
                    let t = match (&ta, &tb) {
                        (Some(Ty::Any), Some(t)) | (Some(t), Some(Ty::Any)) => Some(t.clone()),
                        (Some(x), Some(y)) if x == y => Some(x.clone()),
                        (Some(x), Some(y)) => {
                            self.err(format!(
                                "+ adds two numbers or joins two strings, not a {} and a {}",
                                x.name(),
                                y.name()
                            ));
                            None
                        }
                        (t, None) | (None, t) => t.clone(),
                    };
                    if let Some(t) = &t
                        && !matches!(t, Ty::Num | Ty::Str | Ty::Any)
                    {
                        self.err(format!(
                            "+ adds numbers or joins strings, not {}s",
                            t.name()
                        ));
                    }
                    t
                }
                "-" | "*" | "/" | "%" => {
                    for x in [a, b] {
                        let got = self.infer(x, Some(&Ty::Num));
                        self.want(got, &Ty::Num, &format!("each side of {op}"));
                    }
                    Some(Ty::Num)
                }
                "<" | "<=" | ">" | ">=" => {
                    for x in [a, b] {
                        let got = self.infer(x, Some(&Ty::Num));
                        self.want(got, &Ty::Num, &format!("each side of {op}"));
                    }
                    Some(Ty::Bool)
                }
                "==" | "!=" => {
                    let mut ta = self.infer(a, None);
                    let tb = self.infer(b, ta.as_ref());
                    if ta.is_none() && tb.is_some() {
                        ta = self.infer(a, tb.as_ref());
                    }
                    if let (Some(x), Some(y)) = (&ta, &tb)
                        && !x.fits(y)
                    {
                        self.err(format!(
                            "{op} compares a {} with a {}: they can never be equal",
                            x.name(),
                            y.name()
                        ));
                    }
                    Some(Ty::Bool)
                }
                _ => {
                    for x in [a, b] {
                        let got = self.infer(x, Some(&Ty::Bool));
                        self.want(got, &Ty::Bool, &format!("each side of {op}"));
                    }
                    Some(Ty::Bool)
                }
            },
            Expr::Call(name, args) => match builtin(name) {
                Some((params, ret)) => {
                    if params.len() != args.len() {
                        self.err(format!(
                            "{name} takes {} argument{}, not {}",
                            params.len(),
                            if params.len() == 1 { "" } else { "s" },
                            args.len()
                        ));
                    }
                    for (x, p) in args.iter().zip(params) {
                        let got = self.infer(x, Some(p));
                        // A string-valued enum passes where a string goes.
                        let got = match got {
                            Some(Ty::Enum(en)) if *p == Ty::Str && self.string_enum(&en) => {
                                Some(Ty::Str)
                            }
                            g => g,
                        };
                        self.want(got, p, &format!("{name}'s argument"));
                    }
                    Some(ret)
                }
                None => {
                    // A game's function: its calls must agree on its
                    // arguments and what it gives.
                    let mut sig = self.funcs.remove(name).unwrap_or(FnSig {
                        params: vec![None; args.len()],
                        ret: None,
                    });
                    // Any number of arguments: a YS function can take
                    // several (`& more`), and nothing declares how many.
                    if sig.params.len() < args.len() {
                        sig.params.resize(args.len(), None);
                    }
                    for (k, x) in args.iter().enumerate() {
                        let p = sig.params.get(k).cloned().flatten();
                        let got = self.infer(x, p.as_ref());
                        let got = match got {
                            Some(Ty::Enum(en)) if self.string_enum(&en) => Some(Ty::Str),
                            g => g,
                        };
                        match (p, got) {
                            (None, Some(g)) if g != Ty::Any => {
                                sig.params[k] = Some(g);
                                self.changed = true;
                            }
                            (Some(p), Some(g)) if !g.fits(&p) => {
                                self.err(format!(
                                    "{name}'s argument {} is a {} elsewhere, not a {}",
                                    k + 1,
                                    p.name(),
                                    g.name()
                                ));
                            }
                            _ => {}
                        }
                    }
                    let ret = match (&sig.ret, want) {
                        (Some(r), Some(w)) => {
                            if !r.fits(w) {
                                self.err(format!(
                                    "{name} gives a {} elsewhere, so it can't be a {} here",
                                    r.name(),
                                    w.name()
                                ));
                            }
                            Some(r.clone())
                        }
                        (Some(r), None) => Some(r.clone()),
                        (None, Some(w)) => {
                            sig.ret = Some(w.clone());
                            self.changed = true;
                            Some(Ty::Any)
                        }
                        (None, None) => Some(Ty::Any),
                    };
                    self.funcs.insert(name.clone(), sig);
                    ret
                }
            },
        }
    }

    fn string_enum(&self, en: &str) -> bool {
        self.enums
            .get(en)
            .is_some_and(|d| d.raw && d.cases.iter().all(|(_, v)| v.is_string()))
    }

    fn cond(&mut self, e: &'a Expr, what: &str) {
        let got = self.infer(e, Some(&Ty::Bool));
        self.want(got, &Ty::Bool, what);
    }

    fn text(&mut self, t: &'a Text) {
        self.line = t.line;
        for e in &t.exprs {
            self.infer(e, None);
        }
        if let Some(Cond { expr: Some(e), .. }) = &t.cond {
            self.cond(e, "a line's condition");
        }
    }

    fn stmts(&mut self, body: &'a [Stmt]) {
        for s in body {
            self.stmt(s);
        }
    }

    fn stmt(&mut self, s: &'a Stmt) {
        match s {
            Stmt::Line(t) => self.text(t),
            Stmt::Options(items) | Stmt::Group(items) => {
                for (t, b) in items {
                    self.text(t);
                    self.stmts(b);
                }
            }
            Stmt::If(branches, other, line) => {
                for (c, b) in branches {
                    self.line = *line;
                    self.cond(c, "<<if>>'s condition");
                    self.stmts(b);
                }
                if let Some(b) = other {
                    self.stmts(b);
                }
            }
            Stmt::Once(c, b, other, line) => {
                self.line = *line;
                if let Some(c) = c {
                    self.cond(c, "<<once if>>'s condition");
                }
                self.stmts(b);
                if let Some(b) = other {
                    self.stmts(b);
                }
            }
            Stmt::Set(v, e, line) => {
                self.line = *line;
                if self.smart.contains_key(v) {
                    self.err(format!(
                        "{v} is a smart variable (declared with an expression): it can't be set"
                    ));
                }
                self.used
                    .entry(v.clone())
                    .or_insert((self.file.clone(), *line));
                let have = self.vars.get(v).cloned();
                let got = self.infer(e, have.as_ref());
                match (have, got) {
                    (Some(h), Some(g)) => {
                        if !g.fits(&h) {
                            self.err(format!(
                                "{v} is a {}, so it can't be set to a {}",
                                h.name(),
                                g.name()
                            ));
                        }
                    }
                    (None, Some(g)) if g != Ty::Any => {
                        self.vars.insert(v.clone(), g);
                        self.changed = true;
                    }
                    _ => {}
                }
            }
            Stmt::Declare(v, e, _, line) => {
                self.line = *line;
                if self.smart.contains_key(v) {
                    let have = self.vars.get(v).cloned();
                    let got = self.infer(e, have.as_ref());
                    if have.is_none()
                        && let Some(g) = got
                        && g != Ty::Any
                    {
                        self.vars.insert(v.clone(), g);
                        self.changed = true;
                    }
                }
            }
            Stmt::Call(e, line)
            | Stmt::Jump(Target::Expr(e), line)
            | Stmt::Detour(Target::Expr(e), line) => {
                self.line = *line;
                let jump = !matches!(s, Stmt::Call(..));
                let got = self.infer(e, jump.then_some(&Ty::Str));
                if jump {
                    self.want(got, &Ty::Str, "a jump's node name");
                }
            }
            Stmt::Command(_, exprs, line) => {
                self.line = *line;
                for e in exprs {
                    self.infer(e, None);
                }
            }
            Stmt::Enum(..)
            | Stmt::Jump(..)
            | Stmt::Detour(..)
            | Stmt::Return(_)
            | Stmt::Stop(_) => {}
        }
    }
}

/// Every statement, nested ones too.
fn walk<'a>(body: &'a [Stmt], f: &mut impl FnMut(&'a Stmt)) {
    for s in body {
        f(s);
        match s {
            Stmt::Options(items) | Stmt::Group(items) => items.iter().for_each(|(_, b)| walk(b, f)),
            Stmt::If(br, other, _) => {
                br.iter().for_each(|(_, b)| walk(b, f));
                if let Some(b) = other {
                    walk(b, f);
                }
            }
            Stmt::Once(_, b, other, _) => {
                walk(b, f);
                if let Some(b) = other {
                    walk(b, f);
                }
            }
            _ => {}
        }
    }
}

/// The value of a constant expression (for declare and enum raw values).
fn const_value(
    e: &Expr,
    cases: &HashMap<usize, String>,
    enums: &BTreeMap<String, EnumDef>,
) -> Option<J> {
    Some(match e {
        Expr::Num(n) => json!(*n),
        Expr::Str(s) => json!(s),
        Expr::Bool(b) => json!(*b),
        Expr::Case(en, c) => {
            let en = en
                .clone()
                .or_else(|| cases.get(&(e as *const Expr as usize)).cloned())?;
            enums
                .get(&en)?
                .cases
                .iter()
                .find(|(n, _)| n == c)?
                .1
                .clone()
        }
        Expr::Unary("neg", a) => json!(-const_value(a, cases, enums)?.as_f64()?),
        Expr::Unary(_, a) => json!(!const_value(a, cases, enums)?.as_bool()?),
        Expr::Binary(op, a, b) => {
            let (x, y) = (const_value(a, cases, enums)?, const_value(b, cases, enums)?);
            match (x.as_f64(), y.as_f64()) {
                (Some(x), Some(y)) => match *op {
                    "+" => json!(x + y),
                    "-" => json!(x - y),
                    "*" => json!(x * y),
                    "/" => json!(x / y),
                    "%" => json!(x % y),
                    _ => return None,
                },
                _ => match (*op, x.as_str(), y.as_str()) {
                    ("+", Some(x), Some(y)) => json!(format!("{x}{y}")),
                    _ => return None,
                },
            }
        }
        _ => return None,
    })
}

/// An expression as the runner reads it: numbers, strings and booleans as
/// themselves, everything else a vector that starts with its operator:
/// `["var" "$x"]`, `["call" "dice" 6]`, `["+" a b]`, `["neg" a]`.
fn expr_json(e: &Expr, cases: &HashMap<usize, String>, enums: &BTreeMap<String, EnumDef>) -> J {
    match e {
        Expr::Num(n) => json!(*n),
        Expr::Str(s) => json!(s),
        Expr::Bool(b) => json!(*b),
        Expr::Var(v) => json!(["var", v]),
        Expr::Case(..) => const_value(e, cases, enums).unwrap_or(J::Null),
        Expr::Call(n, args) => {
            let mut v = vec![json!("call"), json!(n)];
            v.extend(args.iter().map(|a| expr_json(a, cases, enums)));
            J::Array(v)
        }
        Expr::Unary(op, a) => json!([op, expr_json(a, cases, enums)]),
        Expr::Binary(op, a, b) => {
            json!([op, expr_json(a, cases, enums), expr_json(b, cases, enums)])
        }
    }
}

/// The program from every file (`{name: parsed}`), checked together.
pub fn program<'a>(files: &'a [File]) -> Result<J, Vec<Error>> {
    let mut errors = Vec::new();
    let mut c = Checker {
        vars: BTreeMap::new(),
        declared: HashMap::new(),
        smart: BTreeMap::new(),
        defaults: BTreeMap::new(),
        enums: BTreeMap::new(),
        cases: HashMap::new(),
        used: BTreeMap::new(),
        funcs: HashMap::new(),
        changed: false,
        strict: true,
        errors: vec![],
        file: String::new(),
        line: 0,
    };

    // Enums first: declarations may use them.
    for f in files {
        for n in &f.nodes {
            walk(&n.body, &mut |s| {
                if let Stmt::Enum(name, cases, line) = s {
                    let err = |m: String| Error::at(*line, m).in_file(&f.name);
                    if c.enums.contains_key(name) {
                        errors.push(err(format!("two enums called {name}")));
                        return;
                    }
                    if cases.is_empty() {
                        errors.push(err(format!("enum {name} has no cases")));
                        return;
                    }
                    let mut out: Vec<(String, J)> = Vec::new();
                    let raws: Vec<Option<J>> = cases
                        .iter()
                        .map(|(_, r, _)| {
                            r.as_ref().map(|r| {
                                const_value(r, &HashMap::new(), &BTreeMap::new()).unwrap_or(J::Null)
                            })
                        })
                        .collect();
                    let any_raw = raws.iter().any(Option::is_some);
                    let strings = raws.iter().flatten().any(J::is_string);
                    let mut next = 0.0;
                    for ((case, raw_expr, cl), raw) in cases.iter().zip(&raws) {
                        let err = |m: String| Error::at(*cl, m).in_file(&f.name);
                        if out.iter().any(|(n, _)| n == case) {
                            errors.push(err(format!("enum {name} has two cases called {case}")));
                            continue;
                        }
                        let v = match raw {
                            Some(J::Null) => {
                                let what = if matches!(raw_expr, Some(Expr::Case(..))) {
                                    "an enum case"
                                } else {
                                    "not a constant"
                                };
                                errors.push(err(format!(
                                    "{name}.{case}'s value is {what}: use a number or a string"
                                )));
                                continue;
                            }
                            Some(J::Bool(_)) => {
                                errors.push(err(format!(
                                    "{name}.{case}'s value is a bool: use a number or a string"
                                )));
                                continue;
                            }
                            Some(v) => {
                                if v.is_string() != strings {
                                    errors.push(err(format!(
                                        "enum {name} mixes numbers and strings"
                                    )));
                                    continue;
                                }
                                if let Some(n) = v.as_f64() {
                                    next = n + 1.0;
                                }
                                v.clone()
                            }
                            None if strings => {
                                errors.push(err(format!("{name}.{case} needs a value: every case of an enum of strings has one")));
                                continue;
                            }
                            None if any_raw => {
                                next += 1.0;
                                json!(next - 1.0)
                            }
                            None => json!(case),
                        };
                        if out.iter().any(|(_, x)| *x == v) {
                            errors
                                .push(err(format!("enum {name} has two cases with the value {v}")));
                            continue;
                        }
                        out.push((case.clone(), v));
                    }
                    c.enums.insert(
                        name.clone(),
                        EnumDef {
                            cases: out,
                            raw: any_raw,
                        },
                    );
                }
            });
        }
    }

    // Declarations: their types and defaults; smart ones are expressions.
    let mut decls: Vec<(&File, &Stmt)> = Vec::new();
    for f in files {
        for n in &f.nodes {
            walk(&n.body, &mut |s| {
                if matches!(s, Stmt::Declare(..)) {
                    decls.push((f, s));
                }
            });
        }
    }
    for (f, s) in &decls {
        let Stmt::Declare(v, e, ty, line) = s else {
            continue;
        };
        c.file = f.name.clone();
        c.line = *line;
        if let Some((pf, pl)) = c.declared.get(v) {
            errors.push(
                Error::at(*line, format!("{v} is declared twice (also at {pf}:{pl})"))
                    .in_file(&f.name),
            );
            continue;
        }
        c.declared.insert(v.clone(), (f.name.clone(), *line));
        let as_ty = match ty.as_deref() {
            None => None,
            Some("number") => Some(Ty::Num),
            Some("string") => Some(Ty::Str),
            Some("bool") => Some(Ty::Bool),
            Some(e) if c.enums.contains_key(e) => Some(Ty::Enum(e.to_string())),
            Some(other) => {
                errors.push(
                    Error::at(
                        *line,
                        format!(
                            "{other} is not a type: use number, string, bool or an enum's name"
                        ),
                    )
                    .in_file(&f.name),
                );
                continue;
            }
        };
        if expr::constant(e) {
            let got = c.infer(e, as_ty.as_ref());
            match (&as_ty, &got) {
                (Some(a), Some(g)) if a != g => {
                    errors.push(
                        Error::at(
                            *line,
                            format!(
                                "{v} is declared as a {} but its value is a {}",
                                a.name(),
                                g.name()
                            ),
                        )
                        .in_file(&f.name),
                    );
                }
                _ => {}
            }
            let t = as_ty.or(got);
            if let Some(t) = t {
                c.vars.insert(v.clone(), t);
            }
            match const_value(e, &c.cases, &c.enums) {
                Some(d) => {
                    c.defaults.insert(v.clone(), d);
                }
                None => errors.push(
                    Error::at(*line, format!("{v}'s value can't be worked out")).in_file(&f.name),
                ),
            }
        } else {
            c.smart.insert(v.clone(), e);
            if let Some(t) = as_ty {
                c.vars.insert(v.clone(), t);
            }
        }
    }
    errors.append(&mut c.errors);

    // Work out the rest of the types, then check them all.
    c.strict = false;
    for round in 0..32 {
        c.changed = false;
        c.strict = round == 31;
        for f in files {
            c.file = f.name.clone();
            for n in &f.nodes {
                c.line = n.line;
                for w in &n.when {
                    if let When::If(e) | When::OnceIf(e) = w {
                        c.cond(e, "when:'s condition");
                    }
                }
                c.stmts(&n.body);
            }
        }
        if !c.changed && !c.strict {
            // Settled: one more round to report.
            c.strict = true;
            for f in files {
                c.file = f.name.clone();
                for n in &f.nodes {
                    c.line = n.line;
                    for w in &n.when {
                        if let When::If(e) | When::OnceIf(e) = w {
                            c.cond(e, "when:'s condition");
                        }
                    }
                    c.stmts(&n.body);
                }
            }
            break;
        }
    }
    errors.append(&mut c.errors);
    for (v, (f, line)) in &c.used {
        if !c.vars.contains_key(v) {
            errors.push(
                Error::at(
                    *line,
                    format!("can't tell what type {v} is: declare it, like <<declare {v} = 0>>"),
                )
                .in_file(f),
            );
        }
    }

    // Smart variables may use each other, but not in a loop.
    for v in c.smart.keys() {
        let mut path = vec![v.clone()];
        if smart_loop(v, &c.smart, &mut path) {
            let (f, line) = c.declared[v].clone();
            errors.push(
                Error::at(
                    line,
                    format!(
                        "smart variables use each other in a loop: {}",
                        path.join(" -> ")
                    ),
                )
                .in_file(&f),
            );
        }
    }

    // Nodes and node groups.
    let mut by_title: BTreeMap<&str, Vec<(&File, &Node)>> = BTreeMap::new();
    for f in files {
        for n in &f.nodes {
            by_title.entry(n.title.as_str()).or_default().push((f, n));
        }
    }
    let mut names: BTreeMap<String, (&File, &Node)> = BTreeMap::new();
    let mut groups = Map::new();
    let name_err = |f: &File, n: &Node, m: String| Error::at(n.line, m).in_file(&f.name);
    for (title, ns) in &by_title {
        let grouped = ns.iter().any(|(_, n)| !n.when.is_empty());
        if !grouped {
            if ns.len() > 1 {
                let (f2, n2) = ns[1];
                errors.push(name_err(
                    f2,
                    n2,
                    format!(
                        "two nodes called {title} (the other is {}:{})",
                        ns[0].0.name, ns[0].1.line
                    ),
                ));
            }
            names.insert(title.to_string(), ns[0]);
            continue;
        }
        let mut members = Vec::new();
        for (k, (f, n)) in ns.iter().enumerate() {
            if n.when.is_empty() {
                errors.push(name_err(
                    f,
                    n,
                    format!("{title} is a node group, so each of its nodes needs a when: header"),
                ));
                continue;
            }
            let name = match &n.subtitle {
                Some(s) => format!("{title}.{s}"),
                None => format!("{title}#{}", k + 1),
            };
            if names.contains_key(&name) {
                errors.push(name_err(f, n, format!("two nodes called {name}")));
                continue;
            }
            members.push(json!(name));
            names.insert(name, (*f, *n));
        }
        groups.insert(title.to_string(), json!({"members": members}));
    }
    for g in groups.keys() {
        if let Some((f, n)) = names.get(g) {
            errors.push(
                Error::at(
                    n.line,
                    format!("{g} is the name of a node group and of a node"),
                )
                .in_file(&f.name),
            );
        }
    }

    // Lines with #line: ids, for the string table and shadow lines.
    let mut lines: BTreeMap<String, (&File, &Text)> = BTreeMap::new();
    for f in files {
        for n in &f.nodes {
            walk(&n.body, &mut |s| {
                let mut add = |t: &'a Text| {
                    if let Some(id) = t.tag("line:") {
                        let id = format!("line:{id}");
                        if let Some((pf, pt)) = lines.get(&id) {
                            errors.push(
                                Error::at(
                                    t.line,
                                    format!(
                                        "two lines with #{id} (the other is {}:{})",
                                        pf.name, pt.line
                                    ),
                                )
                                .in_file(&f.name),
                            );
                        } else {
                            lines.insert(id, (f, t));
                        }
                    }
                };
                match s {
                    Stmt::Line(t) => add(t),
                    Stmt::Options(items) | Stmt::Group(items) => {
                        items.iter().for_each(|(t, _)| add(t))
                    }
                    _ => {}
                }
            });
        }
    }

    let known: HashSet<String> = names
        .keys()
        .cloned()
        .chain(groups.keys().cloned())
        .collect();
    let mut nodes = Map::new();
    for (name, (f, n)) in &names {
        let mut cx = Compile {
            code: vec![],
            file: f,
            node: name,
            errors: &mut errors,
            c: &c,
            lines: &lines,
            known: &known,
        };
        cx.block(&n.body);
        cx.code.push(json!({"op": "return"}));
        let code = std::mem::take(&mut cx.code);
        let mut headers = Map::new();
        for (k, v) in &n.headers {
            headers.insert(k.clone(), json!(v));
        }
        let mut node = json!({
            "title": n.title,
            "file": f.name,
            "line": n.line,
            "tags": n.tags,
            "headers": headers,
            "track": n.track,
            "code": code,
        });
        if !n.when.is_empty() {
            let mut complexity = 0;
            let mut when = Vec::new();
            for w in &n.when {
                match w {
                    When::Always => when.push(json!({})),
                    When::Once => {
                        complexity += 1;
                        when.push(json!({"once": true}));
                    }
                    When::OnceIf(e) => {
                        complexity += 1 + expr::complexity(e);
                        when.push(json!({"once": true, "cond": expr_json(e, &c.cases, &c.enums)}));
                    }
                    When::If(e) => {
                        complexity += expr::complexity(e);
                        when.push(json!({"cond": expr_json(e, &c.cases, &c.enums)}));
                    }
                }
            }
            node["group"] = json!(n.title);
            node["when"] = J::Array(when);
            node["complexity"] = json!(complexity);
        }
        nodes.insert(name.clone(), node);
    }

    if !errors.is_empty() {
        errors.sort_by(|a, b| (&a.file, a.line).cmp(&(&b.file, b.line)));
        errors.dedup();
        return Err(errors);
    }

    let mut vars = Map::new();
    let mut types = Map::new();
    for (v, t) in &c.vars {
        if c.smart.contains_key(v) {
            continue;
        }
        let d = c.defaults.get(v).cloned().unwrap_or_else(|| match t {
            Ty::Num | Ty::Any => json!(0.0),
            Ty::Str => json!(""),
            Ty::Bool => json!(false),
            Ty::Enum(e) => c
                .enums
                .get(e)
                .and_then(|d| d.cases.first())
                .map(|(_, v)| v.clone())
                .unwrap_or(J::Null),
        });
        vars.insert(v.clone(), d);
    }
    for (v, t) in &c.vars {
        types.insert(v.clone(), json!(t.name()));
    }
    let smart: Map<String, J> = c
        .smart
        .iter()
        .map(|(v, e)| (v.clone(), expr_json(e, &c.cases, &c.enums)))
        .collect();
    let enums: Map<String, J> = c
        .enums
        .iter()
        .map(|(n, d)| {
            (
                n.clone(),
                J::Object(
                    d.cases
                        .iter()
                        .map(|(c, v)| (c.clone(), v.clone()))
                        .collect(),
                ),
            )
        })
        .collect();
    let table: Map<String, J> = lines
        .iter()
        .map(|(id, (f, t))| {
            (
                id.clone(),
                json!({"text": t.template, "file": f.name, "line": t.line}),
            )
        })
        .collect();
    let file_tags: Map<String, J> = files
        .iter()
        .map(|f| (f.name.clone(), json!(f.tags)))
        .collect();
    Ok(json!({
        "nodes": nodes,
        "groups": groups,
        "vars": vars,
        "types": types,
        "smart": smart,
        "enums": enums,
        "lines": table,
        "files": file_tags,
    }))
}

fn smart_loop(v: &str, smart: &BTreeMap<String, &Expr>, path: &mut Vec<String>) -> bool {
    let Some(e) = smart.get(v) else { return false };
    let mut deps = Vec::new();
    vars_in(e, &mut deps);
    for d in deps {
        if path.first() == Some(&d) {
            path.push(d);
            return true;
        }
        if path.contains(&d) || path.len() > 64 {
            continue;
        }
        path.push(d.clone());
        if smart_loop(&d, smart, path) {
            return true;
        }
        path.pop();
    }
    false
}

fn vars_in(e: &Expr, out: &mut Vec<String>) {
    match e {
        Expr::Var(v) => out.push(v.clone()),
        Expr::Call(_, a) => a.iter().for_each(|x| vars_in(x, out)),
        Expr::Unary(_, a) => vars_in(a, out),
        Expr::Binary(_, a, b) => {
            vars_in(a, out);
            vars_in(b, out);
        }
        _ => {}
    }
}

struct Compile<'a, 'b> {
    code: Vec<J>,
    file: &'a File,
    node: &'a str,
    errors: &'b mut Vec<Error>,
    c: &'b Checker<'a>,
    lines: &'b BTreeMap<String, (&'a File, &'a Text)>,
    known: &'b HashSet<String>,
}

impl<'a, 'b> Compile<'a, 'b> {
    fn e(&self, e: &Expr) -> J {
        expr_json(e, &self.c.cases, &self.c.enums)
    }

    fn err(&mut self, line: usize, m: String) {
        self.errors
            .push(Error::at(line, m).in_file(&self.file.name));
    }

    fn pc(&self) -> usize {
        self.code.len()
    }

    /// The step for a line's text: template, expressions, tags, its id
    /// and, for a #line: id, the string table key.
    fn text_json(&mut self, t: &Text) -> J {
        let mut text = t.template.clone();
        let mut exprs: Vec<J> = t.exprs.iter().map(|e| self.e(e)).collect();
        let mut id = t.tag("line:").map(|i| format!("line:{i}"));
        if let Some(src) = t.tag("shadow:") {
            match self.lines.get(&format!("line:{src}")) {
                None => self.err(
                    t.line,
                    format!("#shadow:{src} names no line with #line:{src}"),
                ),
                Some((_, s)) => {
                    if !t.exprs.is_empty() || !s.exprs.is_empty() {
                        self.err(
                            t.line,
                            "a shadow line and its source can't have {expressions}".into(),
                        );
                    } else if s.template != t.template {
                        self.err(
                            t.line,
                            format!(
                                "a shadow line's text must be its source's: {:?}",
                                s.template
                            ),
                        );
                    }
                    text = s.template.clone();
                    exprs = vec![];
                    id = Some(format!("line:{src}"));
                }
            }
        }
        let mut out = json!({"text": text, "exprs": exprs, "tags": t.tags, "line": t.line});
        match id {
            Some(id) => {
                let short = id.trim_start_matches("line:");
                out["key"] = json!(format!("dialogue.{}.{short}", self.file.name));
                out["id"] = json!(id);
            }
            None => out["id"] = json!(format!("line:{}-{}-{}", self.file.name, self.node, t.line)),
        }
        out
    }

    fn cond_json(&self, c: &Option<Cond>, key: String, out: &mut J) {
        if let Some(c) = c {
            if let Some(e) = &c.expr {
                out["cond"] = self.e(e);
            }
            if c.once {
                out["once"] = json!(key);
            }
        }
    }

    fn block(&mut self, body: &'a [Stmt]) {
        for s in body {
            self.stmt(s);
        }
    }

    fn target(&mut self, op: &str, t: &Target, line: usize) {
        match t {
            Target::Node(n) => {
                if !self.known.contains(n) {
                    self.err(line, format!("<<{op} {n}>>: there is no node called {n}"));
                }
                self.code.push(json!({"op": op, "node": n, "line": line}));
            }
            Target::Expr(e) => {
                let v = self.e(e);
                self.code.push(json!({"op": op, "expr": v, "line": line}));
            }
        }
    }

    fn stmt(&mut self, s: &'a Stmt) {
        match s {
            Stmt::Line(t) => {
                let skip = t.cond.as_ref().map(|c| {
                    let mut gate = json!({"op": "when", "line": t.line});
                    self.cond_json(
                        &Some(c.clone()),
                        format!("once:{}:{}", self.node, t.line),
                        &mut gate,
                    );
                    self.code.push(gate);
                    self.pc() - 1
                });
                let mut step = self.text_json(t);
                step["op"] = json!("line");
                self.code.push(step);
                if let Some(at) = skip {
                    let pc = self.pc();
                    self.code[at]["else"] = json!(pc);
                }
            }
            Stmt::Options(items) | Stmt::Group(items) => {
                let group = matches!(s, Stmt::Group(_));
                let at = self.pc();
                self.code.push(J::Null);
                let mut opts = Vec::new();
                let mut ends = Vec::new();
                for (t, body) in items {
                    let mut o = self.text_json(t);
                    self.cond_json(&t.cond, format!("once:{}:{}", self.node, t.line), &mut o);
                    o["to"] = json!(self.pc());
                    if group {
                        o["seen"] = json!(format!("{}:{}", self.node, t.line));
                        let c = t
                            .cond
                            .as_ref()
                            .map(|c| {
                                usize::from(c.once) + c.expr.as_ref().map_or(0, expr::complexity)
                            })
                            .unwrap_or(0);
                        o["complexity"] = json!(c);
                        let mut line = self.text_json(t);
                        line["op"] = json!("line");
                        self.code.push(line);
                    }
                    self.block(body);
                    ends.push(self.pc());
                    self.code.push(json!({"op": "goto"}));
                    opts.push(o);
                }
                let end = self.pc();
                for e in ends {
                    self.code[e]["to"] = json!(end);
                }
                self.code[at] = json!({"op": if group { "group" } else { "options" }, "items": opts, "end": end, "line": items[0].0.line});
            }
            Stmt::If(branches, other, line) => {
                let mut ends = Vec::new();
                for (c, body) in branches {
                    let at = self.pc();
                    let cond = self.e(c);
                    self.code
                        .push(json!({"op": "if", "cond": cond, "line": line}));
                    self.block(body);
                    ends.push(self.pc());
                    self.code.push(json!({"op": "goto"}));
                    let pc = self.pc();
                    self.code[at]["else"] = json!(pc);
                }
                if let Some(b) = other {
                    self.block(b);
                }
                let end = self.pc();
                for e in ends {
                    self.code[e]["to"] = json!(end);
                }
            }
            Stmt::Once(c, body, other, line) => {
                let at = self.pc();
                let mut gate = json!({"op": "when", "once": format!("once:{}:{}", self.node, line), "line": line});
                if let Some(c) = c {
                    gate["cond"] = self.e(c);
                }
                self.code.push(gate);
                self.block(body);
                let skip = self.pc();
                self.code.push(json!({"op": "goto"}));
                let pc = self.pc();
                self.code[at]["else"] = json!(pc);
                if let Some(b) = other {
                    self.block(b);
                }
                let end = self.pc();
                self.code[skip]["to"] = json!(end);
            }
            Stmt::Set(v, e, line) => {
                let x = self.e(e);
                self.code
                    .push(json!({"op": "set", "var": v, "expr": x, "line": line}));
            }
            Stmt::Call(e, line) => {
                let x = self.e(e);
                self.code
                    .push(json!({"op": "call", "expr": x, "line": line}));
            }
            Stmt::Command(t, exprs, line) => {
                let xs: Vec<J> = exprs.iter().map(|e| self.e(e)).collect();
                self.code
                    .push(json!({"op": "command", "text": t, "exprs": xs, "line": line}));
            }
            Stmt::Jump(t, line) => self.target("jump", t, *line),
            Stmt::Detour(t, line) => self.target("detour", t, *line),
            Stmt::Return(line) => self.code.push(json!({"op": "return", "line": line})),
            Stmt::Stop(line) => self.code.push(json!({"op": "stop", "line": line})),
            Stmt::Declare(..) | Stmt::Enum(..) => {}
        }
    }
}
