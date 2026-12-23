//! An app's secrets (app.yaml `secrets:`): the app holds a handle for each,
//! never its value. `req.secrets.NAME` is the handle, plain text that stands
//! for the secret only in this server process; an ask that names it where a
//! key goes is done with the value, here on the Rust side, and no answer
//! gives the value back ([`Secrets::scrub`]).
//!
//! A handle is filled only where the answer is a MAC or a signature made
//! with it, or one bit about it: `hmac`'s `key`, `sign-jwt`'s `key`, `jwt`'s
//! `keys`, both sides of `same`, and `upload-url`'s store `secret`. Anywhere
//! else it stays the handle's own text, which tells nobody anything.

use serde_json::{Map, Value};

/// How every handle starts.
const PREFIX: &str = "gaysecret_";

/// The hex digits of a handle's nonce.
const NONCE_LEN: usize = 32;

/// The nonce of the handles a test file's `secrets:` get, so a test can
/// write one out.
pub const TEST_NONCE: &str = "00000000000000000000000000000000";

/// A shorter value isn't looked for in answers: it would turn up by chance.
const MIN_SCRUBBED: usize = 8;

/// The secrets of one app, as they are now.
#[derive(Clone, Default)]
pub struct Secrets {
    /// 32 hex digits, the same for as long as the process runs.
    nonce: String,
    /// Each name of app.yaml `secrets:`, and its value when it has one.
    list: Vec<(String, Option<String>)>,
}

/// The names, never a value: a `{:?}` in a log or a panic shows no secret.
impl std::fmt::Debug for Secrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.list.iter().map(|(n, v)| format!("{n}: {}", if v.is_some() { "set" } else { "not set" }))).finish()
    }
}

/// Why a handle can't be filled.
fn stale(name: &str) -> String {
    format!("the handle of secret {name} is not from this server (a handle stands for its secret only while the server that made it runs: read req.secrets again, never store one)")
}

