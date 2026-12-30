//! Regexes in RE2 syntax, and the splits and replacements the string natives do with them.

use super::to_str;
use crate::eval::{R, call, err};
use crate::value::Value;
use std::cell::RefCell;
use std::rc::Rc;

pub(super) fn regex_of(v: &Value) -> R<Rc<Re>> {
    match v {
        Value::Regex(r) => Ok(r.clone()),
        Value::Str(s) => {
            // Games split on the same few strings every frame: compile each once.
            thread_local! {
                static CACHE: RefCell<std::collections::HashMap<Rc<str>, Rc<Re>>> = RefCell::new(Default::default());
            }
            if let Some(r) = CACHE.with(|c| c.borrow().get(&**s).cloned()) {
                return Ok(r);
            }
            let r = compile_regex(s).map(Rc::new).map_or_else(err, Ok)?;
            CACHE.with(|c| {
                let mut c = c.borrow_mut();
                if c.len() > 256 {
                    c.clear();
                }
                c.insert(s.clone(), r.clone());
            });
            Ok(r)
        }
        _ => err("expected a regex"),
    }
}

/// A compiled regex and the RE2 text it was written as, which is what
/// printing and hashing show (the text `regex` compiles is translated).
pub struct Re {
    re: regex::Regex,
    src: Box<str>,
}

impl Re {
    /// The pattern as the program wrote it.
    pub fn source(&self) -> &str {
        &self.src
    }
}

impl std::ops::Deref for Re {
    type Target = regex::Regex;
    fn deref(&self) -> &regex::Regex {
        &self.re
    }
}

/// A regex in RE2 syntax (Go's, which Glojure uses), compiled by Rust's
/// `regex`. Where the two read the same text differently, the text is
/// translated so it matches what it matches on libys:
/// - `\Q...\E` quoting (`regex` lacks it) is escaped;
/// - `\d \w \s` and their negations are ASCII-only in Go but Unicode in
///   `regex`, and `\s` has no `\v`: they become explicit ASCII classes;
///   `\b \B` become `regex`'s ASCII word boundaries;
/// - in a class, `[` (not `[:alpha:]`), `&` and `~` are plain characters in
///   Go but nesting and set operators in `regex`: they are escaped;
/// - `\p{..}` takes Go's names only (see `unicode_class`).
pub fn compile_regex(src: &str) -> Result<Re, String> {
    let pat = go_to_rust_regex(src).map_err(|e| format!("bad regex {src:?}: {e}"))?;
    regex::Regex::new(&pat)
        .map(|re| Re { re, src: src.into() })
        .map_err(|e| format!("bad regex {src:?}: {e}"))
}

