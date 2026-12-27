//! YS traps: code that compiles without a word but does not do what it
//! says. Each is a `correctness` rule (crates/gay-ys-host/src/rules.rs) found
//! in the Clojure the front end makes, since that is where the surprise
//! shows: `x =: 1 + 2 * 3` becomes the vector `[1 + 2 * 3]`, and
//! `clojure.string/join(...)` becomes `(string/join clojure ...)`.
//!
//! [`find`] returns each trap's rule id, message and the byte offset in the
//! Clojure of the list it is in (the caller maps it to a YS line).

use std::collections::HashMap;
use std::rc::Rc;
use gay_ys::value::Value;

/// Operators that YS reads as infix only between two operands.
/// As the front end compiles them: `==` is `=` there and `=~` is `=--`.
const OPS: &[&str] = &["+", "-", "*", "/", "%", "**", "<", ">", "<=", ">=", "=", "==", "=--", "!=", "&&", "||"];

/// Calls that read their whole argument (and so never end on `iterate`).
const REALIZE: &[&str] = &[
    "vec", "count", "last", "butlast", "doall", "dorun", "into", "set", "sort", "sort-by", "reverse", "mapv", "filterv", "reduce", "frequencies",
    "group-by", "apply", "run!", "str", "pr-str", "println", "say", "join", "sum", "max", "min",
];

/// Forms whose value a `\(...)` body would call when another form follows
/// it: `\(if(a b c) d)` is `((if a b c) d)`.
const NOT_FNS: &[&str] = &["if", "if-not", "when", "when-not", "do", "let", "cond", "case", "println", "say", "prn", "print", "swap!", "reset!", "def"];

/// Calls whose value is never a function: arithmetic, comparisons, text and
/// numbers. (A map, a vector or a keyword can be called, with an argument.)
const PLAIN_VALUE: &[&str] = &[
    "+", "-", "*", "/", "add+", "sub+", "mul+", "div+", "inc", "dec", "inc+", "dec+", "rem", "mod", "quot", "pow", "abs", "sqrt",
    "=", "==", "not=", "<", ">", "<=", ">=", "gt", "lt", "ge", "le", "not", "boolean", "zero?", "pos?", "neg?", "even?", "odd?",
    "empty?", "some?", "nil?", "every?", "contains?", "str", "count", "int", "long", "float", "double", "floor", "ceil", "round",
    "max", "min", "=--",
];

/// Calls that give a collection, which can only be called with an argument.
const COLLECTION: &[&str] = &[
    "vector", "vec", "mapv", "filterv", "map", "filter", "remove", "range", "concat", "into", "assoc", "assoc-in", "update-in", "merge",
    "hash-map", "conj", "cons", "list", "set", "sort", "sort-by", "take", "drop", "keys", "vals", "for", "%",
];

/// What the value of a form is, as far as calling it goes.
#[derive(Clone, Copy, PartialEq)]
enum Callee {
    /// It can't be called at all.
    Plain,
    /// It can't be called without an argument.
    NeedsArg,
    Unknown,
}

/// What calling v's value would meet; for an `if` and the like, the worst of
/// the values it can give, since that one stops the game.
fn callee(v: &Value) -> Callee {
    let l = match v {
        Value::List(l) => l.as_slice(),
        Value::Int(_) | Value::Float(_) | Value::Str(_) | Value::Bool(_) | Value::Nil => return Callee::Plain,
        Value::Vec(_) | Value::Map(_) | Value::Set(_) | Value::Kw(_) => return Callee::NeedsArg,
        _ => return Callee::Unknown,
    };
    let worst = |xs: &[Value]| {
        let all: Vec<Callee> = xs.iter().map(callee).collect();
        if all.contains(&Callee::Plain) {
            Callee::Plain
        } else if all.contains(&Callee::NeedsArg) {
            Callee::NeedsArg
        } else {
            Callee::Unknown
        }
    };
    match l.first().and_then(Value::as_sym).unwrap_or("") {
        h if PLAIN_VALUE.contains(&h) => Callee::Plain,
        h if COLLECTION.contains(&h) => Callee::NeedsArg,
        "if" | "if-not" => worst(l.get(2..).unwrap_or(&[])),
        "do" | "let" | "let*" | "when" | "when-not" | "and" | "or" if l.len() > 1 => worst(&l[l.len() - 1..]),
        _ => Callee::Unknown,
    }
}

