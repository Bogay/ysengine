//! `gay run --sandboxed [--allow LIST] <dir>`: run a game someone else made
//! (a game package a launcher downloaded, crates/gay-packages/src/runtime_packs.rs) with nothing
//! it wasn't given. Like WASI, nothing is allowed by default; the engine
//! enforces it where effects and backends run, not by trusting what the
//! game says it needs:
//!
//! - no sources (neither the game's programs nor the compiled-in plugins'),
//!   since they reach the system;
//! - its folder is read-only, and `user://`, saves and secrets live in a
//!   folder of its own in the player's data folder (crates/gay-packages/src/sandbox_storage.rs);
//! - `http` only to hosts both its config `http` and `--allow http=HOST`
//!   list, and never to this machine or its network (loopback, private and
//!   link-local addresses, `localhost`, `*.local`), as named or as
//!   resolved, unless `--allow http-local`;
//! - `open`, `notify`, the OS keychain (`secret`) and online play (a
//!   config `relay`) only with `--allow open`, `notify`, `secrets`, `net`;
//! - pictures of its screen (`fs` `write` with `"screen"`), handles to its
//!   files (`fs` `handle`), `engine://system.yaml` and `engine://log.txt` only
//!   with `--allow capture`;
//! - its config is read once, at the start;
//! - files the player picks in a save or open dialog are still the game's
//!   to read and write (the dialog is the player's say, as a Flatpak portal).
//!
//! `--allow all` lifts every limit but keeps the storage, so a game keeps
//! its saves when a launcher stops sandboxing it. What to allow is the
//! launcher's call (its policy, in YS); the engine only enforces it.
//!
//! This file is the policy, which the core reads: what a game is allowed.
//! Where its storage is lives with the shell (crates/gay-packages/src/sandbox_storage.rs).

use anyhow::{bail, Result};
use serde_json::Value;

/// What a sandboxed game is given (`--allow`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Allow {
    /// `capture`: `fs` pictures of its screen, handles to its files, and
    /// what the engine says of the machine and the run (system.rs).
    pub capture: bool,
    /// `all`: no limits (the storage stays the sandbox's).
    pub all: bool,
    /// `http=HOST` (repeatable): hosts it may reach, as config `http`
    /// entries (`host`, `host:port`, `*.domain`).
    pub http: Vec<String>,
    /// `http-local`: also this machine and its network.
    pub http_local: bool,
    pub net: bool,
    pub notify: bool,
    pub open: bool,
    pub secrets: bool,
}

/// The words `--allow` takes, besides `http=HOST`.
pub const WORDS: &[&str] = &["all", "capture", "http-local", "net", "notify", "open", "secrets"];

impl Allow {
    /// Add `--allow` items: comma-separated words and `http=HOST`s.
    pub fn add(&mut self, list: &str) -> Result<()> {
        for item in list.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            match item {
                "all" => self.all = true,
                "capture" => self.capture = true,
                "http-local" => self.http_local = true,
                "net" => self.net = true,
                "notify" => self.notify = true,
                "open" => self.open = true,
                "secrets" => self.secrets = true,
                _ => match item.strip_prefix("http=") {
                    Some(h) if !h.is_empty() && !h.contains(['/', ' ']) => self.http.push(h.to_ascii_lowercase()),
                    _ => bail!("--allow {item}: want {} or http=HOST", WORDS.join(", ")),
                },
            }
        }
        Ok(())
    }

    /// An effect's `"allow"` (`launch`, `host-open` of a game package): a
    /// list of `--allow` words, `"all"`, or nothing.
    pub fn from_effect(allow: Option<&Value>) -> Result<Allow, String> {
        let mut a = Allow::default();
        match allow {
            None | Some(Value::Null) => {}
            Some(Value::String(s)) if s == "all" => a.all = true,
            Some(Value::Array(items)) => {
                for item in items {
                    let word = item.as_str().ok_or_else(|| format!("allow wants words like \"net\" or \"http=HOST\", not {item}"))?;
                    if word.contains(',') {
                        return Err(format!("allow item {word:?} may not contain a comma"));
                    }
                    a.add(word).map_err(|e| e.to_string())?;
                }
            }
            Some(other) => return Err(format!("allow wants a list of words or \"all\", not {other}")),
        }
        Ok(a)
    }

    /// The `--allow` list for these (a launch passes it to the child).
    pub fn to_arg(&self) -> String {
        let mut out: Vec<String> = Vec::new();
        for (on, w) in [(self.all, "all"), (self.capture, "capture"), (self.http_local, "http-local"), (self.net, "net"), (self.notify, "notify"), (self.open, "open"), (self.secrets, "secrets")] {
            if on {
                out.push(w.into());
            }
        }
        out.extend(self.http.iter().map(|h| format!("http={h}")));
        out.join(",")
    }

    /// The game's config `http` cut down to the allowed hosts: an entry
    /// stays when `--allow` names it exactly.
    pub fn http_hosts(&self, config: &[String]) -> Vec<String> {
        if self.all {
            return config.to_vec();
        }
        config.iter().filter(|e| self.http.iter().any(|a| a.eq_ignore_ascii_case(e.trim()))).cloned().collect()
    }

    /// Does an http request go only to public addresses?
    pub fn public_only(&self) -> bool {
        !(self.all || self.http_local)
    }
}

