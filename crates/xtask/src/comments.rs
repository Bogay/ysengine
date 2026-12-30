//! `cargo xtask comments [--update]`: comments explain the code and don't excuse it (the usage in
//! main.rs, AGENTS.md "Comments"). Three rules, the last two with a list that only shrinks,
//! scripts/comments.txt: a TODO(#42) names its issue, a lint switched off in Rust has a reason,
//! and the comment in front of a Rust function or type is short.

use crate::items::items;
use crate::paths::{files, prose};
use std::collections::BTreeMap;
use std::fs;

const LIST: &str = "scripts/comments.txt";
/// The most lines of comment in front of one function or type.
const LIMIT: usize = 8;
const KINDS: &[&str] = &["*.rs", "*.ys", "*.js", "*.mjs", "*.py", "*.sh", "*.toml", "*.yaml", "*.yml", "*.wgsl", "justfile"];
/// Words that put work off or excuse it. The first ones count in capitals only: `todo` is a
/// good name for a list.
const MARKERS: &[&str] = &["TODO", "FIXME", "XXX", "HACK"];
const EXCUSES: &[&str] = &["hack", "hacks", "hacky", "workaround", "workarounds", "kludge", "kludges", "kludgy", "stopgap", "stopgaps"];

/// What the list counts, by its line without the number: `allow PATH` or `comment PATH fn name`.
type Counts = BTreeMap<String, usize>;

pub fn run(args: &[String]) -> Result<bool, String> {
    let update = match args {
        [] => false,
        [a] if a == "--update" => true,
        [a, ..] => return Err(format!("comments: unknown argument: {a}")),
    };
    let list = fs::read_to_string(LIST).map_err(|e| format!("reading {LIST}: {e}"))?;
    let (header, allowed) = parse_list(&list)?;

    let mut problems = Vec::new();
    let mut counts = Counts::new();
    for path in files(KINDS)? {
        if path.starts_with("vendor/") || path.contains("/vendor/") {
            continue;
        }
        // A file deleted but not yet committed is still listed.
        let Ok(text) = fs::read_to_string(&path) else { continue };
        for (line, prose) in prose(&path, &text) {
            for word in excuses(prose) {
                problems.push(format!(
                    "{path}:{line}: `{word}` without an issue: fix the cause now, or open an issue and write {word}(#42) \
                     (another project's: {word}(owner/repo#42))"
                ));
            }
        }
        if path.ends_with(".rs") {
            rust(&path, &text, &mut problems, &mut counts);
        }
    }

    if update {
        let kept = counts.iter().filter_map(|(k, &n)| Some((k, n.min(*allowed.get(k)?))));
        let out = kept.fold(header, |out, (k, n)| out + &line(k, n) + "\n");
        fs::write(LIST, out).map_err(|e| format!("writing {LIST}: {e}"))?;
        println!("updated {LIST}");
        return Ok(true);
    }

    problems.extend(compare(&counts, &allowed));
    for p in &problems {
        println!("{p}");
    }
    if problems.is_empty() {
        println!("comments are short, and every TODO and lint switched off says why ({} exceptions in {LIST})", allowed.len());
    }
    Ok(problems.is_empty())
}

/// The words in a comment that need an issue and don't name one. In backticks or as a part of a
/// name (`hack-week`, `TODO/list`) a word is only talked about.
fn excuses(comment: &str) -> Vec<&str> {
    let of_word = |c: char| c.is_alphanumeric() || "_-/`".contains(c);
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(start) = comment[at..].find(of_word).map(|i| at + i) {
        let end = comment[start..].find(|c| !of_word(c)).map_or(comment.len(), |i| start + i);
        let word = &comment[start..end];
        let excuse = MARKERS.contains(&word) || EXCUSES.contains(&word.to_lowercase().as_str());
        if excuse && !names_issue(&comment[end..]) {
            out.push(word);
        }
        at = end;
    }
    out
}