fn go_to_rust_regex(src: &str) -> Result<String, String> {
    let cs: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len() + 8);
    let mut i = 0;
    let mut in_class = false;
    // Right after `[` or `[^`, where `]` is a plain character.
    let mut class_start = false;
    while i < cs.len() {
        let c = cs[i];
        if c == '\\' && i + 1 < cs.len() {
            let d = cs[i + 1];
            i += 2;
            class_start = false;
            match d {
                'Q' => {
                    let rest: String = cs[i..].iter().collect();
                    let end = rest.find("\\E").unwrap_or(rest.len());
                    out.push_str(&regex::escape(&rest[..end]));
                    i += rest[..end].chars().count() + if end < rest.len() { 2 } else { 0 };
                }
                'd' | 'D' | 'w' | 'W' | 's' | 'S' => {
                    let set = match d.to_ascii_lowercase() {
                        'd' => "0-9",
                        'w' => "0-9A-Za-z_",
                        _ => "\\t\\n\\f\\r\\x20",
                    };
                    match (d.is_ascii_uppercase(), in_class) {
                        (false, true) => out.push_str(set),
                        (false, false) => out.push_str(&format!("[{set}]")),
                        (true, _) => out.push_str(&format!("[^{set}]")),
                    }
                }
                'b' | 'B' if !in_class => {
                    out.push_str(if d == 'b' { "(?-u:\\b)" } else { "(?-u:\\B)" });
                }
                'p' | 'P' => {
                    // `\pL` or `\p{Name}`, with `^` after `{` negating it as `\P` does.
                    let (name, len) = match cs.get(i) {
                        Some('{') => match cs[i..].iter().position(|&c| c == '}') {
                            Some(end) => (cs[i + 1..i + end].iter().collect::<String>(), end + 1),
                            None => return Err(format!("unclosed \\{d}{{")),
                        },
                        Some(&c) => (c.to_string(), 1),
                        None => return Err(format!("\\{d} without a class name")),
                    };
                    i += len;
                    let (neg, name) = match name.strip_prefix('^') {
                        Some(n) => (d == 'p', n),
                        None => (d == 'P', name.as_str()),
                    };
                    out.push_str(&unicode_class(name, neg, in_class)?);
                }
                _ => {
                    out.push('\\');
                    out.push(d);
                }
            }
            continue;
        }
        i += 1;
        if !in_class {
            out.push(c);
            if c == '[' {
                in_class = true;
                class_start = true;
                if cs.get(i) == Some(&'^') {
                    out.push('^');
                    i += 1;
                }
            }
            continue;
        }
        match c {
            ']' if !class_start => {
                in_class = false;
                out.push(']');
            }
            '[' if cs.get(i) == Some(&':') => {
                // A POSIX class such as [:alpha:], which `regex` reads the same.
                out.push('[');
                while i < cs.len() {
                    out.push(cs[i]);
                    i += 1;
                    if cs[i - 1] == ']' {
                        break;
                    }
                }
            }
            '[' | '&' | '~' => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
        class_start = false;
    }
    Ok(out)
}

/// `\p{name}` (`\P{name}` when `neg`) as `regex` reads it. Go knows only
/// `Any`, the general categories and the scripts, by their exact names
/// (`\p{greek}` and `\p{Grek}` are errors there), and its `\p{Greek}` is
/// the Script property, not `regex`'s Script_Extensions guess for a bare
/// name: so the name is checked and the property spelled out.
fn unicode_class(name: &str, neg: bool, in_class: bool) -> Result<String, String> {
    use crate::unicode_names::{GENERAL_CATEGORIES, SCRIPTS};
    let p = if neg { 'P' } else { 'p' };
    // regex has no surrogates (no &str holds one): Go's \p{Cs} matches
    // nothing in a string, and its C is Cc, Cf and Co, without the
    // unassigned code points regex's \p{C} has (Cn, which Go doesn't name).
    let set = match name {
        "C" => Some("\\p{Cc}\\p{Cf}\\p{Co}"),
        "Cs" => Some(""),
        _ => None,
    };
    if let Some(set) = set {
        return Ok(match (neg, set) {
            (false, "") => "[^\\x00-\\x{10FFFF}]".to_string(),
            (true, "") => "[\\x00-\\x{10FFFF}]".to_string(),
            (false, set) if in_class => set.to_string(),
            (false, set) => format!("[{set}]"),
            (true, set) => format!("[^{set}]"),
        });
    }
    if name == "Any" || GENERAL_CATEGORIES.contains(&name) {
        return Ok(format!("\\{p}{{{name}}}"));
    }
    if SCRIPTS.contains(&name) {
        return Ok(format!("\\{p}{{sc={name}}}"));
    }
    let loose = |s: &str| s.replace(['_', ' ', '-'], "").to_ascii_lowercase();
    let like = std::iter::once(&"Any")
        .chain(GENERAL_CATEGORIES)
        .chain(SCRIPTS)
        .find(|n| loose(n) == loose(name));
    Err(match like {
        Some(n) => format!(
            "unknown Unicode class \\{p}{{{name}}}: names are case-sensitive, did you mean \\{p}{{{n}}}?"
        ),
        None => format!(
            "unknown Unicode class \\{p}{{{name}}}: use a general category (L, Lu, N, ...) or a script (Greek, Han, ...)"
        ),
    })
}

