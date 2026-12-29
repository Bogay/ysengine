//! What an app asks for, sorted into what needs no I/O (answered here) and
//! what the host does: native gay-server on tokio (crates/gay-server/src/asks.rs),
//! or the Workers shim in JavaScript. An ask always gets an answer, never an
//! error: a failed one is `{"ok" false "error" ..}`.
//!
//! - `{"fetch" {..}}` (crates/gay-http/src/lib.rs's allow-list), `{"sleep" ms}`
//! - `{"sql" ..}`, `{"sql-batch" ..}`, `{"kv" ..}`: the host's database
//! - `{"job" ..}`: background jobs ([`crate::jobs`]), kept in that database
//! - `{"hash" ..}`, `{"hmac" ..}`, `{"same" ..}`, `{"jwt" ..}`,
//!   `{"sign-jwt" ..}`, `{"id-token" ..}`: [`crate::crypto`]; `{"random" ..}`: the host's randomness
//! - `{"blob" ..}`: files ([`crate::blobs`]), kept by the host
//! - `{"plugin-file" ..}`: a WebAssembly plugin's function given such files ([`crate::plugin_file`])
//! - `{"upload-url" ..}`: a signed URL to put a file in a bucket ([`crate::presign`])
//! - `{"mail" ..}`: one e-mail ([`crate::mail`]), which only a Worker sends
//! - `{"channel" ..}`: pub/sub channels ([`crate::channels`]), kept by the host
//! - `{"password-hash" ..}`, `{"password-check" ..}`: [`crate::password`],
//!   slow on purpose, so the host runs them off the isolate's thread

use crate::config::AppConfig;
use crate::secrets::Secrets;
use crate::{blobs, channels, crypto, http, mail, plugin_file};
use serde_json::{json, Value};

/// Every kind of ask, for the error on an unknown one.
pub const KINDS: &[&str] = &["fetch", "sleep", "sql", "sql-batch", "kv", "hash", "hmac", "same", "random", "jwt", "sign-jwt", "id-token", "passkey-made", "passkey-check", "channel", "password-hash", "password-check", "blob", "did-signed", "upload-url", "job", "plugin-file", "mail"];

pub fn failed(msg: impl std::fmt::Display) -> Value {
    json!({"ok": false, "status": 0, "error": msg.to_string()})
}

/// The engine's http messages name config(); an app's list is app.yaml `fetch:`.
pub fn reword(mut a: Value) -> Value {
    if let Some(Value::String(e)) = a.get_mut("error") {
        *e = e
            .replace("list the hosts the game may use in config(), http: {hosts: [api.example.com]}", "list the hosts the app may fetch in app.yaml, fetch: [api.example.com]")
            .replace("is not in config() http: hosts", "is not in app.yaml fetch")
            .replace("http: ", "fetch: ");
    }
    a
}

/// An ask, sorted.
#[derive(Debug)]
pub enum Sorted {
    /// Answered already: crypto, or a bad ask.
    Done(Value),
    /// A request that passed the allow-list; its answer is
    /// [`http::answer`] of the response (then [`reword`]), or a failed one.
    /// With `"multipart"`, the stored files it sends (their blob keys), which
    /// its parts name by [`sent_file`].
    Fetch(http::Request, Vec<String>),
    /// Wait this many milliseconds (never past the request's deadline); answer nil.
    Sleep(f64),
    /// `sql`, `sql-batch`, `kv` or `job`, for the host's database.
    Store(Value),
    /// `{"random" body}`: [`crypto::random`] with the host's randomness.
    Random(Value),
    /// A channel ask, checked; the host keeps the channels.
    Channel(channels::Ask),
    /// `password-hash` or `password-check` ([`crate::password`]), whole.
    Password(Value),
    /// A blob ask, checked; the host keeps the files.
    Blob(blobs::Ask),
    /// A plugin's function to call with files, checked but for the app
    /// having it ([`plugin_file::find`]).
    File(plugin_file::Ask),
    /// An e-mail to send, checked ([`mail::parse`]).
    Mail(Value),
}

