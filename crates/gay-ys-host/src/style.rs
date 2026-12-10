//! The `style` and `complexity` rules (crates/gay-ys-host/src/rules.rs): a
//! simpler or more usual spelling of the same thing, refurb-like. Each is
//! found in the Clojure the front end makes, like traps.rs and perf.rs.
//!
//! Most come with a fix: a rewrite of the call as the YS source writes it
//! (`vec(map(f xs))` to `mapv(f xs)`), offered only when the call is on one
//! line and the rewritten file compiles to the same code once the rule's
//! own rewrite is applied to the old code ([`same_meaning`]). That is what
//! `gay-engine lint --fix` applies and the LSP offers as a code action.

use crate::traps::Trap;
use std::collections::HashMap;
use std::rc::Rc;
use gay_ys::value::Value;

/// A rule this module finds: how to spot it in the Clojure (and what it
/// means: the same code written the better way), and how to write the
/// better way in YS.
struct Pattern {
    rule: &'static str,
    /// The Clojure the better spelling compiles to, when items is a case.
    rewrite: fn(&[Value]) -> Option<Value>,
    msg: &'static str,
    /// The YS call the fix starts from (`vec` for `vec(map(...))`).
    call: &'static str,
    /// The better spelling, from the call's arguments as written.
    text: Option<fn(&[String]) -> Option<String>>,
}

fn sym(v: &Value) -> Option<&str> {
    v.as_sym()
}

fn list(v: &Value) -> Option<&[Value]> {
    match v {
        Value::List(l) => Some(l.as_slice()),
        _ => None,
    }
}

fn l(items: Vec<Value>) -> Value {
    Value::list(items)
}

/// A call written in YS: its name and its arguments, `name(a b)`.
fn ys_call(text: &str) -> Option<(&str, Vec<String>)> {
    let open = text.find('(')?;
    let name = &text[..open];
    if name.is_empty() || !text.ends_with(')') || !name.chars().all(|c| c.is_alphanumeric() || "-_?!*<>=/.".contains(c)) {
        return None;
    }
    let chars: Vec<char> = text.chars().collect();
    let open_c = text[..open].chars().count();
    let (close, args) = args_at(&chars, open_c)?;
    (close == chars.len() - 1).then_some((name, args))
}

