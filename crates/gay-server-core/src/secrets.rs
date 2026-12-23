//! An app's secrets (app.yaml `secrets:`): the app holds a handle for each,
//! never its value. `req.secrets.NAME` is the handle, plain text that stands
//! for the secret only in this server process; an ask that names it where a
//! key goes is done with the value, here on the Rust side, and no answer
//! gives the value back ([`Secrets::scrub`]).
//!
//! A handle is filled only where the answer is a MAC or a signature made
//! with it, or one bit about it: `hmac`'s `key`, `sign-jwt`'s `key`, `jwt`'s
//! `keys`, one side of `same`, and `upload-url`'s store `secret`
//! ([`Secrets::fill`]). A `fetch` sends one ([`Secrets::fill_fetch`]), but
//! only to the hosts and in the part of the request that app.yaml names for
//! that secret ([`SecretRule`]). Anywhere else it stays the handle's own
//! text, which tells nobody anything.
//!
//! A handle is good for one request (or one scheduled run, or one actor
//! event): [`Secrets::scoped`] gives each its own nonce, so a handle that
//! got out and comes back in a later request stands for nothing.
//!
//! A secret marked `opaque: true` goes one step further: the app gets no
//! text at all, but a value the isolate knows again where an ask leaves it
//! ([`crate::isolate`]). Its handle carries a second nonce the app is never
//! shown ([`Secrets::opaque`]), so no text an app can write, or a stranger
//! can send, stands for the secret: only the value from `req.secrets` does.
//!
//! The other side of a `same` is often what a stranger sent. A handle there,
//! or text that looks like one, is false: neither the secret (or a handle
//! someone saw would do for the secret itself) nor an error (a map, which an
//! app's `if` takes for a yes).

use crate::config::{secret_name_ok, SecretRule, SECRET_NAME_MAX as NAME_MAX};
use hmac::{Hmac, Mac};
use serde_json::{Map, Value};
use sha2::Sha256;
use std::collections::BTreeMap;
use std::sync::Arc;

/// How every handle starts.
const PREFIX: &str = "gaysecret_";

/// The hex digits of a handle's nonce.
const NONCE_LEN: usize = 32;

/// The nonce of the handles a test file's `secrets:` get, so a test can
/// write one out.
pub const TEST_NONCE: &str = "00000000000000000000000000000000";

/// The second nonce of a test file's opaque secrets.
pub const TEST_OPAQUE_NONCE: &str = "11111111111111111111111111111111";

/// What `req.secrets.NAME` is for an opaque secret on its way to the
/// isolate: `{OPAQUE handle}`, which the isolate turns into a value that is
/// no text.
pub const OPAQUE: &str = "opaque";

/// A shorter value isn't looked for in answers: it would turn up by chance.
const MIN_SCRUBBED: usize = 8;

/// The secrets of one app, as they are now.
#[derive(Clone, Default)]
pub struct Secrets {
    /// 32 hex digits, the same for as long as the process runs.
    nonce: String,
    /// Each name of app.yaml `secrets:`, and its value when it has one.
    list: Arc<[(String, Option<String>)]>,
    /// What [`Secrets::scrub`] looks for and what it puts there, longest
    /// first: a value may hold another one.
    scrubs: Arc<[(String, String)]>,
    /// The names whose handle is no text for the app (`opaque: true`).
    opaque: Arc<[String]>,
    /// The nonce of their handles, which the app never sees.
    hidden: String,
    /// The app's settings (`env:`) that are text, for a rule's `env:NAME` host.
    settings: Arc<BTreeMap<String, String>>,
}

/// 32 hex digits of the MAC of `text` under `key`.
fn mac_hex(key: &str, text: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(key.as_bytes()).expect("HMAC takes any key length");
    mac.update(text.as_bytes());
    mac.finalize().into_bytes()[..NONCE_LEN / 2].iter().map(|b| format!("{b:02x}")).collect()
}

/// The key of the nonces that opaque handles carry.
fn hidden_key(nonce: &str) -> String {
    format!("{nonce}/opaque")
}

/// Where in a request a handle was found.
#[derive(Clone, Copy)]
enum Place<'a> {
    Url,
    Header(&'a str),
    Body,
}

fn allows(rule: &SecretRule, at: Place) -> bool {
    match at {
        Place::Url => rule.url,
        Place::Body => rule.body,
        Place::Header(h) => rule.headers.iter().any(|x| x.eq_ignore_ascii_case(h)),
    }
}

/// What makes a header's value from a secret: `{"bearer" handle}`,
/// `{"basic" [id handle]}`, `{"oauth-basic" [id handle]}`. `arg` is what the app wrote under its name;
/// `value` gives the text an argument stands for (a handle's secret, or
/// the text itself), and notes that the secret goes in this header.
pub type Signer = fn(arg: &Value, to: &Sending, value: &mut dyn FnMut(&str) -> Result<String, String>) -> Result<String, String>;

/// The request a signer's header goes on, for one that signs it (AWS's
/// SigV4): its secrets are filled in and its `"query"` has joined the URL.
pub struct Sending<'a> {
    /// `get`, `post`, ..: as the app wrote it.
    pub method: &'a str,
    pub url: &'a str,
}