/// Calls that take a function, and the argument it is: `map(f xs)`,
/// `update-in(m ks f)`.
const FN_ARG: &[(&str, usize)] = &[
    ("map", 1), ("mapv", 1), ("filter", 1), ("filterv", 1), ("remove", 1), ("keep", 1), ("reduce", 1), ("some", 1), ("every?", 1),
    ("sort-by", 1), ("group-by", 1), ("mapcat", 1), ("run!", 1), ("iterate", 1), ("take-while", 1), ("drop-while", 1),
    ("partition-by", 1), ("map-indexed", 1), ("keep-indexed", 1), ("apply", 1), ("swap!", 2), ("update", 3), ("update-in", 3),
];

/// Core functions that return their one argument as it is (`conj(a)` is `a`):
/// passed as a function that way, they were meant to take a second.
const ONE_ARG_SAME: &[&str] = &["conj", "merge", "into", "concat", "max", "min", "dissoc", "disj", "comp", "partial"];

/// The numbers of `in.mouse` and of a pad's `axes` that are floats.
const MOUSE_FLOATS: &[&str] = &["x", "y", "dx", "dy", "wheel", "wheel-x"];
const PAD_FLOATS: &[&str] = &["lx", "ly", "rx", "ry", "lt", "rt"];

/// Calls that give a float when an argument is one.
const FLOAT_ARITHMETIC: &[&str] = &["+", "-", "*", "/", "add+", "sub+", "mul+", "div+", "abs", "max", "min", "floor", "ceil"];

/// Calls that look an index or key up; the argument it is.
const INDEXED: &[(&str, usize)] = &[("get", 2), ("get+", 2), ("nth", 2), ("contains?", 2)];

/// Arithmetic that gives a float from a float: a mouse position stays one.
const FLOAT_KEEPING: &[&str] = &["quot", "div+", "/", "floor", "ceil", "math/floor", "math/ceil", "clojure.math/floor", "clojure.math/ceil"];

/// Namespaces written with a dot (`clojure.string/join`), which YS reads as
/// a call on the name before the dot.
const DOTTED_ROOTS: &[&str] = &["clojure", "java", "cljs"];

pub struct Trap {
    /// Byte offset of the enclosing list in the Clojure.
    pub off: usize,
    pub rule: &'static str,
    pub msg: String,
    /// Operators to look for in the YS from the list's line on, since a
    /// vector has no place of its own (`y =: 1 + 2 * 3`).
    pub ops: Option<(String, String)>,
}

fn is_op(v: &Value) -> bool {
    v.as_sym().is_some_and(|s| OPS.contains(&s))
}

/// Whether v is the whole number 0.
fn is_zero(v: &Value) -> bool {
    matches!(v, Value::Int(0))
}

/// The key a `get` or the end of a `get-in` path looks up.
fn last_key(v: &Value) -> Option<String> {
    match v {
        Value::Str(s) | Value::Kw(s) | Value::Sym(s) => Some(s.to_string()),
        Value::Vec(xs) => xs.iter().last().and_then(last_key),
        Value::List(l) => match l.as_slice() {
            [Value::Sym(q), k] if &**q == "quote" => last_key(k),
            _ => None,
        },
        _ => None,
    }
}

/// Whether v has key in it, as a name or a string, or one of the locals.
fn names(v: &Value, key: &str, locals: &[String]) -> bool {
    match v {
        Value::Str(s) | Value::Kw(s) => &**s == key,
        Value::Sym(s) => &**s == key || locals.iter().any(|m| m == &**s),
        Value::List(l) => l.as_slice().iter().any(|x| names(x, key, locals)),
        Value::Vec(xs) => xs.iter().any(|x| names(x, key, locals)),
        _ => false,
    }
}

/// An operator as it is written in YS.
fn in_ys(op: &str) -> &str {
    match op {
        "=" => "==",
        "==" => "===",
        "=--" => "=~",
        op => op,
    }
}

/// The symbol a list starts with: what it calls.
pub(crate) fn head(v: &Value) -> Option<&str> {
    match v {
        Value::List(l) => l.as_slice().first().and_then(Value::as_sym),
        _ => None,
    }
}

