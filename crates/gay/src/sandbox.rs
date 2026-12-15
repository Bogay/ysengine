//! `gay run --sandboxed [--allow LIST] <dir>`: run a game someone else made
//! (a game package a launcher downloaded, src/packages/runtime_packs.rs) with nothing
//! it wasn't given. Like WASI, nothing is allowed by default; the engine
//! enforces it where effects and backends run, not by trusting what the
//! game says it needs:
//!
//! - no sources (neither the game's programs nor the compiled-in plugins'),
//!   since they reach the system;
//! - its folder is read-only, and `user://`, saves and secrets live in a
//!   folder of its own in the player's data folder (see [`Storage`]);
//! - `http` only to hosts both its config `http` and `--allow http=HOST`
//!   list, and never to this machine or its network (loopback, private and
//!   link-local addresses, `localhost`, `*.local`), as named or as
//!   resolved, unless `--allow http-local`;
//! - `open`, `notify`, the OS keychain (`secret`) and online play (a
//!   config `relay`) only with `--allow open`, `notify`, `secrets`, `net`;
//! - its config is read once, at the start;
//! - files the player picks in a save or open dialog are still the game's
//!   to read and write (the dialog is the player's say, as a Flatpak portal).
//!
//! `--allow all` lifts every limit but keeps the storage, so a game keeps
//! its saves when a launcher stops sandboxing it. What to allow is the
//! launcher's call (its policy, in YS); the engine only enforces it.

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// What a sandboxed game is given (`--allow`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Allow {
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
pub const WORDS: &[&str] = &["all", "http-local", "net", "notify", "open", "secrets"];