fn bearer(arg: &Value, _: &Sending, value: &mut dyn FnMut(&str) -> Result<String, String>) -> Result<String, String> {
    let token = arg.as_str().ok_or("{\"bearer\" token} wants text")?;
    Ok(format!("Bearer {}", value(token)?))
}

/// HTTP Basic (RFC 7617): `Basic base64(id:secret)`.
fn basic(arg: &Value, _: &Sending, value: &mut dyn FnMut(&str) -> Result<String, String>) -> Result<String, String> {
    use base64::Engine;
    let Some([Value::String(id), Value::String(secret)]) = arg.as_array().map(Vec::as_slice) else { return Err("{\"basic\" [id secret]} wants two texts".into()) };
    let id = value(id)?;
    if id.contains(':') {
        return Err("{\"basic\" [id secret]}: the id can't have a colon".into());
    }
    Ok(format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("{id}:{}", value(secret)?))))
}

/// An OAuth client's HTTP Basic (RFC 6749, 2.3.1): as [`basic`], with the
/// id and the secret each written as a form writes them first.
fn oauth_basic(arg: &Value, _: &Sending, value: &mut dyn FnMut(&str) -> Result<String, String>) -> Result<String, String> {
    use base64::Engine;
    let Some([Value::String(id), Value::String(secret)]) = arg.as_array().map(Vec::as_slice) else { return Err("{\"oauth-basic\" [id secret]} wants two texts".into()) };
    let form = |t: String| url::form_urlencoded::byte_serialize(t.as_bytes()).collect::<String>();
    Ok(format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", form(value(id)?), form(value(secret)?)))))
}

/// The signers every server has.
pub const SIGNERS: &[(&str, Signer)] = &[("bearer", bearer), ("basic", basic), ("oauth-basic", oauth_basic)];

/// Each handle in `s`, whole or inside other text: where it starts and
/// ends, its name and its nonce.
fn handles_in(s: &str) -> Vec<(usize, usize, &str, &str)> {
    let (b, mut out, mut from) = (s.as_bytes(), Vec::new(), 0);
    while let Some(i) = s[from..].find(PREFIX).map(|i| i + from) {
        let name_at = i + PREFIX.len();
        // The name runs to the first `_` that 32 hex digits and a `_` follow.
        // No further than a name can be long: a stranger's text may hold the
        // prefix thousands of times, and each would look to the text's end.
        let end = (name_at + 1..b.len()).take(NAME_MAX).take_while(|j| b[*j - 1].is_ascii_alphanumeric() || b[*j - 1] == b'_').find(|j| {
            b[*j] == b'_' && b.len() > *j + NONCE_LEN + 1 && b[*j + 1..=*j + NONCE_LEN].iter().all(u8::is_ascii_hexdigit) && b[*j + NONCE_LEN + 1] == b'_'
        });
        match end {
            Some(j) => {
                out.push((i, j + NONCE_LEN + 2, &s[name_at..j], &s[j + 1..=j + NONCE_LEN]));
                from = j + NONCE_LEN + 2;
            }
            None => from = name_at,
        }
    }
    out
}

/// The names, never a value: a `{:?}` in a log or a panic shows no secret.
impl std::fmt::Debug for Secrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.list.iter().map(|(n, v)| format!("{n}: {}", if v.is_some() { "set" } else { "not set" }))).finish()
    }
}

/// Why a handle can't be filled.
fn stale(name: &str) -> String {
    format!("the handle of secret {name} is not from this request (a handle stands for its secret only in the request, scheduled run or actor event that got it: read req.secrets again, never keep one)")
}

/// Why text can't stand for an opaque secret.
fn not_text(name: &str) -> String {
    format!("secret {name} is opaque: only the value in req.secrets stands for it, never text")
}

/// The name and nonce of `s` when it is a handle, whole.
fn parts(s: &str) -> Option<(&str, &str)> {
    let rest = s.strip_prefix(PREFIX)?.strip_suffix('_')?;
    let at = rest.len().checked_sub(NONCE_LEN)?;
    let (name, nonce) = (rest.get(..at)?.strip_suffix('_')?, &rest[at..]);
    (secret_name_ok(name) && nonce.bytes().all(|b| b.is_ascii_hexdigit())).then_some((name, nonce))
}

impl Secrets {
    /// `nonce`: 32 hex digits. `values`: each name's value, nil when unset.
    pub fn new(nonce: &str, values: &Map<String, Value>) -> Secrets {
        let list: Vec<(String, Option<String>)> = values.iter().map(|(n, v)| (n.clone(), v.as_str().filter(|s| !s.is_empty()).map(str::to_string))).collect();
        let mut scrubs = Vec::new();
        for (n, v) in &list {
            let Some(v) = v.as_deref().filter(|v| v.len() >= MIN_SCRUBBED) else { continue };
            for form in written(v) {
                scrubs.push((form, format!("[secret {n}]")));
            }
        }
        scrubs.sort_by_key(|(v, _)| std::cmp::Reverse(v.len()));
        Secrets { nonce: nonce.to_string(), list: list.into(), scrubs: scrubs.into(), opaque: Arc::new([]), hidden: String::new(), settings: Default::default() }
    }

