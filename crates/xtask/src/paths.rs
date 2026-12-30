//! `cargo xtask paths`: a file or folder that a comment or a doc names is there. A path is
//! written from the repo's root (`crates/gay-core/src/files.rs`) or from a folder the text's own
//! file is in (`src/paths.rs` in this crate), and starts with one of the repo's top folders, so
//! prose is left alone. scripts/made-up-paths.txt lists the ones that are examples.

use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::process::{Command, Stdio};

const LIST: &str = "scripts/made-up-paths.txt";
const KINDS: &[&str] = &["*.rs", "*.ys", "*.js", "*.mjs", "*.py", "*.sh", "*.toml", "*.yaml", "*.yml", "*.wgsl", "justfile", "*.md"];
/// What was true when it was written stays as it is.
const HISTORY: &[&str] = &["CHANGELOG", "changelog.d/", "website/content/blog/", "vendor/"];

/// A path in the text of a file.
#[derive(Debug, PartialEq)]
struct Named {
    file: String,
    line: usize,
    path: String,
}

pub fn run() -> Result<bool, String> {
    let all = files(&[])?;
    let folders: BTreeSet<&str> = all.iter().flat_map(|f| f.match_indices('/').map(|(i, _)| &f[..i])).collect();
    let tops: BTreeSet<&str> = all.iter().filter_map(|f| Some(f.split_once('/')?.0)).collect();
    let text = fs::read_to_string(LIST).map_err(|e| format!("reading {LIST}: {e}"))?;
    let made_up = made_up(&text);
    let there = |p: &str| all.contains(p) || folders.contains(p);

    let mut missing = Vec::new();
    let mut used = BTreeSet::new();
    for file in files(KINDS)? {
        if HISTORY.iter().any(|h| file.starts_with(h)) || file.contains("/vendor/") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&file) else { continue };
        for (line, prose) in prose(&file, &text) {
            for path in paths(prose, &tops) {
                if from_folders(&file, path).any(|p| there(&p)) {
                    continue;
                }
                match made_up.iter().find(|m| within(path, m)) {
                    Some(m) => _ = used.insert(*m),
                    None => missing.push(Named { file: file.clone(), line, path: path.to_string() }),
                }
            }
        }
    }
    // What a build writes is there only after it.
    let ignored = ignored(missing.iter().flat_map(|n| from_folders(&n.file, &n.path)))?;
    missing.retain(|n| !from_folders(&n.file, &n.path).any(|p| ignored.contains(&p)));

    for n in &missing {
        println!("{}:{}: there is no {}: name where it is now, or list it in {LIST} when it is an example", n.file, n.line, n.path);
    }
    let unused: Vec<_> = made_up.iter().filter(|m| !used.contains(*m)).collect();
    for m in &unused {
        println!("{LIST}: nothing names {m} any more, or it is there now: drop its line");
    }
    if missing.is_empty() && unused.is_empty() {
        println!("every path that a comment or a doc names is there");
    }
    Ok(missing.is_empty() && unused.is_empty())
}

/// The list's paths, each with what is under it.
fn made_up(text: &str) -> Vec<&str> {
    text.lines().filter_map(|l| l.split('#').next()?.split_whitespace().next()).collect()
}

fn within(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// `path` from the root, and from each folder `file` is in.
fn from_folders<'a>(file: &'a str, path: &'a str) -> impl Iterator<Item = String> + 'a {
    std::iter::once(path.to_string()).chain(file.match_indices('/').map(move |(i, _)| format!("{}/{path}", &file[..i])))
}

/// The lines of a file that are for people, by number: a page's outside its code, else comments.
pub fn prose<'a>(file: &str, text: &'a str) -> Vec<(usize, &'a str)> {
    let lines = text.lines().enumerate().map(|(i, l)| (i + 1, l));
    if file.ends_with(".md") {
        let mut code = false;
        return lines
            .filter(|(_, l)| {
                let fence = l.trim_start().starts_with("```");
                code ^= fence;
                !code && !fence
            })
            .collect();
    }
    let slashes = [".rs", ".js", ".mjs", ".wgsl"].iter().any(|e| file.ends_with(e));
    let (mark, after) = if slashes { ("//", " // ") } else { ("#", " # ") };
    lines
        .filter_map(|(i, l)| {
            let l = l.trim_end();
            let start = l.trim_start();
            // A block comment's lines too, as JavaScript's `/** ... */` has them.
            let block = || ["/*", "* "].iter().find_map(|b| start.strip_prefix(b)).filter(|_| slashes);
            let whole = start.strip_prefix(mark).or_else(block);
            Some((i, whole.or_else(|| Some(&l[l.find(after)? + after.len()..]))?))
        })
        .collect()
}

