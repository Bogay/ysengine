//! The engine's effects, by the key that names each (docs/game-api.md, "update"),
//! and the `unknown-effect` rule (crates/gay-ys-host/src/rules.rs): a literal
//! map handed to `fx` that has none of these keys. The engine skips such an
//! effect when the game runs (with "unknown effect" on the console), so a
//! typo (`{"soudn" "hit"}`) only shows as a sound that never plays.
//!
//! Only maps written out in the call are read (`fx(s {"quit" true})`,
//! `fx(s hash-map("sound" "hit"))`, or a block map); an effect a function
//! makes (`play-sound(...)`) or a map built with `merge` is not checked.
//!
//! The same walk finds the `webhook-address` rule's strings, and a
//! gay-server app's secret compared or read as text (`secret-compare`).

use crate::traps::Trap;
use std::collections::HashMap;
use std::rc::Rc;
use gay_ys::value::Value;

/// Each effect's key: an effect is a map with one of these. A test in the
/// engine (crates/gay-devtools/src/lint.rs) checks the list against docs/game-api.md's table.
pub const EFFECTS: &[&str] = &[
    "ask-close",
    "bus",
    "content-scale",
    "copy",
    "cursor",
    "font-fallback",
    "fs",
    "fullscreen",
    "game",
    "http",
    "image-drop",
    "ime",
    "load",
    "lobby",
    // set-locale's (docs/prelude/lang.md).
    "listener",
    "locale",
    "log",
    "mesh-free",
    "mesh-make",
    "music",
    "notify",
    "open",
    "pack-forget",
    "physics",
    "pick",
    "quit",
    "rumble",
    "save",
    "screen-keyboard",
    "secret",
    "sound",
    "sound-make",
    "sound-stop",
    "source",
    "take",
    "tick-rate",
    "title",
    "to-host",
    "update-again",
    "video",
    "volume",
    "wake-in",
    "window",
    "window-close",
    "window-drag",
];

/// The string keys of a map written out: `{...}`, `(hash-map ...)` or a
/// block map's `(% ...)`. None for anything else, or a map with a key that
/// isn't a string (worked out, so it may be anything).
fn literal_keys(v: &Value) -> Option<Vec<String>> {
    let keys: Vec<&Value> = match v {
        Value::Map(m) => m.iter().map(|(k, _)| k).collect(),
        Value::List(l) => {
            let xs = l.as_slice();
            if !matches!(xs.first().and_then(Value::as_sym), Some("hash-map" | "%")) || xs.len() % 2 == 0 {
                return None;
            }
            xs[1..].iter().step_by(2).collect()
        }
        _ => return None,
    };
    keys.into_iter()
        .map(|k| match k {
            Value::Str(s) => Some(s.to_string()),
            _ => None,
        })
        .collect()
}

/// `x.secrets.NAME` or `get(x.secrets "NAME")`, as a gay-server app reads
/// one of its secrets (`req.secrets`, `event.secrets`).
fn is_secret(v: &Value) -> bool {
    let named = |k: &Value, name: &str| match k {
        Value::Str(s) | Value::Kw(s) => &**s == name,
        Value::List(q) => matches!(q.as_slice(), [h, Value::Sym(s)] if h.as_sym() == Some("quote") && &**s == name),
        _ => false,
    };
    let get = |v: &Value| match v {
        Value::List(l) => match l.as_slice() {
            [h, from, key, ..] if matches!(h.as_sym(), Some("get+" | "get")) => Some((from.clone(), key.clone())),
            _ => None,
        },
        _ => None,
    };
    get(v).is_some_and(|(from, _)| get(&from).is_some_and(|(_, key)| named(&key, "secrets")))
}

struct Finder<'a> {
    at: &'a HashMap<usize, usize>,
    out: Vec<Trap>,
}

