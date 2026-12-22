//! changelog.d/: one file per change waiting for the next release, so pull requests don't all
//! edit CHANGELOG.md's Unreleased section and conflict there (the way Vector's changelog.d/
//! works, after towncrier). `cargo xtask release` turns them into the new version's section
//! and deletes them; `cargo xtask check` reads them first (changelog.d/README.md says how
//! to write one).

use std::fs;

pub const DIR: &str = "changelog.d";
/// The kinds, in the order the release lists them.
const KINDS: &[&str] = &["breaking", "feature", "fix"];

/// One file: `<name>.<kind>.md`.
#[derive(Debug, PartialEq)]
pub struct Fragment {
    pub path: String,
    name: String,
    kind: usize,
    text: String,
}

/// Every fragment in changelog.d/ (none when there is no folder), or what is wrong with them.
pub fn read_all() -> Result<Vec<Fragment>, String> {
    let Ok(dir) = fs::read_dir(DIR) else { return Ok(Vec::new()) };
    let mut out = Vec::new();
    let mut problems = Vec::new();
    for e in dir.flatten() {
        let file = e.file_name().to_string_lossy().into_owned();
        if file == "README.md" || file.starts_with('.') {
            continue;
        }
        let path = format!("{DIR}/{file}");
        let text = fs::read_to_string(&path).map_err(|e| format!("reading {path}: {e}"))?;
        match parse(&file, &text) {
            Ok(f) => out.push(f),
            Err(why) => problems.push(format!("{path}: {why}")),
        }
    }
    if !problems.is_empty() {
        return Err(problems.join("\n"));
    }
    out.sort_by(|a, b| (a.kind, &a.name).cmp(&(b.kind, &b.name)));
    Ok(out)
}

fn parse(file: &str, text: &str) -> Result<Fragment, String> {
    let shape = || format!("name it <name>.<kind>.md, with a kind of {}, and a name of a-z, 0-9 and -", KINDS.join(", "));
    let stem = file.strip_suffix(".md").ok_or_else(shape)?;
    let (name, kind) = stem.rsplit_once('.').ok_or_else(shape)?;
    let kind = KINDS.iter().position(|k| *k == kind).ok_or_else(shape)?;
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') {
        return Err(shape());
    }
    let text = text.trim();
    if text.is_empty() {
        return Err("it is empty".into());
    }
    if text.starts_with("- ") || text.starts_with("* ") {
        return Err("write the entry without its leading `- `: the release makes each file one item".into());
    }
    if text.lines().any(|l| l.starts_with('#')) {
        return Err("no headings: the release puts the entry under the version's own".into());
    }
    if KINDS[kind] == "breaking" && !text.contains("**Breaking") {
        return Err("a breaking change says **Breaking** in its text, with what to change".into());
    }
    Ok(Fragment { path: format!("{DIR}/{file}"), name: name.to_string(), kind, text: text.to_string() })
}

/// The fragments as CHANGELOG entries: one `- ` item each, its later lines indented under it.
pub fn render(fragments: &[Fragment]) -> String {
    let mut out = String::new();
    for f in fragments {
        for (i, line) in f.text.lines().enumerate() {
            let line = line.trim_end();
            out += match (i, line.is_empty()) {
                (0, _) => "- ",
                (_, true) => "",
                _ => "  ",
            };
            out += line;
            out.push('\n');
        }
    }
    out
}

/// `cargo xtask check`'s step: every fragment has a good name and shape. OUT takes the lines.
pub fn check(out: &mut dyn FnMut(&str)) -> bool {
    match read_all() {
        Ok(f) => {
            out(&format!("{} change(s) in {DIR}/ for the next release", f.len()));
            true
        }
        Err(e) => {
            e.lines().for_each(&mut *out);
            out(&format!("(see {DIR}/README.md)"));
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_file() {
        let f = parse("lod-meshes.feature.md", "**LOD meshes.** A `mesh` takes\n`lod`.\n").unwrap();
        assert_eq!((f.name.as_str(), f.kind), ("lod-meshes", 1));
        assert_eq!(render(&[f]), "- **LOD meshes.** A `mesh` takes\n  `lod`.\n");
    }

    #[test]
    fn refuses_bad_files() {
        assert!(parse("lod.md", "x").is_err());
        assert!(parse("lod.feat.md", "x").is_err());
        assert!(parse("Lod_x.fix.md", "x").is_err());
        assert!(parse("lod.fix.md", "  \n").is_err());
        assert!(parse("lod.fix.md", "- **x**").is_err());
        assert!(parse("lod.fix.md", "## x\nmore").is_err());
        assert!(parse("lod.breaking.md", "**Gone.** It went.").is_err());
        assert!(parse("lod.breaking.md", "**Breaking: gone.** Use `x`.").is_ok());
    }

    #[test]
    fn keeps_paragraphs_inside_the_item() {
        let f = parse("a.fix.md", "**A.** One.\n\nTwo.").unwrap();
        assert_eq!(render(&[f]), "- **A.** One.\n\n  Two.\n");
    }
}
