//! Natives: text and regexes (clojure.core, clojure.string and ys.std).

use super::*;
use std::borrow::Cow;

/// `(join sep xs)` or `(join xs)`.
fn join(a: &[Value]) -> R<Value> {
    let (sep, xs) = if a.len() == 2 { (to_str(&a[0]), &a[1]) } else { (String::new(), &a[0]) };
    let xs = seq_vec(xs)?;
    let parts: Vec<Cow<str>> = xs
        .iter()
        .map(|x| match x {
            Value::Str(s) => Cow::Borrowed(&**s),
            x => Cow::Owned(to_str(x)),
        })
        .collect();
    // One long text many times over is too much memory before the next look at the limit.
    let long = parts.iter().map(|p| p.len() + sep.len()).sum();
    crate::eval::reserve(long, 1)?;
    Ok(Value::str(&parts.join(&sep)))
}

pub(super) fn install() {
    native!("str", |a| {
        let long: usize = a.iter().map(|x| if let Value::Str(s) = x { s.len() } else { 0 }).sum();
        if long > 1 << 20 {
            crate::eval::reserve(long, 1)?;
        }
        let mut s = String::new();
        for x in a {
            print(x, false, &mut s);
        }
        Ok(Value::str(&s))
    });
    native!("pr-str", |a| {
        let parts: Vec<String> = a.iter().map(pr_str).collect();
        Ok(Value::str(&parts.join(" ")))
    });
    native!("format", |a| match &a[0] {
        Value::Str(f) => format_str(f, &a[1..]),
        _ => err("format takes a string"),
    });
    native!("subs", |a| crate::chars::subs(a));
    native!("name", |a| Ok(match &a[0] {
        Value::Str(s) | Value::Kw(s) | Value::Sym(s) =>
            Value::Str(Rc::from(s.rsplit('/').next().unwrap_or(s))),
        x => Value::str(&to_str(x)),
    }));
    native!("keyword", |a| Ok(match &a[0] {
        Value::Str(s) | Value::Sym(s) => Value::Kw(s.clone()),
        Value::Kw(_) => a[0].clone(),
        _ => Value::Nil,
    }));
    native!("symbol", |a| Ok(match &a[0] {
        Value::Str(s) | Value::Kw(s) => Value::Sym(s.clone()),
        Value::Sym(_) => a[0].clone(),
        x => Value::sym(&to_str(x)),
    }));
    native!("clojure.string/join", |a| join(a));
    native!("join", |a| join(a));
    native!("clojure.string/split", |a| {
        let Value::Str(s) = &a[0] else {
            return err("split takes a string");
        };
        let re = regex_of(&a[1])?;
        let n = if a.len() > 2 { int(&a[2])? } else { 0 };
        Ok(Value::vec(go_split(&re, s, n)))
    });
    // ys.std/split: (split s) is the characters; the pattern may be a string
    // (read as a regex, as upstream does) and may come first.
    native!("split", |a| {
        let (sv, rv) = if matches!(a.first(), Some(Value::Regex(_))) {
            (arg(a, 1), arg(a, 0))
        } else {
            (arg(a, 0), arg(a, 1))
        };
        let st = to_str(&sv);
        if a.len() == 1 {
            return Ok(Value::vec(
                st.chars().map(|c| Value::str(&c.to_string())).collect(),
            ));
        }
        let re = regex_of(&rv)?;
        Ok(Value::vec(go_split(&re, &st, 0)))
    });
    // Clojure's split-lines: like split, the trailing empty lines are dropped.
    native!("clojure.string/split-lines", |a| {
        let Value::Str(s) = &a[0] else {
            return err("split-lines takes a string");
        };
        let mut v = split_lines(s);
        drop_trailing_empty(&mut v, s);
        Ok(Value::vec(v))
    });
    // ys.std/lines: split-lines without a trailing empty line.
    native!("lines", |a| {
        let Value::Str(s) = &a[0] else {
            return err("lines takes a string");
        };
        let mut v = split_lines(s);
        if matches!(v.last(), Some(Value::Str(x)) if x.is_empty()) {
            v.pop();
        }
        Ok(Value::vec(v))
    });
    native!("words", |a| {
        // Go's \s+: ASCII white space only.
        thread_local! {
            static WS: Rc<regex::Regex> = Rc::new(regex::Regex::new("[\\t\\n\\f\\r ]+").unwrap());
        }
        let Value::Str(s) = &a[0] else {
            return err("words takes a string");
        };
        Ok(Value::vec(WS.with(|re| go_split(re, s, -1))))
    });
    native!("clojure.string/trim", |a| Ok(Value::str(
        to_str(&a[0]).trim()
    )));
    native!("trim", |a| Ok(Value::str(to_str(&a[0]).trim())));
    native!("clojure.string/triml", |a| Ok(Value::str(
        to_str(&a[0]).trim_start()
    )));
    native!("clojure.string/trimr", |a| Ok(Value::str(
        to_str(&a[0]).trim_end()
    )));
    native!("clojure.string/lower-case", |a| Ok(Value::str(
        &to_str(&a[0]).to_lowercase()
    )));
    native!("clojure.string/upper-case", |a| Ok(Value::str(
        &to_str(&a[0]).to_uppercase()
    )));
    native!("clojure.string/capitalize", |a| {
        let s = to_str(&a[0]);
        let mut c = s.chars();
        Ok(Value::str(&match c.next() {
            Some(f) => f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase(),
            None => String::new(),
        }))
    });
    native!("clojure.string/starts-with?", |a| Ok(Value::Bool(
        to_str(&a[0]).starts_with(&to_str(&a[1]))
    )));
    native!("clojure.string/ends-with?", |a| Ok(Value::Bool(
        to_str(&a[0]).ends_with(&to_str(&a[1]))
    )));
    native!("clojure.string/includes?", |a| Ok(Value::Bool(
        to_str(&a[0]).contains(&to_str(&a[1]))
    )));
    native!("clojure.string/blank?", |a| Ok(Value::Bool(
        to_str(&a[0]).trim().is_empty()
    )));
    // Indexes count characters (Glojure counts bytes here but characters
    // in count and nth; the two agree on ASCII).
    native!("clojure.string/index-of", |a| {
        let (s, x) = (to_str(&a[0]), to_str(&a[1]));
        let from = if a.len() > 2 {
            int(&a[2])?.max(0) as usize
        } else {
            0
        };
        let Some(start) = crate::chars::char_byte(&s, from) else {
            return Ok(Value::Nil);
        };
        Ok(s[start..]
            .find(&x)
            .map(|i| Value::Int((from + s[start..start + i].chars().count()) as i64))
            .unwrap_or(Value::Nil))
    });
    // With `from`, the last match that starts at or before character `from`.
    native!("clojure.string/last-index-of", |a| {
        let (s, x) = (to_str(&a[0]), to_str(&a[1]));
        let from = if a.len() > 2 { Some(int(&a[2])?) } else { None };
        let end = match from {
            Some(f) if f < 0 => return Ok(Value::Nil),
            Some(f) => s.char_indices().nth(f as usize + x.chars().count()).map_or(s.len(), |(b, _)| b),
            None => s.len(),
        };
        Ok(s[..end].rfind(&*x).map(|i| Value::Int(s[..i].chars().count() as i64)).unwrap_or(Value::Nil))
    });
    native!("char", |a| match &a[0] {
        Value::Str(c) if c.chars().count() == 1 => Ok(a[0].clone()),
        x => {
            let n = int(x)?;
            match u32::try_from(n).ok().and_then(char::from_u32) {
                Some(c) => Ok(Value::str(&c.to_string())),
                None => err(format!("not a character code: {n}")),
            }
        }
    });
    native!("clojure.string/replace", |a| string_replace(a, usize::MAX));
    native!("clojure.string/replace-first", |a| string_replace(a, 1));
    native!("re-pattern", |a| Ok(Value::Regex(regex_of(&a[0])?)));
    native!("re-find", |a| {
        let re = regex_of(&a[0])?;
        let s = to_str(&a[1]);
        Ok(re.captures(&s).map(|c| re_groups(&c)).unwrap_or(Value::Nil))
    });
    native!("re-matches", |a| {
        let re = regex_of(&a[0])?;
        let s = to_str(&a[1]);
        let full = regex_of(&Value::str(&format!("^(?:{})$", re.source())))?;
        Ok(full
            .captures(&s)
            .map(|c| re_groups(&c))
            .unwrap_or(Value::Nil))
    });
    native!("re-seq", |a| {
        let re = regex_of(&a[0])?;
        let s = to_str(&a[1]);
        let v: Vec<Value> = re.captures_iter(&s).map(|c| re_groups(&c)).collect();
        Ok(if v.is_empty() {
            Value::Nil
        } else {
            Value::list(v)
        })
    });
}
