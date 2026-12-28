//! The parse guard: outside input is parsed only in the loader (crates/gay-formats/src/load.rs
//! and its submodules in load/, crates/gay-formats/src/load_media.rs and its submodules in load_media/,
//! crates/gay-formats/src/load_archive.rs), where every kind has a fuzz case (fuzz/README.md).
//! clippy.toml lists the raw parsers as disallowed_methods; this fails on a call anywhere
//! else. An allow attribute would switch the lint off, so only the files below may have
//! one (each says why), and the calls clippy can't see (trait impls) are searched for.

use crate::steps::{Log, cmd};
use crate::util::{rust_files, slash};
use std::path::{Path, PathBuf};

const ALLOWED: &[&str] = &[
    "crates/gay-formats/src/load.rs", // the loader
    "crates/gay-formats/src/load_media.rs",
    "crates/gay-formats/src/load_archive.rs",
    "crates/gay-ys/src/core/state.rs", // ys::json/load; the http fuzz case covers it
    "crates/gay-ys/src/main.rs",   // the ysc CLI, a developer tool
    "build/notices.rs",            // cargo metadata's output
    "crates/gay-avg/src/lib.rs",   // a story IR (InputKind::Story; the story fuzz case covers it)
];

const LOADER: &[&str] = &["crates/gay-formats/src/load.rs", "crates/gay-formats/src/load_media.rs", "crates/gay-formats/src/load_archive.rs"];

/// The submodules of load.rs and load_media.rs (load/*.rs, load_media/*.rs),
/// part of the loader: they inherit its allow.
const LOADER_DIRS: &[&str] = &["crates/gay-formats/src/load/", "crates/gay-formats/src/load_media/"];

fn in_loader_dir(path: &str) -> bool {
    LOADER_DIRS.iter().any(|dir| path.starts_with(dir))
}

fn in_loader(path: &str) -> bool {
    LOADER.contains(&path) || in_loader_dir(path)
}

pub fn run(log: &mut Log) -> bool {
    let clippy = cmd(&[
        "cargo", "clippy", "--release", "--workspace", "--all-features", "--quiet", "--", "-A", "clippy::all", "-D",
        "clippy::disallowed_methods",
    ]);
    if !log.run(clippy) {
        return false;
    }
    let mut files: Vec<PathBuf> = Vec::new();
    for dir in ["crates", "build"] {
        rust_files(Path::new(dir), &mut files);
    }
    let mut switched_off = Vec::new();
    let mut raw = Vec::new();
    for f in &files {
        let path = slash(f);
        // Tests, and this file, which names the parsers to look for them.
        if path.contains("/tests/") || path.starts_with("crates/xtask/") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(f) else { continue };
        for (i, line) in text.lines().enumerate() {
            if !ALLOWED.contains(&path.as_str()) && !in_loader_dir(&path) && switches_lint_off(line) {
                switched_off.push(format!("{path}:{}:{line}", i + 1));
            }
            if !in_loader(&path) && raw_parser(line) {
                raw.push(format!("{path}:{}:{line}", i + 1));
            }
        }
    }
    if !switched_off.is_empty() {
        log.line("parse guard: the disallowed_methods lint is switched off outside the loader:");
        switched_off.iter().for_each(|h| log.line(h));
    }
    if !raw.is_empty() {
        log.line("parse guard: a raw parser clippy can't see; use crates/gay-formats/src/load.rs:");
        raw.iter().for_each(|h| log.line(h));
    }
    switched_off.is_empty() && raw.is_empty()
}

/// `allow(...)` or `expect(...)` naming clippy::disallowed_methods, clippy::all or clippy::style.
fn switches_lint_off(line: &str) -> bool {
    ["allow(", "expect("].iter().any(|open| {
        line.match_indices(open).any(|(at, _)| {
            let inner = &line[at + open.len()..];
            let inner = &inner[..inner.find(')').unwrap_or(inner.len())];
            ["clippy::disallowed_methods", "clippy::all", "clippy::style"].iter().any(|lint| {
                inner.match_indices(lint).any(|(i, _)| {
                    !inner[i + lint.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '_')
                })
            })
        })
    })
}

/// `parse::<Value>` (or `serde_json::Value`, spaces allowed) or `Decoder::try_from`.
fn raw_parser(line: &str) -> bool {
    line.contains("Decoder::try_from")
        || line.match_indices("parse::<").any(|(at, open)| {
            let rest = line[at + open.len()..].trim_start();
            let rest = rest.strip_prefix("serde_json::").unwrap_or(rest);
            rest.strip_prefix("Value").is_some_and(|r| r.trim_start().starts_with('>'))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_lint_switched_off() {
        assert!(switches_lint_off("#[allow(clippy::disallowed_methods)]"));
        assert!(switches_lint_off("#![expect(dead_code, clippy::all)]"));
        assert!(switches_lint_off("#[allow(clippy::style, reason = \"x\")]"));
        assert!(!switches_lint_off("#[allow(clippy::all_kinds)]"));
        assert!(!switches_lint_off("#[allow(clippy::too_many_arguments)]"));
        assert!(!switches_lint_off("#[allow(dead_code)] // clippy::all"));
    }

    #[test]
    fn finds_raw_parsers() {
        assert!(raw_parser("let v = s.parse::<Value>()?;"));
        assert!(raw_parser("s.parse::< serde_json::Value >()"));
        assert!(raw_parser("let d = Decoder::try_from(cursor)?;"));
        assert!(!raw_parser("s.parse::<f32>()"));
        assert!(!raw_parser("s.parse::<ValueKind>()"));
    }
}