/// A name a handle can carry: letters, digits and `_`, as a variable's.
pub fn name_ok(n: &str) -> bool {
    !n.is_empty() && n.len() <= 128 && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// The name and nonce of `s` when it is a handle, whole.
fn parts(s: &str) -> Option<(&str, &str)> {
    let rest = s.strip_prefix(PREFIX)?.strip_suffix('_')?;
    let at = rest.len().checked_sub(NONCE_LEN)?;
    let (name, nonce) = (rest.get(..at)?.strip_suffix('_')?, &rest[at..]);
    (name_ok(name) && nonce.bytes().all(|b| b.is_ascii_hexdigit())).then_some((name, nonce))
}

impl Secrets {
    /// `nonce`: 32 hex digits. `values`: each name's value, nil when unset.
    pub fn new(nonce: &str, values: &Map<String, Value>) -> Secrets {
        let list = values.iter().map(|(n, v)| (n.clone(), v.as_str().filter(|s| !s.is_empty()).map(str::to_string))).collect();
        Secrets { nonce: nonce.to_string(), list }
    }

    /// `req.secrets`: each secret's handle, nil for one with no value (so
    /// an app can tell whether it is set).
    pub fn handles(&self) -> Map<String, Value> {
        self.list
            .iter()
            .map(|(n, v)| (n.clone(), if v.is_some() { Value::String(format!("{PREFIX}{n}_{}_", self.nonce)) } else { Value::Null }))
            .collect()
    }

    /// The value `text` stands for where a key goes: None when it is no
    /// handle (a key written out, as before); an error for a handle this
    /// server can't fill, or one with other text around it.
    fn value(&self, text: &str) -> Result<Option<&str>, String> {
        let Some((name, nonce)) = parts(text) else {
            // Filling part of a key would give a MAC of text the app chose around the secret.
            if self.list.iter().any(|(n, _)| text.contains(&format!("{PREFIX}{n}_"))) {
                return Err("a secret's handle goes where a key goes whole, with nothing before or after it".into());
            }
            return Ok(None);
        };
        if nonce != self.nonce {
            return Err(stale(name));
        }
        match self.list.iter().find(|(n, _)| n == name) {
            Some((_, Some(v))) => Ok(Some(v)),
            Some((_, None)) => Err(format!("secret {name} has no value")),
            None => Err(format!("{name} isn't in app.yaml secrets")),
        }
    }

    /// `effect` with the handles in its key positions filled, when it has
    /// any (None: do the ask as it is). An error is the ask's failure.
    pub fn fill(&self, effect: &Value) -> Result<Option<Value>, String> {
        let Some((kind, body)) = effect.as_object().and_then(|m| m.iter().next()) else { return Ok(None) };
        // Where the kind takes a key: the path to it in the ask's body.
        let places: &[&[&str]] = match kind.as_str() {
            "hmac" | "sign-jwt" => &[&["key"]],
            "jwt" => &[&["keys"]],
            "upload-url" => &[&["store", "secret"]],
            "same" => {
                let Some(pair) = body.as_array() else { return Ok(None) };
                let mut out = None;
                for (i, v) in pair.iter().enumerate() {
                    let Some(v) = v.as_str().map(|s| self.value(s)).transpose().map_err(|e| format!("same: {e}"))?.flatten() else { continue };
                    out.get_or_insert_with(|| effect.clone())[kind.as_str()][i] = Value::String(v.to_string());
                }
                return Ok(out);
            }
            _ => return Ok(None),
        };
        let mut out = None;
        for path in places {
            let at = path.iter().try_fold(body, |v, k| v.get(k));
            let Some(v) = at.and_then(Value::as_str).map(|s| self.value(s)).transpose().map_err(|e| format!("{kind}: {e}"))?.flatten() else { continue };
            let mut slot = &mut out.get_or_insert_with(|| effect.clone())[kind.as_str()];
            for k in *path {
                slot = &mut slot[*k];
            }
            *slot = Value::String(v.to_string());
        }
        Ok(out)
    }

    /// `answer` with every secret's value taken out of its text (keys too),
    /// `[secret NAME]` in its place: what an ask answers never holds one,
    /// whatever the other side sent back or an error message quoted.
    pub fn scrub(&self, mut answer: Value) -> Value {
        let known: Vec<(&str, &str)> = self.list.iter().filter_map(|(n, v)| Some((n.as_str(), v.as_deref().filter(|v| v.len() >= MIN_SCRUBBED)?))).collect();
        if !known.is_empty() {
            scrub_in(&mut answer, &known);
        }
        answer
    }
}

fn scrubbed(s: &str, known: &[(&str, &str)]) -> Option<String> {
    let mut out: Option<String> = None;
    for (name, value) in known {
        let now = out.as_deref().unwrap_or(s);
        if now.contains(value) {
            out = Some(now.replace(value, &format!("[secret {name}]")));
        }
    }
    out
}

fn scrub_in(v: &mut Value, known: &[(&str, &str)]) {
    match v {
        Value::String(s) => {
            if let Some(t) = scrubbed(s, known) {
                *s = t;
            }
        }
        Value::Array(l) => l.iter_mut().for_each(|x| scrub_in(x, known)),
        Value::Object(m) => {
            if m.keys().any(|k| scrubbed(k, known).is_some()) {
                *m = std::mem::take(m).into_iter().map(|(k, x)| (scrubbed(&k, known).unwrap_or(k), x)).collect();
            }
            m.values_mut().for_each(|x| scrub_in(x, known));
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn secrets() -> Secrets {
        let Value::Object(m) = json!({"API_KEY": "s3cret-value-1", "SIGNING_KEY": "hs256:c2VjcmV0LXNlY3JldA", "UNSET": null, "PIN": "1234"}) else { unreachable!() };
        Secrets::new(TEST_NONCE, &m)
    }

    fn handle(name: &str) -> String {
        format!("gaysecret_{name}_{TEST_NONCE}_")
    }

    #[test]
    fn a_handle_names_its_secret_and_an_unset_one_is_nil() {
        let h = secrets().handles();
        assert_eq!(h["API_KEY"], json!("gaysecret_API_KEY_00000000000000000000000000000000_"));
        assert_eq!(h["UNSET"], Value::Null);
        assert_eq!(parts(&handle("A_B_C")), Some(("A_B_C", TEST_NONCE)));
        for not in ["gaysecret_A_0000_", "gaysecret__00000000000000000000000000000000_", "xgaysecret_A_00000000000000000000000000000000_", "gaysecret_A_00000000000000000000000000000000", "gaysecret_A_0000000000000000000000000000000g_"] {
            assert_eq!(parts(not), None, "{not}");
        }
    }

    #[test]
    fn key_positions_are_filled_and_nothing_else() {
        let s = secrets();
        let key = handle("API_KEY");
        assert_eq!(s.fill(&json!({"hmac": {"key": key, "text": key}})).unwrap(), Some(json!({"hmac": {"key": "s3cret-value-1", "text": key}})));
        assert_eq!(s.fill(&json!({"sign-jwt": {"key": handle("SIGNING_KEY"), "claims": {}}})).unwrap().unwrap()["sign-jwt"]["key"], json!("hs256:c2VjcmV0LXNlY3JldA"));
        assert_eq!(s.fill(&json!({"jwt": {"keys": key, "token": key}})).unwrap().unwrap()["jwt"], json!({"keys": "s3cret-value-1", "token": key}));
        assert_eq!(s.fill(&json!({"same": [key, "guess"]})).unwrap(), Some(json!({"same": ["s3cret-value-1", "guess"]})));
        assert_eq!(s.fill(&json!({"same": ["guess", key]})).unwrap(), Some(json!({"same": ["guess", "s3cret-value-1"]})));
        let store = json!({"account": "a", "bucket": "b", "key-id": key, "secret": key});
        assert_eq!(s.fill(&json!({"upload-url": {"store": store, "key": key}})).unwrap().unwrap()["upload-url"], json!({"store": {"account": "a", "bucket": "b", "key-id": key, "secret": "s3cret-value-1"}, "key": key}));
        // No handle, or a kind with no key: the ask as it is.
        for plain in [json!({"hmac": {"key": "written out", "text": "t"}}), json!({"hash": {"text": key}}), json!({"kv": {"set": "k", "value": key}}), json!({"fetch": {"url": key}}), json!({"same": "x"}), json!(null)] {
            assert_eq!(s.fill(&plain).unwrap(), None, "{plain}");
        }
    }

    #[test]
    fn a_handle_that_cannot_be_filled_fails_the_ask() {
        let s = secrets();
        let err = |e: Value| s.fill(&e).unwrap_err();
        let old = "gaysecret_API_KEY_0123456789abcdef0123456789abcdef_";
        assert!(err(json!({"hmac": {"key": old, "text": "t"}})).starts_with("hmac: the handle of secret API_KEY is not from this server"));
        assert_eq!(err(json!({"hmac": {"key": handle("UNSET"), "text": "t"}})), "hmac: secret UNSET has no value");
        assert_eq!(err(json!({"same": [handle("NOPE"), "x"]})), "same: NOPE isn't in app.yaml secrets");
        assert!(err(json!({"hmac": {"key": format!("AWS4{}", handle("API_KEY")), "text": "t"}})).contains("whole, with nothing before or after it"));
        // Text that only looks like the start of one is a key as before.
        assert_eq!(s.fill(&json!({"hmac": {"key": "gaysecret_ is our prefix", "text": "t"}})).unwrap(), None);
    }

    #[test]
    fn answers_never_hold_a_value() {
        let s = secrets();
        let a = s.scrub(json!({"ok": false, "error": "bad key s3cret-value-1 (s3cret-value-1)", "rows": [{"s3cret-value-1": 1, "pin": "1234"}], "n": 3}));
        assert_eq!(a, json!({"ok": false, "error": "bad key [secret API_KEY] ([secret API_KEY])", "rows": [{"[secret API_KEY]": 1, "pin": "1234"}], "n": 3}));
        assert_eq!(Secrets::default().scrub(json!("s3cret-value-1")), json!("s3cret-value-1"));
        let shown = format!("{s:?}");
        assert!(shown.contains("API_KEY: set") && shown.contains("UNSET: not set") && !shown.contains("s3cret") && !shown.contains("1234"), "{shown}");
    }
}
