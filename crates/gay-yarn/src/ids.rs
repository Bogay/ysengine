//! Line ids and string tables by hand (#395): `tag` adds a `#line:<id>` tag
//! to every line and option that has none, and `strings` writes the
//! `dialogue:` section of a language's string table from the ids. Both are
//! functions over the files' text (`(name, text)`, as `compile` takes
//! them); `gay yarn tag` and `gay yarn strings` do the reading and writing.
//!
//! Lines are found by the real parser, so a line inside `<<if>>`, under an
//! option or in a line group counts like any other. Ids must be unique
//! across the whole game (`compile` reports a repeat), which `tag` keeps by
//! never reusing an id any file has.

use std::collections::{HashMap, HashSet};

use crate::compile::walk;
use crate::parse::{self, Stmt, Text};
use crate::{Error, file_label};

/// A file with its new text.
#[derive(Debug, Clone, PartialEq)]
pub struct Tagged {
    pub name: String,
    pub text: String,
    /// How many ids were added.
    pub added: usize,
    /// Source lines (1-based) left untagged because their text ends in a lone `\`.
    pub skipped: Vec<usize>,
}

/// The lines and options of a file as the parser sees them: `(line number
/// (1-based), the Text)`, in source order.
fn texts(name: &str, text: &str) -> Result<Vec<Text>, Error> {
    let f = parse::file(name, text).map_err(|e| e.in_file(name))?;
    let mut out: Vec<Text> = Vec::new();
    for n in &f.nodes {
        walk(&n.body, &mut |s| match s {
            Stmt::Line(t) => out.push(t.clone()),
            Stmt::Options(items) | Stmt::Group(items) => out.extend(items.iter().map(|(t, _)| t.clone())),
            _ => {}
        });
    }
    out.sort_by_key(|t| t.line);
    Ok(out)
}

fn parse_all(files: &[(String, String)]) -> Result<Vec<Vec<Text>>, Vec<Error>> {
    let mut all = Vec::new();
    let mut errors = Vec::new();
    for (name, text) in files {
        match texts(name, text) {
            Ok(t) => all.push(t),
            Err(e) => errors.push(e),
        }
    }
    if errors.is_empty() { Ok(all) } else { Err(errors) }
}

/// A file name as the start of an id: letters, digits and `_`.
fn stem(name: &str) -> String {
    name.chars().map(|c| if c.is_alphanumeric() || c == '_' { c } else { '_' }).collect()
}

/// Does a line need an id? A `#shadow:` line takes its source's.
fn untagged(t: &Text) -> bool {
    t.tag("line:").is_none() && t.tag("shadow:").is_none()
}

/// How many lines and options in a file have no id.
pub fn missing(name: &str, text: &str) -> Result<usize, Error> {
    Ok(texts(name, text)?.iter().filter(|t| untagged(t)).count())
}

/// Add ` #line:<id>` to every line and option with no `#line:` or `#shadow:`
/// tag, in every file. The ids are `<file>_<n>`, where `n` starts one past the
/// highest `<file>_<n>` already in use in any file (1 if none), so a number
/// freed by deleting a line in the middle is never reused, and the same files
/// always get the same ids. The text is kept byte for byte but for the added
/// tags (the tag goes before a trailing `//` comment); files with nothing to
/// add come back unchanged. A line whose text ends in a lone `\` is left
/// without an id (a tag after it would change its meaning) and is listed in
/// `Tagged::skipped`.
pub fn tag(files: &[(String, String)]) -> Result<Vec<Tagged>, Vec<Error>> {
    let parsed = parse_all(files)?;
    // The highest number in use per file stem, over every `#line:` id.
    let mut top: HashMap<String, u64> = HashMap::new();
    for id in parsed.iter().flatten().filter_map(|t| t.tag("line:")) {
        if let Some((base, n)) = id.rsplit_once('_')
            && let Ok(n) = n.parse::<u64>()
        {
            let e = top.entry(base.to_string()).or_insert(0);
            *e = (*e).max(n);
        }
    }
    let mut out = Vec::new();
    for ((name, text), found) in files.iter().zip(&parsed) {
        let wanted: Vec<usize> = found.iter().filter(|t| untagged(t)).map(|t| t.line).collect();
        let base = stem(name);
        let (mut lines, mut ids, mut skipped) = (Vec::new(), Vec::new(), Vec::new());
        for &l in &wanted {
            if !can_tag(text, l) {
                skipped.push(l);
                continue;
            }
            let n = top.entry(base.clone()).or_insert(0);
            *n += 1;
            lines.push(l);
            ids.push(format!("{base}_{n}"));
        }
        out.push(Tagged { name: name.clone(), text: insert(text, &lines, &ids), added: lines.len(), skipped });
    }
    Ok(out)
}