/// Does `after` start with `(#42)` or `(owner/repo#42)`?
fn names_issue(after: &str) -> bool {
    let inner = after.strip_prefix('(').and_then(|a| a.split_once(')')).and_then(|(i, _)| i.split_once('#'));
    inner.is_some_and(|(repo, n)| {
        let repo_ok = repo.is_empty() || repo.split_once('/').is_some_and(|(o, r)| !o.is_empty() && !r.is_empty());
        repo_ok && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())
    })
}

/// A Rust file's lints switched off and its long comments.
fn rust(path: &str, text: &str, problems: &mut Vec<String>, counts: &mut Counts) {
    for a in attributes(text) {
        let allows = a.text.contains("allow(");
        if !allows && !a.text.contains("expect(") {
            continue;
        }
        if !a.text.contains("reason =") {
            problems.push(format!(
                "{path}:{}: a lint switched off without a reason: fix what it finds, or say why it is wrong here \
                 (`#[expect(LINT, reason = \"why\")]`)",
                a.line
            ));
        }
        if allows {
            *counts.entry(format!("allow {path}")).or_default() += 1;
        }
    }
    for i in items(path, text).iter().filter(|i| i.comment_lines > LIMIT) {
        // Two of one name in a file (`fn new`) share a line of the list: the longer one counts.
        let n = counts.entry(format!("comment {path} {}", i.name)).or_default();
        *n = i.comment_lines.max(*n);
    }
}

struct Attribute<'a> {
    line: usize,
    text: &'a str,
}

/// Every `#[...]` and `#![...]` in the code, over as many lines as it takes: not the ones in
/// comments or strings.
fn attributes(text: &str) -> Vec<Attribute<'_>> {
    let mut out = Vec::new();
    let mut offset = 0;
    for (i, l) in text.split_inclusive('\n').enumerate() {
        for (at, _) in l.match_indices("#[").chain(l.match_indices("#![")) {
            let before = &l[..at];
            if before.contains("//") || before.ends_with('`') || before.matches('"').count() % 2 == 1 {
                continue;
            }
            let rest = &text[offset + at..];
            out.push(Attribute { line: i + 1, text: &rest[..closing(rest)] });
        }
        offset += l.len();
    }
    out
}

/// Where the first `[` of `s` is closed; brackets in its strings don't count.
fn closing(s: &str) -> usize {
    let (mut depth, mut quoted, mut escaped) = (0, false, false);
    for (i, c) in s.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            '[' if !quoted => depth += 1,
            ']' if !quoted => {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
    }
    s.len()
}

/// The list's comment lines (kept by --update) and its numbers.
fn parse_list(text: &str) -> Result<(String, Counts), String> {
    let mut header = String::new();
    let mut allowed = Counts::new();
    for l in text.lines().filter(|l| !l.trim().is_empty()) {
        if l.starts_with('#') {
            header += l;
            header.push('\n');
            continue;
        }
        let mut words = l.split_whitespace();
        let (Some(kind @ ("allow" | "comment")), Some(n)) = (words.next(), words.next()) else {
            return Err(format!("{LIST}: neither `allow N PATH` nor `comment LINES PATH ITEM`: {l}"));
        };
        let n = n.parse().map_err(|_| format!("{LIST}: not a number: {l}"))?;
        allowed.insert(format!("{kind} {}", words.collect::<Vec<_>>().join(" ")), n);
    }
    Ok((header, allowed))
}

/// A line of the list: the number goes after its first word.
fn line(key: &str, n: usize) -> String {
    let (kind, rest) = key.split_once(' ').unwrap_or((key, ""));
    format!("{kind} {n} {rest}")
}

