//! `cargo xtask stale-comments [BASE]`: the functions and types whose code a change touched while
//! the comment in front stayed as it was. It only lists them, for whoever made the change and
//! whoever reviews it to read: most such comments are still right.

use crate::items::{Item, is_comment, items};
use crate::util::output;
use std::fs;

/// One hunk of `git diff --unified=0`, by the new file's lines (from 0).
#[derive(Debug, Default, PartialEq)]
struct Hunk {
    /// The first new line; where the removed lines were when `added` is 0.
    at: usize,
    added: usize,
    /// Whether it took out a comment line, and a line of code.
    removed_comment: bool,
    removed_code: bool,
}

pub fn run(args: &[String]) -> Result<bool, String> {
    let base = match args {
        [] => output("git", &["merge-base", "origin/main", "HEAD"]).ok_or("stale-comments: no origin/main here: name the commit to compare with")?,
        [b] if !b.starts_with('-') => b.clone(),
        [a, ..] => return Err(format!("stale-comments: unknown argument: {a}")),
    };
    let base = base.trim();
    let diff = output(
        "git",
        &["-c", "core.quotepath=off", "diff", "--unified=0", "--no-color", "--no-ext-diff", "-M", "--src-prefix=a/", "--dst-prefix=b/", base, "--", "*.rs", "*.wgsl", "*.js", "*.mjs", "*.py", "*.ys"],
    )
    .ok_or_else(|| format!("stale-comments: git can't compare with {base}"))?;

    let mut n = 0;
    for (path, hunks) in hunks(&diff) {
        if path.starts_with("vendor/") || path.contains("/vendor/") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else { continue };
        let lines: Vec<&str> = text.lines().collect();
        for i in stale(&path, &text, &hunks) {
            println!("{path}:{}: {}: {}", i.comment + 1, i.name, lines[i.comment].trim());
            n += 1;
        }
    }
    println!("{n} comments to read again: the code under them changed and they didn't");
    Ok(true)
}

/// The changed files and their hunks.
fn hunks(diff: &str) -> Vec<(String, Vec<Hunk>)> {
    let mut out: Vec<(String, Vec<Hunk>)> = Vec::new();
    // Lines of the hunk still to come: a removed line may itself look like a header.
    let (mut old, mut new) = (0, 0);
    for l in diff.lines() {
        if old + new > 0 {
            let Some((path, hunks)) = out.last_mut() else { continue };
            if let Some(gone) = l.strip_prefix('-') {
                old -= 1;
                if let Some(h) = hunks.last_mut().filter(|_| !gone.trim().is_empty()) {
                    let comment = is_comment(path, gone);
                    h.removed_comment |= comment;
                    h.removed_code |= !comment;
                }
            } else if l.starts_with('+') {
                new -= 1;
            }
        } else if let Some(path) = l.strip_prefix("+++ ") {
            // `/dev/null` for a deleted file, which can't be read either.
            out.push((path.strip_prefix("b/").unwrap_or(path).trim_end().to_string(), Vec::new()));
        } else if let Some((from, to)) = l.strip_prefix("@@ -").and_then(|l| l.split_once(" @@")?.0.split_once(" +")) {
            let range = |s: &str| {
                let (at, n) = s.split_once(',').unwrap_or((s, "1"));
                (at.parse().unwrap_or(0), n.parse().unwrap_or(0))
            };
            let (_, gone): (usize, usize) = range(from);
            let (at, added): (usize, usize) = range(to);
            (old, new) = (gone, added);
            if let Some((_, hunks)) = out.last_mut() {
                // Without added lines git names the line before.
                hunks.push(Hunk { at: if added == 0 { at } else { at.saturating_sub(1) }, added, ..Hunk::default() });
            }
        }
    }
    out
}

/// The items with a comment whose own code the hunks touch (not only that of an item inside it)
/// while they leave the comment alone.
fn stale(path: &str, text: &str, hunks: &[Hunk]) -> Vec<Item> {
    let lines: Vec<&str> = text.lines().collect();
    let items = items(path, text);
    let code = |i: usize| lines.get(i).is_some_and(|l| !l.trim().is_empty() && !is_comment(path, l));
    let mut touched = vec![false; items.len()];
    for h in hunks {
        let mut at: Vec<usize> = (h.at..h.at + h.added).filter(|&i| code(i)).collect();
        // Lines only taken out were before line `at`, so inside an item when the line above is too.
        if h.added == 0 && h.removed_code && h.at > 0 && items.iter().any(|i| i.start < h.at && h.at <= i.end) {
            at.push(h.at);
        }
        for line in at {
            if let Some((i, _)) = items.iter().enumerate().filter(|(_, i)| i.start <= line && line <= i.end).max_by_key(|(_, i)| i.start) {
                touched[i] = true;
            }
        }
    }
    let kept = |i: &Item| {
        !hunks.iter().any(|h| {
            let added = (h.at.max(i.comment)..(h.at + h.added).min(i.start)).any(|l| is_comment(path, lines[l]));
            added || (h.removed_comment && h.at <= i.start && h.at + h.added >= i.comment)
        })
    };
    items.iter().zip(touched).filter(|(i, t)| *t && i.comment_lines > 0 && kept(i)).map(|(i, _)| i.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEW: &str = "\
/// One.
fn a() {
    1;
}

/// Two.
struct B {
    x: u8,
}

/// Three.
fn c() {
    // Inside.
    3;
}
";

    fn names(hunks: &[Hunk]) -> Vec<String> {
        stale("a.rs", NEW, hunks).into_iter().map(|i| i.name).collect()
    }

    #[test]
    fn reads_the_hunks() {
        let diff = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -3 +3 @@ fn a() {\n--- x\n+    1;\n@@ -9,2 +8,0 @@ struct B {\n-    // y\n-    y: u8,\n";
        let first = Hunk { at: 2, added: 1, removed_code: true, ..Hunk::default() };
        let second = Hunk { at: 8, added: 0, removed_code: true, removed_comment: true };
        assert_eq!(hunks(diff), [("a.rs".to_string(), vec![first, second])]);
    }

    #[test]
    fn code_changed_under_an_unchanged_comment() {
        assert_eq!(names(&[Hunk { at: 2, added: 1, removed_code: true, ..Hunk::default() }]), ["fn a"]);
        // A field taken out of B.
        assert_eq!(names(&[Hunk { at: 8, added: 0, removed_code: true, ..Hunk::default() }]), ["struct B"]);
        // Only a comment inside c, and an item taken out between a and B.
        assert_eq!(names(&[Hunk { at: 12, added: 1, ..Hunk::default() }, Hunk { at: 4, added: 0, removed_code: true, removed_comment: true }]), [""; 0]);
    }

    #[test]
    fn a_comment_that_changed_too_is_left_out() {
        // The comment and the code in one hunk (a new function), in two, and a comment line taken out.
        assert_eq!(names(&[Hunk { at: 0, added: 4, ..Hunk::default() }]), [""; 0]);
        assert_eq!(names(&[Hunk { at: 10, added: 1, removed_comment: true, ..Hunk::default() }, Hunk { at: 13, added: 1, ..Hunk::default() }]), [""; 0]);
        assert_eq!(names(&[Hunk { at: 6, added: 0, removed_comment: true, ..Hunk::default() }, Hunk { at: 7, added: 1, ..Hunk::default() }]), [""; 0]);
    }
}
