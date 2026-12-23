//! An app's secrets (app.yaml `secrets:`): the app holds a handle for each,
//! never its value. `req.secrets.NAME` is the handle, plain text that stands
//! for the secret only in this server process; an ask that names it where a
//! key goes is done with the value, here on the Rust side, and no answer
//! gives the value back ([`Secrets::scrub`]).
//!
//! A handle is filled only where the answer is a MAC or a signature made
//! with it, or one bit about it: `hmac`'s `key`, `sign-jwt`'s `key`, `jwt`'s
//! `keys`, one side of `same`, and `upload-url`'s store `secret`. Anywhere
//! else it stays the handle's own text, which tells nobody anything.
//!
//! The other side of a `same` is often what a stranger sent. A handle there,
//! or text that looks like one, is false: neither the secret (or a handle
//! someone saw would do for the secret itself) nor an error (a map, which an
//! app's `if` takes for a yes).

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
    /// What [`Secrets::scrub`] looks for and what it puts there, longest
    /// first: a value may hold another one.
    scrubs: Vec<(String, String)>,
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
        let list: Vec<(String, Option<String>)> = values.iter().map(|(n, v)| (n.clone(), v.as_str().filter(|s| !s.is_empty()).map(str::to_string))).collect();
        let mut scrubs = Vec::new();
        for (n, v) in &list {
            let Some(v) = v.as_deref().filter(|v| v.len() >= MIN_SCRUBBED) else { continue };
            // As it is, and as JSON text writes it (a PEM key's line breaks).
            let quoted = Value::String(v.to_string()).to_string();
            let quoted = &quoted[1..quoted.len() - 1];
            if quoted != v {
                scrubs.push((quoted.to_string(), format!("[secret {n}]")));
            }
            scrubs.push((v.to_string(), format!("[secret {n}]")));
        }
        scrubs.sort_by_key(|(v, _)| std::cmp::Reverse(v.len()));
        Secrets { nonce: nonce.to_string(), list, scrubs }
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
    /// any (None: do the ask as it is). An Err is the ask's answer: it
    /// can't be done.
    pub fn fill(&self, effect: &Value) -> Result<Option<Value>, Value> {
        let Some((kind, body)) = effect.as_object().and_then(|m| m.iter().next()) else { return Ok(None) };
        // Where the kind takes a key: the path to it in the ask's body.
        let places: &[&[&str]] = match kind.as_str() {
            "hmac" | "sign-jwt" => &[&["key"]],
            "jwt" => &[&["keys"]],
            "upload-url" => &[&["store", "secret"]],
            "same" => return self.fill_same(effect, body),
            _ => return Ok(None),
        };
        let mut out = None;
        for path in places {
            let at = path.iter().try_fold(body, |v, k| v.get(k));
            let Some(v) = at.and_then(Value::as_str).map(|s| self.value(s)).transpose().map_err(|e| failed(format!("{kind}: {e}")))?.flatten() else { continue };
            let mut slot = &mut out.get_or_insert_with(|| effect.clone())[kind.as_str()];
            for k in *path {
                slot = &mut slot[*k];
            }
            *slot = Value::String(v.to_string());
        }
        Ok(out)
    }

    /// `same`: one side is a handle and the other is not. Two handles, or one
    /// that can't be filled, is the answer false (see the top of this file).
    fn fill_same(&self, effect: &Value, body: &Value) -> Result<Option<Value>, Value> {
        let mut out = None;
        for (i, v) in body.as_array().into_iter().flatten().enumerate() {
            match v.as_str().map_or(Ok(None), |s| self.value(s)) {
                Ok(None) => {}
                Ok(Some(v)) if out.is_none() => out.insert(effect.clone())["same"][i] = Value::String(v.to_string()),
                Ok(Some(_)) | Err(_) => return Err(Value::Bool(false)),
            }
        }
        Ok(out)
    }

    /// `answer` with every secret's value taken out of its text (keys too),
    /// `[secret NAME]` in its place: what an ask answers never holds one,
    /// whatever the other side sent back or an error message quoted.
    pub fn scrub(&self, mut answer: Value) -> Value {
        if !self.scrubs.is_empty() {
            scrub_in(&mut answer, &self.scrubs);
        }
        answer
    }
}

