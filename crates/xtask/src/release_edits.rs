//! The file edits of `cargo xtask release`: CHANGELOG's Unreleased section becomes the new
//! version, and every in-repo version number moves to it. Each function takes a file's text
//! and returns the new text, so the tests below need no repo.

/// A version as three numbers.
pub type Version = (u64, u64, u64);

pub fn parse_version(s: &str) -> Option<Version> {
    let mut it = s.split('.').map(|p| if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) { None } else { p.parse().ok() });
    let v = (it.next()??, it.next()??, it.next()??);
    it.next().is_none().then_some(v)
}

/// The version to release: X.Y.Z (a leading v is dropped), or the next patch, minor or major
/// one after CURRENT.
pub fn next_version(current: Version, target: &str) -> Result<Version, String> {
    let (ma, mi, pa) = current;
    let v = match target {
        "patch" => (ma, mi, pa + 1),
        "minor" => (ma, mi + 1, 0),
        "major" => (ma + 1, 0, 0),
        t => parse_version(t.strip_prefix('v').unwrap_or(t))
            .ok_or_else(|| format!("version must look like 1.2.3 (or patch, minor, major), not {t}"))?,
    };
    if v <= current {
        return Err(format!("{} is not newer than the current version {}", show(v), show(current)));
    }
    Ok(v)
}

pub fn show(v: Version) -> String {
    format!("{}.{}.{}", v.0, v.1, v.2)
}

/// `## Unreleased` keeps its place, empty, and its entries move under `## NEW (DATE)`.
pub fn changelog(log: &str, new: &str, date: &str) -> Result<String, String> {
    let lines: Vec<&str> = log.split_inclusive('\n').collect();
    let start = lines
        .iter()
        .position(|l| l.trim_end() == "## Unreleased")
        .ok_or("CHANGELOG.md has no '## Unreleased' section followed by an older version")?;
    let end = (start + 1..lines.len())
        .find(|&i| lines[i].starts_with("## "))
        .ok_or("CHANGELOG.md has no '## Unreleased' section followed by an older version")?;
    let body: String = lines[start + 1..end].concat();
    if body.trim().is_empty() {
        return Err("CHANGELOG.md's Unreleased section is empty: nothing to release".into());
    }
    let heading = format!("## {new}");
    if lines.iter().any(|l| l.strip_prefix(&heading).is_some_and(|r| !r.starts_with(|c: char| c.is_alphanumeric() || c == '.'))) {
        return Err(format!("CHANGELOG.md already has a {new} section"));
    }
    Ok(format!(
        "{}## Unreleased\n\n## {new} ({date})\n\n{}\n\n{}",
        lines[..start].concat(),
        body.trim_matches('\n'),
        lines[end..].concat()
    ))
}

/// A Cargo.toml's [package] name and version, and the version line's byte range.
pub fn cargo_package(toml: &str) -> Option<(String, String, std::ops::Range<usize>)> {
    let mut in_package = false;
    let (mut name, mut version) = (None, None);
    let mut at = 0;
    for line in toml.split_inclusive('\n') {
        let t = line.trim_end();
        if t.starts_with('[') {
            if in_package {
                break;
            }
            in_package = t == "[package]";
        } else if in_package {
            if let Some(v) = quoted_value(t, "name") {
                name.get_or_insert(v);
            } else if let Some(v) = quoted_value(t, "version") {
                version.get_or_insert((v, at..at + t.len()));
            }
        }
        at += line.len();
    }
    let (v, range) = version?;
    Some((name?, v, range))
}

/// The value of a `KEY = "value"` line (spaces around = as Cargo writes them).
fn quoted_value(line: &str, key: &str) -> Option<String> {
    let rest = line.strip_prefix(key)?.strip_prefix(" = \"")?;
    Some(rest.strip_suffix('"')?.to_string())
}

/// In a Cargo.lock, the in-repo packages NAMES (blocks with no `source` line) at OLD move to NEW.
pub fn cargo_lock(lock: &str, names: &[String], old: &str, new: &str) -> String {
    let mut out = String::with_capacity(lock.len());
    let mut block: Vec<&str> = Vec::new();
    let flush = |block: &mut Vec<&str>, out: &mut String| {
        let name = block.iter().find_map(|l| quoted_value(l.trim_end(), "name"));
        let ours = name.is_some_and(|n| names.contains(&n)) && !block.iter().any(|l| l.starts_with("source = "));
        for l in block.drain(..) {
            if ours && l.trim_end() == format!("version = \"{old}\"") {
                out.push_str(&format!("version = \"{new}\"\n"));
            } else {
                out.push_str(l);
            }
        }
    };
    for line in lock.split_inclusive('\n') {
        if line.trim_end() == "[[package]]" {
            flush(&mut block, &mut out);
        }
        block.push(line);
    }
    flush(&mut block, &mut out);
    out
}