/// The content of source line `n` (1-based) without its line end.
fn content(text: &str, n: usize) -> &str {
    text.split_inclusive('\n').nth(n - 1).unwrap_or("").trim_end_matches(['\n', '\r'])
}

/// A BOM before the first line is not part of its content.
fn bom(n: usize, content: &str) -> usize {
    if n == 1 && content.starts_with('\u{feff}') { '\u{feff}'.len_utf8() } else { 0 }
}

fn can_tag(text: &str, n: usize) -> bool {
    let c = content(text, n);
    parse::content_end(&c[bom(n, c)..]).is_some()
}

/// `text` with ` #line:<id>` added to each source line number in `lines`
/// (1-based, ascending), at the end of its content.
fn insert(text: &str, lines: &[usize], ids: &[String]) -> String {
    if lines.is_empty() {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len() + ids.len() * 16);
    let mut next = lines.iter().zip(ids).peekable();
    for (i, raw) in text.split_inclusive('\n').enumerate() {
        let content = raw.trim_end_matches(['\n', '\r']);
        match next.peek() {
            Some(&(&l, id)) if l == i + 1 => {
                let bom = bom(i + 1, content);
                let at = bom + parse::content_end(&content[bom..]).unwrap_or(content.len() - bom);
                out.push_str(&content[..at]);
                out.push_str(" #line:");
                out.push_str(id);
                out.push_str(&raw[at..]);
                next.next();
            }
            _ => out.push_str(raw),
        }
    }
    out
}

/// What `strings` made.
#[derive(Debug, Clone, PartialEq)]
pub struct Strings {
    /// The `dialogue:` section, as YAML.
    pub yaml: String,
    /// Lines with no id, `(file label, line)`.
    pub skipped: Vec<(String, usize)>,
    /// Ids that clash with another key's nesting (`a.b` and `a`), as a note each.
    pub clashes: Vec<String>,
}

enum Tree {
    Leaf(String),
    Map(Vec<(String, Tree)>),
}

fn put(map: &mut Vec<(String, Tree)>, path: &[&str], value: &str) -> bool {
    let (head, rest) = (path[0], &path[1..]);
    let at = map.iter().position(|(k, _)| k == head);
    if rest.is_empty() {
        return match at {
            None => {
                map.push((head.to_string(), Tree::Leaf(value.to_string())));
                true
            }
            Some(_) => false,
        };
    }
    match at {
        None => {
            map.push((head.to_string(), Tree::Map(vec![])));
            put(map, path, value)
        }
        Some(i) => match &mut map[i].1 {
            Tree::Map(m) => put(m, rest, value),
            Tree::Leaf(_) => false,
        },
    }
}