/// The stored files a `"multipart"` sends, `{"blob" key "name" n "type" t}`
/// each: their keys, with the parts changed to name them as the engine's
/// request does (`"file"` and a handle, `blob-<n>`).
fn stored_files(e: &mut Value) -> Result<Vec<String>, String> {
    let mut keys = Vec::new();
    if e.get("file").is_some_and(|f| !f.is_null()) {
        return Err("send a file as a field of \"multipart\", {\"blob\" key}".into());
    }
    let Some(Value::Object(parts)) = e.get_mut("multipart") else { return Ok(keys) };
    for (field, v) in parts {
        let list = match v {
            Value::Array(items) => items.as_mut_slice(),
            one => std::slice::from_mut(one),
        };
        for part in list {
            let Value::Object(m) = part else { continue };
            let Some(Value::String(key)) = m.remove("blob") else { return Err(format!("multipart field {field:?} wants text, a number, true/false or {{\"blob\" key}}")) };
            blobs::check_key(&key)?;
            if m.get("name").is_none_or(Value::is_null) {
                m.insert("name".into(), json!(key.rsplit('/').next()));
            }
            m.insert("file".into(), json!(format!("blob-{}", keys.len())));
            keys.push(key);
        }
    }
    Ok(keys)
}

/// The key a part's handle (`blob-<n>`) stands for.
pub fn sent_file<'a>(files: &'a [String], handle: &str) -> Option<&'a str> {
    files.get(handle.strip_prefix("blob-")?.parse::<usize>().ok()?).map(String::as_str)
}

/// A fetch's `"query" {name value}` joins its URL, after whatever query the
/// URL has: an app can't look for a `?` in a URL that is a secret's handle.
pub(crate) fn add_query(e: &mut Value) -> Result<(), String> {
    let Some(q) = e.as_object_mut().and_then(|m| m.remove("query")) else { return Ok(()) };
    if q.is_null() {
        return Ok(());
    }
    let wrong = || "\"query\" is a map of texts, numbers and true or false".to_string();
    let mut pairs = url::form_urlencoded::Serializer::new(String::new());
    for (k, v) in q.as_object().ok_or_else(wrong)? {
        match v {
            Value::String(t) => pairs.append_pair(k, t),
            Value::Number(_) | Value::Bool(_) => pairs.append_pair(k, &v.to_string()),
            _ => return Err(wrong()),
        };
    }
    let pairs = pairs.finish();
    let Some(Value::String(url)) = e.get_mut("url") else { return Err("\"query\" needs a \"url\"".into()) };
    if pairs.is_empty() {
        return Ok(());
    }
    let (address, fragment) = url.split_once('#').map_or((url.as_str(), None), |(a, f)| (a, Some(f)));
    let join = if !address.contains('?') { "?" } else if address.ends_with(['?', '&']) { "" } else { "&" };
    *url = format!("{address}{join}{pairs}{}", fragment.map(|f| format!("#{f}")).unwrap_or_default());
    Ok(())
}