/// From the `(` at open: the index of its `)` and the arguments between,
/// split at top-level spaces (strings and brackets kept whole).
pub(crate) fn args_at(chars: &[char], open: usize) -> Option<(usize, Vec<String>)> {
    let mut depth = 0i32;
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut i = open;
    while i < chars.len() {
        let c = chars[i];
        if let Some(q) = quote {
            cur.push(c);
            if c == '\\' && q == '"' {
                i += 1;
                if let Some(&n) = chars.get(i) {
                    cur.push(n);
                }
            } else if c == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match c {
            '(' | '[' | '{' => {
                depth += 1;
                if depth > 1 {
                    cur.push(c);
                }
            }
            ')' | ']' | '}' => {
                depth -= 1;
                if depth == 0 {
                    if !cur.trim().is_empty() {
                        args.push(cur.trim().to_string());
                    }
                    return Some((i, args));
                }
                cur.push(c);
            }
            '"' | '\'' => {
                quote = Some(c);
                cur.push(c);
            }
            ' ' | ',' if depth == 1 => {
                if !cur.trim().is_empty() {
                    args.push(cur.trim().to_string());
                }
                cur.clear();
            }
            _ => cur.push(c),
        }
        i += 1;
    }
    None
}

const PATTERNS: &[Pattern] = &[
    Pattern {
        rule: "bool-if",
        rewrite: |x| match x {
            [_, c, Value::Bool(true), Value::Bool(false)] => Some(l(vec![Value::sym("boolean"), c.clone()])),
            [_, c, Value::Bool(false), Value::Bool(true)] => Some(l(vec![Value::sym("not"), c.clone()])),
            _ => None,
        }
        .filter(|_| sym(&x[0]) == Some("if")),
        msg: "`if(c true false)` is `boolean(c)`, and `if(c false true)` is `not(c)`",
        call: "if",
        text: Some(|a| match a {
            [c, t, f] if t == "true" && f == "false" => Some(format!("boolean({c})")),
            [c, t, f] if t == "false" && f == "true" => Some(format!("not({c})")),
            _ => None,
        }),
    },
    Pattern {
        rule: "when-for-if-nil",
        rewrite: |x| match x {
            [h, c, v, Value::Nil] if sym(h) == Some("if") => Some(l(vec![Value::sym("when"), c.clone(), v.clone()])),
            _ => None,
        },
        msg: "`if(c x nil)` is `when(c x)`",
        call: "if",
        text: Some(|a| match a {
            [c, v, n] if n == "nil" => Some(format!("when({c} {v})")),
            _ => None,
        }),
    },
    Pattern {
        rule: "vec-of-map",
        rewrite: |x| match x {
            [h, inner] if sym(h) == Some("vec") => {
                let i = list(inner)?;
                let to = match sym(i.first()?)? {
                    "map" => "mapv",
                    "filter" => "filterv",
                    _ => return None,
                };
                Some(l([Value::sym(to)].into_iter().chain(i[1..].iter().cloned()).collect()))
            }
            _ => None,
        },
        msg: "`vec(map(...))` is `mapv(...)`, and `vec(filter(...))` is `filterv(...)`: one step, no lazy sequence between",
        call: "vec",
        text: Some(|a| {
            let [inner] = a else { return None };
            let (name, args) = ys_call(inner)?;
            let to = match name {
                "map" => "mapv",
                "filter" => "filterv",
                _ => return None,
            };
            Some(format!("{to}({})", args.join(" ")))
        }),
    },
    Pattern {
        rule: "get-in",
        rewrite: |x| match x {
            [h, inner, b] if sym(h) == Some("get") => match list(inner)? {
                [h2, m, a] if sym(h2) == Some("get") => Some(l(vec![Value::sym("get-in"), m.clone(), Value::vec(vec![a.clone(), b.clone()])])),
                _ => None,
            },
            _ => None,
        },
        msg: "`get(get(m a) b)` is `get-in(m [a b])`",
        call: "get",
        text: Some(|a| {
            let [inner, b] = a else { return None };
            match ys_call(inner)? {
                ("get", args) if args.len() == 2 => Some(format!("get-in({} [{} {b}])", args[0], args[1])),
                _ => None,
            }
        }),
    },
    Pattern {
        rule: "seq-for-not-empty",
        rewrite: |x| match x {
            [h, inner] if sym(h) == Some("not") => match list(inner)? {
                [h2, v] if sym(h2) == Some("empty?") => Some(l(vec![Value::sym("seq"), v.clone()])),
                _ => None,
            },
            _ => None,
        },
        msg: "`not(empty?(x))` is `seq(x)` as a test (it gives the sequence or nil rather than true or false)",
        call: "not",
        text: None,
    },
    Pattern {
        rule: "empty-for-count-zero",
        rewrite: |x| match x {
            [h, a, b] if matches!(sym(h), Some("=" | "==")) => {
                let counted = |v: &Value| match list(v) {
                    Some([c, x]) if sym(c) == Some("count") => Some(x.clone()),
                    _ => None,
                };
                let zero = |v: &Value| matches!(v, Value::Int(0));
                let x = if zero(b) { counted(a) } else if zero(a) { counted(b) } else { None }?;
                Some(l(vec![Value::sym("empty?"), x]))
            }
            _ => None,
        },
        msg: "`count(x) == 0` is `empty?(x)`, which doesn't count a long or lazy sequence to the end",
        call: "",
        text: None,
    },
    Pattern {
        rule: "single-do",
        rewrite: |x| match x {
            [h, v] if sym(h) == Some("do") => Some(v.clone()),
            _ => None,
        },
        msg: "a `do` around one form does nothing",
        call: "do",
        text: Some(|a| match a {
            [v] => Some(v.clone()),
            _ => None,
        }),
    },
    Pattern {
        rule: "redundant-str",
        rewrite: |x| match x {
            [h, s @ Value::Str(_)] if sym(h) == Some("str") => Some(s.clone()),
            _ => None,
        },
        msg: "`str(\"text\")` is the string itself",
        call: "str",
        text: Some(|a| match a {
            [s] if s.starts_with('"') || s.starts_with('\'') => Some(s.clone()),
            _ => None,
        }),
    },
    Pattern {
        rule: "reduce-conj",
        rewrite: |x| match x {
            [h, c, acc, xs] if sym(h) == Some("reduce") && sym(c) == Some("conj") => Some(l(vec![Value::sym("into"), acc.clone(), xs.clone()])),
            _ => None,
        },
        msg: "`reduce(conj acc xs)` is `into(acc xs)`",
        call: "reduce",
        text: Some(|a| match a {
            [c, acc, xs] if c == "conj" => Some(format!("into({acc} {xs})")),
            _ => None,
        }),
    },
    Pattern {
        rule: "nested-when",
        rewrite: |x| match x {
            [h, a, inner] if sym(h) == Some("when") => match list(inner)? {
                [h2, b, rest @ ..] if sym(h2) == Some("when") && !rest.is_empty() => {
                    let mut v = vec![Value::sym("when"), l(vec![Value::sym("and"), a.clone(), b.clone()])];
                    v.extend(rest.iter().cloned());
                    Some(l(v))
                }
                _ => None,
            },
            _ => None,
        },
        msg: "a `when` whose whole body is another `when` is one `when` with `a && b`",
        call: "",
        text: None,
    },
];

fn pattern(rule: &str) -> Option<&'static Pattern> {
    PATTERNS.iter().find(|p| p.rule == rule)
}

