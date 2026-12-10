//! `gay-engine fmt <game-dir|file.ys>... [--check]`: lay out YS files without
//! changing what they mean (crates/gay-ys-host/src/format.rs): trailing
//! whitespace, CRLF line ends and the end of the file. Each result is checked
//! to compile to the same code, or the file is left alone.

use anyhow::{Result, bail};
use std::path::{Path, PathBuf};

const USAGE: &str = "usage: gay-engine fmt <game-dir|file.ys>... [--check]
  Remove trailing whitespace, turn CRLF into LF and end each file with one newline,
  in a game's main.ys, src/*.ys, plugins/<name>/*.ys and tests/*.ys (or the files named).
  A change is kept only when the file compiles to the same code as before.
  --check   change nothing; list the files that would change and exit 1 if any";

pub fn run(args: impl Iterator<Item = String>) -> Result<()> {
    let mut targets: Vec<PathBuf> = Vec::new();
    let mut check = false;
    for a in args {
        match a.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            "--check" => check = true,
            s if s.starts_with('-') => bail!("unknown option {s}\n{USAGE}"),
            _ => targets.push(PathBuf::from(a)),
        }
    }
    if targets.is_empty() {
        bail!("fmt needs a game folder or a .ys file\n{USAGE}");
    }
    let mut files = Vec::new();
    for t in &targets {
        files.extend(ys_files(t)?);
    }
    let (mut changed, mut failed) = (0, 0);
    for f in &files {
        match format_file(f, check) {
            Ok(false) => {}
            Ok(true) => {
                changed += 1;
                println!("{} {}", if check { "would format" } else { "formatted" }, f.display());
            }
            Err(e) => {
                failed += 1;
                eprintln!("{}: {e}", f.display());
            }
        }
    }
    let s = |n: usize| if n == 1 { "" } else { "s" };
    let verb = if check { "would change" } else { "changed" };
    eprintln!("{} file{} checked, {changed} {verb}, {failed} left as they were", files.len(), s(files.len()));
    if failed > 0 || (check && changed > 0) {
        std::process::exit(1);
    }
    Ok(())
}

/// The YS files a target names: the file itself, or a game folder's.
fn ys_files(t: &Path) -> Result<Vec<PathBuf>> {
    if t.is_file() {
        return Ok(vec![t.to_path_buf()]);
    }
    if !t.join("main.ys").is_file() {
        bail!("{}: not a .ys file or a game folder (no main.ys)", t.display());
    }
    let mut out: Vec<PathBuf> = crate::files::code_paths(t).into_iter().map(|p| t.join(p)).collect();
    let mut tests: Vec<PathBuf> = std::fs::read_dir(t.join("tests"))
        .map(|d| d.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "ys")).collect())
        .unwrap_or_default();
    tests.sort();
    out.extend(tests);
    Ok(out)
}

/// Format one file; true when it changed (or would, with check).
fn format_file(path: &Path, check: bool) -> Result<bool> {
    let text = std::fs::read_to_string(path)?;
    let out = gay_ys_host::format::format(&text)?;
    if out == text {
        return Ok(false);
    }
    if !check {
        let tmp = path.with_extension("ys.fmt-tmp");
        std::fs::write(&tmp, &out)?;
        // Keep the file's permissions (the new file got the default ones).
        let kept = std::fs::metadata(path).and_then(|m| std::fs::set_permissions(&tmp, m.permissions())).and_then(|()| std::fs::rename(&tmp, path));
        if let Err(e) = kept {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.into());
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_a_game_folder_and_checks() {
        let dir = std::env::temp_dir().join(format!("gay-fmt-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::create_dir_all(dir.join("tests")).unwrap();
        std::fs::write(dir.join("main.ys"), "defn init(env): 1  \r\n\n\n").unwrap();
        std::fs::write(dir.join("src/a.ys"), "defn a(): 1\n").unwrap();
        std::fs::write(dir.join("tests/t.ys"), "x =: 1\t\n").unwrap();
        let files = ys_files(&dir).unwrap();
        assert_eq!(files.len(), 3, "{files:?}");
        assert!(format_file(&dir.join("main.ys"), true).unwrap());
        assert_eq!(std::fs::read_to_string(dir.join("main.ys")).unwrap(), "defn init(env): 1  \r\n\n\n", "--check writes nothing");
        let changed: Vec<bool> = files.iter().map(|f| format_file(f, false).unwrap()).collect();
        assert_eq!(changed, vec![true, false, true]);
        assert_eq!(std::fs::read_to_string(dir.join("main.ys")).unwrap(), "defn init(env): 1\n");
        assert_eq!(std::fs::read_to_string(dir.join("tests/t.ys")).unwrap(), "x =: 1\n");
        assert!(files.iter().all(|f| !format_file(f, true).unwrap()), "formatted twice is the same");
        assert!(ys_files(&dir.join("src")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