    /// These secrets, with `names` opaque (app.yaml `opaque: true`): the
    /// handle of one carries a nonce of its own, made from this table's but
    /// never shown to the app, and a handle with the shown nonce stands for
    /// nothing. Call it before [`Secrets::scoped`].
    pub fn opaque(mut self, names: &[String]) -> Secrets {
        if !names.is_empty() {
            self.hidden = if self.nonce == TEST_NONCE { TEST_OPAQUE_NONCE.to_string() } else { mac_hex(&hidden_key(&self.nonce), "") };
            self.opaque = names.into();
        }
        self
    }

    /// These secrets, with the app's settings (`req.env`): a rule's host
    /// written `env:NAME` is the host that setting names now.
    pub fn settings(mut self, env: &Map<String, Value>) -> Secrets {
        self.settings = Arc::new(env.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect());
        self
    }

    /// A rule's hosts as `fetch:` writes them: `env:NAME` becomes the host
    /// (with its port, when it gives one) of that setting's value, a URL
    /// or a host; nothing when the setting isn't set.
    fn hosts_of(&self, rule: &SecretRule) -> Vec<String> {
        let named = |n: &str| {
            let v = self.settings.get(n).map(|v| v.trim()).filter(|v| !v.is_empty())?;
            match url::Url::parse(v).ok().filter(|u| u.has_host()) {
                Some(u) => Some(format!("{}{}", u.host_str()?, u.port().map(|p| format!(":{p}")).unwrap_or_default())),
                // Never a pattern: a setting names one host.
                None => (!v.contains('*') && v != "did:web").then(|| v.to_string()),
            }
        };
        rule.hosts.iter().filter_map(|h| h.strip_prefix("env:").map_or_else(|| Some(h.clone()), named)).collect()
    }

    fn is_opaque(&self, name: &str) -> bool {
        self.opaque.iter().any(|n| n == name)
    }

    /// The nonce a handle of `name` carries here.
    fn nonce_of(&self, name: &str) -> &str {
        if self.is_opaque(name) { &self.hidden } else { &self.nonce }
    }

    fn handle(&self, name: &str) -> String {
        format!("{PREFIX}{name}_{}_", self.nonce_of(name))
    }

    /// These secrets with handles of their own for `scope` (a request's
    /// id): a handle made for another scope is stale here. The nonce is a
    /// MAC of the scope under this table's nonce, so a host needs to keep
    /// nothing per request, and one scope's nonce says nothing of another's.
    pub fn scoped(&self, scope: &str) -> Secrets {
        if self.list.is_empty() {
            return self.clone();
        }
        let hidden = if self.opaque.is_empty() { String::new() } else { mac_hex(&hidden_key(&self.nonce), scope) };
        Secrets { nonce: mac_hex(&self.nonce, scope), list: self.list.clone(), scrubs: self.scrubs.clone(), opaque: self.opaque.clone(), hidden, settings: self.settings.clone() }
    }

    /// The value of secret `name` for a handle with `nonce`.
    fn named(&self, name: &str, nonce: &str) -> Result<&str, String> {
        if nonce != self.nonce_of(name) {
            return Err(if self.is_opaque(name) && nonce == self.nonce { not_text(name) } else { stale(name) });
        }
        match self.list.iter().find(|(n, _)| n == name) {
            Some((_, Some(v))) => Ok(v),
            Some((_, None)) => Err(format!("secret {name} has no value")),
            None => Err(format!("{name} isn't in app.yaml secrets")),
        }
    }