/// Java's Pattern.split, as Clojure's clojure.string/split uses it: n > 0
/// gives at most n parts, n < 0 gives all parts, and n == 0 gives all parts
/// without the trailing empty strings. Built on Go's regexp.Split (an empty
/// match right after a match is skipped).
pub(super) fn go_split(re: &regex::Regex, s: &str, n: i64) -> Vec<Value> {
    let mut out = go_split_all(re, s, if n == 0 { -1 } else { n });
    if n == 0 {
        drop_trailing_empty(&mut out, s);
    }
    out
}

/// Drop the trailing empty strings of a split of `s`. A split of "" stays
/// [""], as in Java.
pub(super) fn drop_trailing_empty(v: &mut Vec<Value>, s: &str) {
    if s.is_empty() {
        return;
    }
    while matches!(v.last(), Some(Value::Str(x)) if x.is_empty()) {
        v.pop();
    }
}

pub(super) fn go_split_all(re: &regex::Regex, s: &str, n: i64) -> Vec<Value> {
    if !re.as_str().is_empty() && s.is_empty() {
        return vec![Value::str("")];
    }
    let mut out = Vec::new();
    let (mut beg, mut end) = (0usize, 0usize);
    let mut prev_end: Option<usize> = None;
    for m in re.find_iter(s) {
        if m.start() == m.end() && prev_end == Some(m.start()) {
            continue;
        }
        prev_end = Some(m.end());
        if n > 0 && out.len() as i64 == n - 1 {
            break;
        }
        end = m.start();
        if m.end() != 0 {
            out.push(Value::str(&s[beg..end]));
        }
        beg = m.end();
    }
    if end != s.len() {
        out.push(Value::str(&s[beg..]));
    }
    out
}

/// Split on \n or \r\n, keeping the trailing empty lines.
pub(super) fn split_lines(s: &str) -> Vec<Value> {
    thread_local! {
        static NL: Rc<regex::Regex> = Rc::new(regex::Regex::new("\r?\n").unwrap());
    }
    NL.with(|re| go_split(re, s, -1))
}

/// clojure.string/replace (limit usize::MAX) and replace-first (limit 1):
/// match a string or a regex; replace with a string (`$1` for a regex's
/// groups) or a function of the match (#464), as Clojure's do.
pub(super) fn string_replace(a: &[Value], limit: usize) -> R<Value> {
    let s = to_str(&a[0]);
    let f = matches!(&a[2], Value::Fn(_)).then(|| a[2].clone());
    match &a[1] {
        Value::Regex(re) => {
            if let Some(f) = f {
                let mut out = String::with_capacity(s.len());
                let mut last = 0;
                for c in re.captures_iter(&s).take(limit) {
                    let m = c.get(0).unwrap();
                    out.push_str(&s[last..m.start()]);
                    out.push_str(&to_str(&call(&f, &[re_groups(&c)])?));
                    last = m.end();
                }
                out.push_str(&s[last..]);
                Ok(Value::str(&out))
            } else {
                let rep = to_str(&a[2]);
                // Counting the matches is a second search, so only when the answer may be long.
                if s.len().saturating_mul(rep.len()) > 1 << 20 {
                    let more = re.find_iter(&s).take(limit).count().saturating_mul(rep.len());
                    crate::eval::reserve(more, 1)?;
                }
                Ok(Value::str(&re.replacen(&s, limit, rep.as_str())))
            }
        }
        x => {
            let pat = to_str(x);
            let rep = match f {
                Some(f) => to_str(&call(&f, &[Value::str(&pat)])?),
                None => to_str(&a[2]),
            };
            if rep.len() > pat.len() {
                let more = s.matches(pat.as_str()).take(limit).count().saturating_mul(rep.len());
                crate::eval::reserve(more.saturating_add(s.len()), 1)?;
            }
            Ok(Value::str(&s.replacen(pat.as_str(), &rep, limit)))
        }
    }
}

pub(super) fn re_groups(c: &regex::Captures) -> Value {
    if c.len() == 1 {
        Value::str(c.get(0).unwrap().as_str())
    } else {
        Value::vec(
            c.iter()
                .map(|m| m.map(|m| Value::str(m.as_str())).unwrap_or(Value::Nil))
                .collect(),
        )
    }
}