/// The `dialogue:` section of a string table: every line with a `#line:` id,
/// as `dialogue.<file>.<id>` nested the way lang tables nest, its text as the
/// script writes it (`{0}` for its `{expressions}`). A `#shadow:` line in the
/// same file as its source shares the source's key, so it has none of its
/// own. `compile` looks a shadow line up under its own file's name, so one
/// whose source is in another file gets `dialogue.<its file>.<id>` too, with
/// the source's text.
pub fn strings(files: &[(String, String)]) -> Result<Strings, Vec<Error>> {
    let parsed = parse_all(files)?;
    let mut root: Vec<(String, Tree)> = Vec::new();
    let (mut skipped, mut clashes) = (Vec::new(), Vec::new());
    // Every `#line:` id with its file and text, for shadow lines.
    let mut sources: HashMap<&str, (&str, &str)> = HashMap::new();
    for ((name, _), found) in files.iter().zip(&parsed) {
        for t in found {
            if let Some(id) = t.tag("line:") {
                sources.entry(id).or_insert((name, &t.template));
            }
        }
    }
    let mut shadows: HashSet<String> = HashSet::new();
    for ((name, _), found) in files.iter().zip(&parsed) {
        for t in found {
            let (key, template): (String, &str) = if let Some(id) = t.tag("line:") {
                (format!("{name}.{id}"), t.template.as_str())
            } else if let Some(src) = t.tag("shadow:") {
                match sources.get(src) {
                    // Another file's line: `compile` asks for this file's key.
                    Some(&(file, template)) if file != name => {
                        let key = format!("{name}.{src}");
                        if !shadows.insert(key.clone()) {
                            continue;
                        }
                        (key, template)
                    }
                    _ => continue,
                }
            } else {
                skipped.push((file_label(name), t.line));
                continue;
            };
            let path: Vec<&str> = key.split('.').collect();
            if path.iter().any(|p| p.is_empty()) || !put(&mut root, &path, template) {
                clashes.push(format!("{}:{}: dialogue.{key} clashes with another key and is left out", file_label(name), t.line));
            }
        }
    }
    let mut yaml = String::new();
    if !root.is_empty() {
        yaml.push_str("dialogue:\n");
        emit(&root, 1, &mut yaml);
    }
    Ok(Strings { yaml, skipped, clashes })
}

fn emit(map: &[(String, Tree)], depth: usize, out: &mut String) {
    for (k, v) in map {
        out.push_str(&"  ".repeat(depth));
        out.push_str(&scalar(k));
        match v {
            Tree::Leaf(s) => {
                out.push_str(": ");
                out.push_str(&scalar(s));
                out.push('\n');
            }
            Tree::Map(m) => {
                out.push_str(":\n");
                emit(m, depth + 1, out);
            }
        }
    }
}

/// Is `c` safe to write as it is inside a quoted YAML string? Not control
/// characters (DEL, C1 including U+0085), line separators (U+2028, U+2029), the
/// BOM or U+FFFE/U+FFFF, which YAML does not allow or reads as a line break.
fn printable(c: char) -> bool {
    matches!(c, ' '..='~' | '\u{a0}'..='\u{2027}' | '\u{202a}'..='\u{fefe}' | '\u{ff00}'..='\u{fffd}' | '\u{10000}'..)
}