fn compare(counts: &Counts, allowed: &Counts) -> Vec<String> {
    let mut problems = Vec::new();
    for (key, &n) in counts {
        let most = allowed.get(key).copied().unwrap_or(0);
        if n <= most {
            continue;
        }
        let (kind, what) = key.split_once(' ').unwrap_or((key, ""));
        problems.push(if kind == "allow" {
            format!(
                "{what}: {n} `allow`s, {most} in {LIST}: fix what the lint finds; where it is wrong, use \
                 `#[expect(LINT, reason = \"why\")]`, which rustc or clippy reports once it isn't needed. An `allow` that must stay \
                 (the lint fires on some targets only) or that moved here from another file goes in the list by hand"
            )
        } else {
            format!(
                "{what}: {n} lines of comment in front of it, over {}: keep the reasons, limits and traps, and move the \
                 rest to the file's head or docs/",
                most.max(LIMIT)
            )
        });
    }
    for (key, &most) in allowed {
        let n = counts.get(key).copied().unwrap_or(0);
        if n < most {
            problems.push(format!("{LIST}: `{}` is better now: run `cargo xtask comments --update`", line(key, most)));
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_excuse_names_its_issue() {
        assert_eq!(excuses("TODO: later"), ["TODO"]);
        assert_eq!(excuses("A Hacky fix, a workaround."), ["Hacky", "workaround"]);
        assert_eq!(excuses("TODO(bogay) FIXME(42) XXX (#42) HACK(#)"), ["TODO", "FIXME", "XXX", "HACK"]);
        assert_eq!(excuses("TODO(#42): later; a workaround(gfx-rs/wgpu#1234) for Metal"), [""; 0]);
    }

    #[test]
    fn harmless_words_pass() {
        assert_eq!(excuses("the todo list, a temporary folder, for now, works around the corner"), [""; 0]);
        assert_eq!(excuses("`TODO` and `hack` are words, hack-week and TODO/list names, 掛 text"), [""; 0]);
    }

    fn checked(text: &str) -> (Vec<String>, Counts) {
        let (mut p, mut c) = (Vec::new(), Counts::new());
        rust("a.rs", text, &mut p, &mut c);
        (p, c)
    }

    #[test]
    fn a_lint_switched_off_has_a_reason() {
        let (p, c) = checked(
            "#![allow(a, reason = \"[x]\")]\n#[cfg_attr(b, allow(\n    c,\n))]\nfn f() {}\n#[expect(d)]\nfn g() {}\n\
             // #[allow(e)]\nlet s = \"#[allow(f)]\";\n#[expect(g, reason = \"why\")]\n#[derive(H)]\n",
        );
        assert_eq!(p.len(), 2, "{p:?}");
        assert!(p[0].starts_with("a.rs:2: ") && p[1].starts_with("a.rs:6: "), "{p:?}");
        assert_eq!(c, Counts::from([("allow a.rs".into(), 2)]));
    }

    #[test]
    fn a_long_comment_is_counted() {
        let (p, c) = checked(&format!("{}fn short() {{}}\n\n{}#[test]\nfn long() {{}}\n", "/// x\n".repeat(8), "/// x\n".repeat(9)));
        assert!(p.is_empty());
        assert_eq!(c, Counts::from([("comment a.rs fn long".into(), 9)]));
    }

    #[test]
    fn the_list_only_shrinks() {
        let (header, allowed) = parse_list("# head\nallow 2 a.rs\ncomment 12 b.rs fn b\ncomment 10 c.rs fn c\n").unwrap();
        assert_eq!(header, "# head\n");
        let now = Counts::from([("allow a.rs".into(), 3), ("comment b.rs fn b".into(), 11), ("comment d.rs fn d".into(), 9)]);
        let p = compare(&now, &allowed);
        assert_eq!(p.len(), 4, "{p:?}");
        assert!(p[0].starts_with("a.rs: 3 `allow`s, 2 in"));
        assert!(p[1].starts_with("d.rs fn d: 9 lines of comment in front of it, over 8"));
        assert!(p[2].contains("`comment 12 b.rs fn b` is better"));
        assert!(p[3].contains("`comment 10 c.rs fn c` is better"));
        assert!(parse_list("9 a.rs\n").is_err());
    }
}