impl Allow {
    /// Add `--allow` items: comma-separated words and `http=HOST`s.
    pub fn add(&mut self, list: &str) -> Result<()> {
        for item in list.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            match item {
                "all" => self.all = true,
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
                let words: Vec<&str> = items.iter().map(|i| i.as_str().ok_or_else(|| format!("allow wants words like \"net\" or \"http=HOST\", not {i}"))).collect::<Result<_, _>>()?;
                a.add(&words.join(",")).map_err(|e| e.to_string())?;
            }
            Some(other) => return Err(format!("allow wants a list of words or \"all\", not {other}")),
        }
        Ok(a)
    }

    /// The `--allow` list for these (a launch passes it to the child).
    pub fn to_arg(&self) -> String {
        let mut out: Vec<String> = Vec::new();
        for (on, w) in [(self.all, "all"), (self.http_local, "http-local"), (self.net, "net"), (self.notify, "notify"), (self.open, "open"), (self.secrets, "secrets")] {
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

/// Is `what` (`open`, `notify`, `secrets`, `net`) kept from the game?
pub fn denies(what: &str) -> bool {
    current().is_some_and(|a| {
        !a.all
            && !match what {
                "open" => a.open,
                "notify" => a.notify,
                "secrets" => a.secrets,
                "net" => a.net,
                _ => false,
            }
    })
}

/// Where a sandboxed game keeps what it writes: a folder of its own in the
/// player's data folder (`GAY Engine games/<key>/`, with `saves/`, `user/`,
/// `secrets.json`), keyed by who it is, as the engine knows it:
///
/// - a game package whose signature the engine verified when it was
///   downloaded (`.gay/verdict.json`): its signer's DID and id, so each new
///   version keeps the saves and a game of the same name from someone else
///   doesn't get them. The first key it was signed with is kept
///   (`identity.json`): did:web has no key history, so a domain that
///   changes hands, or a new key, gets no saves (run it as a new game by
///   removing that folder). Its version may only go up, so an older,
///   perhaps broken, version can't be slipped in to read them;
/// - an unsigned (or unverified) package: its hash, so each version starts
///   afresh;
/// - a plain folder: its path.
#[derive(Debug, Clone, PartialEq)]
pub struct Storage {
    pub dir: PathBuf,
    /// How it is known: `signer did:web:bogay.dev id bogay.dev/farm`,
    /// `hash sha256-...` or `folder /path`.
    pub key: String,
}

impl Storage {
    /// The storage of the game in `game_dir`, under `base` (the player's data
    /// folder's `GAY Engine games/`). `kept`: `game_dir` is a pack the
    /// engine downloaded and checked (src/packages/runtime_packs.rs), so its verdict
    /// and hash are the engine's; any other folder is known by its path, as
    /// anyone could have written a `.gay/` claiming another game's. Fails
    /// when a signed game's key or version doesn't follow what was kept.
    pub fn of(game_dir: &Path, base: &Path, kept: bool) -> Result<Storage> {
        let (key, verdict) = who(game_dir, kept);
        let dir = base.join(&crate::package::sha256_hex(key.as_bytes())[..32]);
        if let Some(v) = &verdict {
            pin(&dir, v)?;
        }
        Ok(Storage { dir, key })
    }

    /// Who the game in `game_dir` is, as its storage is keyed (see above).
    pub fn key_of(game_dir: &Path) -> String {
        who(game_dir, crate::runtime_packs::is_kept(game_dir)).0
    }

    /// The storage under the player's data folder.
    pub fn for_game(game_dir: &Path) -> Result<Storage> {
        let base = crate::save::user_dir(BASE).and_then(|d| d.parent().map(Path::to_path_buf)).context("no user data folder (HOME is not set) for the game's saves")?;
        Storage::of(game_dir, &base, crate::runtime_packs::is_kept(game_dir))
    }
}

/// The storage key of the game in `game_dir`, and its verified signature
/// verdict if it has one.
fn who(game_dir: &Path, kept: bool) -> (String, Option<Value>) {
    let meta = |p: &str| -> Option<Value> {
        if !kept {
            return None;
        }
        let text = std::fs::read_to_string(game_dir.join(p)).ok()?;
        crate::load::load::<crate::load::Yaml>(&text).ok().map(|y| y.0)
    };
    let verdict = meta(crate::runtime_packs::VERDICT).filter(|v| v["verified"] == true);
    let hash = meta(crate::package::INDEX).and_then(|i| i.get("hash").and_then(Value::as_str).map(str::to_string));
    let key = match (&verdict, &hash) {
        (Some(v), _) => format!("signer {} id {}", v["did"].as_str().unwrap_or(""), v["id"].as_str().unwrap_or("")),
        (None, Some(h)) => format!("hash {h}"),
        (None, None) => format!("folder {}", std::fs::canonicalize(game_dir).unwrap_or_else(|_| game_dir.to_path_buf()).display()),
    };
    (key, verdict)
}

/// The data folder's name for sandboxed games' storage.
const BASE: &str = "GAY Engine games";
/// The first signing key and the latest version a signed game ran with.
const IDENTITY: &str = "identity.json";

/// Check a verified signer's key and version against the ones kept in
/// `dir`, and keep them (the first key, the newest version).
fn pin(dir: &Path, v: &Value) -> Result<()> {
    let file = dir.join(IDENTITY);
    let (key, version) = (v["key"].as_str().unwrap_or(""), v["version"].as_str().unwrap_or(""));
    if let Ok(text) = std::fs::read_to_string(&file) {
        let kept = crate::load::load::<crate::load::Json>(text.as_bytes()).map(|j| j.0).unwrap_or(Value::Null);
        let kept_key = kept["key"].as_str().unwrap_or("");
        if kept_key != key {
            bail!("{} is signed with another key now ({key}, was {kept_key}): its saves stay with the old key's games (remove {} to start it afresh)", v["id"].as_str().unwrap_or("this game"), dir.display());
        }
        let kept_version = kept["version"].as_str().unwrap_or("");
        if older(version, kept_version) {
            bail!("{} {version} is older than {kept_version}, which already ran here: an older version doesn't get a newer one's saves", v["id"].as_str().unwrap_or("this game"));
        }
        if kept_version == version {
            return Ok(());
        }
    }
    std::fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
    let keep = json!({"did": v["did"], "id": v["id"], "key": key, "version": version});
    std::fs::write(&file, crate::yaml_out::to_json(&keep)).with_context(|| format!("writing {}", file.display()))?;
    Ok(())
}

/// Is version `a` older than `b`? Dot-separated numbers compared in turn
/// (`1.10.0` after `1.9.2`); a `-pre` part comes before the plain version;
/// parts that aren't numbers compare as text.
pub fn older(a: &str, b: &str) -> bool {
    let split = |v: &str| -> (Vec<String>, Option<String>) {
        let (main, pre) = match v.split_once('-') {
            Some((m, p)) => (m, Some(p.to_string())),
            None => (v, None),
        };
        (main.split('.').map(str::to_string).collect(), pre)
    };
    let ((am, ap), (bm, bp)) = (split(a.trim_start_matches('v')), split(b.trim_start_matches('v')));
    for i in 0..am.len().max(bm.len()) {
        let (x, y) = (am.get(i).map(String::as_str).unwrap_or("0"), bm.get(i).map(String::as_str).unwrap_or("0"));
        let ord = match (x.parse::<u64>(), y.parse::<u64>()) {
            (Ok(x), Ok(y)) => x.cmp(&y),
            _ => x.cmp(y),
        };
        if ord != std::cmp::Ordering::Equal {
            return ord.is_lt();
        }
    }
    match (ap, bp) {
        (Some(_), None) => true,
        (Some(x), Some(y)) => x < y,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allow_lists_parse_and_cut_the_hosts() {
        let mut a = Allow::default();
        a.add("net, notify,http=API.example.com,http=*.cdn.example.com").unwrap();
        assert!(a.net && a.notify && !a.open && !a.all);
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

    #[test]
    fn versions_compare_by_number() {
        assert!(older("1.9.2", "1.10.0"));
        assert!(older("1.2.0-beta", "1.2.0"));
        assert!(!older("1.2.0", "1.2.0"));
        assert!(!older("2.0", "1.99.99"));
        assert!(older("1.2", "1.2.1"));
    }

    #[test]
    fn storage_follows_the_signer_and_pins_its_key() {
        let home = std::env::temp_dir().join(format!("gay-sandbox-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let (game, base) = (home.join("game"), home.join("games"));
        std::fs::create_dir_all(game.join(".gay")).unwrap();
        // A plain folder: by path.
        let plain = Storage::of(&game, &base, true).unwrap();
        assert!(plain.key.starts_with("folder "), "{}", plain.key);
        // Unsigned: by hash.
        std::fs::write(game.join(crate::package::INDEX), "format: 1\nhash: sha256-a\n").unwrap();
        assert_eq!(Storage::of(&game, &base, true).unwrap().key, "hash sha256-a");
        // Signed: by signer, the same for each version.
        let verdict = |key: &str, version: &str| {
            std::fs::write(game.join(crate::runtime_packs::VERDICT), json!({"verified": true, "did": "did:web:bogay.dev", "id": "bogay.dev/farm", "version": version, "key": key}).to_string()).unwrap();
        };
        verdict("z6Mk1", "1.0.0");
        let first = Storage::of(&game, &base, true).unwrap();
        assert_eq!(first.key, "signer did:web:bogay.dev id bogay.dev/farm");
        // The same .gay/ in a folder the engine didn't keep: by path, so a
        // forged verdict or hash gets no one else's saves.
        assert_eq!(Storage::of(&game, &base, false).unwrap(), plain);
        std::fs::write(game.join(crate::package::INDEX), "format: 1\nhash: sha256-b\n").unwrap();
        verdict("z6Mk1", "1.1.0");
        assert_eq!(Storage::of(&game, &base, true).unwrap().dir, first.dir);
        // Back to 1.0.0, or another key: refused.
        verdict("z6Mk1", "1.0.0");
        assert!(Storage::of(&game, &base, true).unwrap_err().to_string().contains("older"));
        verdict("z6Mk2", "1.2.0");
        assert!(Storage::of(&game, &base, true).unwrap_err().to_string().contains("another key"));
        // Not verified: by hash again.
        std::fs::write(game.join(crate::runtime_packs::VERDICT), r#"{"verified": false, "why": "unsigned"}"#).unwrap();
        assert_eq!(Storage::of(&game, &base, true).unwrap().key, "hash sha256-b");
        let _ = std::fs::remove_dir_all(&home);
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
    }
}
