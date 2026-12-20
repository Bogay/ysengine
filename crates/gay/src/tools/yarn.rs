//! `gay yarn tag <game-dir> [--check]` and `gay yarn strings <game-dir>`: line ids
//! and the string table of a game's `dialogue/*.yarn` by hand (#395). The work is
//! in crates/gay-yarn/src/ids.rs; this reads and writes the files.

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

const USAGE: &str = "usage: gay yarn tag <game-dir> [--check]
       gay yarn strings <game-dir>
  tag      add a #line:<id> tag to every line and option in dialogue/*.yarn that has no #line:
           or #shadow: tag, in place; the ids (<file>_<n>) are unique across the game's files.
           --check  change nothing; list the files that lack ids and exit 1 if any
  strings  print the dialogue: section of a string table (lang/<locale>.yaml) from the lines'
           ids: dialogue.<file>.<id> keys with the text as the script has it (a #shadow: line from
           another file gets a key under its own file). Lines with no id are left out (a note
           on stderr).";

pub fn run(args: impl Iterator<Item = String>) -> Result<()> {
    let (mut sub, mut dir, mut check) = (None, None, false);
    for a in args {
        match a.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            "--check" => check = true,
            s if s.starts_with('-') => bail!("unknown option {s}\n{USAGE}"),
            _ if sub.is_none() => sub = Some(a),
            _ if dir.is_none() => dir = Some(PathBuf::from(a)),
            _ => bail!("unexpected argument {a}\n{USAGE}"),
        }
    }
    let (Some(sub), Some(dir)) = (sub, dir) else { bail!("yarn needs tag or strings, and a game folder\n{USAGE}") };
    match sub.as_str() {
        "tag" => tag(&dir, check),
        "strings" if check => bail!("--check is for yarn tag\n{USAGE}"),
        "strings" => strings(&dir),
        other => bail!("unknown yarn command {other}\n{USAGE}"),
    }
}

/// `dialogue/*.yarn` as `(name, path, text)`, in name order.
fn read_files(dir: &Path) -> Result<Vec<(String, PathBuf, String)>> {
    let d = dir.join("dialogue");
    let entries = std::fs::read_dir(&d).with_context(|| format!("reading {}", d.display()))?;
    let mut files = Vec::new();
    for e in entries.flatten() {
        let p = e.path();
        let Some(name) = p.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".yarn")) else { continue };
        if name.is_empty() || !p.is_file() {
            continue;
        }
        let text = std::fs::read_to_string(&p).with_context(|| format!("reading {}", p.display()))?;
        files.push((name.to_string(), p, text));
    }
    if files.is_empty() {
        bail!("{}: no .yarn files", d.display());
    }
    files.sort();
    Ok(files)
}

fn texts(files: &[(String, PathBuf, String)]) -> Vec<(String, String)> {
    files.iter().map(|(n, _, t)| (n.clone(), t.clone())).collect()
}

/// Write `text` to a temp file next to `path`, then rename it over `path`, so
/// a crash or a full disk never leaves a half-written script.
fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = path.with_file_name(format!(".{name}.tmp{}", std::process::id()));
    let result = (|| {
        std::fs::write(&tmp, text)?;
        if let Ok(meta) = std::fs::metadata(path) {
            std::fs::set_permissions(&tmp, meta.permissions())?;
        }
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

fn tag(dir: &Path, check: bool) -> Result<()> {
    let files = read_files(dir)?;
    let done = gay_yarn::ids::tag(&texts(&files)).map_err(|e| anyhow::anyhow!(gay_yarn::report(&e)))?;
    let mut total = 0;
    for ((name, path, old), t) in files.iter().zip(&done) {
        if !t.skipped.is_empty() {
            let list: Vec<String> = t.skipped.iter().map(|l| l.to_string()).collect();
            eprintln!("{}: no id for line {}: its text ends in a lone \\, so a tag after it would change it (write \\\\ or move the \\)", gay_yarn::file_label(name), list.join(", "));
        }
        if t.added == 0 {
            continue;
        }
        total += t.added;
        let label = gay_yarn::file_label(name);
        if check {
            println!("{label}: {} line{} without an id", t.added, if t.added == 1 { "" } else { "s" });
        } else {
            debug_assert_ne!(&t.text, old);
            write_atomic(path, &t.text).with_context(|| format!("writing {}", path.display()))?;
            println!("{label}: {} id{} added", t.added, if t.added == 1 { "" } else { "s" });
        }
    }
    if total == 0 {
        eprintln!("every line has an id");
    } else if check {
        eprintln!("{total} lines without an id: run gay yarn tag {}", dir.display());
        std::process::exit(1);
    }
    Ok(())
}

fn strings(dir: &Path) -> Result<()> {
    let files = read_files(dir)?;
    let s = gay_yarn::ids::strings(&texts(&files)).map_err(|e| anyhow::anyhow!(gay_yarn::report(&e)))?;
    for c in &s.clashes {
        eprintln!("{c}");
    }
    if !s.skipped.is_empty() {
        let list: Vec<String> = s.skipped.iter().take(5).map(|(f, l)| format!("{f}:{l}")).collect();
        let more = if s.skipped.len() > 5 { format!(", ... {} more", s.skipped.len() - 5) } else { String::new() };
        eprintln!("{} lines have no #line: id and are left out ({}{more}): run gay yarn tag {}", s.skipped.len(), list.join(", "), dir.display());
    }
    print!("{}", s.yaml);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_checks_and_prints_strings() {
        let dir = std::env::temp_dir().join(format!("gay-yarn-tag-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("dialogue")).unwrap();
        std::fs::write(dir.join("dialogue/a.yarn"), "title: A\n---\nHi\n===\n").unwrap();
        std::fs::write(dir.join("dialogue/notes.txt"), "not a script").unwrap();
        let files = read_files(&dir).unwrap();
        assert_eq!(files.len(), 1);
        tag(&dir, false).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("dialogue/a.yarn")).unwrap(), "title: A\n---\nHi #line:a_1\n===\n");
        assert_eq!(gay_yarn::ids::missing("a", &std::fs::read_to_string(dir.join("dialogue/a.yarn")).unwrap()).unwrap(), 0);
        // No temp file is left behind.
        assert_eq!(std::fs::read_dir(dir.join("dialogue")).unwrap().count(), 2);
        assert!(read_files(&dir.join("nowhere")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