impl Finder<'_> {
    fn off(&self, v: &Value, or: usize) -> usize {
        match v {
            Value::List(l) => self.at.get(&(Rc::as_ptr(&l.items) as usize)).copied().unwrap_or(or),
            _ => or,
        }
    }

    fn walk(&mut self, v: &Value, off: usize) {
        match v {
            Value::List(l) => {
                let off = self.off(v, off);
                let items = l.as_slice();
                match items.first().and_then(Value::as_sym) {
                    Some("quote" | "comment" | "defshader" | "defshader-vertex") => return,
                    Some("fx") => {
                        for e in items.iter().skip(2) {
                            self.check(e, self.off(e, off));
                        }
                    }
                    Some(f) if items[1..].iter().any(is_secret) => {
                        let f = f.rsplit('/').next().unwrap_or(f);
                        let msg = match f {
                            "=" | "==" | "not=" => Some("this compares a secret's handle, never the secret: ask(same-secret(a b)) compares the value".to_string()),
                            "includes?" | "starts-with?" | "ends-with?" | "subs" | "count" | "blank?" | "re-find" | "re-matches" | "split" => {
                                Some(format!("{f} reads a secret's handle, never the secret: the app can't look inside one"))
                            }
                            _ => None,
                        };
                        if let Some(msg) = msg {
                            self.out.push(Trap { off, rule: "secret-compare", msg, ops: None });
                        }
                    }
                    _ => {}
                }
                items.iter().for_each(|x| self.walk(x, off));
            }
            Value::Vec(xs) => xs.iter().for_each(|x| self.walk(x, off)),
            Value::Map(m) => m.iter().for_each(|(k, x)| {
                self.walk(k, off);
                self.walk(x, off);
            }),
            Value::Set(s) => s.iter().for_each(|x| self.walk(x, off)),
            Value::Str(s) if s.contains("discord.com/api/webhooks/") || s.contains("discordapp.com/api/webhooks/") => {
                let msg = "a Discord webhook's address is a password: anyone who has the game's files can post with it; give it when the game starts (`--server NAME=URL`)".to_string();
                self.out.push(Trap { off, rule: "webhook-address", msg, ops: None });
            }
            _ => {}
        }
    }

    fn check(&mut self, e: &Value, off: usize) {
        let Some(keys) = literal_keys(e) else { return };
        if keys.is_empty() || keys.iter().any(|k| EFFECTS.contains(&k.as_str())) {
            return;
        }
        let known: Vec<String> = EFFECTS.iter().map(|s| s.to_string()).collect();
        let near = keys.iter().find_map(|k| crate::perf::near(k, &known).map(|n| (k, n)));
        let written = keys.iter().map(|k| format!("\"{k}\"")).collect::<Vec<_>>().join(" ");
        let msg = match near {
            Some((k, n)) => format!("the effect {{{written} ...}} has no key the engine knows, so it does nothing; did you mean \"{n}\" for \"{k}\"?"),
            None => format!("the effect {{{written} ...}} has no key the engine knows (sound, fs, quit, ...), so it does nothing"),
        };
        self.out.push(Trap { off, rule: "unknown-effect", msg, ops: None });
    }
}

/// The maps handed to `fx` in clj that are no effect.
pub fn find(clj: &str) -> Vec<Trap> {
    let Ok((forms, lists)) = gay_ys::reader::read_all_with_offsets(clj) else { return Vec::new() };
    let at: HashMap<usize, usize> = lists.into_iter().collect();
    let mut f = Finder { at: &at, out: Vec::new() };
    for form in &forms {
        f.walk(form, 0);
    }
    f.out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(ys: &str) -> Vec<String> {
        let clj = gay_ys_front::compile(&format!("!ys-0\n{ys}\n")).unwrap();
        find(&clj).into_iter().map(|t| t.msg).collect()
    }

    #[test]
    fn a_typo_in_an_effect() {
        let ms = found("defn update(s in): fx(s {\"soudn\" \"hit\"})");
        assert_eq!(ms.len(), 1, "{ms:?}");
        assert!(ms[0].contains("did you mean \"sound\" for \"soudn\""), "{ms:?}");
        let ms = found("defn update(s in): fx(s {\"quit\" true} hash-map(\"tick_rate\" 0))");
        assert_eq!(ms.len(), 1, "{ms:?}");
        assert!(ms[0].contains("\"tick-rate\""), "{ms:?}");
        // A block map, and a key nothing is near.
        let ms = found("defn update(s in):\n  fx s::\n    banana: 1");
        assert_eq!(ms.len(), 1, "{ms:?}");
        assert!(ms[0].contains("(sound, fs, quit, ...)"), "{ms:?}");
    }

    #[test]
    fn a_webhook_address() {
        for ys in ["HOOK =: 'https://discord.com/api/webhooks/1/x'", "defn config()::\n  servers: {r: 'https://discordapp.com/api/webhooks/1/x'}"] {
            let ms = found(ys);
            assert!(ms.len() == 1 && ms[0].contains("--server"), "{ms:?}");
        }
        assert!(found("DOCS =: 'https://discord.com/developers/docs/resources/webhook'").is_empty());
    }

    #[test]
    fn what_is_not_checked() {
        for ok in [
            "defn update(s in): fx(s {\"sound\" \"hit\" \"volume\" 0.5})",
            "defn update(s in): fx(s {\"fs\" \"read\" \"id\" \"lvl\" \"path\" \"a.yaml\"} {\"quit\" true})",
            // Made by a function, or built.
            "defn update(s in): fx(s play-sound(\"hit\") merge(base {\"x\" 1}))",
            // The state is fx's first argument, not an effect.
            "defn update(s in): fx({\"n\" 1} {\"quit\" true})",
            // A key worked out.
            "defn update(s in): fx(s hash-map(k 1))",
            // Not handed to fx.
            "defn update(s in): assoc(s \"soudn\" 1)",
        ] {
            assert_eq!(found(ok), Vec::<String>::new(), "{ok}");
        }
    }
}