/// The name a top-level form defines with `defn`, inside `(+++ ...)` too.
pub(crate) fn top_defn(v: &Value) -> Option<String> {
    let Value::List(l) = v else { return None };
    let xs = l.as_slice();
    match xs.first().and_then(Value::as_sym)? {
        "defn" | "defn-" => xs.get(1).and_then(Value::as_sym).map(str::to_string),
        "+++" | "do" => xs.iter().skip(1).find_map(top_defn),
        _ => None,
    }
}

/// Where a list starts in the Clojure (`at` has each list's byte offset by its
/// address); `or`, the enclosing list's, for anything else.
pub(crate) fn offset_of(at: &HashMap<usize, usize>, v: &Value, or: usize) -> usize {
    match v {
        Value::List(l) => at.get(&(Rc::as_ptr(&l.items) as usize)).copied().unwrap_or(or),
        _ => or,
    }
}

/// Add a trap to `out`: one of a kind per list.
pub(crate) fn push_trap(out: &mut Vec<Trap>, off: usize, rule: &'static str, msg: String) {
    if !out.iter().any(|t| t.off == off && t.rule == rule) {
        out.push(Trap { off, rule, msg, ops: None });
    }
}

/// `(fn [& [_1 _2]] ...)`, what `\(...)` compiles to.
fn is_fn_literal(items: &[Value]) -> bool {
    if items.len() != 3 || items[0].as_sym() != Some("fn") {
        return false;
    }
    let Value::Vec(ps) = &items[1] else { return false };
    let ps: Vec<&Value> = ps.iter().collect();
    ps.len() == 2
        && ps[0].as_sym() == Some("&")
        && matches!(ps[1], Value::Vec(xs) if xs.iter().all(|x| x.as_sym().is_some_and(|s| s.starts_with('_'))))
}