/// The style and complexity problems in clj.
pub fn find(clj: &str) -> Vec<Trap> {
    let Ok((forms, lists)) = gay_ys::reader::read_all_with_offsets(clj) else { return Vec::new() };
    let at: HashMap<usize, usize> = lists.into_iter().collect();
    let mut out = Vec::new();
    fn walk(v: &Value, off: usize, at: &HashMap<usize, usize>, out: &mut Vec<Trap>) {
        match v {
            Value::List(l) => {
                let off = at.get(&(Rc::as_ptr(&l.items) as usize)).copied().unwrap_or(off);
                let items = l.as_slice();
                if matches!(items.first().and_then(Value::as_sym), Some("quote" | "comment")) {
                    return;
                }
                for p in PATTERNS {
                    if (p.rewrite)(items).is_some() {
                        out.push(Trap { off, rule: p.rule, msg: p.msg.to_string(), ops: None });
                    }
                }
                items.iter().for_each(|x| walk(x, off, at, out));
            }
            Value::Vec(xs) => xs.iter().for_each(|x| walk(x, off, at, out)),
            Value::Map(m) => m.iter().for_each(|(k, x)| {
                walk(k, off, at, out);
                walk(x, off, at, out);
            }),
            Value::Set(s) => s.iter().for_each(|x| walk(x, off, at, out)),
            _ => {}
        }
    }
    for f in &forms {
        walk(f, 0, &at, &mut out);
    }
    out
}

/// v with every case of the rules' rewrites rewritten, inner ones first.
fn normal(v: &Value) -> Value {
    match v {
        Value::List(l) => {
            let items: Vec<Value> = l.as_slice().iter().map(normal).collect();
            let mut v = Value::list(items);
            // A rewrite can make another case (`vec(map(...))` inside a do).
            // Only the rules with a fix: the others' rewrites don't all keep
            // the meaning (`seq(x)` is not `not(empty?(x))`).
            for _ in 0..4 {
                let Some(items) = list(&v) else { break };
                let Some(n) = PATTERNS.iter().filter(|p| p.text.is_some()).find_map(|p| (p.rewrite)(items)) else { break };
                v = normal(&n);
            }
            v
        }
        Value::Vec(xs) => Value::vec(xs.iter().map(normal).collect()),
        other => other.clone(),
    }
}

