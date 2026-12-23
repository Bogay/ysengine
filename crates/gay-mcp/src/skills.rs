//! Skills: instructions an agent loads when it needs them, served by the protocol's skills
//! extension (`io.modelcontextprotocol/skills`) and as plain resources. The game's are the folders
//! `skills/<name>/` with a `SKILL.md`; the engine adds its own, which one of the same name in the
//! game replaces.

use base64::Engine;
use rmcp::model::{CacheScope, ReadResourceResult, ResourceContents, Skill, SkillFrontmatter, SkillResource, SkillResources};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

/// The engine's own.
const OURS: &[(&str, &str)] = &[("play-testing", include_str!("../skills/play-testing/SKILL.md"))];
/// The protocol's limits for one skill, which every client takes.
const MOST_FILES: usize = 512;
const MOST_BYTES: u64 = 16 << 20;

#[derive(Default)]
pub struct Skills {
    pub all: Vec<Skill>,
    /// Folders in `skills/` that can't be served, and why.
    pub problems: Vec<String>,
    /// Every file, by its address.
    files: BTreeMap<String, Vec<u8>>,
}

impl Skills {
    /// The engine's skills and those in the game folder `dir`.
    pub fn load(dir: &Path) -> Skills {
        let mut s = Skills::default();
        let mut names: Vec<String> = std::fs::read_dir(dir.join("skills")).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| !n.starts_with('.')).collect();
        names.sort();
        for (name, text) in OURS.iter().filter(|(n, _)| !names.iter().any(|x| x == n)) {
            s.add(name, vec![("SKILL.md".into(), text.as_bytes().to_vec())]);
        }
        for name in &names {
            let (mut files, mut room) = (Vec::new(), MOST_BYTES);
            match gather(&dir.join("skills").join(name), "", &mut files, &mut room) {
                Ok(()) => s.add(name, files),
                Err(e) => s.problems.push(format!("skills/{name} is left out: {e}.")),
            }
        }
        s
    }

    fn add(&mut self, name: &str, files: Vec<(String, Vec<u8>)>) {
        match entry(name, &files) {
            Ok(k) => {
                self.files.extend(files.into_iter().map(|(path, bytes)| (address(name, &path), bytes)));
                self.all.push(k);
            }
            Err(e) => self.problems.push(format!("skills/{name} is left out: {e}.")),
        }
    }

    /// One file of a skill.
    pub fn read(&self, uri: &str) -> Option<ReadResourceResult> {
        let bytes = self.files.get(uri)?;
        let contents = match std::str::from_utf8(bytes) {
            Ok(t) => ResourceContents::text(t, uri).with_mime_type(if uri.ends_with(".md") { "text/markdown" } else { "text/plain" }),
            Err(_) => ResourceContents::blob(base64::engine::general_purpose::STANDARD.encode(bytes), uri).with_mime_type("application/octet-stream"),
        };
        Some(ReadResourceResult::new(vec![contents]).with_ttl_ms(0).with_cache_scope(CacheScope::Private))
    }
}

/// `skill://<name>/<path>`, with what an address can't have as `%XX`.
fn address(name: &str, path: &str) -> String {
    let mut s = format!("skill://{name}/");
    for b in path.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => s.push(b as char),
            _ => s.push_str(&format!("%{b:02X}")),
        }
    }
    s
}

/// The files below `dir`, without hidden ones, links (one could lead out of the game) and pipes.
fn gather(dir: &Path, below: &str, files: &mut Vec<(String, Vec<u8>)>, room: &mut u64) -> Result<(), String> {
    let bad = |e: std::io::Error| format!("reading {}: {e}", dir.display());
    let mut found: Vec<_> = std::fs::read_dir(dir).map_err(bad)?.flatten().collect();
    found.sort_by_key(|e| e.file_name());
    for e in found {
        let name = e.file_name().to_string_lossy().into_owned();
        let kind = e.file_type().map_err(bad)?;
        if name.starts_with('.') || !(kind.is_dir() || kind.is_file()) {
            continue;
        }
        let path = format!("{below}{name}");
        if kind.is_dir() {
            gather(&e.path(), &format!("{path}/"), files, room)?;
            continue;
        }
        *room = room.checked_sub(e.metadata().map_err(bad)?.len()).ok_or("its files are more than 16 MB")?;
        if files.len() == MOST_FILES {
            return Err(format!("it has more than {MOST_FILES} files"));
        }
        files.push((path, std::fs::read(e.path()).map_err(bad)?));
    }
    Ok(())
}

