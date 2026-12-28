//! The plugin against git: many small files changed on two sides at random,
//! merged by `git merge-tree` (git 2.38 or later), which merges as GitHub does.

use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;

use conflict::conflicts;

/// A small random generator, so that a failure comes back.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) as usize % n
    }

    /// Lines of a few kinds, so that some repeat as in code.
    fn line(&mut self) -> String {
        match self.below(3) {
            0 => String::from("}\n"),
            1 => format!("  call {}\n", self.below(6)),
            _ => format!("line {}\n", self.below(1000)),
        }
    }

    fn edit(&mut self, base: &[String]) -> Vec<String> {
        let mut out = base.to_vec();
        for _ in 0..=self.below(3) {
            let at = self.below(out.len() + 1);
            let gone = self.below(4).min(out.len() - at);
            let new: Vec<String> = (0..self.below(4)).map(|_| self.line()).collect();
            out.splice(at..at + gone, new);
        }
        out
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@example.com"]).args(args).current_dir(dir).output().expect("git runs");
    assert!(out.status.code().is_some_and(|c| c < 2), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).expect("text")
}

fn commit(dir: &Path, files: &[String], branch: &str) {
    for (i, text) in files.iter().enumerate() {
        std::fs::write(dir.join(format!("f{i}")), text).expect("written");
    }
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-qm", branch]);
}

/// The first line of ours in each conflict git wrote into a merged file, and how many of ours it has.
fn marked(merged: &str) -> Vec<(usize, usize)> {
    let (mut found, mut line, mut start, mut inside) = (Vec::new(), 0, 0, None);
    for l in merged.lines() {
        if l.starts_with("<<<<<<< ") {
            (start, inside) = (line, Some(true));
        } else if l == "=======" {
            found.push((start, line - start));
            inside = Some(false);
        } else if l.starts_with(">>>>>>> ") {
            inside = None;
        } else if inside != Some(false) {
            line += 1;
        }
    }
    found
}

#[test]
fn as_git_merges() {
    const FILES: usize = 3000;
    let dir = std::env::temp_dir().join(format!("conflict-git-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a folder");
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let (mut base, mut ours, mut theirs) = (Vec::new(), Vec::new(), Vec::new());
    for i in 0..FILES {
        let mut text: Vec<String> = (0..rng.below(40)).map(|_| rng.line()).collect();
        // Only the first line of each file is its own: git must not take one for a renamed other.
        text.insert(0, format!("file {i}\n"));
        ours.push(rng.edit(&text).concat());
        theirs.push(rng.edit(&text).concat());
        base.push(text.concat());
    }
    git(&dir, &["init", "-q", "-b", "base"]);
    commit(&dir, &base, "base");
    git(&dir, &["checkout", "-qb", "ours"]);
    commit(&dir, &ours, "ours");
    git(&dir, &["checkout", "-qb", "theirs", "base"]);
    commit(&dir, &theirs, "theirs");
    let said = git(&dir, &["merge-tree", "--write-tree", "--name-only", "ours", "theirs"]);
    let mut parts = said.lines();
    let tree = parts.next().expect("a tree").to_owned();
    let git_says: std::collections::HashSet<&str> = parts.take_while(|l| !l.is_empty()).collect();
    git(&dir, &["checkout", "-q", "-f", "ours"]);
    git(&dir, &["read-tree", "-u", "--reset", &tree]);

    let mut wrong = String::new();
    let (mut conflicted, mut other_size, mut differ) = (0, 0, 0);
    for i in 0..FILES {
        let name = format!("f{i}");
        let got = conflicts(&base[i], &ours[i], &theirs[i]);
        if got.is_empty() == git_says.contains(name.as_str()) {
            differ += 1;
            writeln!(wrong, "{name}: got {got:?}, git says conflict: {}", got.is_empty()).expect("written");
            continue;
        }
        if got.is_empty() {
            continue;
        }
        conflicted += 1;
        // Git counts the lines it merged from theirs too: take the first place of each file, and the number of lines there.
        let merged = std::fs::read_to_string(dir.join(&name)).expect("the merged file");
        let want = marked(&merged);
        if want.first().map(|w| w.1) != got.first().map(|r| r.len()) {
            other_size += 1;
        }
    }
    println!("{conflicted} of {FILES} conflict; {other_size} of their first places have another size than git's; {differ} files merge another way");
    std::fs::remove_dir_all(&dir).expect("removed");
    // A line added or taken out between equal ones can be any of them, and git's
    // choice isn't always the diff's here: then two changes touch or they don't.
    assert!(differ * 500 <= FILES, "{wrong}");
    assert!(other_size * 10 <= conflicted);
    assert!(conflicted > FILES / 20 && conflicted < FILES);
}

#[test]
fn places() {
    let base = "a\nb\nc\nd\ne\nf\ng\n";
    let theirs = "a\nB\nc\nd\ne\nF\ng\n";
    assert_eq!(conflicts(base, "a\nb\nc\nD\ne\nf\ng\n", theirs), []);
    assert_eq!(conflicts(base, "a\nx\ny\nc\nd\ne\nf\ng\n", theirs), [1..3]);
    // Moved down by lines added before it; changed alike on both sides.
    assert_eq!(conflicts(base, "0\na\nB\nc\nd\ne\nx\ng\n", theirs), [6..7]);
    // Gone from ours: nothing there, before line 2.
    assert_eq!(conflicts(base, "a\nc\nd\ne\nf\ng\n", theirs), [1..1]);
    // Both added the file.
    assert_eq!(conflicts("", "x\n", "y\n"), [0..1]);
    assert_eq!(conflicts("", "x\n", "x\n"), []);
}
