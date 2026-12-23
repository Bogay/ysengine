//! Where the values of app.yaml `env:` and `secrets:` names come from
//! (docs/server.md, "Where `env` values come from"). For each name, one of:
//!
//! - the file `NAME_FILE` in the environment points at;
//! - the file `NAME` in the secrets folder (`--secrets-dir DIR`, or systemd's
//!   `$CREDENTIALS_DIRECTORY` when the option isn't given): a Docker or
//!   Compose secret, a mounted Kubernetes Secret, what Vault Agent renders;
//! - the environment variable `NAME`.
//!
//! A name found in two of them stops the server from starting, as which one
//! wins would be a guess. A value from a file is read again every few
//! seconds, so a rotated secret arrives without a restart; a value from the
//! environment changes only with the process.
//!
//! An `env:` value is the app's to read (`req.env`). A `secrets:` value
//! never reaches it: the app gets a handle ([`Secrets`]), which the asks
//! fill.

use gay_server_core::secrets::Secrets;
use gay_server_core::dev_vars::DevVars;
use serde_json::{Map, Value as Json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// The most bytes a value's file may hold (a PEM key is a few KiB).
const MAX_FILE: u64 = 64 * 1024;

/// How long a file's value is used before its file is read again.
const FRESH: Duration = Duration::from_secs(5);

/// What the process environment is asked: a name's value, when it is set to
/// Unicode text. A test hands its own in.
pub type Vars<'a> = &'a dyn Fn(&str) -> Option<String>;

/// The process's own variables.
pub fn process(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// What this process's handles carry (32 hex digits), made once: a handle
/// from another process, or from before a restart, stands for nothing here.
fn nonce() -> Result<&'static str, String> {
    static NONCE: OnceLock<String> = OnceLock::new();
    if let Some(n) = NONCE.get() {
        return Ok(n);
    }
    let mut b = [0u8; 16];
    crate::asks::fill(&mut b).map_err(|e| format!("no randomness for the secrets' handles: {e}"))?;
    Ok(NONCE.get_or_init(|| b.iter().map(|x| format!("{x:02x}")).collect()))
}

/// The values of an app's `env:` and `secrets:` names, and where each comes from.
pub struct Env {
    /// A name and its file, for the names whose value is a file's.
    files: Vec<(String, PathBuf)>,
    /// The names that are secrets.
    secret: Vec<String>,
    /// The secrets the app holds as opaque values (`opaque: true`).
    opaque: Vec<String>,
    nonce: &'static str,
    now: Mutex<Now>,
}

struct Now {
    /// Every name's value, secrets too.
    values: Map<String, Json>,
    /// The secrets among them, as the asks take them.
    secrets: Arc<Secrets>,
    read: Instant,
    /// The names whose file couldn't be read last time: said once, not every
    /// few seconds.
    failed: Vec<String>,
}

impl Env {
    /// Find each name's source and read it: app.yaml's `env:` names and
    /// its `secrets:`. `dir` is `--secrets-dir`.
    pub fn open(env: &[String], secrets: &[String], dir: Option<&Path>) -> Result<Env, String> {
        Env::open_with(env, secrets, dir, &process)
    }

    /// `open` for `gay-server dev`: a name the environment doesn't set takes
    /// its value from the app's `.dev.vars` (dotenv, the file wrangler reads
    /// for a Worker), when there is one. A `NAME_FILE` may be set there too.
    pub fn open_dev(env: &[String], secrets: &[String], dir: Option<&Path>, dev_vars: &Path) -> Result<Env, String> {
        let file = match std::fs::read_to_string(dev_vars) {
            Ok(text) => gay_server_core::load::load::<DevVars>(&text).map_err(|e| format!("{}: {e}", dev_vars.display()))?.0,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(format!("{}: {e}", dev_vars.display())),
        };
        let set = |n: &str| process(n).filter(|v| !v.is_empty()).or_else(|| file.iter().find(|(m, _)| m == n).map(|(_, v)| v.clone()));
        Env::open_with(env, secrets, dir, &set)
    }

    /// `open`, asking `vars` for the environment.
    pub fn open_with(env: &[String], secrets: &[String], dir: Option<&Path>, vars: Vars<'_>) -> Result<Env, String> {
        let nonce = if secrets.is_empty() { "" } else { nonce()? };
        let names = env.iter().chain(secrets);
        let dir: Option<(PathBuf, &str)> = match dir {
            Some(d) => {
                if !d.is_dir() {
                    return Err(format!("--secrets-dir {}: not a folder", d.display()));
                }
                Some((d.to_path_buf(), "--secrets-dir"))
            }
            None => vars("CREDENTIALS_DIRECTORY").filter(|d| !d.is_empty()).map(|d| (PathBuf::from(d), "$CREDENTIALS_DIRECTORY")),
        };
        let mut files = Vec::new();
        let mut values = Map::new();
        for n in names {
            let what = if secrets.contains(n) { "secret" } else { "env" };
            let named = vars(&format!("{n}_FILE")).filter(|p| !p.is_empty());
            // A name is one file name: nothing in it may leave the folder.
            let plain = !n.is_empty() && n != "." && n != ".." && !n.contains(['/', '\\', '\0']);
            let in_dir = match dir.as_ref().filter(|_| plain).map(|(d, from)| (d.join(n), *from)) {
                Some((p, from)) => match std::fs::metadata(&p) {
                    Ok(m) => m.is_file().then_some((p, from)),
                    // A folder this process may not enter isn't an unset name.
                    // (systemd's may be another service's, inherited.)
                    Err(e) if from == "--secrets-dir" && e.kind() != std::io::ErrorKind::NotFound => {
                        return Err(format!("{what} {n}: {}: {e}", p.display()));
                    }
                    Err(_) => None,
                },
                None => None,
            };
            let var = vars(n);
            let mut found = Vec::new();
            if named.is_some() {
                found.push(format!("{n}_FILE"));
            }
            if let Some((p, from)) = &in_dir {
                found.push(format!("{} ({from})", p.display()));
            }
            // Compose's `NAME: ${NAME:-}` sets an empty variable: not a second value.
            if var.as_ref().is_some_and(|v| !v.is_empty()) {
                found.push(format!("the environment variable {n}"));
            }
            if found.len() > 1 {
                return Err(format!("{what} {n} is set in {} places: {}. Keep one.", found.len(), found.join(", ")));
            }
            let value = if let Some(p) = named {
                let p = PathBuf::from(p);
                let v = read(&p).map_err(|e| format!("{n}_FILE: {e}"))?;
                files.push((n.clone(), p));
                v
            } else if let Some((p, _)) = in_dir {
                let v = read(&p).map_err(|e| format!("{what} {n}: {e}"))?;
                files.push((n.clone(), p));
                v
            } else {
                var.map(Json::String).unwrap_or(Json::Null)
            };
            values.insert(n.clone(), value);
        }
        let secret = secrets.to_vec();
        let table = Arc::new(table(nonce, &secret, &[], &values));
        Ok(Env { files, secret, opaque: Vec::new(), nonce, now: Mutex::new(Now { values, secrets: table, read: Instant::now(), failed: Vec::new() }) })
    }

    /// This, with the secrets `names` opaque (app.yaml `secrets: {NAME:
    /// {opaque: true}}`).
    pub fn opaque(mut self, names: &[String]) -> Env {
        self.opaque = names.to_vec();
        let now = self.now.get_mut().unwrap_or_else(|e| e.into_inner());
        now.secrets = Arc::new(table(self.nonce, &self.secret, &self.opaque, &now.values));
        self
    }

    /// The values now, as `req.env`: a file older than a few seconds is read
    /// again first. A file that can't be read then keeps its last value
    /// (Kubernetes swaps a mounted Secret's files, and a read may land in
    /// between), and the error is logged.
    pub fn values(&self) -> Map<String, Json> {
        self.values_after(FRESH)
    }

    /// The app's secrets now (read again as `values` does): their handles
    /// are `req.secrets`, and the asks fill them.
    pub fn secrets(&self) -> Arc<Secrets> {
        self.now_after(FRESH).secrets.clone()
    }

    /// What a name is called in a message.
    fn what(&self, n: &str) -> &'static str {
        if self.secret.iter().any(|s| s == n) { "secret" } else { "env" }
    }

    fn values_after(&self, fresh: Duration) -> Map<String, Json> {
        let now = self.now_after(fresh);
        if self.secret.is_empty() {
            return now.values.clone();
        }
        now.values.iter().filter(|(n, _)| !self.secret.contains(n)).map(|(n, v)| (n.clone(), v.clone())).collect()
    }

    fn now_after(&self, fresh: Duration) -> std::sync::MutexGuard<'_, Now> {
        let lock = || self.now.lock().unwrap_or_else(|e| e.into_inner());
        {
            let mut now = lock();
            if self.files.is_empty() || now.read.elapsed() < fresh {
                return now;
            }
            now.read = Instant::now();
        }
        // Read with the lock free: a slow disk holds up this request only,
        // and the others go on with the values from before.
        let again: Vec<_> = self.files.iter().map(|(n, p)| (n, p, read(p))).collect();
        let mut now = lock();
        let mut rotated = false;
        for (n, p, r) in again {
            let failed = now.failed.iter().position(|f| f == n);
            match r {
                Ok(v) => {
                    if let Some(i) = failed {
                        now.failed.remove(i);
                    }
                    if now.values.get(n) != Some(&v) {
                        crate::log::server(&format!("{} {n}: read again from {}", self.what(n), p.display()));
                        now.values.insert(n.clone(), v);
                        rotated |= self.secret.contains(n);
                    }
                }
                Err(e) if failed.is_none() => {
                    crate::log::server(&format!("{} {n}: {e}; keeping the value read before", self.what(n)));
                    now.failed.push(n.clone());
                }
                Err(_) => {}
            }
        }
        if rotated {
            now.secrets = Arc::new(table(self.nonce, &self.secret, &self.opaque, &now.values));
        }
        now
    }
}

