//! What the lint says about a game's `defn config()`, when it returns a
//! literal map: `unknown-config-key` and `app-id-domain`.

use super::Problem;
use crate::perf::{ConfigKey, near};
use serde_json::Value as Json;

/// A key of the map, at its line and column in the file.
#[derive(Debug)]
pub(super) struct Placed {
    pub key: ConfigKey,
    pub line: u32,
    pub col: u32,
}

/// The keys of the `config()` in `clj`, each at its own place where `lines`
/// (the file's, `shift` before the first) has it written as `key:`, else
/// where its map starts (`at_line`).
pub(super) fn place(clj: &str, lines: &[Vec<char>], shift: u32, at_line: impl Fn(usize) -> (u32, u32)) -> Vec<Placed> {
    let mut out: Vec<Placed> = Vec::new();
    for key in crate::perf::config_keys(clj) {
        // A key of a group is on the group's line or deeper under it.
        let (group, name) = key.path.split_once('.').map_or((None, key.path.as_str()), |(g, n)| (Some(g), n));
        let group = group.and_then(|g| out.iter().rev().find(|p| p.key.path == g)).map(|p| (p.line, p.col));
        let start = at_line(key.at);
        let from = group.map_or(start.0, |g| g.0);
        let label = format!("{name}:");
        let found = lines.iter().enumerate().skip(from as usize - 1 + shift as usize).take(60).find_map(|(i, l)| {
            let t: String = l.iter().collect();
            let lead = (t.len() - t.trim_start().len()) as u32 + 1;
            let row = i as u32 + 1 - shift;
            if t.trim_start().starts_with(&label) && group.is_none_or(|(l, c)| row > l && lead > c) {
                return Some((row, lead));
            }
            group.filter(|g| g.0 == row)?;
            let (at, _) = t.match_indices(&label).find(|(b, _)| t[..*b].ends_with(['{', ' ', ',']))?;
            Some((row, t[..at].chars().count() as u32 + 1))
        });
        let (line, col) = found.or(group).unwrap_or(start);
        out.push(Placed { key, line, col });
    }
    out
}

/// `app-id-domain`: a `package.app-id` that doesn't start with the domain
/// of `package.id` backwards.
pub(super) fn app_id_domain(path: &str, keys: &[Placed]) -> Option<Problem> {
    let find = |k: &str| keys.iter().find(|p| p.key.path == k);
    let (id, at) = (find("package.id")?.key.text.as_deref()?, find("package.app-id")?);
    let app = at.key.text.as_deref()?;
    let want = id_prefix(id).filter(|want| !app.starts_with(want))?;
    let severity = crate::rules::rule("app-id-domain").map_or("warning", |r| crate::rules::default_level(r).name());
    let msg = format!("app-id {app:?} doesn't start with {want:?}, the domain of id {id:?} backwards: a fork that kept the old app-id? (drop app-id to have it made from id)");
    Some(Problem { file: path.to_string(), line: at.line, col: at.col, end: at.col + 5, severity, kind: "engine", msg, rule: "app-id-domain" })
}

/// The reverse-DNS start a game's `id` (`bogay.dev/farm`) gives its
/// `app-id` (`dev.bogay.`); the engine's `notify::id_prefix`, here so the
/// lint needs no engine. None for an id that isn't `<domain>/<name>`.
fn id_prefix(id: &str) -> Option<String> {
    let (domain, name) = id.split_once('/')?;
    if name.is_empty() || !domain.contains('.') || domain.split('.').any(str::is_empty) {
        return None;
    }
    Some(format!("{}.", domain.split('.').rev().collect::<Vec<_>>().join(".")))
}

/// The keys the engine reads, which the host passes in
/// (crates/gay-formats/src/config_keys.rs on the desktop).
pub(super) struct Known {
    /// `title`, `window`, `window.zoom`.
    paths: Vec<String>,
    /// A key's name from before the groups, and its path now.
    moved: Vec<(String, String)>,
}

impl Known {
    /// None where the host doesn't know the keys.
    pub fn of(req: &Json) -> Option<Known> {
        let paths = req.get("config-keys")?.as_array()?.iter().filter_map(Json::as_str).map(str::to_string).collect();
        let moved = req.get("config-moved").and_then(Json::as_object).into_iter().flatten();
        Some(Known { paths, moved: moved.filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect() })
    }

    /// What is wrong with `key`: the message, and whether it stops the game.
    pub fn problem(&self, key: &ConfigKey) -> Option<(String, bool)> {
        let path = key.path.as_str();
        let known = self.paths.iter().any(|p| p == path);
        // `http: [..]` was the hosts, and `http` is a group now.
        if let Some((_, to)) = self.moved.iter().find(|(k, _)| k == path).filter(|_| !known || key.plain) {
            let (group, name) = to.split_once('.')?;
            return Some((format!("config key {path:?} moved, and the game doesn't start with it here: write {group}: {{{name}: ..}}"), true));
        }
        // What a map holds that isn't a group (`plugins:`, `assets:`) is its reader's.
        if known || path.split_once('.').is_some_and(|(g, _)| self.within(g).is_empty()) {
            return None;
        }
        Some((
            match self.nearest(path) {
                Some(n) => format!("config key {path:?} is not one the engine reads: did you mean {n:?}?"),
                None => format!("config key {path:?} is not one this engine reads, so it is ignored (a newer engine may know it)"),
            },
            false,
        ))
    }

    /// The names of the keys in a group.
    fn within(&self, group: &str) -> Vec<String> {
        self.paths.iter().filter_map(|p| p.strip_prefix(group)?.strip_prefix('.')).map(str::to_string).collect()
    }

    /// The known key `path` is most likely meant to be: one beside it, or
    /// else one anywhere.
    fn nearest(&self, path: &str) -> Option<String> {
        let (beside, name) = match path.split_once('.') {
            Some((g, n)) => (near(n, &self.within(g)).map(|n| format!("{g}.{n}")), n),
            None => {
                let top: Vec<String> = self.paths.iter().filter(|p| !p.contains('.')).cloned().collect();
                (near(path, &top).map(str::to_string), path)
            }
        };
        beside.or_else(|| {
            let names: Vec<String> = self.paths.iter().map(|p| p.rsplit('.').next().unwrap_or(p).to_string()).collect();
            let n = near(name, &names)?;
            self.paths.get(names.iter().position(|x| x == n)?).cloned()
        })
    }
}