/// editors/vscode's package.json (its top `"version"`) or package-lock.json (that and the
/// one in `packages[""]`). None when neither is at OLD.
pub fn npm_package(text: &str, old: &str, new: &str) -> Option<String> {
    let top = format!("  \"version\": \"{old}\",");
    let inner = format!("      \"version\": \"{old}\",");
    let mut lines: Vec<String> = text.split_inclusive('\n').map(String::from).collect();
    let mut changed = false;
    if let Some(i) = lines.iter().position(|l| l.trim_end_matches('\n') == top) {
        lines[i] = lines[i].replace(old, new);
        changed = true;
    }
    // packages[""]: from its `    "": {` line to the `    }` that closes it.
    if let Some(start) = lines.iter().position(|l| l.trim_end() == "    \"\": {") {
        let end = (start..lines.len()).find(|&i| lines[i].starts_with("    }")).unwrap_or(lines.len());
        if let Some(i) = (start..end).find(|&i| lines[i].trim_end_matches('\n') == inner) {
            lines[i] = lines[i].replace(old, new);
            changed = true;
        }
    }
    changed.then(|| lines.concat())
}

/// `engine: "X.Y"` lines (at INDENT) name the new release line, MAJOR.MINOR; FIRST_ONLY
/// changes only the first.
pub fn engine_line(text: &str, indent: &str, line: &str, first_only: bool) -> String {
    let mut done = false;
    text.split_inclusive('\n')
        .map(|l| {
            let body = l.trim_end_matches('\n');
            let is_engine = body
                .strip_prefix(indent)
                .and_then(|r| r.strip_prefix("engine: \""))
                .and_then(|r| r.strip_suffix('"'))
                .is_some_and(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit() || b == b'.'));
            if is_engine && !(first_only && done) {
                done = true;
                format!("{indent}engine: \"{line}\"{}", &l[body.len()..])
            } else {
                l.to_string()
            }
        })
        .collect()
}

/// Config keys added since the last release arrive in this one: rows read
/// `key("name", Type::X, UNRELEASED, "doc")` (crates/gay-formats/src/config_keys.rs).
pub fn config_keys(text: &str, new: &str) -> String {
    text.split_inclusive('\n')
        .map(|l| match unreleased_at(l) {
            Some(at) => format!("{}\"{new}\"{}", &l[..at], &l[at + "UNRELEASED".len()..]),
            None => l.to_string(),
        })
        .collect()
}

/// Where UNRELEASED stands in a `key("name", Type::X, UNRELEASED` row.
fn unreleased_at(line: &str) -> Option<usize> {
    let k = line.find("key(\"")?;
    let rest = &line[k + 5..];
    let name_len = rest.find('"')?;
    if name_len == 0 || !rest[..name_len].bytes().all(|b| b.is_ascii_lowercase() || b == b'-') {
        return None;
    }
    let rest = rest[name_len..].strip_prefix("\", Type::")?;
    let ty_len = rest.find(|c: char| !(c.is_alphanumeric() || c == '_'))?;
    let rest = rest[ty_len..].strip_prefix(", ")?;
    let after = rest.strip_prefix("UNRELEASED")?;
    if after.starts_with(|c: char| c.is_alphanumeric() || c == '_') {
        return None;
    }
    Some(line.len() - rest.len())
}

