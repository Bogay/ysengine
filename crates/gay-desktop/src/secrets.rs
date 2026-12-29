//! Where the `secret` effect keeps a game's secrets on the desktop (#493,
//! #535): API tokens a player gave the game, which `http` headers name as
//! `{"secret" "github"}` (crates/gay-http checks both). They are kept in one
//! file in the player's data folder, readable by its owner only, and never
//! in the game's folder, its state, a recording or a log: only an
//! interactive `run` reads or writes them (replays, `shot` and `test` send
//! no requests). The browser keeps them in the page's storage (web/engine.js).
//!
//! With an OS keychain (macOS Keychain, Windows Credential Manager, the
//! Secret Service on Linux) the file is sealed: AES-256-GCM under a random
//! key per game that the keychain keeps (service `GAY Engine`, account the
//! game's id), with the id as associated data, so files can't be swapped
//! between games. Without one, the file is plain JSON, as #493 kept it, and
//! the log says so once. A sealed file whose key can't be read is never
//! started over: the store answers `secrets are locked` until the player
//! runs `gay secrets forget`. `--secrets keychain|file` (or
//! `GAY_SECRETS`) picks one; `auto` is the default.
//!
//! The keychain may ask the player to unlock it, so the store opens on a
//! thread of its own, the first time a secret is needed: requests that name
//! one wait for it (crates/gay-http, `Lookup::Opening`), nothing else does.
//! Errors name the game and the secret, never a value.

use crate::http::{Change, Lookup, Secret, SecretStore};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};

/// The keychain service the keys are kept under.
pub const SERVICE: &str = "GAY Engine";

/// The secrets file of the game in `dir`: `<data>/<bundle>/secrets.json`
/// for a bundled game (`bundle_data`, next to its saves), else
/// `<data>/GAY Engine/secrets/<folder>-<hash>.json`, keyed by the folder's
/// whole path, so another game in a folder of the same name can't name the
/// secrets in its own requests. None without a data folder.
pub fn file_for(dir: &Path, bundle_data: Option<PathBuf>) -> Option<PathBuf> {
    if let Some(d) = bundle_data {
        return Some(d.join("secrets.json"));
    }
    Some(secrets_dir()?.join(file_name(&dir.canonicalize().ok()?)))
}

/// `<data>/GAY Engine/secrets`, where unbundled games keep their secrets.
fn secrets_dir() -> Option<PathBuf> {
    Some(crate::save::user_dir("GAY Engine")?.parent()?.join("secrets"))
}

/// `<folder>-<8 hex digits of a SHA-256 of the whole path>.json`.
fn file_name(dir: &Path) -> String {
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let hash = gay_ys_host::gay_ys::sha(&dir.to_string_lossy());
    format!("{}-{}.json", crate::save::folder_name(&name), &hash[..8])
}

/// The game's id, the keychain account its key is kept under: the secrets
/// file's name without `.json`, or a bundled game's data folder name (its
/// file is `<data>/<bundle>/secrets.json`). The two can never disagree.
pub fn game_id(file: &Path) -> String {
    let stem = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    if stem == "secrets"
        && let Some(dir) = file.parent().and_then(Path::file_name)
    {
        return dir.to_string_lossy().into_owned();
    }
    stem
}

/// Which store keeps the secrets: `--secrets` or `GAY_SECRETS`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    /// The keychain when there is one, else the plain file.
    Auto,
    /// The keychain only: without one, secrets are locked.
    Keychain,
    /// The plain file only (a sealed file stays locked).
    File,
}

impl Backend {
    pub fn parse(s: &str) -> Result<Backend, String> {
        match s {
            "auto" | "" => Ok(Backend::Auto),
            "keychain" => Ok(Backend::Keychain),
            "file" => Ok(Backend::File),
            other => Err(format!("--secrets wants auto, keychain or file, got {other:?}")),
        }
    }

    /// `flag` (from `--secrets`), else `GAY_SECRETS`, else auto.
    pub fn choose(flag: Option<&str>) -> Result<Backend, String> {
        match flag {
            Some(f) => Backend::parse(f),
            None => Backend::parse(&std::env::var("GAY_SECRETS").unwrap_or_default()),
        }
    }
}

