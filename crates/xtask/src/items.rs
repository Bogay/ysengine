//! The functions and types of a source file and the comment in front of each, for the comment
//! checks. It reads lines and their indentation, not the language's grammar: enough for code laid
//! out as this repo's is, and the same few rules do for Rust, WGSL, JavaScript, Python and YS.

/// A function or type; lines count from 0.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// Its keyword and name (`fn run`).
    pub name: String,
    /// Where the comment in front starts, attributes between them aside; `start` without one.
    pub comment: usize,
    /// How many of the lines from `comment` to `start` are comment.
    pub comment_lines: usize,
    /// The line that names it, and its last line.
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Lang {
    Rust,
    Js,
    Python,
    Ys,
}

fn lang(path: &str) -> Option<Lang> {
    Some(match path.rsplit('.').next()? {
        "rs" | "wgsl" => Lang::Rust,
        "js" | "mjs" => Lang::Js,
        "py" => Lang::Python,
        "ys" => Lang::Ys,
        _ => return None,
    })
}

/// Is `line` nothing but a comment? A `//!` is about the file, and `#!` or `#[` is no comment.
pub fn is_comment(path: &str, line: &str) -> bool {
    let l = line.trim_start();
    match lang(path) {
        Some(Lang::Python | Lang::Ys) => l.starts_with('#') && !l.starts_with("#!"),
        Some(_) => (l.starts_with("//") && !l.starts_with("//!")) || l.starts_with("/*") || l.starts_with("* ") || l == "*" || l.starts_with("*/"),
        None => false,
    }
}

pub fn items(path: &str, text: &str) -> Vec<Item> {
    let Some(lang) = lang(path) else { return Vec::new() };
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    for (start, line) in lines.iter().enumerate() {
        let name = if is_comment(path, line) { None } else { name(lang, line.trim_start()) };
        let Some(name) = name else { continue };
        let (comment, comment_lines) = comment_above(path, &lines, start);
        out.push(Item { name, comment, comment_lines, start, end: end(lang, &lines, start) });
    }
    out
}

/// The keyword and name of what `line` starts, when it starts a function or type.
fn name(lang: Lang, line: &str) -> Option<String> {
    let ident = |s: &str| -> String { s.trim_start().chars().take_while(|c| c.is_alphanumeric() || "_$-?!*#/".contains(*c)).collect() };
    let named = |word: &str, rest: &str| Some(format!("{word} {}", ident(rest))).filter(|n| !n.ends_with(' '));
    match lang {
        Lang::Rust => {
            let mut rest = line;
            loop {
                let (word, after) = rest.split_once(' ')?;
                match word {
                    "fn" | "struct" | "enum" | "union" | "trait" | "type" => {
                        let n: String = after.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                        return (!n.is_empty()).then(|| format!("{word} {n}"));
                    }
                    "pub" | "const" | "async" | "unsafe" | "extern" | "default" => {}
                    w if w.starts_with("pub(") => {
                        rest = rest.split_once(") ")?.1;
                        continue;
                    }
                    w if w.starts_with('"') => {} // extern "C"
                    _ => return None,
                }
                rest = after;
            }
        }
        Lang::Js => {
            let mut rest = line;
            for word in ["export ", "default ", "static ", "async "] {
                rest = rest.strip_prefix(word).unwrap_or(rest);
            }
            for word in ["function", "class"] {
                if let Some(r) = rest.strip_prefix(word).filter(|r| r.starts_with([' ', '*'])) {
                    return named(word, r.trim_start_matches('*'));
                }
            }
            if !line.ends_with('{') {
                return None;
            }
            if let Some(r) = rest.strip_prefix("const ").or_else(|| rest.strip_prefix("let ")) {
                return if line.contains("=>") || line.contains("function") { named("const", r) } else { None };
            }
            // A method: `name(args) {`.
            let n = ident(rest);
            let word = ["if", "for", "while", "switch", "catch", "with", "function"].contains(&n.as_str());
            (!n.is_empty() && !word && rest[n.len()..].starts_with('(') && rest.ends_with(") {")).then(|| format!("method {n}"))
        }
        Lang::Python => {
            let rest = line.strip_prefix("async ").unwrap_or(line);
            ["def", "class"].iter().find_map(|w| named(w, rest.strip_prefix(w)?.strip_prefix(' ')?))
        }
        Lang::Ys => {
            let (word, rest) = line.split_once(' ')?;
            (word.starts_with("def") && word.chars().all(|c| c.is_ascii_lowercase() || c == '-')).then(|| named(word, rest))?
        }
    }
}