    /// A `fetch` ask's body `e` with the handles in it filled, each where
    /// its rule lets it go: the URL and its `"query"`, the headers (text, or a signer such as
    /// `{"bearer" handle}`), the JSON body, a form's or a multipart's
    /// fields. Then the URL's host must be one of each sent secret's hosts.
    /// An error names secrets, never a value. A stale handle in the body is
    /// left as the text it is (it may be something a user wrote); in the
    /// URL or a header it is an error.
    pub fn fill_fetch(&self, e: &mut Value, rules: &BTreeMap<String, SecretRule>, signers: &[(&str, Signer)]) -> Result<(), String> {
        // A URL in parts, which is how an opaque secret gets into one:
        // `"url" ["https://hooks.example.com/" req.secrets.HOOK]`.
        if let Some(url) = e.get_mut("url")
            && let Value::Array(parts) = url
        {
            let Some(parts) = parts.iter().map(Value::as_str).collect::<Option<Vec<_>>>() else { return Err("a url in parts is a list of texts and secrets".into()) };
            *url = Value::String(parts.concat());
        }
        let mut sent: Vec<String> = Vec::new();
        // `text` with its handles filled; None when it has none to fill.
        let mut filled = |text: &str, at: Place| -> Result<Option<String>, String> {
            let (mut out, mut from) = (String::new(), 0);
            for (start, end, name, nonce) in handles_in(text) {
                if nonce != self.nonce_of(name) && matches!(at, Place::Body) {
                    continue;
                }
                let value = self.named(name, nonce)?;
                if !rules.get(name).is_some_and(|r| allows(r, at)) {
                    let place = match at {
                        Place::Url => "the URL".to_string(),
                        Place::Body => "the body".to_string(),
                        Place::Header(h) => format!("the header {h}"),
                    };
                    return Err(format!("secret {name} may not go in {place} (app.yaml secrets: {name}: its in)"));
                }
                if !sent.iter().any(|n| n == name) {
                    sent.push(name.to_string());
                }
                out.push_str(&text[from..start]);
                out.push_str(value);
                from = end;
            }
            Ok((from > 0).then(|| out + &text[from..]))
        };
        if let Some(Value::String(url)) = e.get_mut("url")
            && let Some(t) = filled(url, Place::Url)?
        {
            *url = t;
        }
        if let Some(q) = e.get_mut("query") {
            fill_in(q, &mut |s| filled(s, Place::Url))?;
        }
        // Before the headers: a signer signs the whole URL.
        crate::asks::add_query(e)?;
        let method = e.get("http").and_then(Value::as_str).unwrap_or("get").to_string();
        let url = e.get("url").and_then(Value::as_str).unwrap_or_default().to_string();
        let to = Sending { method: &method, url: &url };
        if let Some(Value::Object(headers)) = e.get_mut("headers") {
            for (k, v) in headers.iter_mut() {
                let at = Place::Header(k);
                match v {
                    Value::String(s) => {
                        if let Some(t) = filled(s, at)? {
                            *s = t;
                        }
                    }
                    Value::Object(m) if m.len() == 1 => {
                        let (kind, arg) = m.iter().next().expect("one entry");
                        if kind == "secret" {
                            return Err(format!("header {k}: {{\"secret\" name}} is a game's stored secret; an app sends one of its own with {{\"bearer\" req.secrets.NAME}} or the handle in the text"));
                        }
                        let Some((_, sign)) = signers.iter().find(|(n, _)| n == kind) else { continue };
                        let text = sign(arg, &to, &mut |t| Ok(filled(t, at)?.unwrap_or_else(|| t.to_string()))).map_err(|why| format!("header {k}: {why}"))?;
                        *v = Value::String(text);
                    }
                    _ => {}
                }
            }
        }
        for key in ["body", "form", "multipart"] {
            if let Some(v) = e.get_mut(key) {
                fill_in(v, &mut |s| filled(s, Place::Body))?;
            }
        }
        // An opaque secret left anywhere else (the method, a file's name)
        // would go out, or come back in an error, as its handle's text.
        if let Some(name) = self.opaque_in(e) {
            return Err(format!("secret {name} is opaque: a fetch takes it in the url, a header or the body, and nowhere else"));
        }
        if sent.is_empty() {
            return Ok(());
        }
        // The host the request really goes to, read as the transport reads it.
        let url = e.get("url").and_then(Value::as_str).and_then(|u| url::Url::parse(u).ok());
        // Said here, as the check that follows quotes the URL.
        if url.as_ref().is_some_and(|u| !matches!(u.scheme(), "http" | "https")) {
            return Err("only http and https urls".into());
        }
        for name in &sent {
            let hosts = rules.get(name).map(|r| self.hosts_of(r)).unwrap_or_default();
            if !url.as_ref().is_some_and(|u| crate::http::host_allowed(&hosts, u)) {
                let host = url.as_ref().and_then(|u| u.host_str()).unwrap_or("this URL");
                // The host only when the URL holds no secret (one that does may be bent to show it).
                let host = if rules.iter().any(|(n, r)| r.url && sent.contains(n)) { "this URL's host" } else { host };
                return Err(format!("secret {name} may not go to {host} (app.yaml secrets: {name}: its hosts)"));
            }
        }
        Ok(())
    }

    /// `req.secrets`: each secret's handle, nil for one with no value (so
    /// an app can tell whether it is set). An opaque secret's is
    /// `{OPAQUE handle}`, for the isolate to make a value of
    /// ([`crate::isolate::Isolate::begin`]): the app never sees that text.
    pub fn handles(&self) -> Map<String, Value> {
        let handle = |n: &str| match self.is_opaque(n) {
            true => serde_json::json!({OPAQUE: self.handle(n)}),
            false => Value::String(self.handle(n)),
        };
        self.list.iter().map(|(n, v)| (n.clone(), if v.is_some() { handle(n) } else { Value::Null })).collect()
    }

    /// The opaque secret whose handle is somewhere in `v`'s text.
    fn opaque_in(&self, v: &Value) -> Option<&str> {
        match v {
            Value::String(s) => self.opaque.iter().find(|n| s.contains(&self.handle(n))).map(String::as_str),
            Value::Array(l) => l.iter().find_map(|x| self.opaque_in(x)),
            Value::Object(m) => m.iter().find_map(|(k, x)| self.opaque.iter().find(|n| k.contains(&self.handle(n))).map(String::as_str).or_else(|| self.opaque_in(x))),
            _ => None,
        }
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
        self.named(name, nonce).map(Some)
    }

