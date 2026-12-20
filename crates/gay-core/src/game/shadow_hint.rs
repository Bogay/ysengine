//! A runtime error that comes from a game definition replacing a prelude or
//! clojure.core function (#405).
//!
//! A game's `defn cell-center(c)` replaces the prelude's for the prelude too,
//! so a prelude function calling `cell-center` with three arguments stops
//! with an arity error at a prelude line that mentions nothing of the game.
//! The error gets one more line naming the game's definition.

use super::*;

/// The names a ysc error says the prelude called, in order and once each: the
/// function of a prelude-placed "wrong number of args" error, and each callee
/// of a trace line whose call site is in the prelude
/// (`  in fn, calling cell-center (prelude:7934:12)`).
fn called_from_prelude(msg: &str) -> Vec<&str> {
    let mut names: Vec<&str> = Vec::new();
    let mut add = |n| {
        if !names.contains(&n) {
            names.push(n);
        }
    };
    let mut lines = msg.lines();
    if let Some(first) = lines.next()
        && first.starts_with("prelude:")
        && first.contains(": wrong number of args (")
        && let Some((_, f)) = first.rsplit_once(" passed to ")
    {
        add(f.trim());
    }
    for l in lines {
        if l.starts_with("  in ")
            && let Some((_, after)) = l.split_once(", calling ")
            && let Some((f, site)) = after.split_once(" (")
            && site.starts_with("prelude:")
        {
            add(f);
        }
    }
    names
}

impl Game {
    /// `fix_sites`, then a line for each game definition (file and line) that
    /// the prelude called in place of its own or clojure.core's. Nothing is
    /// worked out unless the error has a prelude call site.
    pub(super) fn fix_error(&self, msg: &str) -> String {
        let mut out = self.source_map.fix_sites(msg);
        let hints: Vec<String> = called_from_prelude(&out)
            .into_iter()
            .filter_map(|name| {
                let (file, line) = self.source_map.0.iter().rev().find_map(|(f, ..)| Some((f, *self.file_defs.get(f)?.lines.get(name)?)))?;
                let whose = if super::plugins::prelude_defs().contains(name) {
                    "the prelude's"
                } else if gay_ys_host::code::is_core(name) {
                    "clojure.core's"
                } else {
                    return None;
                };
                Some(format!("`{name}` here is the game's ({file}:{line}), not {whose}"))
            })
            .collect();
        for h in hints {
            out.push('\n');
            out.push_str(&h);
        }
        out
    }
}