/// The paths in a line that start with a top folder. One with a gap to fill in
/// (`plugins/<name>/`, `web/*.test.mjs`) is no path.
fn paths<'a>(line: &'a str, tops: &BTreeSet<&str>) -> Vec<&'a str> {
    let of_path = |c: char| c.is_ascii_alphanumeric() || "/._-".contains(c);
    let mut out = Vec::new();
    let mut rest = line;
    let mut before = ' ';
    while let Some(start) = rest.find(of_path) {
        before = rest[..start].chars().next_back().unwrap_or(before);
        let word = &rest[start..];
        let end = word.find(|c| !of_path(c)).unwrap_or(word.len());
        let (path, after) = word.split_at(end);
        let gap = "<>{}*$~@:%".contains(before) || after.starts_with(['<', '{', '*', '$']) || path.contains("..");
        let path = path.trim_end_matches(['.', '/', '-']);
        if !gap && path.split_once('/').is_some_and(|(top, _)| tops.contains(top)) {
            out.push(path);
        }
        before = path.chars().next_back().unwrap_or(before);
        rest = after;
    }
    out
}

/// The repo's files of these kinds, with those not added yet: the check runs before a commit.
pub fn files(kinds: &[&str]) -> Result<BTreeSet<String>, String> {
    let out = Command::new("git").args(["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--"]).args(kinds).output().map_err(|e| format!("running git ls-files: {e}"))?;
    if !out.status.success() {
        return Err("git ls-files failed".into());
    }
    Ok(split(&out.stdout))
}

/// Those that .gitignore leaves out.
fn ignored(paths: impl Iterator<Item = String>) -> Result<BTreeSet<String>, String> {
    let fail = |e| format!("running git check-ignore: {e}");
    let mut git = Command::new("git").args(["check-ignore", "-z", "--stdin"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().map_err(fail)?;
    // Each also as a folder: a rule like `out/` is for folders only. On a thread of its own, as
    // git answers while it reads, and neither may wait for the other.
    let all: String = paths.map(|p| format!("{p}\0{p}/\0")).collect();
    let stdin = git.stdin.take();
    let feed = std::thread::spawn(move || stdin.map_or(Ok(()), |mut i| i.write_all(all.as_bytes())));
    let out = git.wait_with_output().map_err(fail)?;
    feed.join().map_err(|_| "git check-ignore: the writer panicked")?.map_err(fail)?;
    // 1 is "none of them".
    match out.status.code() {
        Some(0 | 1) => Ok(split(&out.stdout).iter().map(|p| p.trim_end_matches('/').to_string()).collect()),
        _ => Err("git check-ignore failed".into()),
    }
}

fn split(out: &[u8]) -> BTreeSet<String> {
    out.split(|&b| b == 0).filter(|p| !p.is_empty()).map(|p| String::from_utf8_lossy(p).into_owned()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(line: &str) -> Vec<&str> {
        paths(line, &["crates", "docs", "web"].into())
    }

    #[test]
    fn paths_start_with_a_top_folder() {
        assert_eq!(found("See crates/a/src/b.rs, docs/c.md (`web/d.js`)."), ["crates/a/src/b.rs", "docs/c.md", "web/d.js"]);
        assert_eq!(found("[the page](docs/c.md#a-part) and web/engine/."), ["docs/c.md", "web/engine"]);
        assert_eq!(found("either/or, src/a.rs, the web, https://x.org/docs/a, ../docs/a.md"), [""; 0]);
    }

    #[test]
    fn a_path_with_a_gap_is_none() {
        assert_eq!(found("web/*.test.mjs, crates/<name>/src, docs/{a,b}.md, $ROOT/web/a.js, web/$f"), [""; 0]);
    }

    #[test]
    fn only_comments_and_pages_are_read() {
        assert_eq!(prose("a.rs", "// one\nlet x = 1; // two\nlet y = \"http://a\";\n"), [(1, " one"), (2, "two")]);
        assert_eq!(prose("a.js", "/** one\n * two\n */\nlet x = 1;\n"), [(1, "* one"), (2, "two")]);
        assert_eq!(prose("a.ys", "# one\nx =: 1 # two\ny =: \"#fff\"\n"), [(1, " one"), (2, "two")]);
        assert_eq!(prose("a.md", "one\n```bash\ntwo\n```\nthree\n"), [(1, "one"), (5, "three")]);
    }

    #[test]
    fn from_the_root_or_a_folder_above() {
        assert!(from_folders("crates/a/src/b.rs", "tests/c.rs").eq(["tests/c.rs", "crates/tests/c.rs", "crates/a/tests/c.rs", "crates/a/src/tests/c.rs"]));
        assert_eq!(made_up("# why\nplugins/trail  # an example\n\n"), ["plugins/trail"]);
        assert!(within("plugins/trail/a.ys", "plugins/trail") && !within("plugins/trailer", "plugins/trail"));
    }
}