/// The secrets among `values`.
fn table(nonce: &str, secret: &[String], opaque: &[String], values: &Map<String, Json>) -> Secrets {
    Secrets::new(nonce, &secret.iter().map(|n| (n.clone(), values.get(n).cloned().unwrap_or(Json::Null))).collect()).opaque(opaque).settings(&values.iter().filter(|(n, _)| !secret.contains(n)).map(|(n, v)| (n.clone(), v.clone())).collect())
}

/// A file's value: its text without one line break at the end; nil when
/// the file is empty, as an unset variable is.
fn read(p: &Path) -> Result<Json, String> {
    let m = std::fs::metadata(p).map_err(|e| format!("{}: {e}", p.display()))?;
    // A pipe (`<(command)`) gives its text once: the next read would wait forever.
    if !m.is_file() {
        return Err(format!("{}: not a file", p.display()));
    }
    let size = m.len();
    if size > MAX_FILE {
        return Err(format!("{}: {size} bytes, more than the {MAX_FILE} a value may be", p.display()));
    }
    let text = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
    let text = text.strip_suffix('\n').map(|t| t.strip_suffix('\r').unwrap_or(t)).unwrap_or(&text);
    Ok(if text.is_empty() { Json::Null } else { Json::String(text.to_string()) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A scratch folder of the test's own, removed when dropped.
    struct Dir(PathBuf);
    impl Dir {
        fn new(name: &str) -> Dir {
            let d = std::env::temp_dir().join(format!("gay-server-sources-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Dir(d)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn names(n: &[&str]) -> Vec<String> {
        n.iter().map(|s| s.to_string()).collect()
    }

    fn vars(pairs: &[(&str, String)]) -> impl Fn(&str) -> Option<String> + use<> {
        let pairs: Vec<(String, String)> = pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
        move |n| pairs.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone())
    }

    #[test]
    fn a_value_comes_from_a_variable_a_named_file_or_the_folder() {
        let dir = Dir::new("t1");
        std::fs::write(dir.path().join("IN_DIR"), "from the folder\n").unwrap();
        let file = dir.path().join("elsewhere.txt");
        std::fs::write(&file, "-----BEGIN KEY-----\r\nabc\r\n").unwrap();
        std::fs::write(dir.path().join("EMPTY"), "").unwrap();
        let v = vars(&[("PLAIN", "from a variable".into()), ("KEY_FILE", file.display().to_string())]);
        let env = Env::open_with(&names(&["PLAIN", "KEY", "IN_DIR", "EMPTY", "UNSET"]), &[], Some(dir.path()), &v).unwrap();
        assert_eq!(
            Json::Object(env.values()),
            json!({"PLAIN": "from a variable", "KEY": "-----BEGIN KEY-----\r\nabc", "IN_DIR": "from the folder", "EMPTY": null, "UNSET": null})
        );
    }

    #[test]
    fn dev_takes_what_the_environment_leaves_unset_from_dev_vars() {
        let dir = Dir::new("dev-vars");
        let file = dir.path().join(".dev.vars");
        // PATH is set wherever the tests run: the file doesn't replace it.
        std::fs::write(&file, "GAY_TEST_DEV_ONLY='from the file'\nPATH=not-this\nGAY_TEST_DEV_KEY=\"key-line-1\\nkey-line-2\"\n").unwrap();
        let env = Env::open_dev(&names(&["GAY_TEST_DEV_ONLY", "PATH", "GAY_TEST_DEV_UNSET"]), &names(&["GAY_TEST_DEV_KEY"]), None, &file).unwrap();
        let v = env.values();
        assert_eq!((&v["GAY_TEST_DEV_ONLY"], &v["GAY_TEST_DEV_UNSET"]), (&json!("from the file"), &Json::Null));
        assert_ne!(v["PATH"], json!("not-this"));
        assert!(!v.contains_key("GAY_TEST_DEV_KEY") && env.secrets().scrub(json!("key-line-1\nkey-line-2")) != json!("key-line-1\nkey-line-2"));
        // No file is no values; a broken one says where.
        assert_eq!(Env::open_dev(&names(&["GAY_TEST_DEV_ONLY"]), &[], None, &dir.path().join("none")).unwrap().values()["GAY_TEST_DEV_ONLY"], Json::Null);
        std::fs::write(&file, "A='open").unwrap();
        let e = Env::open_dev(&names(&["A"]), &[], None, &file).err().unwrap();
        assert!(e.ends_with(".dev.vars: line 1: A: the quote ' never closes"), "{e}");
    }

    #[test]
    fn systemd_names_the_folder_when_the_option_does_not() {
        let dir = Dir::new("t2");
        std::fs::write(dir.path().join("TOKEN"), "t0").unwrap();
        let v = vars(&[("CREDENTIALS_DIRECTORY", dir.path().display().to_string())]);
        assert_eq!(Env::open_with(&names(&["TOKEN"]), &[], None, &v).unwrap().values()["TOKEN"], json!("t0"));
        // The option's folder is the one used when both are there.
        let other = Dir::new("t3");
        assert_eq!(Env::open_with(&names(&["TOKEN"]), &[], Some(other.path()), &v).unwrap().values()["TOKEN"], Json::Null);
    }

    #[test]
    fn a_name_in_two_places_is_an_error() {
        let dir = Dir::new("t4");
        std::fs::write(dir.path().join("TOKEN"), "a").unwrap();
        let v = vars(&[("TOKEN", "b".into())]);
        let e = Env::open_with(&names(&["TOKEN"]), &[], Some(dir.path()), &v).err().unwrap();
        assert!(e.starts_with("env TOKEN is set in 2 places: ") && e.contains("--secrets-dir") && e.contains("the environment variable TOKEN"), "{e}");
        let v = vars(&[("TOKEN", "b".into()), ("TOKEN_FILE", dir.path().join("TOKEN").display().to_string())]);
        let e = Env::open_with(&names(&["TOKEN"]), &[], None, &v).err().unwrap();
        assert!(e.contains("TOKEN_FILE, the environment variable TOKEN"), "{e}");
    }

    #[test]
    fn an_empty_variable_is_not_a_second_place() {
        let dir = Dir::new("t7");
        std::fs::write(dir.path().join("TOKEN"), "a").unwrap();
        let v = vars(&[("TOKEN", String::new()), ("PLAIN", String::new())]);
        let env = Env::open_with(&names(&["TOKEN", "PLAIN"]), &[], Some(dir.path()), &v).unwrap();
        assert_eq!(Json::Object(env.values()), json!({"TOKEN": "a", "PLAIN": ""}));
    }

    #[test]
    fn a_bad_file_or_folder_says_which() {
        let dir = Dir::new("t5");
        let gone = dir.path().join("gone");
        let v = vars(&[("A_FILE", gone.display().to_string())]);
        let e = Env::open_with(&names(&["A"]), &[], None, &v).err().unwrap();
        assert!(e.starts_with("A_FILE: ") && e.contains("gone"), "{e}");
        let e = Env::open_with(&names(&["A"]), &[], Some(&gone), &vars(&[])).err().unwrap();
        assert!(e.starts_with("--secrets-dir ") && e.ends_with("not a folder"), "{e}");
        std::fs::write(dir.path().join("BIG"), vec![b'x'; MAX_FILE as usize + 1]).unwrap();
        let e = Env::open_with(&names(&["BIG"]), &[], Some(dir.path()), &vars(&[])).err().unwrap();
        assert!(e.contains("more than the 65536 a value may be"), "{e}");
        // A folder (or a pipe) is no value.
        let v = vars(&[("A_FILE", dir.path().display().to_string())]);
        let e = Env::open_with(&names(&["A"]), &[], None, &v).err().unwrap();
        assert!(e.starts_with("A_FILE: ") && e.ends_with("not a file"), "{e}");
        // A name can't reach outside the folder.
        std::fs::write(dir.path().join("x"), "secret").unwrap();
        let sub = dir.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        assert_eq!(Env::open_with(&names(&["../x"]), &[], Some(&sub), &vars(&[])).unwrap().values()["../x"], Json::Null);
    }

    #[test]
    fn a_file_is_read_again_and_a_missing_one_keeps_its_value() {
        let dir = Dir::new("t6");
        let f = dir.path().join("TOKEN");
        std::fs::write(&f, "one\n").unwrap();
        let env = Env::open_with(&names(&["TOKEN", "PLAIN"]), &[], Some(dir.path()), &vars(&[("PLAIN", "p".into())])).unwrap();
        std::fs::write(&f, "two\n").unwrap();
        assert_eq!(env.values()["TOKEN"], json!("one"), "still fresh");
        assert_eq!(env.values_after(Duration::ZERO)["TOKEN"], json!("two"));
        std::fs::remove_file(&f).unwrap();
        let v = env.values_after(Duration::ZERO);
        assert_eq!((&v["TOKEN"], &v["PLAIN"]), (&json!("two"), &json!("p")));
        std::fs::write(&f, "three\n").unwrap();
        assert_eq!(env.values_after(Duration::ZERO)["TOKEN"], json!("three"));
    }

    #[test]
    fn a_secret_is_a_handle_and_never_among_the_values() {
        let dir = Dir::new("t8");
        let f = dir.path().join("KEY");
        std::fs::write(&f, "first-value\n").unwrap();
        let env = Env::open_with(&names(&["MODE"]), &names(&["KEY", "UNSET"]), Some(dir.path()), &vars(&[("MODE", "demo".into())])).unwrap();
        assert_eq!(Json::Object(env.values()), json!({"MODE": "demo"}));
        let handles = env.secrets().handles();
        assert!(handles["KEY"].as_str().unwrap().starts_with("gaysecret_KEY_") && handles["UNSET"].is_null(), "{handles:?}");
        let mac = |env: &Env| env.secrets().fill(&json!({"hmac": {"key": handles["KEY"], "text": "t"}})).unwrap().unwrap()["hmac"]["key"].clone();
        assert_eq!(mac(&env), json!("first-value"));
        // Rotated: the handle the app holds stands for the new value.
        std::fs::write(&f, "second-value\n").unwrap();
        drop(env.now_after(Duration::ZERO));
        assert_eq!((mac(&env), env.secrets().handles()), (json!("second-value"), handles.clone()));
        let e = Env::open_with(&[], &names(&["KEY"]), Some(dir.path()), &vars(&[("KEY", "x".into())])).err().unwrap();
        assert!(e.starts_with("secret KEY is set in 2 places: "), "{e}");
    }
}