/// The `_1 _2` a `\\(...)` takes.
fn fn_params(items: &[Value]) -> Vec<String> {
    match &items[1] {
        Value::Vec(ps) => match ps.iter().nth(1) {
            Some(Value::Vec(xs)) => xs.iter().filter_map(Value::as_sym).map(str::to_string).collect(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// Whether v names one of names outside any `\\(...)` in it.
fn refers_outside(v: &Value, names: &[String]) -> bool {
    match v {
        Value::Sym(s) => names.iter().any(|n| **n == **s),
        Value::List(l) => !is_fn_literal(l.as_slice()) && l.as_slice().iter().any(|x| refers_outside(x, names)),
        Value::Vec(xs) => xs.iter().any(|x| refers_outside(x, names)),
        Value::Map(m) => m.iter().any(|(k, x)| refers_outside(k, names) || refers_outside(x, names)),
        Value::Set(xs) => xs.iter().any(|x| refers_outside(x, names)),
        _ => false,
    }
}

struct Finder<'a> {
    at: &'a HashMap<usize, usize>,
    out: Vec<Trap>,
    /// How many `\(...)` the walk is inside.
    in_fn_literal: usize,
    /// Locals bound to a mouse position in this top-level form (`y =: in.mouse.y`).
    mouse_locals: Vec<String>,
    /// Locals bound to an input number that is a float (`dx =: in.mouse.dx`).
    float_locals: Vec<String>,
}

impl Finder<'_> {
    fn push(&mut self, off: usize, rule: &'static str, msg: String) {
        push_trap(&mut self.out, off, rule, msg);
    }

    /// Whether v reads the mouse: `in.mouse.y`, `get-in(in ["mouse" "x"])`,
    /// or a local bound to such a value.
    fn reads_mouse(&self, v: &Value) -> bool {
        match v {
            Value::Str(s) | Value::Kw(s) => &**s == "mouse",
            Value::Sym(s) => &**s == "mouse" || self.mouse_locals.iter().any(|m| m == &**s),
            Value::List(l) => {
                let items = l.as_slice();
                // `int(...)` and `long(...)` make it a whole number.
                !matches!(items.first().and_then(Value::as_sym), Some("int" | "long" | "round"))
                    && items.iter().any(|x| self.reads_mouse(x))
            }
            Value::Vec(xs) => xs.iter().any(|x| self.reads_mouse(x)),
            _ => false,
        }
    }

    /// A float index: `quot(...)`, `/` or `floor(...)` of a mouse position.
    fn float_index(&self, v: &Value) -> bool {
        match v {
            Value::List(l) => {
                let items = l.as_slice();
                items.first().and_then(Value::as_sym).is_some_and(|h| FLOAT_KEEPING.contains(&h))
                    && items[1..].iter().any(|x| self.reads_mouse(x))
            }
            _ => false,
        }
    }

    /// Whether v is an input number the engine gives as a float: a mouse
    /// field (`in.mouse.dx`), a pad's axis (`pad.axes.lx`), arithmetic on
    /// one, or a local bound to one.
    fn input_float(&self, v: &Value) -> bool {
        match v {
            Value::Sym(s) => self.float_locals.iter().any(|m| m == &**s),
            Value::List(l) => {
                let items = l.as_slice();
                match items.first().and_then(Value::as_sym).unwrap_or("") {
                    "get" | "get+" | "get-in" => {
                        let Some(key) = items.get(2).and_then(last_key) else { return false };
                        (MOUSE_FLOATS.contains(&&*key) && names(v, "mouse", &self.mouse_locals)) || (PAD_FLOATS.contains(&&*key) && names(v, "axes", &[]))
                    }
                    h if FLOAT_ARITHMETIC.contains(&h) => items[1..].iter().any(|x| self.input_float(x)),
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// The offset of the first `\\(...)` in v.
    fn first_fn_literal(&self, v: &Value) -> Option<usize> {
        match v {
            Value::List(l) if is_fn_literal(l.as_slice()) => self.at.get(&(Rc::as_ptr(&l.items) as usize)).copied(),
            Value::List(l) => l.as_slice().iter().find_map(|x| self.first_fn_literal(x)),
            Value::Vec(xs) => xs.iter().find_map(|x| self.first_fn_literal(x)),
            Value::Map(m) => m.iter().find_map(|(k, x)| self.first_fn_literal(k).or_else(|| self.first_fn_literal(x))),
            _ => None,
        }
    }

    /// `x op y op z` among items: YS made a sequence of them, not arithmetic.
    fn mixed_operators(&mut self, items: &[Value], off: usize) -> bool {
        for i in 1..items.len().saturating_sub(3) {
            if is_op(&items[i]) && is_op(&items[i + 2]) && !is_op(&items[i - 1]) && !is_op(&items[i + 1]) && !is_op(&items[i + 3]) {
                let (a, b) = (in_ys(items[i].as_sym().unwrap_or("")), in_ys(items[i + 2].as_sym().unwrap_or("")));
                self.push(
                    off,
                    "mixed-operators",
                    format!(
                        "`x {a} y {b} z` is not arithmetic in YS: an expression mixes no operators without parentheses, so these \
                         became separate values (`{a}` and `{b}` among them); write `(x {a} y) {b} z` or `x {a} (y {b} z)`"
                    ),
                );
                if let Some(t) = self.out.last_mut()
                    && t.rule == "mixed-operators"
                    && t.off == off
                {
                    t.ops = Some((a.to_string(), b.to_string()));
                }
                return true;
            }
        }
        false
    }

    /// `((x - 10))`: a second pair of parentheses calls the value inside.
    fn extra_parens(&mut self, items: &[Value], off: usize) {
        let [first @ Value::List(_), args @ ..] = items else { return };
        let fails = match callee(first) {
            Callee::Plain => true,
            Callee::NeedsArg => args.is_empty(),
            Callee::Unknown => false,
        };
        if fails {
            self.push(
                off,
                "call-of-value",
                "parentheses around an expression that has its own call its value, `((x - 10))` like `f()`: this one gives no function to \
                 call, so it fails when it runs; take the outer pair away"
                    .to_string(),
            );
        } else if args.is_empty() && !matches!(head(first), Some("fn" | "fn*" | "partial" | "comp" | "constantly")) {
            self.push(
                off,
                "extra-parens",
                "a second pair of parentheses calls what the expression inside gives, with no arguments (`(f(x))` is `f(x)` and then a call \
                 of its value); take the outer pair away, unless the value is a function to call"
                    .to_string(),
            );
        }
    }

    fn walk(&mut self, v: &Value, off: usize) {
        match v {
            Value::List(l) => {
                let off = self.at.get(&(Rc::as_ptr(&l.items) as usize)).copied().unwrap_or(off);
                self.list(l.as_slice(), off);
            }
            Value::Vec(xs) => {
                let items: Vec<Value> = xs.iter().cloned().collect();
                // `[...]` written as a vector of names and operators is data;
                // the trap is YS turning `1 + 2 * 3` into one.
                self.mixed_operators(&[&[Value::Nil][..], &items].concat(), off);
                for x in &items {
                    self.walk(x, off);
                }
            }
            Value::Map(m) => {
                for (k, x) in m.iter() {
                    self.walk(k, off);
                    self.walk(x, off);
                }
            }
            Value::Set(s) => {
                for x in s.iter() {
                    self.walk(x, off);
                }
            }
            _ => {}
        }
    }

    fn list(&mut self, items: &[Value], off: usize) {
        let h = items.first().and_then(Value::as_sym).unwrap_or("");
        if matches!(h, "quote" | "case" | "condp" | "comment") {
            return;
        }
        self.extra_parens(items, off);
        if !self.mixed_operators(items, off) {
            self.operator_in_body(h, items, off);
        }
        if is_fn_literal(items) {
            // `\(filterv(\(get(_ "t") == _1) us))`: the inner `_1` is its
            // own, so the outer's arguments are used nowhere but inside it.
            if self.in_fn_literal == 0
                && let ps = fn_params(items)
                && !ps.is_empty()
                && !refers_outside(&items[2], &ps)
                && let Some(inner) = self.first_fn_literal(&items[2])
            {
                self.push(
                    inner,
                    "nested-fn-literal",
                    "a `\\(...)` inside another `\\(...)` whose `_` names are used only in the inner one: there they are the inner one's \
                     own arguments, not the outer's; write one of them as `fn([x] ...)` or a named `defn`"
                        .to_string(),
                );
            }
            let mut told = false;
            if let Value::List(body) = &items[2] {
                let b = body.as_slice();
                if let Some(hh) = b.first().and_then(head)
                    && NOT_FNS.contains(&hh)
                {
                    told = true;
                    self.push(
                        off,
                        "fn-literal-many-forms",
                        format!(
                            "`\\({hh}(...) ...)` holds two forms, and YS calls the value of the first with the rest (`(({hh} ...) ...)`), \
                             which fails when it runs; write `fn([x] ...)` with a block body, or one form"
                        ),
                    );
                }
            }
            self.in_fn_literal += 1;
            match &items[2] {
                // Not a second time, as call-of-value.
                Value::List(body) if told => body.as_slice().iter().for_each(|x| self.walk(x, off)),
                body => self.walk(body, off),
            }
            self.in_fn_literal -= 1;
            return;
        }
        if self.in_fn_literal > 0 {
            let percent = items.iter().skip(1).any(|x| x.as_sym().is_some_and(|s| s == "%" || s.starts_with('%') && s[1..].chars().all(|c| c.is_ascii_digit() || c == '&')));
            let rem_of_op = h == "rem" && items.get(1).is_some_and(is_op);
            if percent || rem_of_op {
                self.push(
                    off,
                    "percent-in-fn-literal",
                    "`%` is not the argument in a YS `\\(...)`: it is the remainder operator (`\\(+ % 2)` is `rem(+ 2)`); write `_` (or `_1`, `_2`)"
                        .to_string(),
                );
            }
        }
        if let Some((ns, f)) = h.split_once('/')
            && !ns.is_empty()
            && !f.is_empty()
            && let Some(root) = items.get(1).and_then(Value::as_sym)
            && DOTTED_ROOTS.contains(&root)
        {
            self.push(
                off,
                "namespace-slash",
                format!("`{root}.{ns}/{f}(...)` is read as `{ns}/{f}({root} ...)`, a call on `{root}`; write `{root}::{ns}/{f}(...)`, or `{ns}/{f}(...)` where that alias exists"),
            );
        }
        if matches!(h, "let" | "let*" | "loop" | "loop*")
            && let Some(Value::Vec(bs)) = items.get(1)
        {
            let bs: Vec<Value> = bs.iter().cloned().collect();
            for pair in bs.chunks(2) {
                if let [Value::Sym(name), x] = pair
                    && self.reads_mouse(x)
                {
                    self.mouse_locals.push(name.to_string());
                }
                if let [Value::Sym(name), x] = pair {
                    let float = self.input_float(x);
                    // A name bound again (`dx =: int(dx)`) is what it is now.
                    self.float_locals.retain(|m| m != &**name);
                    if float {
                        self.float_locals.push(name.to_string());
                    }
                }
            }
        }
        if let Some(&(_, i)) = FN_ARG.iter().find(|(f, _)| *f == h)
            && let Some(Value::List(arg)) = items.get(i)
            && let [Value::Sym(f), _] = arg.as_slice()
            && ONE_ARG_SAME.contains(&&**f)
        {
            let at = self.at.get(&(Rc::as_ptr(&arg.items) as usize)).copied().unwrap_or(off);
            self.push(
                at,
                "one-arg-call-as-fn",
                format!(
                    "`{f}(x)` here is a call, not a function waiting for more: YS has no automatic partial application, and `{f}` of one \
                     argument is that argument, so `{h}` calls it as the function; pass the function and its argument separately, like \
                     `update-in(s [\"log\"] {f} x)`, or write `\\({f}(_ x))`"
                ),
            );
        }
        if let Some(&(_, i)) = INDEXED.iter().find(|(f, _)| *f == h)
            && items.get(i).is_some_and(|x| self.float_index(x))
        {
            self.push(
                off,
                "float-index",
                format!(
                    "this `{h}` looks up a number made from a mouse position, which is a float: `quot(y 44)` is `2.0`, and `{h}(xs 2.0)` \
                     finds nothing (`2 == 2.0` is false); make it whole first, like `int(floor(y / 44))`"
                ),
            );
        }
        if let "=" | "not=" = h
            && let [_, a, b] = items
            && ((is_zero(b) && self.input_float(a)) || (is_zero(a) && self.input_float(b)))
        {
            let (op, instead) = if h == "not=" { ("!=", "not(zero?(..))") } else { ("==", "zero?(..)") };
            let always = if h == "not=" { "true" } else { "false" };
            self.push(
                off,
                "float-zero",
                format!("`{op} 0` on an input number that is a float in a window: `0.0 {op} 0` is always {always}; write `{instead}`"),
            );
        }
        if h == "get-in"
            && let Some(Value::Vec(path)) = items.get(2)
            && path.iter().any(|x| self.float_index(x))
        {
            self.push(
                off,
                "float-index",
                "this `get-in` path has a number made from a mouse position, which is a float (`quot(y 44)` is `2.0`) and finds nothing; \
                 make it whole first, like `int(floor(y / 44))`"
                    .to_string(),
            );
        }
        let realizes = REALIZE.contains(&h.trim_start_matches('+'));
        for x in items.iter().skip(1) {
            if realizes && head(x) == Some("iterate") {
                let x_off = match x {
                    Value::List(l) => self.at.get(&(Rc::as_ptr(&l.items) as usize)).copied().unwrap_or(off),
                    _ => off,
                };
                self.push(
                    x_off,
                    "unbounded-iterate",
                    format!("`{h}` reads all of `iterate(...)`, which never ends; take what you need first: `take(n iterate(...))` or `take-while(...)`"),
                );
            }
        }
        for x in items {
            self.walk(x, off);
        }
    }

    /// `(fn [c] a && b)`: a bare operator among a body's forms.
    fn operator_in_body(&mut self, h: &str, items: &[Value], off: usize) {
        let body_from = match h {
            "fn" | "fn*" => items.iter().position(|x| matches!(x, Value::Vec(_))).map(|i| i + 1),
            "defn" | "defn-" | "defmacro" => items.iter().skip(2).position(|x| matches!(x, Value::Vec(_))).map(|i| i + 3),
            "let" | "let*" | "loop" | "when" | "when-not" | "when-let" | "binding" => Some(2),
            "do" => Some(1),
            _ => None,
        };
        let Some(from) = body_from else { return };
        let body = items.get(from..).unwrap_or(&[]);
        if body.len() > 1
            && let Some(op) = body.iter().find(|x| is_op(x)).and_then(Value::as_sym).map(in_ys)
        {
            self.push(
                off,
                "operator-in-body",
                format!(
                    "`{op}` stands alone in a body, so it is a value thrown away and not an operator: YS reads infix only for a whole \
                     argument; wrap the expression in parentheses, like `fn([c] (a {op} b))`"
                ),
            );
        }
    }
}

/// The traps in clj (YS compiled by the front end).
pub fn find(clj: &str) -> Vec<Trap> {
    let Ok((forms, lists)) = gay_ys::reader::read_all_with_offsets(clj) else { return Vec::new() };
    let at: HashMap<usize, usize> = lists.into_iter().collect();
    let mut f = Finder { at: &at, out: Vec::new(), in_fn_literal: 0, mouse_locals: Vec::new(), float_locals: Vec::new() };
    for form in &forms {
        f.mouse_locals.clear();
        f.float_locals.clear();
        f.walk(form, 0);
    }
    f.out
}

/// What is surely wrong in a piece of code about to run, the traps that `gay lint` calls errors:
/// they give a wrong value without a word. None for code that doesn't compile.
pub fn errors_in(ys: &str) -> Option<Vec<String>> {
    let clj = gay_ys_front::compile(ys).ok()?;
    let wrong = |t: &Trap| crate::rules::rule(t.rule).is_some_and(|r| crate::rules::default_level(r) == crate::rules::Level::Error);
    Some(find(&clj).into_iter().filter(wrong).map(|t| t.msg).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(ys: &str) -> Vec<&'static str> {
        let clj = gay_ys_front::compile(&format!("!ys-0\n{ys}\n")).unwrap();
        find(&clj).into_iter().map(|t| t.rule).collect()
    }

    #[test]
    fn an_input_float_compared_with_zero() {
        for bad in [
            "x =: in.mouse.dx != 0",
            "x =: 0 == in.mouse.wheel",
            "x =: get-in(in [\"mouse\" \"dy\"]) == 0",
            "x =: (in.mouse.dx + in.mouse.dy) == 0",
            "x =: pad.axes.lx == 0",
            "defn f(in):\n  dx =: in.mouse.dx\n  =>: dx != 0",
            "defn f(in):\n  m =: in.mouse\n  =>: m.dx != 0",
        ] {
            assert_eq!(rules(bad), ["float-zero"], "{bad}");
        }
        for ok in [
            "x =: zero?(in.mouse.dx)",
            "x =: in.mouse.dx == 0.0",
            "x =: in.mouse.clicks == 0",
            "x =: s.vel.dx == 0",
            "x =: s.player.x == 0",
            "x =: int(in.mouse.x) == 0",
            "x =: in.mouse.dx > 0",
            "defn f(in):\n  dx =: in.mouse.dx\n  dx =: int(dx)\n  =>: dx != 0",
        ] {
            assert_eq!(rules(ok), Vec::<&str>::new(), "{ok}");
        }
        let clj = gay_ys_front::compile("!ys-0\nx =: in.mouse.dx != 0\n").unwrap();
        assert!(find(&clj)[0].msg.contains("`0.0 != 0` is always true; write `not(zero?(..))`"));
    }

    #[test]
    fn each_trap_from_its_issue() {
        // docs/yamlscript.md: no precedence, so a vector.
        assert_eq!(rules("x =: 1 + 2 * 3"), ["mixed-operators"]);
        assert_eq!(rules("x =: a + 1 == b"), ["mixed-operators"]);
        assert_eq!(rules("x =: vector(a + b * c)"), ["mixed-operators"]);
        assert_eq!(rules("defn f(a b c): a + b * c"), ["mixed-operators"]);
        // #357: an operator alone in a fn body.
        assert_eq!(rules("x =: filter(fn([c] a && b) xs)"), ["operator-in-body"]);
        assert_eq!(rules("x =: filter(fn([m] m.k == \"a\") xs)"), ["operator-in-body"]);
        assert_eq!(rules("x =: filter(fn([m] m.k =~ /a/) xs)"), ["operator-in-body"]);
        // #423: nested \( and two forms in one.
        assert_eq!(rules("x =: \\(filterv(\\(get(_ \"t\") == _1) us))"), ["nested-fn-literal"]);
        assert_eq!(rules("x =: \\(filterv(\\(get(_1 \"t\") == _2) us))"), ["nested-fn-literal"]);
        assert_eq!(rules("x =: map(\\(if(a b c) d) xs)"), ["fn-literal-many-forms"]);
        assert_eq!(rules("x =: clojure.string/join(\", \" xs)"), ["namespace-slash"]);
        // docs/yamlscript.md: % in \(.
        assert_eq!(rules("x =: map(\\(+ % 2) xs)"), ["percent-in-fn-literal"]);
        assert_eq!(rules("x =: map(\\(inc(%)) xs)"), ["percent-in-fn-literal"]);
        assert_eq!(rules("x =: count(iterate(inc 0))"), ["unbounded-iterate"]);
        // #755: a one-argument call passed as the function, and a float index from the mouse.
        assert_eq!(rules("x =: update-in(s [\"log\"] conj(a))"), ["one-arg-call-as-fn"]);
        assert_eq!(rules("x =: swap!(queue conj(e))"), ["one-arg-call-as-fn"]);
        assert_eq!(rules("x =: map(merge(m) xs)"), ["one-arg-call-as-fn"]);
        assert_eq!(rules("x =: get(rows quot(in.mouse.y 44))"), ["float-index"]);
        assert_eq!(rules("defn f(in):\n  y =: in.mouse.y\n  =>: nth(rows quot((y - 40) 44))"), ["float-index"]);
        assert_eq!(rules("x =: get-in(s [\"rows\" floor(get-in(in [\"mouse\" \"x\"]) / 8)])"), ["float-index"]);
    }

    #[test]
    fn a_second_pair_of_parentheses_calls_the_value() {
        for bad in [
            "defn f(s): ((s.x - 10))",
            "defn f(a b): max(0.1 (v3-dist(a b)) ((a > b)))",
            "defn f(a): vector((if(a 1 2)))",
            "defn f(a): vector((when(a {\"x\" 1})))",
            "defn f(a): vector((let([x a] x + 1)))",
            "defn f(a): vector((str(a)))",
            "defn f(a): vector((vector(a)))",
        ] {
            assert_eq!(rules(bad).iter().filter(|r| **r == "call-of-value").count(), 1, "{bad}");
        }
        assert_eq!(rules("defn f(s): str((s.name))"), ["extra-parens"]);
        assert_eq!(rules("defn f(a b): max(0.1 (v3-dist(a b)))"), ["extra-parens"]);
        assert_eq!(rules("x =: map(\\(if(a b c) d) xs)"), ["fn-literal-many-forms"]);
        for ok in [
            "defn f(s): (s.x - 10) * 2",
            "defn f(s): max((s.x - 10) (if s.a 1 2))",
            "defn f(s): s.go()",
            "defn f(a): (a > 3) && (a < 5)",
            "defn f(a): vector((fn([] a)))",
            "x =: map(\\((_ + 1)) xs)",
        ] {
            assert_eq!(rules(ok), Vec::<&str>::new(), "{ok}");
        }
    }

    #[test]
    fn errors_in_leaves_out_what_may_be_meant() {
        assert_eq!(errors_in("!ys-0\n=>: filter(fn([m] m.kind == \"packer\") xs)").unwrap().len(), 1);
        assert_eq!(errors_in("!ys-0\n=>: map(\\(get(% \"kind\")) xs)").unwrap().len(), 1);
        assert!(errors_in("!ys-0\n=>: update-in(s [\"log\"] conj(a))").unwrap().is_empty());
        assert!(errors_in("!ys-0\n=>: count(").is_none());
    }

    #[test]
    fn the_right_spellings_pass() {
        for ok in [
            "x =: a + b + c",
            "x =: (a + b) * c",
            "x =: 1 + (2 * 3)",
            "x =: filter(fn([c] (a && b)) xs)",
            "x =: reduce(+ 0 xs)",
            "x =: update(m :a + 1)",
            "x =: map(\\(_ % 2) xs)",
            "x =: map(\\(rand-int(5)) xs)",
            "x =: clojure::string/join(\", \" xs)",
            "x =: str/join(\", \" xs)",
            "x =: take(5 iterate(inc 0))",
            "x =: iterate(inc 0).take(5)",
            "x =: if((i < j) -0.4 0.4)",
            "x =: cond(a b c d)",
            "x =: map(fn([y] map(\\(_ + y) xs)) ys)",
            "x =: mapcat(\\(map(\\(get(_ \"t\" 0)) get(_ \"keys\" []))) tracks)",
            "x =: map(\\(ui-number(_ {\"min\" 0})) xs)",
            "x =: update-in(s [\"log\"] conj a)",
            "x =: swap!(queue conj e)",
            "x =: map(merge(m n) xs)",
            "x =: map(\\(conj(_ a)) xs)",
            "x =: get(rows int(floor(in.mouse.y / 44)))",
            "x =: get(rows quot(i 2))",
            "defn f(in):\n  y =: int(in.mouse.y)\n  =>: nth(rows quot((y - 40) 44))",
        ] {
            assert_eq!(rules(ok), Vec::<&str>::new(), "{ok}");
        }
    }
}