fn entry(name: &str, files: &[(String, Vec<u8>)]) -> Result<Skill, String> {
    let main = files.iter().find(|(p, _)| p == "SKILL.md").ok_or("it has no SKILL.md")?;
    let text = std::str::from_utf8(&main.1).map_err(|_| "SKILL.md is not UTF-8 text")?;
    let head = front(text).ok_or("SKILL.md starts with --- lines around its name and description")?;
    let head = gay_formats::load::load::<gay_formats::load::Yaml>(head).map_err(|e| format!("SKILL.md: {e}"))?.0;
    let said = |k: &str| head[k].as_str().map(str::trim).filter(|s| !s.is_empty()).ok_or(format!("SKILL.md has no {k}"));
    if said("name")? != name {
        return Err(format!("its name in SKILL.md is {}, not its folder's", said("name")?));
    }
    let mut about = SkillFrontmatter::new(name, head["description"].as_str().unwrap_or_default());
    said("description")?;
    for (k, v) in head.as_object().into_iter().flatten().filter(|(k, _)| !["name", "description"].contains(&k.as_str())) {
        about = about.with_field(k, Value::clone(v));
    }
    let listed = files.iter().map(|(p, bytes)| SkillResource::from_bytes(address(name, p), bytes)).collect();
    let k = Skill::new(address(name, "SKILL.md"), about, SkillResources::Files(listed));
    k.validate().map_err(|e| e.to_string())?;
    Ok(k)
}

/// The YAML between the first line `---` and the next.
fn front(text: &str) -> Option<&str> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let rest = text.strip_prefix("---\n").or_else(|| text.strip_prefix("---\r\n"))?;
    let mut at = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end() == "---" {
            return Some(&rest[..at]);
        }
        at += line.len();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_games_skills_join_the_engines() {
        let dir = std::env::temp_dir().join(format!("gay-mcp-skills-{}", std::process::id()));
        let write = |path: &str, text: &[u8]| {
            let p = dir.join("skills").join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        write("perf-run/SKILL.md", b"---\nname: perf-run\ndescription: Measure it.\nlicense: MIT\n---\n# Run\n");
        write("perf-run/data/a b.bin", &[0xff, 0]);
        write("perf-run/.hidden", b"x");
        write("wrong/SKILL.md", b"---\nname: other\ndescription: d\n---\n");
        write("bare/notes.md", b"x");
        write("plain/SKILL.md", b"# no front matter\n");
        let s = Skills::load(&dir);
        assert_eq!(s.all.iter().map(|k| k.uri.as_str()).collect::<Vec<_>>(), ["skill://play-testing/SKILL.md", "skill://perf-run/SKILL.md"]);
        assert_eq!(s.all[1].frontmatter.extra["license"], "MIT");
        let SkillResources::Files(files) = &s.all[1].resources else { panic!("a list of files") };
        assert_eq!(files.iter().map(|f| f.uri.as_str()).collect::<Vec<_>>(), ["skill://perf-run/SKILL.md", "skill://perf-run/data/a%20b.bin"]);
        assert!(s.read(&files[0].uri).is_some() && s.read(&files[1].uri).is_some());
        assert!(s.read("skill://perf-run/../wrong/SKILL.md").is_none() && s.read("skill://perf-run/.hidden").is_none());
        assert_eq!(s.problems.len(), 3, "{:?}", s.problems);
        assert!(s.problems[2].contains("is other, not its folder's"));
        // One of the engine's name replaces it.
        write("play-testing/SKILL.md", b"---\nname: play-testing\ndescription: Ours.\n---\n");
        let s = Skills::load(&dir);
        assert_eq!(s.all.iter().filter(|k| k.name() == "play-testing").map(|k| k.frontmatter.description.as_str()).collect::<Vec<_>>(), ["Ours."]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
