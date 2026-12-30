//! `cargo xtask pr-size [BASE]`: how much there is to read in a branch, for the guideline in
//! CONTRIBUTING.md ("The size of a pull request"). GitHub's numbers also count generated files,
//! lock files, moved lines, and a changed line twice. It only prints: a guideline fails nothing.

use crate::util::{diff_base, output};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::ops::Range;

/// Past the first, think about a split; past the second, say why there is none.
const SPLIT: usize = 800;
const EXPLAIN: usize = 1500;

const CODE: &[&str] = &["rs", "ys", "js", "mjs", "py", "sh", "wgsl", "toml", "yaml", "yml", "html", "css", "sql", "scm"];

const COLOURS: &[&str] = &[
    "color.diff.meta=normal",
    "color.diff.frag=normal",
    "color.diff.func=normal",
    "color.diff.new=green",
    "color.diff.newMoved=blue",
    "color.diff.newMovedAlternative=blue",
    "color.diff.old=red",
    "color.diff.oldMoved=red",
    "color.diff.oldMovedAlternative=red",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Code,
    Tests,
    Docs,
    /// Vendored code, data and lock files.
    Other,
    Generated,
}

/// A line the branch adds, by the new file's numbers (from 1), or removes (`line` 0).
#[derive(Debug, PartialEq)]
struct Changed {
    path: String,
    line: usize,
    moved: bool,
}

pub fn run(args: &[String]) -> Result<bool, String> {
    let base = diff_base("pr-size", args)?;
    // Colours are how git tells which lines moved: green for new, blue for moved, red for removed.
    let mut git = vec!["-c", "core.quotepath=off"];
    git.extend(COLOURS.iter().flat_map(|c| ["-c", c]));
    git.extend(["diff", "--unified=0", "--color=always", "--color-moved=blocks", "--color-moved-ws=allow-indentation-change"]);
    git.extend(["--ws-error-highlight=none", "--no-ext-diff", "-M", "--src-prefix=a/", "--dst-prefix=b/", &base]);
    let diff = output("git", &git).ok_or_else(|| format!("pr-size: git can't compare with {base}"))?;
    let changed = changed(&diff);

    let paths: BTreeSet<&str> = changed.iter().map(|c| c.path.as_str()).collect();
    let generated = generated(&paths);
    let own_tests: BTreeMap<&str, Vec<Range<usize>>> = paths.iter().filter_map(|p| Some((*p, own_tests(p, &fs::read_to_string(p).ok()?)))).collect();

    let mut added: BTreeMap<Kind, usize> = BTreeMap::new();
    let (mut moved, mut removed) = (0, 0);
    for c in &changed {
        if c.line == 0 {
            removed += 1;
        } else if c.moved {
            moved += 1;
        } else {
            let k = match kind(&c.path) {
                _ if generated.contains(&c.path) => Kind::Generated,
                Kind::Code if own_tests.get(c.path.as_str()).is_some_and(|t| t.iter().any(|t| t.contains(&c.line))) => Kind::Tests,
                k => k,
            };
            *added.entry(k).or_default() += 1;
        }
    }
    let n = |k| added.get(&k).copied().unwrap_or(0);
    let code = n(Kind::Code);
    println!("{code} lines of code added or changed, comments included");
    println!("not counted: {} tests, {} docs, {} data and vendored, {} generated, {moved} moved, {removed} removed", n(Kind::Tests), n(Kind::Docs), n(Kind::Other), n(Kind::Generated));
    if let Some(advice) = advice(code) {
        println!("{advice}");
    }
    Ok(true)
}

fn advice(code: usize) -> Option<String> {
    if code > EXPLAIN {
        Some(format!("over {EXPLAIN}: split it, or say in the pull request why not and in which order to read it"))
    } else {
        (code > SPLIT).then(|| format!("over {SPLIT}: can it be split into stacked pull requests?"))
    }
}

/// The added and removed lines of the coloured diff, blank ones left out.
fn changed(diff: &str) -> Vec<Changed> {
    let mut out = Vec::new();
    let (mut path, mut line) = (String::new(), 0);
    for l in diff.lines() {
        if let Some(p) = l.strip_prefix("+++ ") {
            path = plain(p).trim_end().strip_prefix("b/").unwrap_or("").to_string();
        } else if let Some(p) = l.strip_prefix("--- a/") {
            // A deleted file has no name of its own on the `+++` line.
            path = plain(p).trim_end().to_string();
        } else if let Some(at) = l.strip_prefix("@@ -").and_then(|l| l.split_once(" +")?.1.split([',', ' ']).next()?.parse().ok()) {
            line = at;
        } else if let Some(text) = l.strip_prefix("\u{1b}[31m-") {
            if !plain(text).trim().is_empty() {
                out.push(Changed { path: path.clone(), line: 0, moved: false });
            }
        } else if let Some((moved, text)) = l.strip_prefix("\u{1b}[32m+").map(|t| (false, t)).or(l.strip_prefix("\u{1b}[34m+").map(|t| (true, t))) {
            if !plain(text).trim().is_empty() {
                out.push(Changed { path: path.clone(), line, moved });
            }
            line += 1;
        }
    }
    out
}

/// The text without git's colours.
fn plain(text: &str) -> String {
    let mut parts = text.split("\u{1b}[");
    let first = parts.next().unwrap_or("").to_string();
    parts.fold(first, |out, p| out + p.split_once('m').map_or("", |(_, rest)| rest))
}

