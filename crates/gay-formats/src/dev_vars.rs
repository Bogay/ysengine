//! A `.dev.vars` file: the values of an app's `env:` and `secrets:` names
//! while it is developed (`gay-server dev`), in the dotenv form wrangler
//! reads for a Worker. Outside input, so it is read here, through
//! [`crate::load::load`].
//!
//! ```text
//! # a comment
//! MODE=demo                      # to the end of the line, trimmed
//! API_KEY='as it is, # and all'  # also in `back quotes`
//! PEM="two\nlines"               # \n \r \t \" \\ are read; may run over lines
//! export TOKEN=abc
//! ```

use crate::load::{Fuzzable, InputKind, LoadError};

/// The file's names and values, in its order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DevVars(pub Vec<(String, String)>);

/// The most a file may hold.
pub const MAX_DEV_VARS_BYTES: usize = 1024 * 1024;

/// A name a file may set: a letter or `_`, then letters, digits and `_`.
pub fn dev_var_name_ok(n: &str) -> bool {
    n.bytes().next().is_some_and(|b| b.is_ascii_alphabetic() || b == b'_') && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

impl DevVars {
    /// The file that reads back as these names and values.
    pub fn write(&self) -> String {
        let mut out = String::new();
        for (n, v) in &self.0 {
            out.push_str(n);
            out.push_str("=\"");
            for c in v.chars() {
                match c {
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    '"' => out.push_str("\\\""),
                    '\\' => out.push_str("\\\\"),
                    c => out.push(c),
                }
            }
            out.push_str("\"\n");
        }
        out
    }
}

impl Fuzzable for DevVars {
    const KINDS: &'static [InputKind] = &[InputKind::DevVars];
    type Input<'a> = &'a str;
    fn parse(text: &str) -> Result<DevVars, LoadError> {
        if text.len() > MAX_DEV_VARS_BYTES {
            return Err(LoadError(format!("{} bytes, more than the {MAX_DEV_VARS_BYTES} a .dev.vars may be", text.len())));
        }
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut out: Vec<(String, String)> = Vec::new();
        let mut rest = text;
        let line_of = |rest: &str| text.strip_suffix(rest).unwrap_or(text).matches('\n').count() + 1;
        loop {
            rest = rest.trim_start();
            if rest.is_empty() {
                break;
            }
            let line = line_of(rest);
            let bad = |why: &str| LoadError(format!("line {line}: {why}"));
            if rest.starts_with('#') {
                rest = rest.split_once('\n').map_or("", |(_, r)| r);
                continue;
            }
            if let Some(r) = rest.strip_prefix("export").filter(|r| r.starts_with([' ', '\t'])) {
                rest = r.trim_start_matches([' ', '\t']);
            }
            let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(rest.len());
            let (name, after) = rest.split_at(end);
            if !dev_var_name_ok(name) {
                return Err(bad("wants NAME=value"));
            }
            let Some(after) = after.trim_start_matches([' ', '\t']).strip_prefix('=') else { return Err(bad(&format!("wants {name}=value"))) };
            let after = after.trim_start_matches([' ', '\t']);
            let mut inner = after.chars();
            let first = inner.next();
            let inner = inner.as_str();
            let (value, after) = match first {
                Some(q @ ('\'' | '`')) => {
                    let Some((v, r)) = inner.split_once(q) else { return Err(bad(&format!("{name}: the quote {q} never closes"))) };
                    (v.to_string(), Some(r))
                }
                Some('"') => {
                    let (mut v, mut chars, mut closed) = (String::new(), inner.chars(), None);
                    while let Some(c) = chars.next() {
                        match c {
                            '"' => {
                                closed = Some(chars.as_str());
                                break;
                            }
                            '\\' => match chars.next() {
                                Some('n') => v.push('\n'),
                                Some('r') => v.push('\r'),
                                Some('t') => v.push('\t'),
                                Some(c @ ('"' | '\\')) => v.push(c),
                                // Any other is kept with its backslash, as dotenv keeps it.
                                Some(c) => {
                                    v.push('\\');
                                    v.push(c);
                                }
                                None => v.push('\\'),
                            },
                            c => v.push(c),
                        }
                    }
                    let Some(r) = closed else { return Err(bad(&format!("{name}: the quote \" never closes"))) };
                    (v, Some(r))
                }
                _ => {
                    let (l, r) = after.split_once('\n').map_or((after, ""), |(l, r)| (l, r));
                    // A comment starts at a # after a space. wrangler starts one at
                    // any #, so a value with one inside would differ there.
                    let (value, note) = l.split_at(l.find('#').unwrap_or(l.len()));
                    if !note.is_empty() && !value.is_empty() && !value.ends_with([' ', '\t']) {
                        return Err(bad(&format!("{name}: a value with a # in it wants quotes")));
                    }
                    rest = r;
                    (value.trim().to_string(), None)
                }
            };
            // After a closing quote: nothing but a comment.
            if let Some(after) = after {
                let (l, r) = after.split_once('\n').map_or((after, ""), |(l, r)| (l, r));
                let l = l.trim();
                if !(l.is_empty() || l.starts_with('#')) {
                    return Err(bad(&format!("{name}: text after the closing quote")));
                }
                rest = r;
            }
            if out.iter().any(|(n, _)| n == name) {
                return Err(bad(&format!("{name} is set twice")));
            }
            out.push((name.to_string(), value));
        }
        Ok(DevVars(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::load;

    #[test]
    fn reads_a_dotenv_file() {
        let text = "\u{feff}# keys\nMODE=demo   # the mode\n\nexport TOKEN = a b c \nKEY='it''s'\n";
        assert_eq!(load::<DevVars>(text).unwrap_err().0, "line 5: KEY: text after the closing quote");
        let text = "# keys\r\nMODE=demo   # the mode\r\n\nexport TOKEN = a b c \nKEY='as it is, # \\n and all' # yes\nPEM=\"a\\nb \\\"c\\\" \\\\ \\x\nd\"\nTICK=`one\ntwo`\nEMPTY=\nLAST=end";
        let DevVars(v) = load(text).unwrap();
        let want = [("MODE", "demo"), ("TOKEN", "a b c"), ("KEY", "as it is, # \\n and all"), ("PEM", "a\nb \"c\" \\ \\x\nd"), ("TICK", "one\ntwo"), ("EMPTY", ""), ("LAST", "end")];
        assert_eq!(v, want.map(|(n, v)| (n.to_string(), v.to_string())));
        assert_eq!(load::<DevVars>(&DevVars(v.clone()).write()).unwrap().0, v);
        assert_eq!(load::<DevVars>("").unwrap(), DevVars::default());
    }

    #[test]
    fn says_which_line_is_wrong() {
        for (text, why) in [
            ("A=1\nnot a line\n", "line 2: wants not=value"),
            ("A=1\n=x", "line 2: wants NAME=value"),
            ("1A=x", "line 1: wants NAME=value"),
            ("A-B=x", "line 1: wants A=value"),
            ("\n\nA=\"open\nB=2", "line 3: A: the quote \" never closes"),
            ("A='open", "line 1: A: the quote ' never closes"),
            ("A=1\nB=a#b", "line 2: B: a value with a # in it wants quotes"),
            ("A=1\nB=2\nA=3", "line 3: A is set twice"),
        ] {
            assert_eq!(load::<DevVars>(text).unwrap_err().0, why, "{text:?}");
        }
        let big = format!("A={}", "x".repeat(MAX_DEV_VARS_BYTES));
        assert!(load::<DevVars>(&big).unwrap_err().0.ends_with("a .dev.vars may be"));
    }
}