/// YS's Clojure as forms.
fn forms(ys: &str) -> Option<Vec<Value>> {
    let src: std::borrow::Cow<str> = if ys.trim_start_matches('\u{feff}').starts_with("!ys") { ys.into() } else { format!("!ys-0\n{ys}").into() };
    let clj = gay_ys_front::compile(&src).ok()?;
    gay_ys::reader::read_all_with_offsets(&clj).ok().map(|(f, _)| f)
}

/// Whether new means what old does: both compile, and they are the same
/// once each rule's rewrite is applied to both (so `vec(map(f xs))` and
/// `mapv(f xs)` are the same, and nothing else may change).
pub fn same_meaning(old: &str, new: &str) -> bool {
    forms(old).is_some_and(|a| same_as(&a.iter().map(normal).collect::<Vec<_>>(), new))
}

/// [`same_meaning`] with the old file's forms already normal.
fn same_as(old: &[Value], new: &str) -> bool {
    forms(new).is_some_and(|b| old.len() == b.len() && old.iter().zip(&b).all(|(x, y)| *x == normal(y)))
}

/// A fix: on line (1-based), the characters from col to end (1-based,
/// end exclusive) become text.
#[derive(Clone, Debug, PartialEq)]
pub struct Fix {
    pub line: u32,
    pub col: u32,
    pub end: u32,
    pub text: String,
}

/// The fix for a problem of rule found at line (1-based) of the file's
/// text: the first call the rule rewrites on that line or the few below,
/// when the result means the same ([`same_meaning`]).
pub fn fix_for(text: &str, rule: &str, line: u32) -> Option<Fix> {
    let p = pattern(rule)?;
    let rewrite = p.text?;
    let lines: Vec<&str> = text.split('\n').collect();
    // Compiled once for every candidate below.
    let mut old: Option<Option<Vec<Value>>> = None;
    for li in line..(line + 6).min(lines.len() as u32 + 1) {
        let chars: Vec<char> = lines[li as usize - 1].trim_end_matches('\r').chars().collect();
        let name: Vec<char> = p.call.chars().collect();
        for i in 0..chars.len() {
            if chars[i..].starts_with(&name)
                && chars.get(i + name.len()) == Some(&'(')
                && (i == 0 || !(chars[i - 1].is_alphanumeric() || "-_?!*<>=/.".contains(chars[i - 1])))
                && let Some((close, args)) = args_at(&chars, i + name.len())
                && let Some(new) = rewrite(&args)
            {
                let fix = Fix { line: li, col: i as u32 + 1, end: close as u32 + 2, text: new };
                let old = old.get_or_insert_with(|| forms(text).map(|f| f.iter().map(normal).collect()));
                if old.as_deref().is_some_and(|o| same_as(o, &apply(text, std::slice::from_ref(&fix)))) {
                    return Some(fix);
                }
            }
        }
    }
    None
}