static CURRENT: std::sync::OnceLock<Allow> = std::sync::OnceLock::new();

/// Sandbox this process (`run --sandboxed`): every game it runs, the hosted
/// ones too.
pub fn set(a: Allow) {
    let _ = CURRENT.set(a);
}

/// The sandbox this process runs in, if any.
pub fn current() -> Option<&'static Allow> {
    CURRENT.get()
}

/// Is `what` (`capture`, `open`, `notify`, `secrets`, `net`) kept from the game?
pub fn denies(what: &str) -> bool {
    current().is_some_and(|a| {
        !a.all
            && !match what {
                "capture" => a.capture,
                "open" => a.open,
                "notify" => a.notify,
                "secrets" => a.secrets,
                "net" => a.net,
                _ => false,
            }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn allow_lists_parse_and_cut_the_hosts() {
        let mut a = Allow::default();
        a.add("net, notify,capture,http=API.example.com,http=*.cdn.example.com").unwrap();
        assert!(a.net && a.notify && a.capture && !a.open && !a.all);
        assert_eq!(a.http, vec!["api.example.com", "*.cdn.example.com"]);
        assert!(a.add("http=").is_err() && a.add("files").is_err());
        let config = vec!["api.example.com".to_string(), "evil.example.com".to_string(), "*.cdn.example.com".into()];
        assert_eq!(a.http_hosts(&config), vec!["api.example.com", "*.cdn.example.com"]);
        assert_eq!(Allow { all: true, ..Allow::default() }.http_hosts(&config), config);
        let mut back = Allow::default();
        back.add(&a.to_arg()).unwrap();
        assert_eq!(back, a);
        assert!(a.public_only());
    }

    #[test]
    fn local_hosts_are_told_apart() {
        for h in ["localhost", "127.0.0.1", "10.1.2.3", "192.168.0.9", "172.16.0.1", "169.254.1.1", "[::1]", "[fe80::1]", "[fd00::1]", "printer.local", "nas", "0.0.0.0", "100.64.0.1", "[::ffff:127.0.0.1]"] {
            assert!(crate::http::local_name(h), "{h}");
        }
        for h in ["example.com", "8.8.8.8", "[2001:4860::8888]", "api.example.org."] {
            assert!(!crate::http::local_name(h), "{h}");
        }
    }

    /// `*` in a sandbox (`--allow http=*`): any public host, still never
    /// this machine or its network.
    #[test]
    fn a_sandboxed_star_still_reaches_no_local_address() {
        let mut a = Allow::default();
        a.add("http=*").unwrap();
        assert_eq!(a.http_hosts(&["*".to_string()]), ["*"]);
        assert!(a.public_only());
        let mut h = crate::http::Http::default();
        h.public_only = a.public_only();
        let get = |id: &str, url: &str| json!({"http": "get", "id": id, "url": url});
        h.take(vec![get("lo", "http://127.0.0.1:9/x"), get("lan", "http://192.168.1.2/x"), get("name", "http://localhost:8787/x")], &a.http_hosts(&["*".to_string()]));
        let mut i = json!({});
        h.answer(&mut i);
        for id in ["lo", "lan", "name"] {
            assert!(i["http"][id]["error"].as_str().unwrap().contains("this machine or its network"), "{id}: {i}");
        }
        // Outside a sandbox, "*" is any host and port.
        let any = ["*".to_string()];
        for u in ["https://anywhere.example/x.gay", "http://localhost:8787/shelf.json", "http://[::1]:9000/"] {
            assert!(crate::http::host_allowed(&any, &url::Url::parse(u).unwrap()), "{u}");
        }
        // Without http=* in --allow, a config "*" gives nothing.
        assert!(Allow::default().http_hosts(&["*".to_string()]).is_empty());
        // Array entries may not smuggle extra flags via commas.
        assert!(Allow::from_effect(Some(&json!(["net,all"]))).is_err());
        assert!(Allow::from_effect(Some(&json!(["net", "notify"]))).is_ok());
    }
}