fn kind(path: &str) -> Kind {
    let (folders, name) = path.rsplit_once('/').unwrap_or(("", path));
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    // crates/avg-vm is a copy of avgc's (scripts/sync-avgc.sh).
    if path.starts_with("vendor/") || path.contains("/vendor/") || path.starts_with("crates/avg-vm/src/") {
        Kind::Other
    } else if folders.split('/').any(|f| ["test", "tests", "testdata", "regressions", "proptest-regressions"].contains(&f))
        || name == "test-skip.mjs"
        || (ext == "rs" && name.trim_end_matches(".rs").split('_').any(|w| w == "tests"))
        || [".test.", ".e2e."].iter().any(|t| name.contains(t))
    {
        Kind::Tests
    } else if ext == "md" {
        Kind::Docs
    } else if CODE.contains(&ext) || name == "justfile" {
        Kind::Code
    } else {
        Kind::Other
    }
}

/// The lines (from 1) of a Rust file's own tests, each `#[cfg(test)] mod tests {` to its `}`. A `}`
/// with more right under it is in a test's text, not the end.
fn own_tests(path: &str, text: &str) -> Vec<Range<usize>> {
    let lines: Vec<&str> = if path.ends_with(".rs") { text.lines().collect() } else { Vec::new() };
    let mut out: Vec<Range<usize>> = Vec::new();
    for (i, two) in lines.windows(2).enumerate() {
        if two[0] == "#[cfg(test)]" && two[1].starts_with("mod ") && two[1].ends_with('{') && out.last().is_none_or(|t| t.end <= i + 1) {
            let end = (i + 2..lines.len()).find(|&j| lines[j] == "}" && lines.get(j + 1).is_none_or(|l| l.is_empty()));
            out.push(i + 1..end.unwrap_or(lines.len()) + 2);
        }
    }
    out
}

/// Those that .gitattributes marks as `linguist-generated`.
fn generated(paths: &BTreeSet<&str>) -> BTreeSet<String> {
    if paths.is_empty() {
        return BTreeSet::new();
    }
    let mut args = vec!["-c", "core.quotepath=off", "check-attr", "linguist-generated", "--"];
    args.extend(paths);
    let out = output("git", &args).unwrap_or_default();
    let set = |l: &str| Some(l.strip_suffix(": linguist-generated: set").or(l.strip_suffix(": linguist-generated: true"))?.to_string());
    out.lines().filter_map(set).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_coloured_diff() {
        let diff = "--- a/a.rs\u{1b}[m\n+++ b/a.rs\u{1b}[m\n@@ -3 +3,3 @@ fn a() {\n\u{1b}[31m-old\u{1b}[m\n\u{1b}[32m+\u{1b}[m\u{1b}[32m+++ new\u{1b}[m\n\u{1b}[32m+\u{1b}[m\n\u{1b}[34m+\u{1b}[m\u{1b}[34mmoved\u{1b}[m\n--- a/b.rs\u{1b}[m\n+++ /dev/null\u{1b}[m\n@@ -1 +0,0 @@\n\u{1b}[31m-gone\u{1b}[m\n";
        let line = |path: &str, line, moved| Changed { path: path.into(), line, moved };
        let got = changed(diff);
        assert_eq!(got[..3], [line("a.rs", 0, false), line("a.rs", 3, false), line("a.rs", 5, true)]);
        assert_eq!((got.len(), got[3].line), (4, 0));
    }

    #[test]
    fn sorts_the_files() {
        let k = |paths: &[&str], kind_: Kind| paths.iter().for_each(|p| assert_eq!(kind(p), kind_, "{p}"));
        k(&["crates/a/src/b.rs", "plugins/a/10-a.ys", "justfile", "web/a.js"], Kind::Code);
        k(&["crates/a/tests/b.rs", "crates/a/src/tests_3d.rs", "crates/a/src/b/tests.rs", "crates/a/src/gpu_tests_3d.rs", "web/a.test.mjs", "scripts/a.test.yaml"], Kind::Tests);
        k(&["docs/a.md", "README.md"], Kind::Docs);
        k(&["Cargo.lock", "vendor/a/src/lib.rs", "crates/avg-vm/src/vm.rs", "web/vendor/a.mjs", "a.json", "a.png"], Kind::Other);
    }

    #[test]
    fn a_files_own_tests_are_tests() {
        assert_eq!(own_tests("a.rs", "fn a() {}\n\n#[cfg(test)]\nmod tests {\n}\n").first(), Some(&(3..6)));
        assert_eq!(own_tests("a.rs", "#[cfg(test)]\nmod tests {\n}\n\nfn a() {}\n").first(), Some(&(1..4)));
        assert_eq!(own_tests("a.rs", "#[cfg(test)]\nmod tests {\n    r\"fn b() {\n}\n\";\n}\n").first(), Some(&(1..7)));
        assert_eq!(own_tests("a.rs", "#[cfg(test)]\nmod tests;\nfn a() {}\n"), Vec::new());
        assert_eq!(own_tests("a.md", "#[cfg(test)]\nmod tests {\n}\n"), Vec::new());
    }

    #[test]
    fn the_guideline() {
        assert_eq!(advice(800), None);
        assert!(advice(801).unwrap().contains("stacked"));
        assert!(advice(1501).unwrap().contains("why not"));
    }
}