fn failed(why: String) -> Value {
    serde_json::json!({"ok": false, "error": why})
}

fn scrubbed(s: &str, scrubs: &[(String, String)]) -> Option<String> {
    let mut out: Option<String> = None;
    for (value, instead) in scrubs {
        let now = out.as_deref().unwrap_or(s);
        if now.contains(value) {
            out = Some(now.replace(value, instead));
        }
    }
    out
}

fn scrub_in(v: &mut Value, scrubs: &[(String, String)]) {
    match v {
        Value::String(s) => {
            if let Some(t) = scrubbed(s, scrubs) {
                *s = t;
            }
        }
        Value::Array(l) => l.iter_mut().for_each(|x| scrub_in(x, scrubs)),
        Value::Object(m) => {
            if m.keys().any(|k| scrubbed(k, scrubs).is_some()) {
                *m = std::mem::take(m).into_iter().map(|(k, x)| (scrubbed(&k, scrubs).unwrap_or(k), x)).collect();
            }
            m.values_mut().for_each(|x| scrub_in(x, scrubs));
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
        let err = |e: Value| s.fill(&e).unwrap_err()["error"].as_str().unwrap().to_string();
        let old = "gaysecret_API_KEY_0123456789abcdef0123456789abcdef_";
        assert!(err(json!({"hmac": {"key": old, "text": "t"}})).starts_with("hmac: the handle of secret API_KEY is not from this server"));
        assert_eq!(err(json!({"hmac": {"key": handle("UNSET"), "text": "t"}})), "hmac: secret UNSET has no value");
        assert_eq!(err(json!({"jwt": {"keys": handle("NOPE"), "token": "t"}})), "jwt: NOPE isn't in app.yaml secrets");
        assert!(err(json!({"hmac": {"key": format!("AWS4{}", handle("API_KEY")), "text": "t"}})).contains("whole, with nothing before or after it"));
        // Text that only looks like the start of one is a key as before.
        assert_eq!(s.fill(&json!({"hmac": {"key": "gaysecret_ is our prefix", "text": "t"}})).unwrap(), None);
    }

    /// What a stranger sends as their guess can't make `same` true, or an
    /// error, which an app's `if` takes for true.
    #[test]
    fn a_handle_someone_sent_is_no_secret() {
        let s = secrets();
        let key = handle("API_KEY");
        let old = "gaysecret_API_KEY_0123456789abcdef0123456789abcdef_";
        for guess in [key.as_str(), old, &handle("UNSET"), &handle("NOPE"), &format!("x{key}"), "gaysecret_API_KEY_"] {
            assert_eq!(s.fill(&json!({"same": [key, guess]})), Err(json!(false)), "{guess}");
            assert_eq!(s.fill(&json!({"same": [guess, key]})), Err(json!(false)), "{guess}");
        }
        // A handle kept from an earlier run, or with text round it, and the same text sent back.
        for kept in [old.to_string(), format!("Bearer {key}")] {
            assert_eq!(s.fill(&json!({"same": [kept, kept]})), Err(json!(false)), "{kept}");
        }
    }

    #[test]
    fn a_value_that_holds_another_or_is_quoted_goes_whole() {
        let Value::Object(m) = json!({"A": "abcdefgh", "B": "abcdefgh-the-rest", "PEM": "-----BEGIN\nabc\"d\n"}) else { unreachable!() };
        let s = Secrets::new(TEST_NONCE, &m);
        assert_eq!(s.scrub(json!("got abcdefgh-the-rest, abcdefgh")), json!("got [secret B], [secret A]"));
        let body = json!({"key": m["PEM"]}).to_string();
        assert_eq!(s.scrub(json!(body)), json!(r#"{"key":"[secret PEM]"}"#));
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
