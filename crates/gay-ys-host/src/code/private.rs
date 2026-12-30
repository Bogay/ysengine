//! Which definitions a file sees: a plugin's `defn-` names are for that
//! plugin's files alone (gay_ys::private, docs/plugins.md, "Names").

use super::{Def, Project};

/// The plugin a file belongs to: `plugins/<name>/...`.
pub fn plugin_of(path: &str) -> Option<&str> {
    path.strip_prefix("plugins/")?.split_once('/').map(|(p, _)| p).filter(|p| !p.is_empty())
}

impl Def {
    /// Does code in `path` see this definition?
    pub(super) fn seen_from(&self, path: &str) -> bool {
        !self.private || plugin_of(&self.file) == plugin_of(path)
    }
}

impl Project {
    /// What a global `name` in `path` is: its plugin's own private one, else
    /// everyone's.
    pub(super) fn global(&self, path: &str, name: &str) -> Option<&Def> {
        let own = self.privates.get(name).into_iter().flatten().rev().find(|d| d.seen_from(path));
        own.or_else(|| self.globals.get(name))
    }

    /// What `lint` says of a name `path` doesn't know.
    pub(super) fn unknown(&self, name: &str) -> String {
        match self.privates.get(name).and_then(|ds| ds.last()) {
            Some(d) => format!("unknown name {name}: it is private to plugin {} ({}, line {})", plugin_of(&d.file).unwrap_or(""), d.file, d.line),
            None => format!("unknown name {name}"),
        }
    }
}

/// The public names a file defines at its top level, with their line and
/// column: `defn name`, `defasks name`, `defkernel name`, `defmacro name` and `name =:`, not `defn- name`
/// (private) or `=>:`.
pub fn public_names(text: &str) -> Vec<(u32, u32, String)> {
    let is_name = |c: char| c.is_ascii_alphanumeric() || "-/?!+*<>_.".contains(c);
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let (rest, col) = match ["defn ", "defasks ", "defkernel ", "defmacro "].iter().find_map(|p| line.strip_prefix(p).map(|r| (r, p.len()))) {
            Some((r, n)) => (r.trim_start(), n + (r.len() - r.trim_start().len()) + 1),
            None => (line, 1),
        };
        let name: String = rest.chars().take_while(|&c| is_name(c)).collect();
        let first_ok = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic());
        if !first_ok {
            continue;
        }
        let after = rest[name.len()..].trim_start();
        let defines = col > 1 || after.starts_with("=:");
        if defines {
            out.push((i as u32 + 1, col as u32, name));
        }
    }
    out
}

/// What follows `defn- ` or `defasks- ` at a line's start: a private function.
pub(super) fn private_def(line: &str) -> Option<&str> {
    line.strip_prefix("defn- ").or_else(|| line.strip_prefix("defasks- ")).or_else(|| line.strip_prefix("defkernel- "))
}

/// The names a plugin's `files` define with `defn-` (or `defasks-`) alone: one that a file of
/// it also defines publicly is public.
pub fn private_names(files: &[&str]) -> Vec<String> {
    let public: Vec<String> = files.iter().flat_map(|f| public_names(f)).map(|(_, _, n)| n).collect();
    let name = |line: &str| private_def(line)?.trim_start().split(['(', ':', ' ']).next().map(str::to_string);
    files.iter().flat_map(|f| f.lines()).filter_map(name).filter(|n| !n.is_empty() && !public.contains(n)).collect()
}

/// The first public name two plugins both define, as the error that stops
/// the program: they share one namespace, so one would silently replace the
/// other. `names` is (plugin, file, name) in load order.
pub fn plugin_clash<'a>(names: impl IntoIterator<Item = (&'a str, &'a str, &'a str)>) -> Option<String> {
    let mut seen: std::collections::HashMap<&str, (&str, &str)> = Default::default();
    for (plugin, file, name) in names {
        let (other, other_file) = *seen.entry(name).or_insert((plugin, file));
        if other != plugin {
            return Some(format!(
                "{file} and {other_file} both define {name}: plugins {other} and {plugin} share one namespace, so one would replace the other; \
                 each plugin's names take its own prefix ({other}/..., {plugin}/...)"
            ));
        }
    }
    None
}