/// Where the games' keys are kept: the OS keychain, or a map in tests.
pub trait Keys: Send {
    /// The key of game `id` as stored (base64), None when there is none.
    fn get(&self, id: &str) -> Result<Option<String>, String>;
    fn set(&self, id: &str, key: &str) -> Result<(), String>;
    /// Forget game `id`'s key; Ok(false) when there was none.
    fn delete(&self, id: &str) -> Result<bool, String>;
}

/// How to reach the keys: called once, on the store's own thread.
pub type OpenKeys = Box<dyn FnOnce() -> Result<Box<dyn Keys>, String> + Send>;

/// The OS keychain, or why there is none.
pub fn os_keys() -> Result<Box<dyn Keys>, String> {
    os::keys()
}

#[cfg(feature = "keychain")]
mod os {
    use super::{Keys, SERVICE};
    use keyring_core::{CredentialStore, Entry, Error};
    use std::sync::Arc;

    struct OsKeys(Arc<CredentialStore>);

    /// Why the keychain failed, from the store's own error: its text is
    /// about the store (no bus, locked), never a key.
    fn why(e: Error) -> String {
        match e {
            Error::NoStorageAccess(e) => format!("keychain locked or unavailable: {e}"),
            Error::PlatformFailure(e) => e.to_string(),
            e => e.to_string(),
        }
    }

    impl OsKeys {
        fn entry(&self, id: &str) -> Result<Entry, String> {
            Entry::new_in_store(&self.0, SERVICE, id).map_err(why)
        }
    }

    impl Keys for OsKeys {
        fn get(&self, id: &str) -> Result<Option<String>, String> {
            match self.entry(id)?.get_password() {
                Ok(k) => Ok(Some(k)),
                Err(Error::NoEntry) => Ok(None),
                Err(e) => Err(why(e)),
            }
        }
        fn set(&self, id: &str, key: &str) -> Result<(), String> {
            self.entry(id)?.set_password(key).map_err(why)
        }
        fn delete(&self, id: &str) -> Result<bool, String> {
            match self.entry(id)?.delete_credential() {
                Ok(()) => Ok(true),
                Err(Error::NoEntry) => Ok(false),
                Err(e) => Err(why(e)),
            }
        }
    }

    pub fn keys() -> Result<Box<dyn Keys>, String> {
        #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
        let store: Arc<CredentialStore> = zbus_secret_service_keyring_store::Store::new().map_err(why)?;
        #[cfg(target_os = "macos")]
        let store: Arc<CredentialStore> = apple_native_keyring_store::keychain::Store::new().map_err(why)?;
        #[cfg(windows)]
        let store: Arc<CredentialStore> = windows_native_keyring_store::Store::new().map_err(why)?;
        #[cfg(not(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd", target_os = "macos", windows)))]
        let store: Arc<CredentialStore> = return Err("no keychain support on this system".into());
        Ok(Box::new(OsKeys(store)))
    }
}

#[cfg(not(feature = "keychain"))]
mod os {
    pub fn keys() -> Result<Box<dyn super::Keys>, String> {
        Err("built without the keychain feature".into())
    }
}

/// One game's secrets, open: the map, and the key that seals its file (None:
/// a plain file).
struct Vault {
    file: PathBuf,
    id: String,
    key: Option<[u8; 32]>,
    map: BTreeMap<String, Secret>,
}

impl Vault {
    fn save(&self) -> Result<(), String> {
        let all = gay_formats::secret::all_json(&self.map);
        let bytes = match &self.key {
            Some(k) => seal(k, &self.id, all.to_string().as_bytes()).into_bytes(),
            None => serde_json::to_string_pretty(&all).unwrap_or_default().into_bytes(),
        };
        write_private(&self.file, &bytes).map_err(|e| format!("could not keep the secrets in {}: {e}", self.file.display()))
    }
}

/// The sealed envelope of `plain`: `{"v" 1 "nonce" .. "data" ..}`.
fn seal(key: &[u8; 32], id: &str, plain: &[u8]) -> String {
    use base64::Engine;
    use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM};
    let mut nonce = [0u8; 12];
    getrandom::fill(&mut nonce).expect("the system's random numbers");
    let k = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, key).expect("a 32-byte key"));
    let mut data = plain.to_vec();
    k.seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::from(id.as_bytes()), &mut data).expect("sealing in memory");
    let b64 = base64::engine::general_purpose::STANDARD;
    serde_json::json!({"v": 1, "nonce": b64.encode(nonce), "data": b64.encode(&data)}).to_string()
}