/// text with fixes made (on different lines or spans that don't overlap).
pub fn apply(text: &str, fixes: &[Fix]) -> String {
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    let mut fixes = fixes.to_vec();
    // Right to left, so earlier columns stay put.
    fixes.sort_by_key(|f| (f.line, std::cmp::Reverse(f.col)));
    let mut last: Option<(u32, u32)> = None;
    for f in fixes {
        if last.is_some_and(|(l, c)| l == f.line && f.end > c) {
            continue;
        }
        let Some(line) = lines.get_mut(f.line as usize - 1) else { continue };
        let chars: Vec<char> = line.chars().collect();
        let (a, b) = ((f.col - 1) as usize, ((f.end - 1) as usize).min(chars.len()));
        if a > b {
            continue;
        }
        *line = chars[..a].iter().collect::<String>() + &f.text + &chars[b..].iter().collect::<String>();
        last = Some((f.line, f.col));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(ys: &str) -> Vec<&'static str> {
        let clj = gay_ys_front::compile(&format!("!ys-0\n{ys}\n")).unwrap();
        find(&clj).into_iter().map(|t| t.rule).collect()
    }

    fn fixed(ys: &str, rule: &str) -> Option<String> {
        let text = format!("!ys-0\n{ys}\n");
        let f = fix_for(&text, rule, 2)?;
        Some(apply(&text, &[f]).lines().nth(1).unwrap().to_string())
    }

    #[test]
    fn fixes_name_only_what_ysc_has() {
        // A rewrite to a name ysc lacks (Clojure's ffirst) breaks the game.
        for name in ["boolean", "not", "mapv", "filterv", "get-in", "seq", "empty?", "into"] {
            assert!(crate::code::is_core(name), "{name}");
        }
        assert!(!crate::code::is_core("ffirst"), "ffirst came to ysc: a rule may suggest it again");
    }

    #[test]
    fn each_rule_and_its_fix() {
        let cases = [
            ("x =: if(c true false)", "bool-if", Some("x =: boolean(c)")),
            ("x =: if(c false true)", "bool-if", Some("x =: not(c)")),
            ("x =: if(c f(x) nil)", "when-for-if-nil", Some("x =: when(c f(x))")),
            ("x =: vec(map(inc xs))", "vec-of-map", Some("x =: mapv(inc xs)")),
            ("x =: vec(filter(\\(_ > 1) xs))", "vec-of-map", Some("x =: filterv(\\(_ > 1) xs)")),
            ("x =: get(get(m :a) \"b\")", "get-in", Some("x =: get-in(m [:a \"b\"])")),
            ("x =: not(empty?(xs))", "seq-for-not-empty", None),
            ("x =: count(xs) == 0", "empty-for-count-zero", None),
            ("x =: str(\"hi there\")", "redundant-str", Some("x =: \"hi there\"")),
            ("x =: reduce(conj [] xs)", "reduce-conj", Some("x =: into([] xs)")),
            ("x =: when(a when(b c))", "nested-when", None),
        ];
        for (ys, rule, fix) in cases {
            assert_eq!(rules(ys), [rule], "{ys}");
            assert_eq!(fixed(ys, rule).as_deref(), fix, "{ys}");
        }
    }

    #[test]
    fn the_usual_spellings_pass_and_fixes_keep_meaning() {
        for ok in ["x =: mapv(inc xs)", "x =: if(c 1 nil)", "x =: if(c true nil)", "x =: get(get(m :a) :b :d)", "x =: str(\"a\" b)", "x =: reduce(conj [] xs ys)"] {
            let r = rules(ok);
            assert!(r.is_empty() || r == ["when-for-if-nil"] && ok.contains("if(c"), "{ok}: {r:?}");
        }
        assert!(same_meaning("x =: vec(map(inc xs))", "x =: mapv(inc xs)"));
        assert!(!same_meaning("x =: vec(map(inc xs))", "x =: mapv(dec xs)"));
        assert!(!same_meaning("x =: 1", "x =: ("));
        // A rule without a fix may not change the meaning either.
        assert!(!same_meaning("x =: not(empty?(xs))", "x =: seq(xs)"));
        // Two on one line: both made, right to left.
        let text = "!ys-0\nx =: vector(vec(map(f a)) vec(map(f b)))\n";
        let c = text.lines().nth(1).unwrap().rfind("vec(map(f b))").unwrap() as u32 + 1;
        let fs = [fix_for(text, "vec-of-map", 2).unwrap(), Fix { line: 2, col: c, end: c + 13, text: "mapv(f b)".into() }];
        assert_eq!(apply(text, &fs), "!ys-0\nx =: vector(mapv(f a) mapv(f b))\n");
    }
}