/// Sort one ask. `left_ms` is the time to the request's deadline (a fetch's
/// timeout never goes past it); `now_ms` the request's time. `secrets` fills
/// the handles in the ask's key positions ([`Secrets::fill`]); the host then
/// gives the app the answer through [`Secrets::scrub`].
pub fn sort(effect: &Value, config: &AppConfig, secrets: &Secrets, left_ms: f64, now_ms: u64) -> Sorted {
    // The handles where a key goes become the secrets' values; from here on
    // the ask holds them, so nothing below may show or log it.
    let filled = match secrets.fill(effect) {
        Ok(f) => f,
        Err(answer) => return Sorted::Done(answer),
    };
    let effect = filled.as_ref().unwrap_or(effect);
    let Value::Object(m) = effect else { return Sorted::Done(failed(format!("an ask is a map like {{\"fetch\" {{..}}}}, not {effect}"))) };
    let Some(kind) = m.keys().next() else { return Sorted::Done(failed("an empty ask")) };
    match kind.as_str() {
        "fetch" => {
            let mut e = m["fetch"].clone();
            if !e.is_object() {
                return Sorted::Done(failed("fetch wants {\"url\" ..}"));
            }
            e["id"] = json!("fetch");
            let timeout = e.get("timeout").and_then(Value::as_f64).unwrap_or(http::DEFAULT_TIMEOUT).min((left_ms / 1000.0).max(0.001));
            e["timeout"] = json!(timeout);
            let files = match stored_files(&mut e) {
                Ok(f) => f,
                Err(why) => return Sorted::Done(failed(format!("fetch: {why}"))),
            };
            // The secrets a request sends go in now, and its "query" joins the
            // URL, before the URL is read and the body encoded; what fails after this may quote them.
            if let Err(why) = secrets.fill_fetch(&mut e, &config.secret_rules, &crate::extend::signers()) {
                return Sorted::Done(failed(format!("fetch: {why}")));
            }
            match http::check_server(&e, &config.fetch) {
                Ok(mut r) => {
                    let url = url::Url::parse(&r.url).ok();
                    r.public_only = !url.as_ref().is_some_and(|u| http::is_explicit_local(&config.fetch, u));
                    // By name here, as behind an HTTPS_PROXY the proxy resolves it;
                    // a name that only resolves there is the transport's to refuse.
                    let host = url.as_ref().and_then(|u| u.host_str()).unwrap_or_default();
                    if r.public_only && http::local_name(host) {
                        return Sorted::Done(failed(format!("fetch: {host} is this machine or its network; name it in app.yaml fetch to reach it")));
                    }
                    Sorted::Fetch(r, files)
                }
                Err(a) => Sorted::Done(secrets.scrub(reword(a))),
            }
        }
        "sleep" => match m["sleep"].as_f64().filter(|n| *n >= 0.0 && n.is_finite()) {
            Some(ms) => Sorted::Sleep(ms.min(left_ms.max(0.0))),
            None => Sorted::Done(failed("sleep wants milliseconds")),
        },
        "job" | "sql-batch" if crate::jobs::adds(effect) && config.jobs.is_empty() => Sorted::Done(failed("app.yaml lists no jobs")),
        "sql" | "sql-batch" | "kv" | "job" => Sorted::Store(effect.clone()),
        "random" => Sorted::Random(m["random"].clone()),
        "password-hash" | "password-check" => Sorted::Password(effect.clone()),
        "blob" => match blobs::parse(&m["blob"]) {
            Ok(a) => Sorted::Blob(a),
            Err(e) => Sorted::Done(failed(e)),
        },
        "plugin-file" => match plugin_file::parse(&m["plugin-file"]) {
            Ok(a) => Sorted::File(a),
            Err(e) => Sorted::Done(failed(e)),
        },
        "mail" => match mail::parse(&m["mail"]) {
            Ok(a) => Sorted::Mail(a),
            Err(e) => Sorted::Done(failed(e)),
        },
        "channel" => match channels::parse(&m["channel"]) {
            Ok(a) => Sorted::Channel(a),
            Err(e) => Sorted::Done(failed(e)),
        },
        k => match crypto::perform(effect, now_ms).or_else(|| crate::extend::perform(effect, now_ms)) {
            Some(a) => Sorted::Done(a),
            None => Sorted::Done(failed(format!("unknown ask {k:?} (asks: {})", [KINDS, &crate::extend::kinds()].concat().join(", ")))),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fetchs_query_joins_its_url() {
        let c = AppConfig { fetch: vec!["api.example.com".into()], ..AppConfig::default() };
        let url = |url: &str, q: Value| match sort(&json!({"fetch": {"http": "get", "url": url, "query": q}}), &c, &Secrets::default(), 1000.0, 0) {
            Sorted::Fetch(r, _) => r.url,
            Sorted::Done(a) => a["error"].as_str().unwrap().to_string(),
            _ => panic!(),
        };
        assert_eq!(url("https://api.example.com/x", json!({"wait": true, "n": 2, "q": "a b&c"})), "https://api.example.com/x?wait=true&n=2&q=a+b%26c");
        assert_eq!(url("https://api.example.com/x?thread_id=7", json!({"wait": "true"})), "https://api.example.com/x?thread_id=7&wait=true");
        assert_eq!(url("https://api.example.com/x?", json!({"wait": "true"})), "https://api.example.com/x?wait=true");
        assert_eq!(url("https://api.example.com/x?a=1#top", json!({"b": 2})), "https://api.example.com/x?a=1&b=2#top");
        assert_eq!(url("https://api.example.com/x", json!({})), "https://api.example.com/x");
        assert_eq!(url("https://api.example.com/x", Value::Null), "https://api.example.com/x");
        assert_eq!(url("https://api.example.com/x", json!({"a": [1]})), "fetch: \"query\" is a map of texts, numbers and true or false");
        assert_eq!(url("https://api.example.com/x", json!("a=1")), "fetch: \"query\" is a map of texts, numbers and true or false");
    }

    #[test]
    fn sorts() {
        let c = AppConfig { fetch: vec!["api.example.com".into()], ..AppConfig::default() };
        assert!(matches!(sort(&json!({"fetch": {"http": "get", "url": "https://api.example.com/x"}}), &c, &Secrets::default(), 1000.0, 0), Sorted::Fetch(..)));
        let Sorted::Done(a) = sort(&json!({"fetch": {"http": "get", "url": "https://evil.com/"}}), &c, &Secrets::default(), 1000.0, 0) else { panic!() };
        assert!(a["error"].as_str().unwrap().contains("is not in app.yaml fetch"), "{a}");
        assert!(matches!(sort(&json!({"sleep": 5000}), &c, &Secrets::default(), 100.0, 0), Sorted::Sleep(ms) if ms == 100.0));
        assert!(matches!(sort(&json!({"kv": {"get": "a"}}), &c, &Secrets::default(), 1.0, 0), Sorted::Store(_)));
        assert!(matches!(sort(&json!({"random": {"bytes": 4}}), &c, &Secrets::default(), 1.0, 0), Sorted::Random(_)));
        assert!(matches!(sort(&json!({"channel": {"receive": 10}}), &c, &Secrets::default(), 1.0, 0), Sorted::Channel(_)));
        assert!(matches!(sort(&json!({"channel": {"receive": "soon"}}), &c, &Secrets::default(), 1.0, 0), Sorted::Done(_)));
        let Sorted::Done(h) = sort(&json!({"hash": {"text": ""}}), &c, &Secrets::default(), 1.0, 0) else { panic!() };
        assert_eq!(h, json!("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"));
        let Sorted::Done(u) = sort(&json!({"nope": 1}), &c, &Secrets::default(), 1.0, 0) else { panic!() };
        assert!(u["error"].as_str().unwrap().starts_with("unknown ask"));

        let Sorted::Fetch(pub_req, _) = sort(&json!({"fetch": {"http": "get", "url": "https://api.example.com/x"}}), &c, &Secrets::default(), 1000.0, 0) else { panic!() };
        assert!(pub_req.public_only);
        let did_cfg = AppConfig { fetch: vec!["did:web".into()], ..AppConfig::default() };
        let Sorted::Fetch(did_req, _) = sort(&json!({"fetch": {"http": "get", "url": "https://example.org/.well-known/did.json"}}), &did_cfg, &Secrets::default(), 1000.0, 0) else { panic!() };
        assert!(did_req.public_only);
        let star_cfg = AppConfig { fetch: vec!["*".into()], ..AppConfig::default() };
        for url in ["http://127.0.0.1:9999/x", "http://localhost/x", "http://[::1]/x", "http://169.254.169.254/latest"] {
            let Sorted::Done(a) = sort(&json!({"fetch": {"http": "get", "url": url}}), &star_cfg, &Secrets::default(), 1000.0, 0) else { panic!("{url}") };
            assert!(a["error"].as_str().unwrap().contains("name it in app.yaml fetch"), "{a}");
        }
        let Sorted::Fetch(star_req, _) = sort(&json!({"fetch": {"http": "get", "url": "https://api.example.com/x"}}), &star_cfg, &Secrets::default(), 1000.0, 0) else { panic!() };
        assert!(star_req.public_only);
        let local_cfg = AppConfig { fetch: vec!["127.0.0.1:9999".into()], ..AppConfig::default() };
        let Sorted::Fetch(local_req, _) = sort(&json!({"fetch": {"http": "get", "url": "http://127.0.0.1:9999/x"}}), &local_cfg, &Secrets::default(), 1000.0, 0) else { panic!() };
        assert!(!local_req.public_only);
    }

    #[test]
    fn a_handle_where_a_key_goes_is_the_secret() {
        let c = AppConfig::default();
        let Value::Object(values) = json!({"SIGNING": "key-of-the-test"}) else { unreachable!() };
        let s = Secrets::new(crate::secrets::TEST_NONCE, &values);
        let handle = s.handles()["SIGNING"].clone();
        let mac = |key: &Value| match sort(&json!({"hmac": {"key": key, "text": "hello"}}), &c, &s, 1.0, 0) {
            Sorted::Done(a) => a,
            other => panic!("{other:?}"),
        };
        assert_eq!(mac(&handle), mac(&json!("key-of-the-test")));
        assert_ne!(mac(&handle), sort_done(&json!({"hmac": {"key": handle, "text": "hello"}}), &Secrets::default()));
        let old = json!("gaysecret_SIGNING_ffffffffffffffffffffffffffffffff_");
        assert!(mac(&old)["error"].as_str().unwrap().starts_with("hmac: the handle of secret SIGNING is not from this request"), "{}", mac(&old));
        // A handle is not a key to anyone without the table: the text itself is used.
        fn sort_done(e: &Value, s: &Secrets) -> Value {
            match sort(e, &AppConfig::default(), s, 1.0, 0) {
                Sorted::Done(a) => a,
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn a_fetch_sends_a_secret_only_as_app_yaml_says() {
        let c = crate::config::check_config(&json!({"fetch": ["api.example.com", "hooks.example.com"],
            "secrets": {"TOKEN": {"hosts": "api.example.com"}, "HOOK": {"hosts": ["hooks.example.com"], "in": ["url", "body"]}, "SIGNING": null}}))
        .unwrap();
        let Value::Object(values) = json!({"TOKEN": "token-of-the-test", "HOOK": "hook/of-the-test", "SIGNING": "key-of-the-test"}) else { unreachable!() };
        let s = Secrets::new(crate::secrets::TEST_NONCE, &values).scoped("request-1");
        let h = s.handles();
        let ask = |e: Value| sort(&json!({"fetch": e}), &c, &s, 1000.0, 0);
        let Sorted::Fetch(r, _) = ask(json!({"http": "post", "url": "https://api.example.com/x", "headers": {"authorization": {"bearer": h["TOKEN"]}}, "body": {"a": 1}})) else { panic!() };
        assert_eq!(r.headers, [("authorization".to_string(), "Bearer token-of-the-test".to_string())]);
        let Sorted::Fetch(r, _) = ask(json!({"http": "post", "url": format!("https://hooks.example.com/{}?wait=true", h["HOOK"].as_str().unwrap()), "form": {"k": h["HOOK"]}})) else { panic!() };
        assert_eq!((r.url.as_str(), r.body.as_deref()), ("https://hooks.example.com/hook/of-the-test?wait=true", Some("k=hook%2Fof-the-test")));
        // As a value of the query it is written as a query writes it, and its rule is the URL's.
        let Sorted::Fetch(r, _) = ask(json!({"http": "get", "url": "https://hooks.example.com/x?a=1", "query": {"key": h["HOOK"]}})) else { panic!() };
        assert_eq!(r.url, "https://hooks.example.com/x?a=1&key=hook%2Fof-the-test");
        for (bad, why) in [
            (json!({"http": "get", "url": "https://api.example.com/", "query": {"key": h["TOKEN"]}}), "fetch: secret TOKEN may not go in the URL (app.yaml secrets: TOKEN: its in)"),
            (json!({"http": "get", "url": "https://api.example.com/", "query": {"key": h["HOOK"]}}), "fetch: secret HOOK may not go to this URL's host (app.yaml secrets: HOOK: its hosts)"),
            (json!({"http": "get", "url": "https://hooks.example.com/", "headers": {"authorization": {"bearer": h["TOKEN"]}}}), "fetch: secret TOKEN may not go to hooks.example.com (app.yaml secrets: TOKEN: its hosts)"),
            (json!({"http": "post", "url": "https://api.example.com/", "body": {"t": h["TOKEN"]}}), "fetch: secret TOKEN may not go in the body (app.yaml secrets: TOKEN: its in)"),
            (json!({"http": "get", "url": "https://api.example.com/", "headers": {"authorization": h["SIGNING"]}}), "fetch: secret SIGNING may not go in the header authorization (app.yaml secrets: SIGNING: its in)"),
            // A value with a line break can't be a header, and the message doesn't quote it.
            (json!({"http": "get", "url": "https://api.example.com/", "headers": {"authorization": format!("a\nb {}", h["TOKEN"].as_str().unwrap())}}), "fetch: bad header \"authorization\""),
        ] {
            let Sorted::Done(a) = ask(bad) else { panic!() };
            assert_eq!(a["error"], json!(why));
        }
        // What fails after the fill never quotes a value: here a URL the secret made unreadable.
        let c = crate::config::check_config(&json!({"fetch": ["hooks.example.com"], "secrets": {"HOOK": {"hosts": ["hooks.example.com"], "in": "url"}}})).unwrap();
        let Value::Object(values) = json!({"HOOK": "https://hooks.example.com:notaport/secret-path"}) else { unreachable!() };
        let s = Secrets::new(crate::secrets::TEST_NONCE, &values);
        let Sorted::Done(a) = sort(&json!({"fetch": {"http": "get", "url": s.handles()["HOOK"]}}), &c, &s, 1000.0, 0) else { panic!() };
        assert_eq!(a["error"], json!("fetch: secret HOOK may not go to this URL's host (app.yaml secrets: HOOK: its hosts)"));
    }

    #[test]
    fn a_multipart_fetch_sends_stored_files() {
        let c = AppConfig { fetch: vec!["h.dev".into()], ..AppConfig::default() };
        let ask = |m: Value| sort(&json!({"fetch": {"http": "post", "url": "https://h.dev/x", "multipart": m}}), &c, &Secrets::default(), 1000.0, 0);
        let Sorted::Fetch(r, files) = ask(json!({"a": "1", "f": [{"blob": "k/a.png"}, {"blob": "k/b", "name": "b.txt", "type": "text/plain"}]})) else { panic!() };
        assert_eq!(files, ["k/a.png", "k/b"]);
        assert_eq!(sent_file(&files, "blob-1"), Some("k/b"));
        assert_eq!((sent_file(&files, "blob-2"), sent_file(&files, "file-0")), (None, None));
        assert_eq!(http::upload_json(r.upload.as_ref().unwrap()), json!({"multipart": [["a", {"text": "1"}],
            ["f", {"file": "blob-0", "name": "a.png", "type": null}], ["f", {"file": "blob-1", "name": "b.txt", "type": "text/plain"}]]}));
        for (bad, why) in [(json!({"f": {"file": "blob-0"}}), "{\"blob\" key}"), (json!({"f": {"blob": "../x"}}), "can't be empty, . or .."), (json!({"f": {"blob": "k", "size": 1}}), "not \"size\"")] {
            let Sorted::Done(a) = ask(bad) else { panic!() };
            assert!(a["error"].as_str().unwrap().contains(why), "{a}");
        }
        let Sorted::Done(a) = sort(&json!({"fetch": {"http": "put", "url": "https://h.dev/x", "file": "file-0"}}), &c, &Secrets::default(), 1000.0, 0) else { panic!() };
        assert!(a["error"].as_str().unwrap().contains("as a field of"), "{a}");
    }
}