/// The first line of the comment right above `start` and its number of lines: past the
/// attributes, up to a blank line or code.
fn comment_above(path: &str, lines: &[&str], start: usize) -> (usize, usize) {
    let (mut first, mut n, mut at) = (start, 0, start);
    while at > 0 {
        at -= 1;
        let l = lines[at].trim();
        if is_comment(path, l) {
            (first, n) = (at, n + 1);
        } else if l.starts_with("#[") || l.starts_with('@') {
        } else if l.ends_with(")]") {
            // An attribute over several lines: go on from where it opens.
            match (at.saturating_sub(12)..at).rev().find(|&i| lines[i].trim_start().starts_with("#[")) {
                Some(open) => at = open,
                None => break,
            }
        } else {
            break;
        }
    }
    (first, n)
}

fn end(lang: Lang, lines: &[&str], start: usize) -> usize {
    let indent = |l: &str| l.len() - l.trim_start().len();
    let own = indent(lines[start]);
    let braces = !matches!(lang, Lang::Python | Lang::Ys);
    let first = lines[start].trim_end();
    if braces && first.matches('{').count() == first.matches('}').count() && first.ends_with([';', '}']) {
        return start;
    }
    let mut last = start;
    for (i, l) in lines.iter().enumerate().skip(start + 1) {
        if l.trim().is_empty() {
            continue;
        }
        let t = l.trim();
        if indent(l) < own {
            break;
        }
        if indent(l) == own {
            if braces && (t.starts_with('}') || t.ends_with(';')) {
                return i;
            }
            // `) -> T {`, `where` and `{` go on with the signature.
            if !braces && !t.starts_with(')') {
                break;
            }
        }
        last = i;
    }
    last
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(path: &str, text: &str) -> Vec<(String, usize, usize, usize)> {
        items(path, text).into_iter().map(|i| (i.name, i.comment_lines, i.start + 1, i.end + 1)).collect()
    }

    #[test]
    fn rust_items_with_their_comments() {
        let text = "\
//! The file.

/// One.
/// Two.
#[derive(Debug)]
#[cfg(any(
    a,
))]
pub(super) struct A {
    /// A field.
    x: u8,
}

// Apart.

pub struct B(u8);
impl A {
    // Three.
    pub async fn go<T>(
        &self,
    ) -> T
    where
        T: Copy,
    {
        let fn_name = 1;
    }
    unsafe extern \"C\" fn raw() {}
}
type C = u8;
";
        assert_eq!(
            found("a.rs", text),
            [("struct A".into(), 2, 9, 12), ("struct B".into(), 0, 16, 16), ("fn go".into(), 1, 19, 26), ("fn raw".into(), 0, 27, 27), ("type C".into(), 0, 29, 29)]
        );
    }

    #[test]
    fn items_of_the_other_languages() {
        let js = "/**\n * One.\n */\nexport function a(x) {\n  if (x) {\n  }\n}\nclass B {\n  // Two.\n  go(x) {\n  }\n}\nconst c = (x) => {\n};\n";
        assert_eq!(found("a.js", js), [("function a".into(), 3, 4, 7), ("class B".into(), 0, 8, 12), ("method go".into(), 1, 10, 11), ("const c".into(), 0, 13, 14)]);
        let ys = "# One.\ndefn a-b?(x):\n  x\n\n  inc: x\n\ndefn- c/d():\n  1\nd =: 2\n";
        assert_eq!(found("a.ys", ys), [("defn a-b?".into(), 1, 2, 5), ("defn- c/d".into(), 0, 7, 8)]);
        let py = "# One.\n@cached\ndef a(\n    x,\n):\n    return x\n\nb = 1\n";
        assert_eq!(found("a.py", py), [("def a".into(), 1, 3, 6)]);
    }
}
