//! `cargo xtask file-sizes [--update]`: keep source files small enough to read (see the
//! usage in main.rs and the head of scripts/file-sizes.txt).

use std::collections::BTreeMap;
use std::fs;
use std::process::Command;

const LIMIT: usize = 1500;
const LIST: &str = "scripts/file-sizes.txt";
const KINDS: &[&str] = &["*.rs", "*.ys", "*.js", "*.mjs", "*.py", "*.sh"];

/// A listed file: the most lines it may have, and its reason (`# why`) when it is an exception.
struct Allowed {
    lines: usize,
    why: String,
}

pub fn run(args: &[String]) -> Result<bool, String> {
    let update = match args {
        [] => false,
        [a] if a == "--update" => true,
        [a, ..] => return Err(format!("file-sizes: unknown argument: {a}")),
    };
    let text = fs::read_to_string(LIST).map_err(|e| format!("reading {LIST}: {e}"))?;
    let (header, allowed) = parse_list(&text)?;
    let sizes = sizes()?;

    if update {
        let mut out = header;
        for (path, a) in &allowed {
            let n = sizes.get(path).copied().unwrap_or(0);
            if n <= LIMIT {
                continue;
            }
            let n = n.min(a.lines);
            out.push_str(&format!("{n} {path}"));
            if !a.why.is_empty() {
                out.push_str(&format!("  {}", a.why));
            }
            out.push('\n');
        }
        fs::write(LIST, out).map_err(|e| format!("writing {LIST}: {e}"))?;
        println!("updated {LIST}");
        return Ok(true);
    }

    let problems = check(&sizes, &allowed);
    for p in &problems {
        println!("{p}");
    }
    if problems.is_empty() {
        println!("every code file is within its limit ({} bigger files listed in {LIST})", allowed.len());
    }
    Ok(problems.is_empty())
}

/// The list's comment lines (kept by --update) and its entries by path.
fn parse_list(text: &str) -> Result<(String, BTreeMap<String, Allowed>), String> {
    let mut header = String::new();
    let mut allowed = BTreeMap::new();
    for line in text.lines() {
        if line.starts_with('#') {
            header.push_str(line);
            header.push('\n');
            continue;
        }
        let mut words = line.split_whitespace();
        let (Some(n), Some(path)) = (words.next(), words.next()) else { continue };
        let lines = n.parse().map_err(|_| format!("{LIST}: not a number of lines: {line}"))?;
        let why = words.collect::<Vec<_>>().join(" ");
        allowed.insert(path.to_string(), Allowed { lines, why });
    }
    Ok((header, allowed))
}

/// Lines in every tracked code file, vendored code aside.
fn sizes() -> Result<BTreeMap<String, usize>, String> {
    let out = Command::new("git")
        .args(["ls-files", "-z"])
        .args(KINDS)
        .output()
        .map_err(|e| format!("running git ls-files: {e}"))?;
    if !out.status.success() {
        return Err("git ls-files failed".into());
    }
    let mut sizes = BTreeMap::new();
    for path in out.stdout.split(|&b| b == 0).filter(|p| !p.is_empty()) {
        let path = String::from_utf8_lossy(path).into_owned();
        if path.starts_with("vendor/") || path.contains("/vendor/") {
            continue;
        }
        // A file deleted but not yet committed is still listed.
        let Ok(bytes) = fs::read(&path) else { continue };
        sizes.insert(path, bytes.iter().filter(|&&b| b == b'\n').count());
    }
    Ok(sizes)
}

fn check(sizes: &BTreeMap<String, usize>, allowed: &BTreeMap<String, Allowed>) -> Vec<String> {
    let mut problems = Vec::new();
    for (path, &n) in sizes {
        match allowed.get(path) {
            Some(a) if n > a.lines => problems.push(if a.why.is_empty() {
                format!(
                    "{path}: {n} lines, more than the {} allowed in {LIST}: put new code in a file of its own; \
                     for a small fix, raise the number in the list and say so in the pull request",
                    a.lines
                )
            } else {
                format!(
                    "{path}: {n} lines, more than the {} allowed in {LIST} (an exception: {}); raise its number \
                     in the list if it still reads better whole, and say why in the pull request",
                    a.lines,
                    a.why.trim_start_matches('#').trim_start()
                )
            }),
            Some(_) => {}
            None if n > LIMIT => problems.push(format!(
                "{path}: {n} lines, over the {LIMIT}-line limit: split it by topic, or list it in {LIST} with a \
                 reason (`LINES PATH  # why`) if it is one thing that reads better whole"
            )),
            None => {}
        }
    }
    for path in allowed.keys() {
        let n = sizes.get(path).copied().unwrap_or(0);
        if n <= LIMIT {
            problems.push(format!(
                "{path}: {n} lines, back under {LIMIT}: run `cargo xtask file-sizes --update` to drop it from {LIST}"
            ));
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(text: &str) -> BTreeMap<String, Allowed> {
        parse_list(text).unwrap().1
    }

    #[test]
    fn reads_entries_and_reasons() {
        let (header, a) = parse_list("# head\n2000 a.rs\n1800 b.rs  # one parser\n").unwrap();
        assert_eq!(header, "# head\n");
        assert_eq!(a["a.rs"].lines, 2000);
        assert_eq!(a["a.rs"].why, "");
        assert_eq!(a["b.rs"].why, "# one parser");
    }

    #[test]
    fn flags_growth_new_big_files_and_shrunk_entries() {
        let allowed = list("2000 a.rs\n1800 b.rs  # one parser\n1600 c.rs\n");
        let sizes: BTreeMap<String, usize> =
            [("a.rs", 2001), ("b.rs", 1800), ("c.rs", 1400), ("d.rs", 1501), ("e.rs", 1500)]
                .into_iter()
                .map(|(p, n)| (p.to_string(), n))
                .collect();
        let p = check(&sizes, &allowed);
        assert_eq!(p.len(), 3, "{p:?}");
        assert!(p[0].starts_with("a.rs: 2001 lines, more than the 2000"));
        assert!(p[1].starts_with("d.rs: 1501 lines, over the 1500-line limit"));
        assert!(p[2].starts_with("c.rs: 1400 lines, back under 1500"));
    }
}