/// A short diff for --dry-run: the changed lines when the line count stayed the same,
/// otherwise the changed middle between the common start and end.
pub fn short_diff(path: &str, before: &str, after: &str) -> Vec<String> {
    let a: Vec<&str> = before.lines().collect();
    let b: Vec<&str> = after.lines().collect();
    let mut out = vec![format!("--- a/{path}"), format!("+++ b/{path}")];
    if a.len() == b.len() {
        for (i, (x, y)) in a.iter().zip(&b).enumerate() {
            if x != y {
                out.push(format!("@@ line {} @@", i + 1));
                out.push(format!("-{x}"));
                out.push(format!("+{y}"));
            }
        }
    } else {
        let pre = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
        let suf = a[pre..].iter().rev().zip(b[pre..].iter().rev()).take_while(|(x, y)| x == y).count();
        out.push(format!("@@ line {} @@", pre + 1));
        out.extend(a[pre..a.len() - suf].iter().map(|l| format!("-{l}")));
        out.extend(b[pre..b.len() - suf].iter().map(|l| format!("+{l}")));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(parse_version("0.4.0"), Some((0, 4, 0)));
        assert_eq!(parse_version("0.4"), None);
        assert_eq!(parse_version("0.4.0.1"), None);
        assert_eq!(parse_version("0.x.0"), None);
        assert_eq!(next_version((0, 4, 2), "patch"), Ok((0, 4, 3)));
        assert_eq!(next_version((0, 4, 2), "minor"), Ok((0, 5, 0)));
        assert_eq!(next_version((0, 4, 2), "major"), Ok((1, 0, 0)));
        assert_eq!(next_version((0, 4, 2), "v0.10.0"), Ok((0, 10, 0)));
        assert!(next_version((0, 4, 2), "0.4.2").is_err());
        assert!(next_version((0, 4, 2), "0.3.9").is_err());
        assert!(next_version((0, 4, 2), "next").is_err());
    }

    #[test]
    fn changelog_moves_unreleased() {
        let log = "# Changelog\n\n## Unreleased\n\n- a\n- b\n\n## 0.4.0 (2026-12-12)\n\n- old\n";
        assert_eq!(
            changelog(log, "0.5.0", "2026-12-20").unwrap(),
            "# Changelog\n\n## Unreleased\n\n## 0.5.0 (2026-12-20)\n\n- a\n- b\n\n## 0.4.0 (2026-12-12)\n\n- old\n"
        );
        assert!(changelog("## Unreleased\n\n\n## 0.4.0\n", "0.5.0", "d").unwrap_err().contains("empty"));
        assert!(changelog("## Unreleased\n- a\n", "0.5.0", "d").is_err());
        assert!(changelog("## Unreleased\n- a\n## 0.5.0 (x)\n", "0.5.0", "d").unwrap_err().contains("already"));
        assert!(changelog("## Unreleased\n- a\n## 0.5.0.1 (x)\n", "0.5.0", "d").is_ok());
    }

    #[test]
    fn cargo_files() {
        let toml = "[package]\nname = \"gay-ys\"\nversion = \"0.4.0\"\n\n[dependencies]\nversion = \"9\"\n";
        let (name, v, r) = cargo_package(toml).unwrap();
        assert_eq!((name.as_str(), v.as_str()), ("gay-ys", "0.4.0"));
        assert_eq!(&toml[r], "version = \"0.4.0\"");
        assert_eq!(cargo_package("[workspace]\nmembers = []\n"), None);
        let lock = "[[package]]\nname = \"gay-ys\"\nversion = \"0.4.0\"\n\n[[package]]\nname = \"serde\"\nversion = \"0.4.0\"\nsource = \"registry\"\n";
        let out = cargo_lock(lock, &["gay-ys".into(), "serde".into()], "0.4.0", "0.5.0");
        assert_eq!(out, lock.replacen("0.4.0", "0.5.0", 1));
    }

    #[test]
    fn npm_files() {
        let lock = "{\n  \"name\": \"x\",\n  \"version\": \"0.4.0\",\n  \"packages\": {\n    \"\": {\n      \"name\": \"x\",\n      \"version\": \"0.4.0\",\n    },\n    \"node_modules/y\": {\n      \"version\": \"0.4.0\",\n    }\n  }\n}\n";
        let out = npm_package(lock, "0.4.0", "0.5.0").unwrap();
        assert_eq!(out.matches("0.5.0").count(), 2);
        assert!(out.contains("node_modules/y\": {\n      \"version\": \"0.4.0\""));
        assert_eq!(npm_package(lock, "0.3.0", "0.5.0"), None);
    }

    #[test]
    fn engine_lines_and_config_keys() {
        assert_eq!(engine_line("name: a\nengine: \"0.4\"\n", "", "0.5", false), "name: a\nengine: \"0.5\"\n");
        assert_eq!(engine_line("  engine: \"0.4\"\n  engine: \"0.4\"\n", "  ", "0.5", true), "  engine: \"0.5\"\n  engine: \"0.4\"\n");
        assert_eq!(engine_line("engine: \"latest\"\n", "", "0.5", false), "engine: \"latest\"\n");
        let keys = "    key(\"id\", Type::Text, UNRELEASED, \"doc\"),\n    key(\"x\", Type::Num, \"0.3.0\", \"d\"),\n    /// or [`UNRELEASED`]\n";
        assert_eq!(
            config_keys(keys, "0.5.0"),
            keys.replacen("UNRELEASED, \"doc\"", "\"0.5.0\", \"doc\"", 1)
        );
    }

    #[test]
    fn diffs() {
        let d = short_diff("a", "x\ny\nz\n", "x\nY\nz\n");
        assert_eq!(d[2..], ["@@ line 2 @@", "-y", "+Y"]);
        let d = short_diff("a", "x\nz\n", "x\nnew\nz\n");
        assert_eq!(d[2..], ["@@ line 2 @@", "+new"]);
    }
}