/// A YAML string: plain when that reads back as the same text, else in
/// single quotes, or in double quotes with escapes when it has a character
/// that is not printable.
fn scalar(s: &str) -> String {
    if !s.chars().all(printable) {
        let mut out = String::from("\"");
        for c in s.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c if printable(c) => out.push(c),
                c if (c as u32) < 0x100 => out.push_str(&format!("\\x{:02X}", c as u32)),
                c if (c as u32) < 0x10000 => out.push_str(&format!("\\u{:04X}", c as u32)),
                c => out.push_str(&format!("\\U{:08X}", c as u32)),
            }
        }
        out.push('"');
        return out;
    }
    let lower = s.to_ascii_lowercase();
    let reserved = matches!(lower.as_str(), "true" | "false" | "null" | "yes" | "no" | "on" | "off" | "y" | "n");
    let plain = s.starts_with(char::is_alphabetic)
        && !reserved
        && !s.contains(": ")
        && !s.contains(" #")
        && !s.ends_with([':', ' '])
        && s.parse::<f64>().is_err();
    if plain { s.to_string() } else { format!("'{}'", s.replace('\'', "''")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(name: &str, text: &str) -> (String, String) {
        (name.to_string(), text.to_string())
    }

    const SRC: &str = "title: Start\n---\nMae: Hi {$n}! // note\n-> Yes <<if $x>> #happy\n    Mae: ok #line:done\n-> No\nBye. #shadow:done\n<<if $x>>\n  Inside\n<<endif>>\n===\n";

    #[test]
    fn adds_ids_and_keeps_the_rest() {
        let out = tag(&[f("intro", SRC)]).unwrap();
        assert_eq!(out[0].added, 4);
        assert_eq!(
            out[0].text,
            "title: Start\n---\nMae: Hi {$n}! #line:intro_1 // note\n-> Yes <<if $x>> #happy #line:intro_2\n    Mae: ok #line:done\n-> No #line:intro_3\nBye. #shadow:done\n<<if $x>>\n  Inside #line:intro_4\n<<endif>>\n===\n"
        );
        // Run again: nothing to do.
        let again = tag(&[f("intro", &out[0].text)]).unwrap();
        assert_eq!(again[0].added, 0);
        assert_eq!(again[0].text, out[0].text);
        assert_eq!(missing("intro", &out[0].text).unwrap(), 0);
        assert_eq!(missing("intro", SRC).unwrap(), 4);
    }

    #[test]
    fn ids_are_unique_across_files() {
        let a = "title: A\n---\nOne #line:b_1\nTwo\n===\n";
        let b = "title: B\n---\nThree\nFour\n===\n";
        let out = tag(&[f("a", a), f("b", b)]).unwrap();
        assert!(out[0].text.contains("Two #line:a_1"));
        // b_1 is taken by a's line.
        assert!(out[1].text.contains("Three #line:b_2"));
        assert!(out[1].text.contains("Four #line:b_3"));
        let all: Vec<(String, String)> = out.into_iter().map(|t| (t.name, t.text)).collect();
        assert!(crate::compile(&all).is_ok());
    }

    #[test]
    fn crlf_bom_and_no_final_newline() {
        let src = "\u{feff}title: A\r\n---\r\nHi  \r\n  -> Go // c\r\nEnd\r\n===";
        let out = tag(&[f("a", src)]).unwrap();
        assert_eq!(out[0].text, "\u{feff}title: A\r\n---\r\nHi #line:a_1  \r\n  -> Go #line:a_2 // c\r\nEnd #line:a_3\r\n===");
    }

    #[test]
    fn comments_and_escapes_do_not_confuse_the_end() {
        let src = "title: A\n---\nSee http:\\//x \\// y {\"//\"} //c\n===\n";
        let out = tag(&[f("a", src)]).unwrap();
        assert!(out[0].text.contains("{\"//\"} #line:a_1 //c"), "{}", out[0].text);
    }

    #[test]
    fn a_freed_id_is_not_reused() {
        // a_2 was deleted: the new line gets a_4, past the highest, not a_2.
        let a = "title: A\n---\nOne #line:a_1\nNew\nThree #line:a_3\n===\n";
        let out = tag(&[f("a", a)]).unwrap();
        assert!(out[0].text.contains("New #line:a_4"), "{}", out[0].text);
        // The highest id may be in another file.
        let b = "title: B\n---\nX #line:a_7\nY\n===\n";
        let out = tag(&[f("a", a), f("b", b)]).unwrap();
        assert!(out[0].text.contains("New #line:a_8"), "{}", out[0].text);
        assert!(out[1].text.contains("Y #line:b_1"), "{}", out[1].text);
    }

    #[test]
    fn slashes_in_tags_and_text_are_not_comments() {
        let src = "title: A\n---\nHi #see://x\nGo to http:\\//x.org {\"http://y\"} now\n-> Opt #a //c\nTag <<if true>> #u://v //c\n===\n";
        let out = tag(&[f("a", src)]).unwrap();
        assert_eq!(
            out[0].text,
            "title: A\n---\nHi #see://x #line:a_1\nGo to http:\\//x.org {\"http://y\"} now #line:a_2\n-> Opt #a #line:a_3 //c\nTag <<if true>> #u://v #line:a_4 //c\n===\n"
        );
        let all = [(out[0].name.clone(), out[0].text.clone())];
        assert_eq!(missing("a", &all[0].1).unwrap(), 0);
        let got = texts("a", &all[0].1).unwrap();
        assert_eq!(got[0].tag("see:"), Some("//x"));
        assert_eq!(got[0].tag("line:"), Some("a_1"));
    }

    #[test]
    fn a_lone_trailing_backslash_is_skipped() {
        let src = "title: A\n---\nHo \\\nKept \\\\\nNext\n===\n";
        let out = tag(&[f("a", src)]).unwrap();
        assert_eq!(out[0].skipped, [3]);
        assert_eq!(out[0].added, 2);
        assert_eq!(out[0].text, "title: A\n---\nHo \\\nKept \\\\ #line:a_1\nNext #line:a_2\n===\n");
    }

    #[test]
    fn errors_change_nothing() {
        let e = tag(&[f("a", "title: A\n---\nHi\n===\n"), f("b", "title: B\n---\nnever ends\n")]).unwrap_err();
        assert_eq!(e.len(), 1);
        assert!(e[0].to_string().contains("dialogue/b.yarn"));
    }

    #[test]
    fn string_table() {
        let src = "title: S\n---\nMae: Hi {$n}! #line:hi\n-> It's 5 <<if $x>> #line:five\nPlain\nA: b #line:a.b\nAgain #shadow:five\n===\n";
        let s = strings(&[f("intro", src)]).unwrap();
        assert_eq!(s.yaml, "dialogue:\n  intro:\n    hi: 'Mae: Hi {0}!'\n    five: It's 5\n    a:\n      b: 'A: b'\n");
        assert_eq!(s.skipped, [("dialogue/intro.yarn".to_string(), 5)]);
        assert!(s.clashes.is_empty());
    }

    #[test]
    fn shadow_in_another_file_gets_its_own_files_key() {
        let a = "title: A\n---\nHello #line:hi\n===\n";
        let b = "title: B\n---\nHello #shadow:hi\nHello #shadow:hi\n===\n";
        let s = strings(&[f("a", a), f("b", b)]).unwrap();
        assert_eq!(s.yaml, "dialogue:\n  a:\n    hi: Hello\n  b:\n    hi: Hello\n");
        assert!(s.skipped.is_empty() && s.clashes.is_empty());
        // The key the compiler asks for exists.
        let c = crate::compile(&[f("a", a), f("b", b)]).unwrap();
        assert!(c.to_string().contains("dialogue.b.hi"));
    }

    #[test]
    fn odd_characters_read_back() {
        for text in ["a\u{85}b", "a\u{7f}b", "a\u{2028}b", "a\u{2029}b", "a\u{feff}b", "a\u{1}b\n\"q\" \\", "x\u{fffe}", "emoji \u{1F600} ok", "it's #1"] {
            let y = format!("k: {}\n", scalar(text));
            // The test's own output read back, not outside input.
            #[allow(clippy::disallowed_methods)]
            let v: std::collections::BTreeMap<String, String> = serde_yaml_ng::from_str(&y).unwrap_or_else(|e| panic!("{y:?}: {e}"));
            assert_eq!(v["k"], text, "{y:?}");
        }
        assert_eq!(scalar("a\u{85}b"), "\"a\\x85b\"");
        assert_eq!(scalar("a\u{2028}b"), "\"a\\u2028b\"");
    }

    #[test]
    fn string_table_clash_and_quoting() {
        let src = "title: S\n---\nOne #line:a\nTwo #line:a.b\n===\n";
        let s = strings(&[f("t", src)]).unwrap();
        assert_eq!(s.yaml, "dialogue:\n  t:\n    a: One\n");
        assert_eq!(s.clashes.len(), 1);
        for (text, want) in [("yes", "'yes'"), ("12", "'12'"), ("[b]x[/b]", "'[b]x[/b]'"), ("a #b", "'a #b'"), ("it's", "it's"), ("a\tb", "\"a\\tb\"")] {
            assert_eq!(scalar(text), want, "{text}");
        }
    }
}