/// The secrets in a sealed file, or None when the key, the id or the bytes
/// don't match.
fn unseal(key: &[u8; 32], id: &str, nonce: [u8; 12], mut data: Vec<u8>) -> Option<BTreeMap<String, Secret>> {
    use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM};
    let k = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, key).ok()?);
    let plain = k.open_in_place(Nonce::assume_unique_for_key(nonce), Aad::from(id.as_bytes()), &mut data).ok()?;
    match crate::load::load::<crate::load::SecretsFile>(plain).ok()? {
        crate::load::SecretsFile::Plain(m) => Some(m),
        crate::load::SecretsFile::Sealed { .. } => None,
    }
}

/// A key as the keychain keeps it: 32 random bytes in base64.
fn new_key() -> ([u8; 32], String) {
    use base64::Engine;
    let mut k = [0u8; 32];
    getrandom::fill(&mut k).expect("the system's random numbers");
    (k, base64::engine::general_purpose::STANDARD.encode(k))
}

fn decode_key(text: &str) -> Result<[u8; 32], String> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(text.trim())
        .ok()
        .and_then(|b| <[u8; 32]>::try_from(b).ok())
        .ok_or_else(|| "the key in the OS keychain is not one this engine made".to_string())
}

/// Open the secrets in `file`: the plain or sealed file, and the key from
/// `keys` (asked only when the backend allows one). Err is why the secrets
/// are locked. A plain file found while the keychain works is sealed, once.
fn open(file: PathBuf, id: String, backend: Backend, keys: OpenKeys) -> Result<Vault, String> {
    use crate::load::SecretsFile;
    let bytes = match std::fs::read(&file) {
        Ok(b) => Some(b),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("can't read {}: {e}", file.display())),
    };
    let parsed = match &bytes {
        Some(b) => crate::load::load::<SecretsFile>(b).map_err(|e| format!("{}: {e}", file.display()))?,
        None => SecretsFile::Plain(BTreeMap::new()),
    };
    match parsed {
        SecretsFile::Sealed { nonce, data } => {
            if backend == Backend::File {
                return Err(format!("{} is sealed with a key in the OS keychain, and --secrets file was asked", file.display()));
            }
            let keys = keys().map_err(|why| format!("the key of {} is in the OS keychain, which can't be reached ({why})", file.display()))?;
            let text = keys.get(&id).map_err(|why| format!("the OS keychain didn't give the key of {} ({why})", file.display()))?;
            let text = text.ok_or_else(|| format!("the key of {} is not in the OS keychain", file.display()))?;
            let key = decode_key(&text)?;
            let map = unseal(&key, &id, nonce, data).ok_or_else(|| format!("{} doesn't open with its key (changed or damaged)", file.display()))?;
            Ok(Vault { file, id, key: Some(key), map })
        }
        SecretsFile::Plain(map) => {
            if backend == Backend::File {
                return Ok(Vault { file, id, key: None, map });
            }
            let key = keys().and_then(|k| match k.get(&id)? {
                Some(text) => decode_key(&text),
                None => {
                    let (key, text) = new_key();
                    k.set(&id, &text)?;
                    Ok(key)
                }
            });
            match key {
                Ok(key) => {
                    let v = Vault { file, id, key: Some(key), map };
                    if bytes.is_some() {
                        v.save()?;
                        gay_formats::note!("[secret] sealed {} with a key in the OS keychain", v.file.display());
                    }
                    Ok(v)
                }
                Err(why) if backend == Backend::Keychain => Err(format!("no OS keychain ({why})")),
                Err(why) => {
                    gay_formats::note!("[secret] no OS keychain ({why}); keeping secrets in {}", file.display());
                    Ok(Vault { file, id, key: None, map })
                }
            }
        }
    }
}

enum State {
    Closed(OpenKeys),
    Opening(Receiver<Result<Vault, String>>),
    Open(Vault),
    Locked(String),
}

/// A game's secrets on the desktop, opened the first time one is needed.
pub struct Store {
    file: PathBuf,
    id: String,
    backend: Backend,
    state: State,
    /// `secret` effects that came while the store was opening, in order.
    sets: Vec<(String, Change)>,
}

impl Store {
    /// The secrets in `file`, with keys from the OS keychain.
    pub fn new(file: PathBuf, backend: Backend) -> Store {
        Store::with_keys(file, backend, Box::new(os_keys))
    }