    /// `effect` with the handles in its key positions filled, when it has
    /// any (None: do the ask as it is). An Err is the ask's answer: it
    /// can't be done.
    pub fn fill(&self, effect: &Value) -> Result<Option<Value>, Value> {
        let filled = self.fill_keys(effect)?;
        // An opaque secret that is still here goes nowhere: stored or sent as
        // it is, its handle would come back to the app as text. A fetch says
        // where it may go ([`Secrets::fill_fetch`]); `same` has dealt with its own.
        if !self.opaque.is_empty()
            && let Some((kind, _)) = effect.as_object().and_then(|m| m.iter().next()).filter(|(k, _)| !matches!(k.as_str(), "fetch" | "same"))
            && let Some(name) = self.opaque_in(filled.as_ref().unwrap_or(effect))
        {
            return Err(failed(format!("{kind}: secret {name} is opaque: it goes where an ask takes a key, or in a fetch, and nowhere else")));
        }
        Ok(filled)
    }

    fn fill_keys(&self, effect: &Value) -> Result<Option<Value>, Value> {
        let Some((kind, body)) = effect.as_object().and_then(|m| m.iter().next()) else { return Ok(None) };
        // Where the kind takes a key: the path to it in the ask's body.
        let places: &[&[&str]] = match kind.as_str() {
            "hmac" | "sign-jwt" => &[&["key"]],
            "jwt" => &[&["keys"]],
            "upload-url" => &[&["store", "secret"]],
            "same" => return self.fill_same(effect, body),
            // A native plugin's kind says its own places.
            k => match crate::extend::keys(k) {
                Some(places) => places,
                None => return Ok(None),
            },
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
        // An opaque secret's handle too: an answer that quoted the ask would
        // hand the app the text it is kept from.
        if !self.opaque.is_empty() {
            let handles: Vec<_> = self.opaque.iter().map(|n| (self.handle(n), format!("[secret {n}]"))).collect();
            scrub_in(&mut answer, &handles);
        }
        answer
    }
}

fn failed(why: String) -> Value {
    serde_json::json!({"ok": false, "error": why})
}

/// Every text in `v` (not the keys) through `f`, which gives the text to put in its place.
fn fill_in(v: &mut Value, f: &mut dyn FnMut(&str) -> Result<Option<String>, String>) -> Result<(), String> {
    match v {
        Value::String(s) => {
            if let Some(t) = f(s)? {
                *s = t;
            }
        }
        Value::Array(l) => l.iter_mut().try_for_each(|x| fill_in(x, f))?,
        Value::Object(m) => m.values_mut().try_for_each(|x| fill_in(x, f))?,
        _ => {}
    }
    Ok(())
}

/// `v` as an answer may write it: as it is, as JSON text does (a PEM key's
/// line breaks), as a URL or a form does, and in base64, as HTTP Basic does
/// (what stands before it there shifts it by 0, 1 or 2 bytes, and the digits
/// it shares with what is around it are left out).
fn written(v: &str) -> Vec<String> {
    use base64::Engine;
    let quoted = Value::String(v.to_string()).to_string();
    let mut out = vec![v.to_string(), quoted[1..quoted.len() - 1].to_string()];
    out.push(url::form_urlencoded::byte_serialize(v.as_bytes()).collect());
    if let Ok(mut u) = url::Url::parse("http://h/") {
        u.set_path(v);
        out.push(u.path()[1..].to_string());
        u.set_query(Some(v));
        out.push(u.query().unwrap_or_default().to_string());
    }
    for shift in 0..3 {
        let bytes = [&[0u8; 2][..shift], v.as_bytes()].concat();
        let text = base64::engine::general_purpose::STANDARD_NO_PAD.encode(&bytes);
        // Whole digits of the value alone: 6 bits each, from the first past the shift.
        let (from, to) = ((shift * 8).div_ceil(6), bytes.len() * 8 / 6);
        out.push(text[from..to].to_string());
    }
    out.retain(|f| f.len() >= MIN_SCRUBBED);
    out.sort();
    out.dedup();
    out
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
        assert!(err(json!({"hmac": {"key": old, "text": "t"}})).starts_with("hmac: the handle of secret API_KEY is not from this request"));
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

    fn rules() -> BTreeMap<String, SecretRule> {
        let host = |h: &str| vec![h.to_string()];
        BTreeMap::from([
            ("API_KEY".to_string(), SecretRule { hosts: host("api.example.com"), headers: vec!["authorization".into(), "x-api-key".into()], ..SecretRule::default() }),
            ("SIGNING_KEY".to_string(), SecretRule { hosts: host("hooks.example.com"), url: true, body: true, ..SecretRule::default() }),
        ])
    }

    fn fetch(mut e: Value) -> Result<Value, String> {
        secrets().fill_fetch(&mut e, &rules(), SIGNERS).map(|()| e)
    }

    #[test]
    fn a_fetch_sends_a_secret_where_its_rule_says() {
        let (key, hook) = (handle("API_KEY"), handle("SIGNING_KEY"));
        let e = fetch(json!({"url": "https://api.example.com/x", "headers": {"Authorization": format!("Bearer {key}"), "x-api-key": key, "accept": "text/plain"}})).unwrap();
        assert_eq!(e["headers"], json!({"Authorization": "Bearer s3cret-value-1", "x-api-key": "s3cret-value-1", "accept": "text/plain"}));
        let e = fetch(json!({"url": format!("https://hooks.example.com/{hook}?wait=true"), "body": {"content": "hi", "list": [{"k": hook}]}})).unwrap();
        assert_eq!(e, json!({"url": "https://hooks.example.com/hs256:c2VjcmV0LXNlY3JldA?wait=true", "body": {"content": "hi", "list": [{"k": "hs256:c2VjcmV0LXNlY3JldA"}]}}));
        let e = fetch(json!({"url": "https://hooks.example.com/", "form": {"client_secret": hook, "n": 1}, "multipart": {"a": [hook]}})).unwrap();
        assert_eq!((&e["form"]["client_secret"], &e["multipart"]["a"][0]), (&json!("hs256:c2VjcmV0LXNlY3JldA"), &json!("hs256:c2VjcmV0LXNlY3JldA")));
        // Nothing to fill: the ask as it was.
        let plain = json!({"url": "https://other.example/", "headers": {"authorization": "Bearer written-out"}, "body": "gaysecret_ and text"});
        assert_eq!(fetch(plain.clone()).unwrap(), plain);
    }

    #[test]
    fn signers_make_a_header_from_a_secret() {
        let key = handle("API_KEY");
        let e = fetch(json!({"url": "https://api.example.com/", "headers": {"authorization": {"bearer": key}}})).unwrap();
        assert_eq!(e["headers"]["authorization"], json!("Bearer s3cret-value-1"));
        let e = fetch(json!({"url": "https://api.example.com/", "headers": {"authorization": {"basic": ["client-id", key]}}})).unwrap();
        // base64("client-id:s3cret-value-1")
        assert_eq!(e["headers"]["authorization"], json!("Basic Y2xpZW50LWlkOnMzY3JldC12YWx1ZS0x"));
        // A signer works on plain text too, and an unknown one is left for the check that follows.
        let e = fetch(json!({"url": "https://other.example/", "headers": {"authorization": {"bearer": "plain"}, "x": {"nope": 1}}})).unwrap();
        assert_eq!(e["headers"], json!({"authorization": "Bearer plain", "x": {"nope": 1}}));
        for (bad, why) in [
            (json!({"basic": ["a:b", key]}), "header authorization: {\"basic\" [id secret]}: the id can't have a colon"),
            (json!({"basic": [key]}), "header authorization: {\"basic\" [id secret]} wants two texts"),
            (json!({"bearer": 1}), "header authorization: {\"bearer\" token} wants text"),
            (json!({"secret": "API_KEY"}), "header authorization: {\"secret\" name} is a game's stored secret"),
        ] {
            let e = fetch(json!({"url": "https://api.example.com/", "headers": {"authorization": bad}})).unwrap_err();
            assert!(e.starts_with(why), "{e}");
        }
    }

    #[test]
    fn a_secrets_host_can_come_from_a_setting() {
        let rules = BTreeMap::from([("API_KEY".to_string(), SecretRule { hosts: vec!["env:BASE".into()], headers: vec!["authorization".into()], ..SecretRule::default() })]);
        let ask = |base: Value, url: &str| {
            let mut e = json!({"url": url, "headers": {"authorization": {"oauth-basic": ["an id", handle("API_KEY")]}}});
            let env = json!({"BASE": base, "OTHER": "https://other.example"});
            secrets().settings(env.as_object().unwrap()).fill_fetch(&mut e, &rules, SIGNERS).map(|()| e["headers"]["authorization"].clone())
        };
        // base64("an+id:s3cret-value-1"): the id and the secret as a form writes them.
        let sent = json!("Basic YW4raWQ6czNjcmV0LXZhbHVlLTE=");
        assert_eq!(ask(json!("http://127.0.0.1:9771/base"), "http://127.0.0.1:9771/token").unwrap(), sent);
        assert_eq!(ask(json!("https://id.example.com"), "https://id.example.com/token").unwrap(), sent);
        assert_eq!(ask(json!("id.example.com"), "https://id.example.com/token").unwrap(), sent);
        // Another port, another host, a setting that isn't set, and one that reads as a pattern.
        for (base, url) in [
            (json!("http://127.0.0.1:9771"), "http://127.0.0.1:9772/token"),
            (json!("https://id.example.com"), "https://other.example/token"),
            (Value::Null, "https://id.example.com/token"),
            (json!(""), "https://id.example.com/token"),
            (json!("*"), "https://id.example.com/token"),
            (json!("*.example.com"), "https://id.example.com/token"),
        ] {
            let e = ask(base.clone(), url).unwrap_err();
            assert!(e.starts_with("secret API_KEY may not go to"), "{base}: {e}");
        }
    }

    #[test]
    fn a_fetch_refuses_a_secret_in_the_wrong_place_or_to_the_wrong_host() {
        let (key, hook) = (handle("API_KEY"), handle("SIGNING_KEY"));
        let err = |e: Value| fetch(e).unwrap_err();
        assert_eq!(err(json!({"url": format!("https://api.example.com/?k={key}")})), "secret API_KEY may not go in the URL (app.yaml secrets: API_KEY: its in)");
        assert_eq!(err(json!({"url": "https://api.example.com/", "body": {"k": key}})), "secret API_KEY may not go in the body (app.yaml secrets: API_KEY: its in)");
        assert_eq!(err(json!({"url": "https://api.example.com/", "headers": {"x-other": key}})), "secret API_KEY may not go in the header x-other (app.yaml secrets: API_KEY: its in)");
        assert_eq!(err(json!({"url": "https://hooks.example.com/", "headers": {"authorization": hook}})), "secret SIGNING_KEY may not go in the header authorization (app.yaml secrets: SIGNING_KEY: its in)");
        assert_eq!(err(json!({"url": "https://evil.example/", "headers": {"authorization": key}})), "secret API_KEY may not go to evil.example (app.yaml secrets: API_KEY: its hosts)");
        // The host is what the transport will read, not what the text looks like.
        assert_eq!(err(json!({"url": "https://api.example.com@evil.example/", "headers": {"authorization": key}})), "secret API_KEY may not go to evil.example (app.yaml secrets: API_KEY: its hosts)");
        // A URL that holds a secret isn't quoted, host or not.
        assert_eq!(err(json!({"url": format!("https://evil.example/{hook}")})), "secret SIGNING_KEY may not go to this URL's host (app.yaml secrets: SIGNING_KEY: its hosts)");
        assert_eq!(err(json!({"url": format!("https://{hook}.evil.example/")})), "secret SIGNING_KEY may not go to this URL's host (app.yaml secrets: SIGNING_KEY: its hosts)");
        // Nor is one of another kind, which the next check would quote.
        assert_eq!(err(json!({"url": format!("ftp://hooks.example.com/{hook}")})), "only http and https urls");
        // A secret with no rule is a key only; one with no value can't be sent.
        assert_eq!(err(json!({"url": "https://api.example.com/", "headers": {"authorization": handle("PIN")}})), "secret PIN may not go in the header authorization (app.yaml secrets: PIN: its in)");
        assert_eq!(err(json!({"url": "https://api.example.com/", "headers": {"authorization": handle("UNSET")}})), "secret UNSET has no value");
        for e in [err(json!({"url": format!("https://evil.example/{hook}")})), err(json!({"url": "https://evil.example/", "headers": {"authorization": key}}))] {
            assert!(!e.contains("s3cret") && !e.contains("hs256"), "{e}");
        }
    }

    #[test]
    fn a_handle_from_another_request_is_stale() {
        let s = secrets();
        let (a, b) = (s.scoped("request-a"), s.scoped("request-b"));
        let (ha, hb) = (a.handles()["API_KEY"].as_str().unwrap().to_string(), b.handles()["API_KEY"].as_str().unwrap().to_string());
        assert!(ha != hb && ha != handle("API_KEY") && parts(&ha).is_some(), "{ha} {hb}");
        assert_eq!(a.scoped("x").handles(), s.scoped("request-a").scoped("x").handles());
        let ask = |h: &str| json!({"url": "https://api.example.com/", "headers": {"authorization": {"bearer": h}}});
        let mut e = ask(&ha);
        a.fill_fetch(&mut e, &rules(), SIGNERS).unwrap();
        assert_eq!(e["headers"]["authorization"], json!("Bearer s3cret-value-1"));
        // Another request's handle: an error in a header or the URL or where a key goes...
        assert!(a.fill_fetch(&mut ask(&hb), &rules(), SIGNERS).unwrap_err().contains("is not from this"));
        assert!(a.fill(&json!({"hmac": {"key": hb, "text": "t"}})).unwrap_err().to_string().contains("is not from this"));
        // ...and text like any other in a body, where a user may have put it.
        let mut e = json!({"url": "https://hooks.example.com/", "body": {"content": format!("look: {hb}")}});
        let before = e.clone();
        a.fill_fetch(&mut e, &rules(), SIGNERS).unwrap();
        assert_eq!(e, before);
        assert_eq!(Secrets::default().scoped("x").handles(), Map::new());
    }

    #[test]
    fn handles_are_found_inside_text() {
        let h = handle("A_B");
        let text = format!("x{h}y{h}gaysecret_nope_{h}");
        let found: Vec<_> = handles_in(&text).into_iter().map(|(a, b, n, _)| (&text[a..b], n)).collect();
        assert_eq!(found, [(h.as_str(), "A_B"), (h.as_str(), "A_B"), (format!("gaysecret_nope_{h}").as_str(), "nope_gaysecret_A_B")]);
        for none in ["", "gaysecret_", "gaysecret_A_", "gaysecret_A_0000_", "gaysecret__00000000000000000000000000000000_"] {
            assert!(handles_in(none).is_empty(), "{none}");
        }
    }

    /// A body a stranger wrote, all prefixes: each is given up on soon.
    #[test]
    fn a_text_full_of_prefixes_is_read_quickly() {
        let long = format!("{}{}", PREFIX.repeat(100_000), handle("A"));
        let t = std::time::Instant::now();
        assert!(handles_in(&long).len() <= 1);
        assert!(t.elapsed() < std::time::Duration::from_secs(5), "{:?}", t.elapsed());
        let longest = handle(&"N".repeat(NAME_MAX));
        assert_eq!(handles_in(&longest).len(), 1);
    }

    /// Another server's page that shows the request it got.
    #[test]
    fn a_value_written_another_way_is_taken_out_too() {
        use base64::Engine;
        let v = "pa ss/w+rd|é-of-the-test";
        let Value::Object(m) = json!({ "KEY": v }) else { unreachable!() };
        let s = Secrets::new(TEST_NONCE, &m);
        let form: String = url::form_urlencoded::byte_serialize(v.as_bytes()).collect();
        assert_eq!(s.scrub(json!(format!("k={form}&n=1"))), json!("k=[secret KEY]&n=1"));
        for u in [format!("https://h.dev/{v}?a=1"), format!("https://h.dev/x?k={v}&a=1")] {
            let shown = s.scrub(json!(url::Url::parse(&u).unwrap().to_string()));
            assert!(shown.as_str().unwrap().contains("[secret KEY]"), "{shown}");
        }
        for id in ["", "i", "id", "ida", "client"] {
            for after in ["", "x", "xy"] {
                let basic = base64::engine::general_purpose::STANDARD.encode(format!("{id}{v}{after}"));
                let shown = s.scrub(json!(format!("Basic {basic}")));
                assert!(shown.as_str().unwrap().contains("[secret KEY]"), "{id:?} {after:?}: {shown}");
            }
        }
    }

    #[test]
    fn an_opaque_handle_carries_a_nonce_of_its_own() {
        let rules: BTreeMap<String, SecretRule> = [("HOOK".to_string(), SecretRule { hosts: vec!["h.dev".into()], url: true, body: true, ..Default::default() })].into();
        let values = serde_json::json!({"HOOK": "hook-value-1234", "KEY": "key-value-1234"});
        let base = Secrets::new("0123456789abcdef0123456789abcdef", values.as_object().unwrap()).opaque(&["HOOK".to_string()]);
        let (a, b) = (base.scoped("a"), base.scoped("b"));
        let hidden = |s: &Secrets| s.handles()["HOOK"][OPAQUE].as_str().unwrap().to_string();
        // Each scope has its own, and it is not the nonce the app sees.
        assert!(hidden(&a) != hidden(&b) && !hidden(&a).contains(&a.nonce) && a.handles()["KEY"].is_string());
        let fetch = |s: &Secrets, e: Value| {
            let mut e = e;
            s.fill_fetch(&mut e, &rules, SIGNERS).map(|()| e)
        };
        let sent = fetch(&a, serde_json::json!({"url": ["https://h.dev/", hidden(&a), "?x"], "body": {"h": hidden(&a)}})).unwrap();
        assert_eq!(sent, serde_json::json!({"url": "https://h.dev/hook-value-1234?x", "body": {"h": "hook-value-1234"}}));
        // Text with the nonce the app sees, as it could write: nothing in the
        // URL, and in the body the text it is.
        let text = format!("{PREFIX}HOOK_{}_", a.nonce);
        assert_eq!(fetch(&a, serde_json::json!({"url": format!("https://h.dev/{text}")})).unwrap_err(), not_text("HOOK"));
        assert_eq!(fetch(&a, serde_json::json!({"url": "https://h.dev/", "body": text})).unwrap()["body"], serde_json::json!(text));
        // Another scope's, and a part that is no text.
        assert_eq!(fetch(&b, serde_json::json!({"url": ["https://h.dev/", hidden(&a)]})).unwrap_err(), stale("HOOK"));
        assert_eq!(fetch(&a, serde_json::json!({"url": ["https://h.dev/", 1]})).unwrap_err(), "a url in parts is a list of texts and secrets");
        // Where a fetch doesn't take one, and an ask that takes none.
        assert!(fetch(&a, serde_json::json!({"url": "https://h.dev/", "http": hidden(&a)})).unwrap_err().starts_with("secret HOOK is opaque"));
        let kept = a.fill(&serde_json::json!({"kv": {"put": "k", "value": {"x": [hidden(&a)]}}})).unwrap_err();
        assert_eq!(kept["error"], serde_json::json!("kv: secret HOOK is opaque: it goes where an ask takes a key, or in a fetch, and nowhere else"));
        assert_eq!(a.fill(&serde_json::json!({"hmac": {"key": hidden(&a), "text": "t"}})).unwrap().unwrap()["hmac"]["key"], serde_json::json!("hook-value-1234"));
        // No answer gives the handle back.
        assert_eq!(a.scrub(serde_json::json!({"error": format!("bad {}", hidden(&a))})), serde_json::json!({"error": "bad [secret HOOK]"}));
        // A test file's is one it can write.
        let t = Secrets::new(TEST_NONCE, values.as_object().unwrap()).opaque(&["HOOK".to_string()]);
        assert_eq!(hidden(&t), format!("{PREFIX}HOOK_{TEST_OPAQUE_NONCE}_"));
    }
}