    pub fn with_keys(file: PathBuf, backend: Backend, keys: OpenKeys) -> Store {
        Store { id: game_id(&file), file, backend, state: State::Closed(keys), sets: Vec::new() }
    }

    /// Start opening, or see whether it is done.
    fn poll(&mut self) {
        let state = std::mem::replace(&mut self.state, State::Locked(String::new()));
        self.state = match state {
            State::Closed(keys) => {
                let (tx, rx) = std::sync::mpsc::channel();
                let (file, id, backend) = (self.file.clone(), self.id.clone(), self.backend);
                std::thread::spawn(move || {
                    let _ = tx.send(open(file, id, backend, keys));
                });
                State::Opening(rx)
            }
            State::Opening(rx) => match rx.try_recv() {
                Ok(r) => self.opened(r),
                Err(TryRecvError::Empty) => State::Opening(rx),
                Err(TryRecvError::Disconnected) => self.opened(Err("the keychain's thread stopped".into())),
            },
            other => other,
        };
    }

    /// The store opened (or didn't): keep the secrets set meanwhile.
    fn opened(&mut self, r: Result<Vault, String>) -> State {
        let sets = std::mem::take(&mut self.sets);
        match r {
            Ok(mut v) => {
                if !sets.is_empty() {
                    for (name, change) in sets {
                        if let Err(e) = crate::http::change_secret(&mut v.map, name, change) {
                            gay_formats::note!("[secret] {e}");
                        }
                    }
                    if let Err(e) = v.save() {
                        gay_formats::note!("[secret] {e}");
                    }
                }
                State::Open(v)
            }
            Err(why) => {
                gay_formats::note!("[secret] secrets are locked: {why}");
                for (name, _) in sets {
                    gay_formats::note!("[secret] {name:?} not kept: secrets are locked");
                }
                State::Locked(why)
            }
        }
    }

    /// Wait for the store to open (up to `most`): at exit, so secrets set
    /// while it opened are written.
    fn finish(&mut self, most: std::time::Duration) {
        if let State::Opening(rx) = &self.state {
            let r = rx.recv_timeout(most).unwrap_or_else(|_| Err("the keychain didn't answer before the game closed".into()));
            self.state = self.opened(r);
        }
    }
}

impl SecretStore for Store {
    fn get(&mut self, name: &str) -> Lookup {
        self.poll();
        match &self.state {
            State::Open(v) => v.map.get(name).map_or(Lookup::Missing, |s| Lookup::Found(s.clone())),
            State::Locked(why) => Lookup::Locked(why.clone()),
            State::Closed(_) | State::Opening(_) => Lookup::Opening,
        }
    }

    fn change(&mut self, name: String, change: Change) -> Result<(), String> {
        self.poll();
        match &mut self.state {
            State::Open(v) => {
                crate::http::change_secret(&mut v.map, name, change)?;
                v.save()
            }
            State::Locked(why) => Err(format!("{name:?} not kept: secrets are locked: {why}")),
            State::Closed(_) | State::Opening(_) => {
                self.sets.push((name, change));
                Ok(())
            }
        }
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        if !self.sets.is_empty() {
            self.finish(std::time::Duration::from_secs(60));
        }
    }
}

/// Write `bytes` to `file`, readable and writable by its owner only.
fn write_private(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = file.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".secrets.{}.tmp", std::process::id()));
    // A stale one (a crash, a reused pid) would keep its own mode: `mode`
    // only applies to a file this call creates.
    let _ = std::fs::remove_file(&tmp);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    std::io::Write::write_all(&mut o.open(&tmp)?, bytes)?;
    std::fs::rename(&tmp, file).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// `gay secrets [list]` and `gay secrets forget <game-dir|id>`:
/// list the games that keep secrets, or forget one game's secrets file and
/// its key in the keychain (the way out of `secrets are locked`, and of the
/// files a moved game folder leaves behind).
pub fn cli(args: &[String]) -> anyhow::Result<()> {
    const USAGE: &str = "usage: gay secrets [list] | gay secrets forget <game-dir | id>";
    match args.first().map(String::as_str) {
        None | Some("list") => {
            let dir = secrets_dir().ok_or_else(|| anyhow::anyhow!("no user data folder"))?;
            let mut names: Vec<_> = std::fs::read_dir(&dir).map(|d| d.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect()).unwrap_or_default();
            names.sort();
            if names.is_empty() {
                println!("no game keeps secrets in {}", dir.display());
            }
            for p in names {
                let sealed = std::fs::read(&p).ok().and_then(|b| crate::load::load::<crate::load::SecretsFile>(&b).ok());
                let how = match sealed {
                    Some(crate::load::SecretsFile::Sealed { .. }) => "sealed, key in the OS keychain",
                    Some(_) => "plain file",
                    None => "unreadable",
                };
                println!("{}  ({how})", game_id(&p));
            }
            println!("(bundled games keep theirs in their own data folder; forget one by its name)");
            Ok(())
        }
        Some("forget") if args.len() == 2 => {
            let what = &args[1];
            let path = Path::new(what);
            let file = if path.is_dir() {
                file_for(path, None)
            } else if *what == crate::save::folder_name(what) {
                let own = secrets_dir().map(|d| d.join(format!("{what}.json")));
                match own {
                    Some(f) if f.exists() => Some(f),
                    _ => crate::save::user_dir(what).and_then(|d| Some(d.parent()?.join("secrets.json"))).filter(|f| f.exists()).or(own),
                }
            } else {
                anyhow::bail!("{what:?} is neither a game folder nor a game id (see `gay secrets list`)")
            };
            let file = file.ok_or_else(|| anyhow::anyhow!("no user data folder"))?;
            let id = game_id(&file);
            match std::fs::remove_file(&file) {
                Ok(()) => println!("removed {}", file.display()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => println!("no secrets file {}", file.display()),
                Err(e) => anyhow::bail!("{}: {e}", file.display()),
            }
            match os_keys().and_then(|k| k.delete(&id)) {
                Ok(true) => println!("removed the key of {id} from the OS keychain"),
                Ok(false) => println!("no key for {id} in the OS keychain"),
                Err(why) => println!("the OS keychain can't be reached ({why}); no key removed"),
            }
            Ok(())
        }
        _ => anyhow::bail!("{USAGE}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// Keys in memory; `locked` makes every call fail, as a locked keyring.
    #[derive(Clone, Default)]
    struct MemKeys(Arc<Mutex<(BTreeMap<String, String>, bool)>>);

    impl Keys for MemKeys {
        fn get(&self, id: &str) -> Result<Option<String>, String> {
            let k = self.0.lock().unwrap();
            if k.1 { Err("locked".into()) } else { Ok(k.0.get(id).cloned()) }
        }
        fn set(&self, id: &str, key: &str) -> Result<(), String> {
            let mut k = self.0.lock().unwrap();
            if k.1 {
                return Err("locked".into());
            }
            k.0.insert(id.into(), key.into());
            Ok(())
        }
        fn delete(&self, id: &str) -> Result<bool, String> {
            Ok(self.0.lock().unwrap().0.remove(id).is_some())
        }
    }

    impl MemKeys {
        fn open(&self) -> OpenKeys {
            let k = self.clone();
            Box::new(move || Ok(Box::new(k) as Box<dyn Keys>))
        }
        fn lock(&self, locked: bool) {
            self.0.lock().unwrap().1 = locked;
        }
    }

    fn none() -> OpenKeys {
        Box::new(|| Err("no session bus".into()))
    }

    fn tmp(name: &str) -> PathBuf {
        let d = gay_test_tmp::dir().join(format!("gay-secrets-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    /// Ask until the store has opened.
    fn get(s: &mut Store, name: &str) -> Lookup {
        for _ in 0..500 {
            match s.get(name) {
                Lookup::Opening => std::thread::sleep(std::time::Duration::from_millis(5)),
                l => return l,
            }
        }
        panic!("the store never opened")
    }

    fn set(s: &mut Store, name: &str, value: Option<&str>) {
        s.change(name.into(), value.map_or(Change::Forget, |v| Change::Keep(v.into()))).unwrap();
    }

    #[test]
    fn sealed_with_a_key_in_the_keychain() {
        let dir = tmp("sealed");
        let file = dir.join("pong-12345678.json");
        let keys = MemKeys::default();
        let mut s = Store::with_keys(file.clone(), Backend::Auto, keys.open());
        set(&mut s, "github", Some("ghp_secret_value")); // queued while it opens
        assert_eq!(get(&mut s, "github"), Lookup::Found("ghp_secret_value".into()));
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains("ghp_secret_value") && text.contains("\"nonce\""), "{text}");
        assert!(keys.0.lock().unwrap().0.contains_key("pong-12345678"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        }
        // A new run reads it back.
        let mut s = Store::with_keys(file.clone(), Backend::Auto, keys.open());
        assert_eq!(get(&mut s, "github"), Lookup::Found("ghp_secret_value".into()));
        set(&mut s, "github", None);
        assert_eq!(get(&mut s, "github"), Lookup::Missing);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn another_game_or_a_changed_file_does_not_open() {
        let dir = tmp("swap");
        let (a, b) = (dir.join("a-11111111.json"), dir.join("b-22222222.json"));
        let keys = MemKeys::default();
        for f in [&a, &b] {
            let mut s = Store::with_keys(f.clone(), Backend::Auto, keys.open());
            set(&mut s, "k", Some("v"));
            assert_eq!(get(&mut s, "k"), Lookup::Found("v".into()));
        }
        // b's file under a's name: a's key and id don't open it.
        let a_was = std::fs::read(&a).unwrap();
        std::fs::copy(&b, &a).unwrap();
        let mut s = Store::with_keys(a.clone(), Backend::Auto, keys.open());
        assert!(matches!(get(&mut s, "k"), Lookup::Locked(w) if w.contains("doesn't open")));
        // A flipped byte doesn't either, and the file is left alone.
        let mut env = String::from_utf8(a_was).unwrap();
        let at = env.find("\"data\":\"").unwrap() + 9;
        env.replace_range(at..at + 1, if &env[at..at + 1] == "A" { "B" } else { "A" });
        std::fs::write(&a, &env).unwrap();
        let mut s = Store::with_keys(a.clone(), Backend::Auto, keys.open());
        assert!(matches!(get(&mut s, "k"), Lookup::Locked(_)));
        assert!(s.change("k".into(), Change::Keep("new".into())).unwrap_err().contains("secrets are locked"));
        assert_eq!(std::fs::read_to_string(&a).unwrap(), env);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_locked_keychain_never_starts_over() {
        let dir = tmp("locked");
        let file = dir.join("g-33333333.json");
        let keys = MemKeys::default();
        let mut s = Store::with_keys(file.clone(), Backend::Auto, keys.open());
        set(&mut s, "api", Some("token-1"));
        assert_eq!(get(&mut s, "api"), Lookup::Found("token-1".into()));
        drop(s);
        let sealed = std::fs::read(&file).unwrap();
        keys.lock(true);
        let mut s = Store::with_keys(file.clone(), Backend::Auto, keys.open());
        set(&mut s, "api", Some("token-2")); // queued, then dropped: locked
        let l = get(&mut s, "api");
        assert!(matches!(&l, Lookup::Locked(w) if w.contains("didn't give the key") && !w.contains("token")), "{l:?}");
        assert_eq!(std::fs::read(&file).unwrap(), sealed);
        // No keychain at all: the same.
        let mut s = Store::with_keys(file.clone(), Backend::Auto, none());
        assert!(matches!(get(&mut s, "api"), Lookup::Locked(w) if w.contains("can't be reached (no session bus)")));
        // --secrets file can't open a sealed file either.
        let mut s = Store::with_keys(file.clone(), Backend::File, keys.open());
        assert!(matches!(get(&mut s, "api"), Lookup::Locked(w) if w.contains("--secrets file")));
        assert_eq!(std::fs::read(&file).unwrap(), sealed);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_keychain_keeps_the_plain_file_and_upgrades_it_later() {
        let dir = tmp("plain");
        let file = dir.join("g-44444444.json");
        let mut s = Store::with_keys(file.clone(), Backend::Auto, none());
        set(&mut s, "api", Some("plain-token"));
        assert_eq!(get(&mut s, "api"), Lookup::Found("plain-token".into()));
        assert!(std::fs::read_to_string(&file).unwrap().contains("plain-token"));
        // A locked keychain with nothing sealed yet: the plain file too.
        let keys = MemKeys::default();
        keys.lock(true);
        let mut s = Store::with_keys(file.clone(), Backend::Auto, keys.open());
        assert_eq!(get(&mut s, "api"), Lookup::Found("plain-token".into()));
        // --secrets keychain refuses to go on without one.
        let mut s = Store::with_keys(file.clone(), Backend::Keychain, keys.open());
        assert!(matches!(get(&mut s, "api"), Lookup::Locked(w) if w.contains("no OS keychain")));
        // The keychain works again: the file is sealed, once.
        keys.lock(false);
        let mut s = Store::with_keys(file.clone(), Backend::Auto, keys.open());
        assert_eq!(get(&mut s, "api"), Lookup::Found("plain-token".into()));
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains("plain-token") && text.contains("\"v\":1"), "{text}");
        // --secrets file writes plain and never touches the keychain.
        let other = dir.join("h-55555555.json");
        let mut s = Store::with_keys(other.clone(), Backend::File, Box::new(|| panic!("the keychain was asked")));
        set(&mut s, "x", Some("y"));
        assert_eq!(get(&mut s, "x"), Lookup::Found("y".into()));
        assert!(std::fs::read_to_string(&other).unwrap().contains("\"y\""));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_made_secret_waits_for_the_store_and_stays() {
        let dir = tmp("made");
        let file = dir.join("g-77777777.json");
        let mut s = Store::with_keys(file.clone(), Backend::Auto, none());
        s.change("key".into(), Change::Make(Vec::new())).unwrap();
        let Lookup::Found(made) = get(&mut s, "key") else { panic!("no secret was made") };
        assert_eq!(made.value.len(), 64);
        drop(s);
        let mut s = Store::with_keys(file, Backend::Auto, none());
        s.change("key".into(), Change::Make(Vec::new())).unwrap();
        assert_eq!(get(&mut s, "key"), Lookup::Found(made));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hosts_are_kept_with_the_secret() {
        let dir = tmp("hosts");
        for (name, backend) in [("s-88888888.json", Backend::Auto), ("p-99999999.json", Backend::File)] {
            let keys = MemKeys::default();
            let bound = Secret { value: "v".into(), hosts: vec!["a.dev".into()] };
            let mut s = Store::with_keys(dir.join(name), backend, keys.open());
            s.change("k".into(), Change::Keep(bound.clone())).unwrap();
            s.change("old".into(), Change::Keep("w".into())).unwrap();
            assert_eq!(get(&mut s, "k"), Lookup::Found(bound.clone()));
            let mut s = Store::with_keys(dir.join(name), backend, keys.open());
            assert_eq!(get(&mut s, "k"), Lookup::Found(bound));
            assert_eq!(get(&mut s, "old"), Lookup::Found("w".into()));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_secrets_limit_holds() {
        let dir = tmp("limit");
        let mut s = Store::with_keys(dir.join("g-66666666.json"), Backend::Auto, none());
        assert_eq!(get(&mut s, "x"), Lookup::Missing);
        for i in 0..crate::http::MAX_SECRETS {
            set(&mut s, &format!("k{i}"), Some("v"));
        }
        assert!(s.change("one-more".into(), Change::Keep("v".into())).unwrap_err().contains("more than"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_of_its_own_per_game() {
        let bundled = file_for(Path::new("."), Some(PathBuf::from("/data/Gaugeloft"))).unwrap();
        assert_eq!(bundled, PathBuf::from("/data/Gaugeloft/secrets.json"));
        assert_eq!(game_id(&bundled), "Gaugeloft");
        if let Some(f) = file_for(Path::new("examples/games/pong"), None) {
            let name = f.file_name().unwrap().to_string_lossy().into_owned();
            assert!(f.parent().unwrap().ends_with("GAY Engine/secrets") && name.starts_with("pong-") && name.len() == "pong-12345678.json".len(), "{}", f.display());
            assert_eq!(format!("{}.json", game_id(&f)), name);
        }
        // Two games in folders of the same name keep apart.
        let a = file_name(Path::new("/home/p/games/gaugeloft"));
        let b = file_name(Path::new("/home/p/Downloads/gaugeloft"));
        assert!(a.starts_with("gaugeloft-") && b.starts_with("gaugeloft-") && a != b, "{a} {b}");
        assert_eq!(a, file_name(Path::new("/home/p/games/gaugeloft")));
    }

    #[test]
    fn backends() {
        assert_eq!(Backend::parse("keychain"), Ok(Backend::Keychain));
        assert_eq!(Backend::parse("file"), Ok(Backend::File));
        assert_eq!(Backend::parse(""), Ok(Backend::Auto));
        assert!(Backend::parse("vault").is_err());
    }
}
